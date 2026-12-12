use super::*;

impl Discogs {
    pub(crate) fn predicted_next(&self, previous: &Track) -> Result<Option<Track>> {
        let Some(id) = previous
            .extra
            .get("discogs_release_id")
            .and_then(Value::as_i64)
        else {
            return Ok(None);
        };
        let Some(index) = previous
            .extra
            .get("discogs_track_index")
            .and_then(Value::as_i64)
        else {
            return Ok(None);
        };
        let data = self.tracklist(id)?;
        let Some(tracks) = data["tracks"].as_array() else {
            return Ok(None);
        };
        let Some(current) = tracks
            .iter()
            .find(|r| r["track_index"].as_i64() == Some(index))
        else {
            return Ok(None);
        };
        let Some(next) = tracks
            .iter()
            .find(|r| r["track_index"].as_i64() == Some(index + 1))
        else {
            return Ok(None);
        };
        let Some(side) = current["side"].as_str().filter(|s| !s.is_empty()) else {
            return Ok(None);
        };
        if next["side"].as_str() != Some(side) {
            return Ok(None);
        }
        let Some(title) = next["title"].as_str().filter(|s| !s.trim().is_empty()) else {
            return Ok(None);
        };
        let mut track = Track {
            title: title.to_owned(),
            artist: next["artist"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&previous.artist)
                .to_owned(),
            album: previous.album.clone(),
            cover_url: previous.cover_url.clone(),
            duration_ms: next["duration_seconds"]
                .as_i64()
                .filter(|d| *d > 0 && *d <= 1800)
                .map(|d| d * 1000),
            ..Default::default()
        };
        if track.identity() == previous.identity() {
            return Ok(None);
        }
        for key in [
            "release_id",
            "cover_url",
            "year",
            "label",
            "catalog_number",
            "track_count",
            "side_track_count",
        ] {
            let key = format!("discogs_{key}");
            if let Some(value) = previous.extra.get(&key) {
                track.extra.insert(key, value.clone());
            }
        }
        for key in ["position", "side", "track_index"] {
            track
                .extra
                .insert(format!("discogs_{key}"), next[key].clone());
        }
        if let Some(number) = previous
            .extra
            .get("discogs_side_track_number")
            .and_then(Value::as_i64)
        {
            track
                .extra
                .insert("discogs_side_track_number".into(), json!(number + 1));
        }
        if let Some(following) = tracks
            .iter()
            .find(|r| r["track_index"].as_i64() == Some(index + 2))
        {
            for key in ["title", "artist", "position", "side"] {
                track.extra.insert(
                    format!("discogs_expected_next_{key}"),
                    following[key].clone(),
                );
            }
        }
        track
            .extra
            .insert("discogs_match_source".into(), json!("sequence_inferred"));
        track
            .extra
            .insert("recognition_source".into(), json!("predicted"));
        Ok(Some(track))
    }
    pub fn enrich(&self, t: &mut Track, cfg: &Config, previous: Option<&Track>) -> Result<()> {
        self.enrich_with_selection(t, cfg, previous, None)
    }

    pub(crate) fn enrich_with_selection(
        &self,
        t: &mut Track,
        cfg: &Config,
        previous: Option<&Track>,
        selected_release: Option<i64>,
    ) -> Result<()> {
        if !cfg.discogs.enabled {
            return Ok(());
        };
        let title = normalized(&t.title);
        let prefix = track_search_prefix(&t.title);
        let wanted_title = track_match_key(&t.title);
        let wanted_artist = t.artist.as_str();
        let album_name = t.album.as_deref().unwrap_or_default();
        let wanted_album = album_match_key(album_name);
        if wanted_title.is_empty() || folded_key(wanted_artist).is_empty() {
            return Ok(());
        }
        let previous = previous.filter(|_| cfg.discogs.sequence_matching);
        let old_id = previous
            .and_then(|t| t.extra.get("discogs_release_id"))
            .and_then(Value::as_i64);
        let old_idx = previous
            .and_then(|t| t.extra.get("discogs_track_index"))
            .and_then(Value::as_i64);
        let context = MatchContext {
            title: &wanted_title,
            artist: wanted_artist,
            album: &wanted_album,
            album_name,
            performance_title: performance_suffix(strip_mastering(&t.title))
                .map(|(title, performance)| (track_match_key(title), performance)),
            old_id,
            old_idx,
            duration_ms: t.duration_ms,
        };

        // Album/artist-first search, using the current local collection. This
        // also finds tracks whose title spelling would never match a SQL prefix.
        // Scan release metadata and distinct track-level artist credits, not
        // every full track row. Compilation artists may differ from their
        // track artists; legacy SQL keys alone lose collaboration separators.
        let releases = self
            .db
            .query("SELECT release_id,title,artist FROM discogs_releases", [])?;
        let release_ids = releases
            .iter()
            .filter_map(|row| {
                let id = row["release_id"].as_i64()?;
                let artist = artist_similarity(wanted_artist, row["artist"].as_str().unwrap_or(""));
                let album = album_similarity(&wanted_album, row["title"].as_str().unwrap_or(""));
                // Include compilations via the album path; the individual track's
                // artist is checked below, not assumed from the release artist.
                (Some(id) == old_id
                    || Some(id) == selected_release
                    || artist >= 0.90
                    || album >= 0.90)
                    .then_some(id)
            })
            .collect::<Vec<_>>();
        let track_artists = self
            .db
            .query("SELECT DISTINCT artist FROM discogs_tracks", [])?;
        let artist_credits = track_artists
            .iter()
            .filter_map(|row| {
                let artist = row["artist"].as_str()?;
                (artist_similarity(wanted_artist, artist) >= 0.90).then_some(artist)
            })
            .collect::<Vec<_>>();
        // json_each avoids SQLite's bound-parameter limit for large collections.
        // No arbitrary LIMIT: it could hide a better or ambiguous candidate.
        let matches = self.db.query(
            "SELECT t.*,r.title release_title,r.artist release_artist,r.cover_url,r.year,r.label,r.catalog_number FROM discogs_tracks t JOIN discogs_releases r USING(release_id) WHERE t.release_id IN (SELECT value FROM json_each(?)) OR t.normalized_title=? OR replace(t.normalized_title,' ','')=replace(?,' ','') OR t.normalized_title LIKE ? OR t.normalized_artist=? OR t.artist IN (SELECT value FROM json_each(?))",
            params![serde_json::to_string(&release_ids)?, title, title, format!("{prefix}%"), normalized(&t.artist), serde_json::to_string(&artist_credits)?],
        )?;
        let mut rejected = std::collections::BTreeMap::<&str, usize>::new();
        let mut ranked = matches
            .iter()
            .filter_map(|row| match context.score(row) {
                Ok(evidence) => Some((row, evidence)),
                Err(reason) => {
                    *rejected.entry(reason).or_default() += 1;
                    None
                }
            })
            .collect::<Vec<_>>();
        ranked.sort_by(|a, b| b.1.score.total_cmp(&a.1.score));
        let best = ranked.first();
        let ambiguous = best.is_some_and(|(_, evidence)| {
            ranked
                .iter()
                .skip(1)
                .any(|(_, other)| ambiguous_match(*evidence, *other))
        });
        let accepted = best
            .is_some_and(|(_, evidence)| evidence.score >= cfg.discogs.min_match_confidence)
            && !ambiguous;
        // A selected pressing breaks ties only between tracks supported by
        // the fingerprint result. Normal matching remains the fallback.
        let mut selected = ranked.iter().filter(|(row, evidence)| {
            selected_release.is_some()
                && row["release_id"].as_i64() == selected_release
                && evidence.score >= cfg.discogs.min_match_confidence
                && context.supports_selected_release(row, *evidence)
        });
        let preferred = selected
            .next()
            .filter(|(_, best)| !selected.any(|(_, other)| ambiguous_match(*best, *other)));
        if cfg.debug.logs && tracing::enabled!(tracing::Level::TRACE) {
            let reason = if preferred.is_some() {
                "selected pressing supported"
            } else if best.is_none() {
                "no eligible candidate"
            } else if ambiguous {
                "ambiguous candidates"
            } else if !accepted {
                "below minimum confidence"
            } else {
                "accepted"
            };
            let top = ranked.iter().take(3).map(|(row, e)| format!(
                "#{}:{} {} / {} [title {:.3}, artist {:.3}, album {:.3}, sequence {}, performance alias {}, score {:.3}]",
                row["release_id"], row["track_index"], row["release_title"], row["title"],
                e.title, e.artist, e.album, e.sequence, e.performance_alias, e.score
            )).collect::<Vec<_>>().join("; ");
            let rejected_artists = if accepted || preferred.is_some() {
                String::new()
            } else {
                matches
                    .iter()
                    .filter(|row| {
                        title_similarity(
                            &wanted_title,
                            &track_match_key(row["title"].as_str().unwrap_or("")),
                            1.,
                        ) == 1.
                            && artist_similarity(
                                wanted_artist,
                                row["artist"].as_str().unwrap_or(""),
                            ) < 0.90
                    })
                    .take(3)
                    .map(|row| {
                        format!(
                            "#{}:{} {:?} [artist {:.3}]",
                            row["release_id"],
                            row["track_index"],
                            row["artist"],
                            artist_similarity(wanted_artist, row["artist"].as_str().unwrap_or(""))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            };
            tracing::trace!(
                "Discogs match for {} – {} (album {:?}): {reason}; {} contextual releases, {} matching track artist credits, {} candidate tracks, {} eligible; rejected {:?}; minimum {:.3}; top: {top}; rejected artist credits: {rejected_artists}",
                t.artist,
                t.title,
                t.album,
                release_ids.len(),
                artist_credits.len(),
                matches.len(),
                ranked.len(),
                rejected,
                cfg.discogs.min_match_confidence
            );
        }
        let chosen = preferred
            .or(best.filter(|_| accepted))
            .map(|(row, e)| (*row, e.score, e.title < 1. && !e.performance_alias));
        if let Some((v, score, was_typo)) = chosen {
            let id = v["release_id"].as_i64().context("Release id")?;
            let index = v["track_index"].as_i64().context("Track index")?;
            self.repair_cached_track_positions(id)?;
            let all = self.db.query(
                "SELECT * FROM discogs_tracks WHERE release_id=? ORDER BY track_index",
                [id],
            )?;
            let current = all
                .iter()
                .find(|row| row["track_index"].as_i64() == Some(index))
                .context("Matched Discogs track missing")?;
            // Display and count the *collection* title, not Shazam's spelling.
            // Otherwise even exact aliases and one-off Shazam typos alternate
            // between separate song identities and restart Pixoo animations.
            if let Some(collection_title) = v["title"].as_str()
                && !collection_title.is_empty()
                && t.title != collection_title
            {
                t.extra
                    .insert("shazam_original_title".into(), json!(t.title));
                t.title = collection_title.to_owned();
                if was_typo && cfg.debug.logs {
                    self.db.log(
                        "INFO",
                        &format!(
                            "Discogs corrected Shazam title to collection: {} – {} (release {id})",
                            t.artist, t.title
                        ),
                    );
                }
            }
            t.album = v["release_title"].as_str().map(str::to_owned);
            if t.duration_ms.is_none() {
                t.duration_ms = v["duration_seconds"]
                    .as_i64()
                    .filter(|s| *s > 0)
                    .map(|s| s * 1000);
            }
            for (a, b) in [
                ("release_id", "release_id"),
                ("position", "position"),
                ("side", "side"),
                ("track_index", "track_index"),
                ("cover_url", "cover_url"),
                ("year", "year"),
                ("label", "label"),
                ("catalog_number", "catalog_number"),
            ] {
                let value = if matches!(b, "position" | "side" | "track_index") {
                    &current[b]
                } else {
                    &v[b]
                };
                t.extra.insert(format!("discogs_{a}"), value.clone());
            }
            t.extra.insert("discogs_confidence".into(), json!(score));
            t.extra.insert(
                "discogs_match_source".into(),
                json!(if preferred.is_some() {
                    "selected_release"
                } else {
                    "collection"
                }),
            );
            t.extra
                .insert("discogs_track_count".into(), json!(all.len()));
            let side_tracks = all
                .iter()
                .filter(|r| r["side"] == current["side"])
                .collect::<Vec<_>>();
            t.extra
                .insert("discogs_side_track_count".into(), json!(side_tracks.len()));
            t.extra.insert(
                "discogs_side_track_number".into(),
                json!(
                    side_tracks
                        .iter()
                        .position(|r| r["track_index"] == index)
                        .map(|i| i + 1)
                ),
            );
            if let Some(next) = all.iter().find(|r| r["track_index"] == index + 1) {
                for key in ["title", "artist", "position", "side"] {
                    t.extra
                        .insert(format!("discogs_expected_next_{key}"), next[key].clone());
                }
            }
            if cfg.discogs.cover_source == "discogs" {
                if let Some(url) = &t.cover_url {
                    t.extra.insert("shazam_cover_url".into(), json!(url));
                }
                t.cover_url = v["cover_url"]
                    .as_str()
                    .map(str::to_owned)
                    .or(t.cover_url.clone());
            }
        }
        Ok(())
    }
}
