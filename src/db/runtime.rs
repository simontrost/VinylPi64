use super::{Db, rows};
use crate::model::Mode;
use anyhow::Result;
use chrono::Utc;
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

impl Db {
    pub fn log(&self, level: &str, message: &str) {
        match level {
            "ERROR" => tracing::error!("{message}"),
            "WARNING" => tracing::warn!("{message}"),
            "DEBUG" => tracing::debug!("{message}"),
            _ => tracing::info!("{message}"),
        }
        if let Err(e) = self.with(|c| {
            c.execute(
                "INSERT INTO runtime_logs(timestamp,level,logger,message) VALUES(?,?,?,?)",
                params![
                    Utc::now().timestamp_millis() as f64 / 1000.,
                    level,
                    "vinylpi64",
                    message
                ],
            )?;
            c.execute(
                "DELETE FROM runtime_logs WHERE id < (SELECT MAX(id)-3000 FROM runtime_logs)",
                [],
            )?;
            Ok(())
        }) {
            tracing::error!(error=%e,"Unable to persist diagnostic");
        }
    }
    pub fn last_status(&self, mode: Mode) -> Result<Option<Value>> {
        if mode == Mode::Off {
            return Ok(None);
        }
        self.with(|c| {
            if mode == Mode::Spotify && c.query_row("SELECT EXISTS(SELECT 1 FROM meta WHERE key='spotify_active_account')", [], |r| r.get::<_, bool>(0))? {
                let saved: Option<String> = c.query_row("SELECT s.value FROM meta s JOIN meta a ON a.key='spotify_active_account' AND s.key='spotify_status:'||a.value", [], |r| r.get(0)).optional()?;
                return saved.as_deref().map(serde_json::from_str::<Value>).transpose().map_err(Into::into);
            }
            let json: Option<String> = c.query_row(
                "SELECT status_json FROM source_status WHERE source=?",
                [mode.as_str()], |r| r.get(0),
            ).optional()?;
            let cached: Option<Value> = json.as_deref().map(serde_json::from_str::<Value>).transpose()?;
            if let Some(mut remembered) = cached.filter(|s| {
                s["artist"].as_str().is_some_and(|a| !a.is_empty())
                    && s["title"].as_str().is_some_and(|t| !t.is_empty())
            }) {
                if remembered["cover_url"].as_str().is_none_or(|url| url.is_empty()) {
                    let table = if mode == Mode::Spotify { "spotify_songs" } else { "songs" };
                    let query = format!("SELECT cover_url,album FROM {table} WHERE artist=? AND title=? ORDER BY updated_at DESC LIMIT 1");
                    let album = rows(c, &query, params![remembered["artist"].as_str(), remembered["title"].as_str()])?
                        .into_iter().next();
                    if let Some(entry) = album {
                        if entry["cover_url"].as_str().is_some_and(|url| !url.is_empty()) {
                            remembered["cover_url"] = entry["cover_url"].clone();
                        }
                        if remembered["album"].as_str().is_none_or(|name| name.is_empty()) {
                            remembered["album"] = entry["album"].clone();
                        }
                    }
                }
                return Ok(Some(remembered));
            }
            // Databases can have song history without a stored source status.
            // Recover the last known song for the dashboard only, without
            // marking it playing or incrementing any statistics.
            let query = if mode == Mode::Spotify {
                "SELECT s.artist,s.title,s.album,s.cover_url,s.genre,s.track_id,s.artist_id,s.duration_ms FROM spotify_songs s LEFT JOIN (SELECT song_key, MAX(occurred_at) last_at FROM playback_events WHERE source='spotify' AND event_type='play' GROUP BY song_key) p ON p.song_key=s.track_id ORDER BY COALESCE(p.last_at,s.updated_at) DESC,s.updated_at DESC LIMIT 1"
            } else {
                "SELECT s.artist,s.title,s.album,s.cover_url,s.genre,s.shazam_track_id AS track_id,s.shazam_artist_id AS artist_id,s.duration_ms FROM songs s LEFT JOIN (SELECT song_key, MAX(occurred_at) last_at FROM playback_events WHERE source='vinyl' AND event_type='play' GROUP BY song_key) p ON p.song_key=s.song_key ORDER BY COALESCE(p.last_at,s.updated_at) DESC,s.updated_at DESC LIMIT 1"
            };
            let candidate = rows(c, query, [])?.into_iter().next();
            Ok(candidate.map(|mut track| {
                track["source"] = json!(mode.as_str());
                track["is_playing"] = json!(false);
                track
            }))
        })
    }
    pub fn save_status(&self, mode: Mode, v: &Value) -> Result<()> {
        self.with(|c|{if mode == Mode::Spotify && let Some(id) = v["spotify_account_id"].as_str() {
            c.execute("INSERT OR REPLACE INTO meta(key,value) VALUES(?,?)", params![format!("spotify_status:{id}"),v.to_string()])?;
        }
        c.execute("INSERT INTO source_status(source,status_json) VALUES(?,?) ON CONFLICT(source) DO UPDATE SET status_json=excluded.status_json,updated_at=strftime('%s','now')",params![mode.as_str(),v.to_string()])?;Ok(())})
    }
}
