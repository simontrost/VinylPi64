use super::*;

impl Discogs {
    pub(super) fn repair_cached_track_positions(&self, release_id: i64) -> Result<()> {
        let existing = self.db.query(
            "SELECT track_index,position FROM discogs_tracks WHERE release_id=? ORDER BY track_index",
            [release_id],
        )?;
        if existing.is_empty()
            || existing.iter().all(|row| {
                row["position"]
                    .as_str()
                    .is_some_and(|p| !p.trim().is_empty())
            })
        {
            return Ok(());
        }
        let cached = self.db.query(
            "SELECT payload FROM rust_cache WHERE key=?",
            [format!("discogs-release:{release_id}")],
        )?;
        let Some(payload) = cached.first().and_then(|row| row["payload"].as_str()) else {
            // Imported legacy collections may not have a cached Discogs release.
            // A fresh collection sync will populate it, without speculative sides.
            return Ok(());
        };
        let Ok(detail) = serde_json::from_str::<Value>(payload) else {
            tracing::warn!(
                release_id,
                "Cached Discogs release is invalid; skipping automatic position repair"
            );
            return Ok(());
        };
        let entries = release_track_entries(&detail);
        if entries.len() != existing.len() {
            tracing::warn!(
                release_id,
                stored = existing.len(),
                cached = entries.len(),
                "Discogs tracklist changed; skipping position repair until resync"
            );
            return Ok(());
        }
        let repairs = existing
            .iter()
            .zip(entries)
            .filter_map(|(row, entry)| {
                if row["position"]
                    .as_str()
                    .is_some_and(|p| !p.trim().is_empty())
                {
                    return None;
                }
                Some((
                    row["track_index"].as_i64()?,
                    effective_track_position(entry)?,
                ))
            })
            .collect::<Vec<_>>();
        if repairs.is_empty() {
            return Ok(());
        }
        self.db.with(|conn| {
            let tx = conn.transaction()?;
            for (index, position) in &repairs {
                tx.execute(
                    "UPDATE discogs_tracks SET position=?,side=? WHERE release_id=? AND track_index=? AND (position IS NULL OR trim(position)='')",
                    params![position, side_for_position(position), release_id, index],
                )?;
            }
            tx.commit()?;
            Ok(())
        })?;
        tracing::info!(
            release_id,
            repaired = repairs.len(),
            "Repaired Discogs index-track positions from cached release"
        );
        Ok(())
    }

    /// Restore missing durations from the exact release snapshot already stored
    /// during collection sync. This also repairs older imported databases without
    /// requiring another full Discogs synchronization.
    pub(super) fn repair_cached_track_durations(&self, release_id: i64) -> Result<()> {
        let tracks = self.db.query(
            "SELECT track_index,title,duration_seconds FROM discogs_tracks WHERE release_id=? ORDER BY track_index",
            [release_id],
        )?;
        if tracks.is_empty()
            || !tracks
                .iter()
                .any(|row| row["duration_seconds"].as_i64().is_none_or(|v| v <= 0))
        {
            return Ok(());
        }
        let cached = self.db.query(
            "SELECT payload FROM rust_cache WHERE key=?",
            [format!("discogs-release:{release_id}")],
        )?;
        let Some(raw) = cached.first().and_then(|row| row["payload"].as_str()) else {
            return Ok(());
        };
        let Ok(detail) = serde_json::from_str::<Value>(raw) else {
            return Ok(());
        };
        let Some(durations) = aligned_durations(&tracks, &detail) else {
            return Ok(());
        };
        self.db.with(|conn| {
            let tx = conn.transaction()?;
            for (row, seconds) in tracks.iter().zip(durations) {
                if let Some(seconds) = seconds {
                    tx.execute(
                        "UPDATE discogs_tracks SET duration_seconds=? WHERE release_id=? AND track_index=? AND (duration_seconds IS NULL OR duration_seconds<=0)",
                        params![seconds, release_id, row["track_index"].as_i64()],
                    )?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn tracklist(&self, id: i64) -> Result<Value> {
        self.repair_cached_track_positions(id)?;
        self.repair_cached_track_durations(id)?;
        let release = self
            .db
            .query(
                "SELECT title,artist FROM discogs_releases WHERE release_id=?",
                [id],
            )?
            .into_iter()
            .next()
            .context("Release not found")?;
        let tracks=self.db.query("SELECT track_index,position,side,title,artist,duration_seconds FROM discogs_tracks WHERE release_id=? ORDER BY track_index",[id])?;
        Ok(
            json!({"ok":true,"release_id":id,"title":release["title"],"artist":release["artist"],"tracks":tracks,"track_count":tracks.len()}),
        )
    }
    /// Supplement incomplete tracklists without inventing exact pressing lengths:
    /// cached / exact Discogs release first, Discogs master second, MusicBrainz last.
    /// A missing external service must never break the locally stored tracklist.
    pub async fn tracklist_with_durations(&self, id: i64) -> Result<Value> {
        let mut result = self.tracklist(id)?;
        let needs_durations = |data: &Value| {
            data["tracks"].as_array().is_some_and(|tracks| {
                tracks
                    .iter()
                    .any(|track| track["duration_seconds"].as_i64().is_none_or(|v| v <= 0))
            })
        };
        if !needs_durations(&result) {
            return Ok(result);
        }

        if !std::env::var("DISCOGS_API_TOKEN")
            .unwrap_or_default()
            .trim()
            .is_empty()
        {
            // Both positive and negative Discogs lookups are cached for one week.
            let key = format!("discogs-track-duration-lookup:{id}");
            let supplement = if let Some(cached) = self.db.cache(&key)? {
                Some(cached)
            } else {
                match self.get(&format!("/releases/{id}")).await {
                    Ok(release) => {
                        let master_id = release["master_id"].as_i64().filter(|id| *id > 0);
                        let master = if let Some(master_id) = master_id {
                            match self.get(&format!("/masters/{master_id}")).await {
                                Ok(master) => master,
                                Err(error) => {
                                    tracing::warn!(release_id = id, master_id, %error, "Discogs master durations unavailable");
                                    Value::Null
                                }
                            }
                        } else {
                            Value::Null
                        };
                        let supplement = json!({"release": release, "master": master});
                        self.db.put_cache(&key, &supplement, 7 * 86400)?;
                        Some(supplement)
                    }
                    Err(error) => {
                        tracing::warn!(release_id = id, %error, "Discogs duration lookup unavailable; trying MusicBrainz");
                        None
                    }
                }
            };
            if let Some(supplement) = supplement
                && let Some(tracks) = result["tracks"].as_array_mut()
            {
                let exact = supplement_track_durations(tracks, &supplement["release"], false);
                if exact > 0 {
                    // Only the user's exact Discogs release is persisted as exact.
                    self.db.with(|conn| {
                        let tx = conn.transaction()?;
                        for track in tracks.iter() {
                            if let (Some(index), Some(seconds)) = (
                                track["track_index"].as_i64(), track["duration_seconds"].as_i64(),
                            ) {
                                tx.execute(
                                    "UPDATE discogs_tracks SET duration_seconds=? WHERE release_id=? AND track_index=? AND (duration_seconds IS NULL OR duration_seconds<=0)",
                                    params![seconds, id, index],
                                )?;
                            }
                        }
                        tx.commit()?;
                        Ok(())
                    })?;
                }
                supplement_track_durations(tracks, &supplement["master"], true);
            }
        }

        if needs_durations(&result) {
            match self.supplement_musicbrainz_tracklist(id, &mut result).await {
                Ok(()) => {
                    // Avoid duplicate browser requests on rebuilt binaries.
                    result["duration_lookup_attempted"] = json!(true);
                }
                Err(error) => {
                    tracing::warn!(release_id = id, %error, "MusicBrainz track durations unavailable; showing local tracklist");
                    // Leave the compatibility fallback enabled if the Pi has
                    // no internet but the dashboard browser does.
                }
            }
        }
        Ok(result)
    }

    /// Rate-limit MusicBrainz lookups and keep them out of the hot playback path.
    /// This is only called when the user expands a tracklist with missing lengths.
    pub(super) async fn musicbrainz_request(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<Value> {
        let mut last = self.rate.lock().await;
        tokio::time::sleep_until(*last).await;
        *last = tokio::time::Instant::now() + Duration::from_millis(1100);
        drop(last);
        net::json(request).await
    }

    pub(super) async fn find_musicbrainz_durations(
        &self,
        release: &Value,
    ) -> Result<Option<Vec<Option<i64>>>> {
        let title = release["title"].as_str().unwrap_or("").trim();
        let artist = release["artist"].as_str().unwrap_or("").trim();
        if title.is_empty() || artist.is_empty() {
            return Ok(None);
        }
        // Quoted Lucene terms prevent unrelated artists / albums being matched.
        let clean = |s: &str| s.replace(['"', '\\'], " ");
        let query = format!(
            "release:\"{}\" AND artist:\"{}\"",
            clean(title),
            clean(artist)
        );
        let search = self
            .musicbrainz_request(
                self.client
                    .get("https://musicbrainz.org/ws/2/release")
                    .query(&[("query", query.as_str()), ("fmt", "json"), ("limit", "12")]),
            )
            .await?;
        let candidates = search["releases"].as_array().cloned().unwrap_or_default();
        let mut checked = 0;
        for candidate in candidates {
            let candidate_title = candidate["title"].as_str().unwrap_or("");
            if normalized(candidate_title) != normalized(title)
                || candidate["score"].as_i64().unwrap_or(0) < 90
            {
                continue;
            }
            let Some(mbid) = candidate["id"].as_str() else {
                continue;
            };
            // A handful of editions are enough; never perform unbounded API calls.
            if checked >= 4 {
                break;
            }
            checked += 1;
            let detail = self
                .musicbrainz_request(
                    self.client
                        .get(format!("https://musicbrainz.org/ws/2/release/{mbid}"))
                        .query(&[("inc", "recordings"), ("fmt", "json")]),
                )
                .await?;
            if let Some(durations) = aligned_musicbrainz_durations(
                release["tracks"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]),
                &detail,
            ) && durations.iter().any(Option::is_some)
            {
                return Ok(Some(durations));
            }
        }
        Ok(None)
    }

    pub(super) async fn supplement_musicbrainz_tracklist(
        &self,
        id: i64,
        result: &mut Value,
    ) -> Result<()> {
        let key = format!("discogs-track-duration-mb:{id}");
        let durations = if let Some(cached) = self.db.cache(&key)? {
            cached["durations"]
                .as_array()
                .map(|values| values.iter().map(Value::as_i64).collect::<Vec<_>>())
        } else {
            let found = self.find_musicbrainz_durations(result).await?;
            // Short negative cache; valid approximate lengths are reusable for a month.
            self.db.put_cache(
                &key,
                &json!({"durations": found}),
                if found.is_some() { 30 * 86400 } else { 86400 },
            )?;
            found
        };
        if let (Some(tracks), Some(durations)) = (result["tracks"].as_array_mut(), durations) {
            supplement_musicbrainz_durations(tracks, &durations);
        }
        Ok(())
    }
}
