//! Cache-backed duration resolution. Network lookups never run in the recognition loop.
use crate::{
    db::Db,
    discogs::{Discogs, normalized},
    metadata::Metadata,
    model::Track,
};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;

fn identity(track: &Track) -> Option<(i64, i64)> {
    Some((
        track.extra.get("discogs_release_id")?.as_i64()?,
        track.extra.get("discogs_track_index")?.as_i64()?,
    ))
}
fn release_key(id: i64) -> String {
    format!("prediction-duration-release-v1:{id}")
}
fn recording_key(id: i64, index: i64) -> String {
    format!("prediction-duration-recording-v1:{id}:{index}")
}
fn valid_ms(value: Option<i64>) -> Option<i64> {
    value.filter(|v| (1_000..=1_800_000).contains(v))
}
fn matches_title(row: &Value, title: &str) -> bool {
    row["title"]
        .as_str()
        .is_some_and(|s| normalized(s) == normalized(title))
}
fn row_duration(row: &Value, title: &str) -> Option<(i64, &'static str)> {
    if !matches_title(row, title) {
        return None;
    }
    let ms = valid_ms(
        row["duration_seconds"]
            .as_i64()
            .and_then(|s| s.checked_mul(1000)),
    )?;
    let source = if row["duration_source"] == "musicbrainz" {
        "MusicBrainz tracklist"
    } else if row["duration_approximate"] == true {
        "Discogs master"
    } else {
        "Discogs release"
    };
    Some((ms, source))
}

/// The exact pressing takes precedence. Approximate results are kept in the
/// expiring cache, not written to discogs_tracks as if they were exact lengths.
fn cached_duration(db: &Db, track: &Track) -> anyhow::Result<Option<(i64, &'static str)>> {
    let Some((id, index)) = identity(track) else {
        return Ok(None);
    };
    let rows = db.query(
        "SELECT title,duration_seconds FROM discogs_tracks WHERE release_id=? AND track_index=?",
        [id, index],
    )?;
    if let Some(duration) = rows.first().and_then(|r| row_duration(r, &track.title)) {
        return Ok(Some(duration));
    }
    if let Some(data) = db.cache(&release_key(id))?
        && let Some(row) = data["tracks"].as_array().and_then(|rows| {
            rows.iter()
                .find(|r| r["track_index"].as_i64() == Some(index))
        })
        && let Some(duration) = row_duration(row, &track.title)
    {
        return Ok(Some(duration));
    }
    if let Some(data) = db.cache(&recording_key(id, index))?
        && matches_title(&data, &track.title)
        && data["artist"]
            .as_str()
            .is_some_and(|a| normalized(a) == normalized(&track.artist))
        && let Some(ms) = valid_ms(data["duration_ms"].as_i64())
    {
        return Ok(Some((ms, "MusicBrainz recording")));
    }
    Ok(None)
}

/// Returns true only if a missing duration was supplied. Already known lengths
/// stay untouched, and callers can use the same duration in status/statistics.
pub(crate) fn fill_cached(db: &Db, track: &mut Track) -> bool {
    if valid_ms(track.duration_ms).is_some() {
        return false;
    }
    track.duration_ms = None;
    match cached_duration(db, track) {
        Ok(Some((ms, source))) => {
            track.duration_ms = Some(ms);
            track.extra.insert("duration_source".into(), json!(source));
            track.extra.insert(
                "duration_approximate".into(),
                json!(source != "Discogs release"),
            );
            true
        }
        Ok(None) => false,
        Err(e) => {
            db.log(
                "WARNING",
                &format!("Prediction duration cache unavailable: {e}"),
            );
            false
        }
    }
}

#[derive(Default)]
pub(crate) struct DurationResolver {
    active: Option<(i64, JoinHandle<()>)>,
    attempts: HashMap<(i64, i64), Instant>,
}
impl Drop for DurationResolver {
    fn drop(&mut self) {
        if let Some((_, task)) = self.active.take() {
            task.abort();
        }
    }
}
impl DurationResolver {
    /// Resolve the release once and prefetch at most three individual recordings
    /// on the current side if the release/master/MB tracklist still lacks lengths.
    pub fn request(
        &mut self,
        track: &Track,
        discogs: &Arc<Discogs>,
        metadata: &Arc<Metadata>,
        db: &Db,
    ) {
        let Some((id, index)) = identity(track) else {
            return;
        };
        if let Some((active_id, task)) = &self.active
            && !task.is_finished()
        {
            if *active_id == id {
                return;
            }
            task.abort();
        }
        let now = Instant::now();
        self.attempts
            .retain(|_, attempted| now.duration_since(*attempted) < Duration::from_secs(300));
        if self.attempts.contains_key(&(id, index)) {
            return;
        }
        self.attempts.insert((id, index), now);
        let discogs = discogs.clone();
        let metadata = metadata.clone();
        let db = db.clone();
        let task = tokio::spawn(async move {
            let result = tokio::time::timeout(
                Duration::from_secs(90),
                resolve(id, index, &discogs, &metadata, &db),
            )
            .await;
            match result {
                Ok(Ok(())) => (),
                Ok(Err(e)) => db.log(
                    "WARNING",
                    &format!("Prediction duration lookup failed for release {id}: {e}"),
                ),
                Err(_) => db.log(
                    "WARNING",
                    &format!("Prediction duration lookup timed out for release {id}"),
                ),
            }
        });
        self.active = Some((id, task));
    }
}

/// Shared by the dashboard's tracklist endpoint and the background prefetch.
/// Preserve exact local lengths and merge only identity-checked cached results.
pub(crate) async fn resolved_tracklist(
    discogs: &Discogs,
    db: &Db,
    id: i64,
) -> anyhow::Result<Value> {
    let mut data = discogs.tracklist(id)?;
    let missing = data["tracks"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|r| r["duration_seconds"].as_i64().is_none_or(|d| d <= 0))
    });
    if !missing {
        return Ok(data);
    }
    let supplement = if let Some(cached) = db.cache(&release_key(id))? {
        cached
    } else {
        db.log(
            "DEBUG",
            &format!("Resolving track durations for Discogs release {id}"),
        );
        let result = match discogs.tracklist_with_durations(id).await {
            Ok(result) => result,
            Err(e) => {
                db.log(
                    "WARNING",
                    &format!("Extended tracklist lookup failed: {e}; using local tracks"),
                );
                data.clone()
            }
        };
        let rows = result["tracks"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let known = rows
            .iter()
            .filter(|r| r["duration_seconds"].as_i64().is_some_and(|d| d > 0))
            .count();
        db.put_cache(
            &release_key(id),
            &result,
            if known == rows.len() && known > 0 {
                30 * 86400
            } else {
                300
            },
        )?;
        db.log(
            "DEBUG",
            &format!(
                "Prediction durations for release {id}: {known}/{} resolved from tracklist",
                rows.len()
            ),
        );
        result
    };
    if supplement["duration_lookup_attempted"] == true {
        data["duration_lookup_attempted"] = json!(true);
    }
    if let Some(rows) = data["tracks"].as_array_mut() {
        for row in rows {
            if row["duration_seconds"].as_i64().is_some_and(|d| d > 0) {
                continue;
            }
            let Some(index) = row["track_index"].as_i64() else {
                continue;
            };
            let title = row["title"].as_str().unwrap_or_default().to_owned();
            if let Some(found) = supplement["tracks"]
                .as_array()
                .and_then(|r| r.iter().find(|r| r["track_index"].as_i64() == Some(index)))
                && matches_title(found, &title)
                && found["duration_seconds"].as_i64().is_some_and(|d| d > 0)
            {
                for key in [
                    "duration_seconds",
                    "duration_approximate",
                    "duration_source",
                ] {
                    if let Some(value) = found.get(key) {
                        row[key] = value.clone();
                    }
                }
            } else if let Some(found) = db.cache(&recording_key(id, index))?
                && matches_title(&found, &title)
                && found["artist"].as_str().is_some_and(|a| {
                    normalized(a) == normalized(row["artist"].as_str().unwrap_or_default())
                })
                && let Some(ms) = valid_ms(found["duration_ms"].as_i64())
            {
                row["duration_seconds"] = json!((ms + 500) / 1000);
                row["duration_approximate"] = json!(true);
                row["duration_source"] = json!("musicbrainz");
            }
        }
    }
    Ok(data)
}

async fn resolve(
    id: i64,
    index: i64,
    discogs: &Discogs,
    metadata: &Metadata,
    db: &Db,
) -> anyhow::Result<()> {
    let data = resolved_tracklist(discogs, db, id).await?;
    let Some(rows) = data["tracks"].as_array() else {
        return Ok(());
    };
    let Some(current) = rows
        .iter()
        .find(|r| r["track_index"].as_i64() == Some(index))
    else {
        return Ok(());
    };
    let side = &current["side"];
    for row in rows.iter().filter(|r| {
        r["track_index"]
            .as_i64()
            .is_some_and(|i| i >= index && i <= index.saturating_add(2))
            && &r["side"] == side
    }) {
        let Some(i) = row["track_index"].as_i64() else {
            continue;
        };
        let Some(title) = row["title"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(artist) = row["artist"].as_str().filter(|s| !s.is_empty()) else {
            continue;
        };
        let mut track = Track {
            title: title.into(),
            artist: artist.into(),
            album: data["title"].as_str().map(str::to_owned),
            ..Default::default()
        };
        track.extra.insert("discogs_release_id".into(), json!(id));
        track.extra.insert("discogs_track_index".into(), json!(i));
        if fill_cached(db, &mut track) || db.cache(&recording_key(id, i))?.is_some() {
            continue;
        }
        // Metadata::enrich performs a rate-limited exact-title recording lookup.
        // The result is approximate, since it is not the physical pressing.
        match metadata.enrich(&mut track).await {
            Ok(()) => {
                let ms = valid_ms(track.duration_ms);
                db.put_cache(
                    &recording_key(id, i),
                    &json!({"title": title, "artist": artist, "duration_ms": ms}),
                    if ms.is_some() { 30 * 86400 } else { 300 },
                )?;
                db.log(
                    "DEBUG",
                    &format!(
                        "Prediction duration: {artist} – {title}: {} (MusicBrainz recording)",
                        ms.map_or_else(
                            || "unknown".into(),
                            |v| format!("{:.1}s", v as f64 / 1000.)
                        )
                    ),
                );
            }
            Err(e) => db.log(
                "WARNING",
                &format!("Prediction recording duration lookup failed: {e}"),
            ),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cached_track_lengths() {
        let row = json!({"title":"Track A","duration_seconds":120,"duration_approximate":true,"duration_source":"musicbrainz"});
        assert_eq!(
            row_duration(&row, "track a"),
            Some((120_000, "MusicBrainz tracklist"))
        );
        assert_eq!(row_duration(&row, "Track B"), None);
        assert_eq!(
            row_duration(
                &json!({"title":"Track A","duration_seconds":null}),
                "Track A"
            ),
            None
        );
    }
    #[test]
    fn preserves_exact_durations() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("durations.db")).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO discogs_releases(release_id,title,artist) VALUES(7,'Album','Artist')", [])?;
            c.execute("INSERT INTO discogs_tracks(release_id,track_index,title,artist,duration_seconds,normalized_title,normalized_artist) VALUES(7,1,'Track A','Artist',NULL,'track a','artist')", [])?;
            Ok(())
        }).unwrap();
        db.put_cache(&release_key(7), &json!({"tracks":[{"track_index":1,"title":"Track A","duration_seconds":120,"duration_approximate":true}]}), 60).unwrap();
        let mut t = Track {
            title: "Track A".into(),
            artist: "Artist".into(),
            ..Default::default()
        };
        t.extra.insert("discogs_release_id".into(), json!(7));
        t.extra.insert("discogs_track_index".into(), json!(1));
        assert!(fill_cached(&db, &mut t));
        assert_eq!(t.duration_ms, Some(120_000));
        assert_eq!(t.extra["duration_source"], "Discogs master");
        let rows = db
            .query(
                "SELECT duration_seconds FROM discogs_tracks WHERE release_id=7",
                [],
            )
            .unwrap();
        assert!(rows[0]["duration_seconds"].is_null());
        db.with(|c| {
            c.execute(
                "UPDATE discogs_tracks SET duration_seconds=110 WHERE release_id=7",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        t.duration_ms = None;
        assert!(fill_cached(&db, &mut t));
        assert_eq!(t.duration_ms, Some(110_000));
    }
}
