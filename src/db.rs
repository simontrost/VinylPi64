use crate::model::{Mode, Track, album_identity, canonical_album_name, normalize, canonical_title};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Local, Utc};
use rusqlite::{Connection, OptionalExtension, params, types::ValueRef};
use serde_json::{Value, json};
use std::{
    path::Path,
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);
pub fn rows(c: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
    let mut stmt = c.prepare(sql)?;
    let names = stmt
        .column_names()
        .iter()
        .map(|s| s.to_string())
        .collect::<Vec<_>>();
    let result = stmt
        .query_map(args, |r| {
            let mut obj = serde_json::Map::new();
            for (i, n) in names.iter().enumerate() {
                let v = match r.get_ref(i)? {
                    ValueRef::Null => Value::Null,
                    ValueRef::Integer(v) => json!(v),
                    ValueRef::Real(v) => json!(v),
                    ValueRef::Text(v) => json!(String::from_utf8_lossy(v)),
                    ValueRef::Blob(_) => Value::Null,
                };
                obj.insert(n.clone(), v);
            }
            Ok(Value::Object(obj))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(result)
}
/// Group historical album editions at read-time. No migration or rewriting
/// of recorded events is necessary, and original release names remain intact
/// in SQLite for auditing. Artists are included to prevent false merges.
fn rank_albums(rows: Vec<Value>) -> Vec<Value> {
    struct Album {
        name: String,
        artist: String,
        cover_url: Option<String>,
        count: i64,
    }
    let mut by_identity: HashMap<String, Album> = HashMap::new();
    for row in rows {
        let Some(raw_name) = row["name"].as_str() else { continue };
        let name = canonical_album_name(raw_name);
        if name.is_empty() { continue; }
        let artist = row["artist"].as_str().unwrap_or("");
        let count = row["count"].as_i64().unwrap_or(0);
        if count <= 0 { continue; }
        let cover = row["cover_url"].as_str().filter(|s| !s.is_empty()).map(str::to_owned);
        let entry = by_identity.entry(album_identity(artist, raw_name)).or_insert_with(|| Album {
            name,
            artist: artist.to_owned(),
            cover_url: None,
            count: 0,
        });
        entry.count += count;
        if entry.cover_url.is_none() {
            entry.cover_url = cover;
        }
    }
    let mut result = by_identity.into_values().collect::<Vec<_>>();
    result.sort_by(|a,b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    result.into_iter().take(10).map(|a| json!({
        "name": a.name,
        "artist": a.artist,
        "cover_url": a.cover_url,
        "count": a.count,
    })).collect()
}

pub fn snapshot(source: &Path, dest: &Path) -> Result<()> {
    let c = Connection::open_with_flags(source, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut to = Connection::open(dest)?;
    rusqlite::backup::Backup::new(&c, &mut to)?.run_to_completion(
        128,
        Duration::from_millis(10),
        None,
    )?;
    let check: String = to.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(check == "ok", "Database integrity check failed");
    Ok(())
}
// Keep schema evolution in one transaction: an interrupted upgrade must not
// leave partially applied columns or annual statistics behind.
fn initialize_schema(connection: &mut Connection) -> Result<()> {
    let tx = connection.transaction()?;
    tx.execute_batch(include_str!("../migrations/001_compatible.sql"))?;

    // Add columns introduced after the original Python schema. The reference
    // database is built from the same bundled schema as a fresh installation.
    let reference = Connection::open_in_memory()?;
    reference.execute_batch(include_str!("../migrations/001_compatible.sql"))?;
    let tables = rows(
        &reference,
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
        [],
    )?;
    for table in tables {
        let name = table["name"].as_str().context("table name")?;
        let expected = rows(&reference, &format!("PRAGMA table_info({name})"), [])?;
        let actual = rows(&tx, &format!("PRAGMA table_info({name})"), [])?;
        for column in expected {
            if actual.iter().any(|existing| existing["name"] == column["name"]) {
                continue;
            }
            let key = column["name"].as_str().context("column")?;
            let ty = column["type"].as_str().context("column type")?;
            ensure!(
                column["pk"].as_i64() == Some(0),
                "Cannot migrate missing key {name}.{key}"
            );
            tx.execute_batch(&format!("ALTER TABLE {name} ADD COLUMN {key} {ty}"))?;
            // SQLite cannot ADD a column with a non-constant default.
            // Populate old rows after the column has been added.
            if let Some(default) = column["dflt_value"].as_str() {
                tx.execute_batch(&format!(
                    "UPDATE {name} SET {key}={default} WHERE {key} IS NULL"
                ))?;
            }
        }
    }

    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS runtime_logs(id INTEGER PRIMARY KEY AUTOINCREMENT, timestamp REAL NOT NULL, level TEXT NOT NULL, logger TEXT NOT NULL, message TEXT NOT NULL, details TEXT);
         CREATE TABLE IF NOT EXISTS rust_cache(key TEXT PRIMARY KEY,payload TEXT NOT NULL,expires INTEGER NOT NULL);
         INSERT OR REPLACE INTO meta(key,value) VALUES('rust_schema_version','1');",
    )?;

    // Historical Python aggregates have no event timestamps. Seed the annual
    // snapshot exactly once rather than fabricating individual play events.
    for (source, table, key, albums, count, usage) in [
        ("vinyl", "songs", "song_key", "album_sessions", "session_count", "listening_totals"),
        ("spotify", "spotify_songs", "track_id", "spotify_album_totals", "play_count", "spotify_listening_totals"),
    ] {
        let marker = format!("annual_seed_{source}_v1");
        let seeded = tx
            .query_row("SELECT 1 FROM meta WHERE key=?", [&marker], |row| row.get::<_, i64>(0))
            .optional()?
            .is_some();
        if seeded {
            continue;
        }
        tx.execute(
            &format!("INSERT INTO yearly_plays(source,year,song_key,artist,title,album,count) SELECT ?,2026,{key},artist,title,album,play_count FROM {table} WHERE play_count>0 ON CONFLICT DO NOTHING"),
            [source],
        )?;
        tx.execute(
            &format!("INSERT INTO yearly_albums(source,year,album,count) SELECT ?,2026,album,{count} FROM {albums} WHERE {count}>0 ON CONFLICT DO NOTHING"),
            [source],
        )?;
        tx.execute(
            &format!("INSERT INTO yearly_usage(source,year,kind,seconds) SELECT ?,2026,'listening',total_seconds FROM {usage} WHERE id=1 AND total_seconds>0 ON CONFLICT DO NOTHING"),
            [source],
        )?;
        if source == "vinyl" {
            tx.execute_batch("INSERT INTO yearly_usage(source,year,kind,seconds) SELECT 'vinyl',2026,'pickup',total_seconds FROM pickup_usage_totals WHERE id=1 AND total_seconds>0 ON CONFLICT DO NOTHING")?;
        }
        tx.execute("INSERT INTO meta(key,value) VALUES(?,'2026')", [marker])?;
    }
    tx.commit()?;
    Ok(())
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let connection = Connection::open(path)?;
        connection.busy_timeout(Duration::from_secs(5))?;
        connection.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL;")?;

        let initialized = connection
            .query_row(
                "SELECT value FROM meta WHERE key='rust_schema_version'",
                [],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .is_some();
        if !initialized && path.metadata()?.len() > 4096 {
            snapshot(
                path,
                &path.with_extension(format!("pre-rust-{}.db", uuid::Uuid::new_v4())),
            )?;
        }

        let db = Self(Arc::new(Mutex::new(connection)));
        db.with(initialize_schema)?;
        Ok(db)
    }
    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut c = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("Database mutex poisoned"))?;
        f(&mut c)
    }
    pub async fn call<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let d = self.clone();
        tokio::task::spawn_blocking(move || d.with(f)).await?
    }
    pub fn query(&self, sql: &str, args: impl rusqlite::Params) -> Result<Vec<Value>> {
        self.with(|c| rows(c, sql, args))
    }
    pub fn cache(&self, key: &str) -> Result<Option<Value>> {
        self.with(|c| {
            let s: Option<String> = c
                .query_row(
                    "SELECT payload FROM rust_cache WHERE key=? AND expires>?",
                    params![key, Utc::now().timestamp()],
                    |r| r.get(0),
                )
                .optional()?;
            s.map(|s| Ok(serde_json::from_str(&s)?)).transpose()
        })
    }
    pub fn put_cache(&self, key: &str, v: &Value, ttl: i64) -> Result<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO rust_cache VALUES(?,?,?)",
                params![key, v.to_string(), Utc::now().timestamp() + ttl],
            )?;
            Ok(())
        })
    }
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
    pub fn record_play(&self, mode: Mode, t: &Track, new_album: bool) -> Result<()> {
        self.record_play_event(mode, t, new_album, None, false).map(|_| ())
    }
    pub(crate) fn record_prediction(&self, t: &Track, count: bool) -> Result<i64> {
        if count {
            return self.record_play_event(Mode::Vinyl, t, false, None, true).map(|(id, _)| id);
        }
        self.with(|c| {
            c.execute("INSERT INTO playback_events(source,event_type,occurred_at,song_key,artist,title,album,recognition_source,cover_url) VALUES('vinyl','prediction',?,?,?,?,?,'predicted',?)", params![Utc::now().timestamp(),t.key(Mode::Vinyl),t.artist,t.title,t.album,t.cover_url])?;
            Ok(c.last_insert_rowid())
        })
    }
    /// Upgrade an event only after the normal consecutive Shazam confirmation.
    /// Return whether this confirmation newly added a play (and its duration).
    pub(crate) fn confirm_prediction(&self, t: &Track, new_album: bool, id: i64) -> Result<bool> {
        self.record_play_event(Mode::Vinyl, t, new_album, Some(id), false).map(|(_, counted)| counted)
    }
    fn record_play_event(&self, mode: Mode, t: &Track, new_album: bool, prediction_id: Option<i64>, predicted: bool) -> Result<(i64, bool)> {
        ensure!(mode != Mode::Off, "Cannot record playback for Off");
        let year = Local::now().year();
        let now = Utc::now().timestamp();
        let key = t.key(mode);
        let source = mode.as_str();
        self.with(|c|{let tx=c.transaction()?;
            let prediction = if let Some(id) = prediction_id {
                tx.query_row("SELECT id,event_type,song_key FROM playback_events WHERE id=? AND source='vinyl' AND recognition_source='predicted'", [id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).optional()?
            } else { None };
            let already_counted = prediction.as_ref().is_some_and(|(_, kind, _)| kind == "play");
            // Counted predictions already own a song key, even if a later real
            // match uses slightly different casing. Preserve that attribution.
            let key = if already_counted { prediction.as_ref().expect("counted prediction").2.clone() } else { key };
            if !already_counted && mode==Mode::Vinyl {
                tx.execute("INSERT INTO songs(song_key,artist,title,album,cover_url,genre,shazam_track_id,shazam_artist_id,duration_ms,play_count) VALUES(?,?,?,?,?,?,?,?,?,1) ON CONFLICT(song_key) DO UPDATE SET play_count=play_count+1,album=COALESCE(excluded.album,songs.album),cover_url=COALESCE(excluded.cover_url,songs.cover_url),genre=COALESCE(excluded.genre,songs.genre),duration_ms=COALESCE(excluded.duration_ms,songs.duration_ms),updated_at=strftime('%s','now')",params![key,t.artist,t.title,t.album,t.cover_url,t.genre,t.track_id,t.artist_id,t.duration_ms])?;
                tx.execute("INSERT INTO artist_totals(artist,play_count) VALUES(?,1) ON CONFLICT(artist) DO UPDATE SET play_count=play_count+1",[&t.artist])?;
            } else if mode == Mode::Spotify {
                tx.execute("INSERT INTO spotify_songs(track_id,artist,title,artist_id,album,cover_url,genre,duration_ms,play_count) VALUES(?,?,?,?,?,?,?,?,1) ON CONFLICT(track_id) DO UPDATE SET play_count=play_count+1,cover_url=COALESCE(excluded.cover_url,spotify_songs.cover_url),genre=COALESCE(excluded.genre,spotify_songs.genre),updated_at=strftime('%s','now')",params![key,t.artist,t.title,t.artist_id,t.album,t.cover_url,t.genre,t.duration_ms])?;
                tx.execute("INSERT INTO spotify_artist_totals(artist,play_count) VALUES(?,1) ON CONFLICT(artist) DO UPDATE SET play_count=play_count+1",[&t.artist])?;
                if let Some(a)=&t.album{tx.execute("INSERT INTO spotify_album_totals(album,artist,cover_url,play_count) VALUES(?,?,?,1) ON CONFLICT(album) DO UPDATE SET play_count=play_count+1,cover_url=COALESCE(excluded.cover_url,spotify_album_totals.cover_url)",params![a,t.artist,t.cover_url])?;}
            }
            if mode == Mode::Vinyl && new_album && let Some(album)=&t.album {
                tx.execute("INSERT INTO album_sessions(album,session_count) VALUES(?,1) ON CONFLICT(album) DO UPDATE SET session_count=session_count+1",[album])?;
                tx.execute("INSERT INTO album_covers(album,artist,play_count,cover_url) VALUES(?,?,1,?) ON CONFLICT(album) DO UPDATE SET play_count=play_count+1,cover_url=COALESCE(excluded.cover_url,album_covers.cover_url)",params![album,t.artist,t.cover_url])?;
            }
            if !already_counted {
                tx.execute("INSERT INTO yearly_plays(source,year,song_key,artist,title,album,count) VALUES(?,?,?,?,?,?,1) ON CONFLICT(source,year,song_key) DO UPDATE SET count=count+1",params![source,year,key,t.artist,t.title,t.album])?;
            }
            let event_id = if let Some((id, _, _)) = prediction {
                if already_counted {
                    tx.execute("UPDATE playback_events SET recognition_source='predicted_confirmed',cover_url=COALESCE(?,cover_url) WHERE id=?", params![t.cover_url,id])?;
                } else {
                    tx.execute("UPDATE playback_events SET event_type='play',recognition_source='predicted_confirmed',song_key=?,artist=?,title=?,album=?,cover_url=? WHERE id=?", params![key,t.artist,t.title,t.album,t.cover_url,id])?;
                }
                id
            } else {
                tx.execute("INSERT INTO playback_events(source,event_type,occurred_at,song_key,artist,title,album,recognition_source,cover_url) VALUES(?,'play',?,?,?,?,?,?,?)",params![source,now,key,t.artist,t.title,t.album,if predicted { "predicted" } else if mode==Mode::Vinyl { "shazam" } else { "spotify" },t.cover_url])?;
                tx.last_insert_rowid()
            };
            if (new_album || mode==Mode::Spotify) && let Some(a)=&t.album {
                tx.execute("INSERT INTO yearly_albums(source,year,album,count) VALUES(?,?,?,1) ON CONFLICT(source,year,album) DO UPDATE SET count=count+1",params![source,year,a])?;
                if mode==Mode::Vinyl{tx.execute("INSERT INTO playback_events(source,event_type,occurred_at,album,song_key) VALUES('vinyl','album_session',?,?,?)",params![now,a,key])?;}
            }
            tx.commit()?;Ok((event_id, !already_counted))
        })
    }
    /// Delete exactly the persisted source-specific song identities selected in
    /// the Library. All counter updates are committed atomically. A Discogs
    /// release/track is never removed by this operation.
    pub fn delete_song_history(&self, entries: &[crate::stats_search::DeleteEntry]) -> Result<Value> {
        ensure!(!entries.is_empty() && entries.len() <= 100, "invalid_delete_selection");
        self.with(|c| {
            let tx = c.transaction()?;
            let mut seen = std::collections::HashSet::new();
            let mut selected = Vec::new();
            let mut identity: Option<String> = None;
            for entry in entries {
                ensure!(["vinyl", "spotify"].contains(&entry.source.as_str())
                    && !entry.song_key.is_empty() && entry.song_key.len() <= 512,
                    "invalid_song_key");
                ensure!(seen.insert((entry.source.as_str(), entry.song_key.as_str())), "duplicate_song_key");
                let (table, key) = if entry.source == "vinyl" { ("songs", "song_key") } else { ("spotify_songs", "track_id") };
                let sql = format!("SELECT artist,title,album,play_count,COALESCE({},0) seconds FROM {table} WHERE {key}=?",
                    if entry.source == "vinyl" { "measured_listen_seconds" } else { "listened_seconds" });
                let song = rows(&tx, &sql, [&entry.song_key])?.into_iter().next()
                    .context("song_not_found")?;
                let signature = format!("{}\n{}", normalize(song["artist"].as_str().unwrap_or("")), canonical_title(song["title"].as_str().unwrap_or("")));
                if let Some(expected) = &identity { ensure!(*expected == signature, "mixed_song_selection"); }
                identity = Some(signature);
                ensure!(song["play_count"].as_i64().unwrap_or(0) > 0, "song_has_no_history");
                selected.push((entry, song));
            }
            let mut removed = 0i64;
            let mut vinyl_albums = std::collections::HashSet::new();
            for (entry, song) in &selected {
                let source = entry.source.as_str();
                let key = entry.song_key.as_str();
                let album = song["album"].as_str().unwrap_or("");
                removed += song["play_count"].as_i64().unwrap_or(0);
                if source == "vinyl" && !album.is_empty() { vinyl_albums.insert(album.to_owned()); }

                // An album session is not a per-track play. If other tracks
                // from the album remain, its session remains valid; only drop
                // the deleted song as the session's event reference.
                if source == "vinyl" {
                    tx.execute("UPDATE playback_events SET song_key=NULL WHERE source='vinyl' AND event_type='album_session' AND song_key=?",[key])?;
                }

                // Listening increments are attributable to the track, but old
                // schema versions did not record which year received them.
                let tracked = rows(&tx,"SELECT year,seconds FROM yearly_song_seconds WHERE source=? AND song_key=?",params![source,key])?;
                let exact: f64 = tracked.iter().map(|r|r["seconds"].as_f64().unwrap_or(0.)).sum();
                let seconds = song["seconds"].as_f64().unwrap_or(0.).max(0.);
                let total_table = if source == "vinyl" { "listening_totals" } else { "spotify_listening_totals" };
                tx.execute(&format!("UPDATE {total_table} SET total_seconds=MAX(0,total_seconds-?) WHERE id=1"),[seconds])?;
                for r in &tracked {
                    tx.execute("UPDATE yearly_usage SET seconds=MAX(0,seconds-?) WHERE source=? AND year=? AND kind='listening'",
                        params![r["seconds"].as_f64().unwrap_or(0.),source,r["year"].as_i64().unwrap_or(0)])?;
                }
                // For legacy increments with no per-year provenance, debit the
                // one recorded year when unambiguous; otherwise keep annual
                // history rather than incorrectly assigning a time to a year.
                let old_seconds = (seconds-exact).max(0.);
                if old_seconds > 0. {
                    let years = rows(&tx,"SELECT year FROM yearly_plays WHERE source=? AND song_key=? AND count>0",params![source,key])?;
                    if years.len() == 1 {
                        tx.execute("UPDATE yearly_usage SET seconds=MAX(0,seconds-?) WHERE source=? AND year=? AND kind='listening'",
                            params![old_seconds,source,years[0]["year"].as_i64().unwrap_or(0)])?;
                    }
                }
                tx.execute("DELETE FROM yearly_song_seconds WHERE source=? AND song_key=?",params![source,key])?;
                tx.execute("DELETE FROM yearly_plays WHERE source=? AND song_key=?",params![source,key])?;
                tx.execute("DELETE FROM playback_events WHERE source=? AND event_type='play' AND song_key=?",params![source,key])?;
                let (table, col) = if source == "vinyl" { ("songs","song_key") } else { ("spotify_songs","track_id") };
                tx.execute(&format!("DELETE FROM {table} WHERE {col}=?"),[key])?;
                let stored: Option<String> = tx.query_row("SELECT status_json FROM source_status WHERE source=?",[source],|row|row.get(0)).optional()?;
                if let Some(raw) = stored
                    && let Ok(status) = serde_json::from_str::<Value>(&raw)
                    && normalize(status["artist"].as_str().unwrap_or(""))
                        == normalize(song["artist"].as_str().unwrap_or(""))
                    && canonical_title(status["title"].as_str().unwrap_or(""))
                        == canonical_title(song["title"].as_str().unwrap_or(""))
                {
                    tx.execute("DELETE FROM source_status WHERE source=?",[source])?;
                }
            }

            // Derive totals from remaining primary song rows, not from a
            // possibly stale delta of historic aggregate counters.
            tx.execute_batch("DELETE FROM artist_totals;
                INSERT INTO artist_totals(artist,play_count)
                    SELECT artist,SUM(play_count) FROM songs WHERE play_count>0 GROUP BY artist;
                DELETE FROM spotify_artist_totals;
                INSERT INTO spotify_artist_totals(artist,play_count)
                    SELECT artist,SUM(play_count) FROM spotify_songs WHERE play_count>0 GROUP BY artist;
                -- Keep enriched artwork/artist metadata on surviving albums.
                UPDATE spotify_album_totals SET play_count=COALESCE(
                    (SELECT SUM(play_count) FROM spotify_songs WHERE spotify_songs.album=spotify_album_totals.album),0);
                DELETE FROM spotify_album_totals WHERE play_count<=0;
                INSERT OR IGNORE INTO spotify_album_totals(album,artist,cover_url,play_count)
                    SELECT album,MAX(artist),MAX(cover_url),SUM(play_count)
                    FROM spotify_songs WHERE album IS NOT NULL AND trim(album)!='' AND play_count>0 GROUP BY album;
                DELETE FROM yearly_albums WHERE source='spotify';
                INSERT INTO yearly_albums(source,year,album,count)
                    SELECT 'spotify',year,album,SUM(count) FROM yearly_plays
                    WHERE source='spotify' AND album IS NOT NULL AND trim(album)!='' GROUP BY year,album;
                DELETE FROM album_sessions WHERE session_count<=0;
                DELETE FROM album_covers WHERE play_count<=0;
                DELETE FROM yearly_albums WHERE count<=0;")?;
            // A session remains valid while other recorded tracks of the
            // album exist. Remove all orphaned sessions if none remain.
            for album in vinyl_albums {
                let remaining: i64 = tx.query_row("SELECT COALESCE(SUM(play_count),0) FROM songs WHERE album=?",[&album],|r|r.get(0))?;
                if remaining == 0 {
                    tx.execute("DELETE FROM album_sessions WHERE album=?",[&album])?;
                    tx.execute("DELETE FROM album_covers WHERE album=?",[&album])?;
                    tx.execute("DELETE FROM yearly_albums WHERE source='vinyl' AND album=?",[&album])?;
                    tx.execute("DELETE FROM playback_events WHERE source='vinyl' AND event_type='album_session' AND album=?",[&album])?;
                }
            }
            tx.commit()?;
            Ok(json!({"ok":true,"removed_plays":removed,"removed_entries":entries.len()}))
        })
    }
    /// Reduce a Library song's play count without inventing history. The
    /// selected source/year rows, events, track totals and attributable listen
    /// time are updated in one SQLite transaction. Latest plays are removed
    /// first, and vinyl album sessions remain independent of individual plays.
    pub fn reduce_song_history(&self, request: &crate::stats_search::ReduceRequest) -> Result<Value> {
        use std::collections::{HashMap, HashSet};
        ensure!(!request.entries.is_empty() && request.entries.len() <= 100, "invalid_edit_selection");
        ensure!(request.expected_count > 0 && request.new_count >= 0
            && request.new_count < request.expected_count, "play_count_can_only_decrease");
        ensure!(request.year.is_none_or(|year| (2000..=2100).contains(&year)), "invalid_year");

        self.with(|c| {
            let tx = c.transaction()?;
            let mut seen = HashSet::new();
            let mut identity: Option<String> = None;
            // Each row is a source-specific, year-specific counter. The yearly
            // aggregate is also the backing store for a Library search result.
            let mut years: Vec<(String, String, i32, i64, i64)> = Vec::new();
            let mut original: HashMap<(String, String), (i64, f64, String)> = HashMap::new();
            let mut total = 0i64;
            for entry in &request.entries {
                let source = entry.source.as_str();
                ensure!(["vinyl", "spotify"].contains(&source)
                    && !entry.song_key.is_empty() && entry.song_key.len() <= 512, "invalid_song_key");
                ensure!(seen.insert((source, entry.song_key.as_str())), "duplicate_song_key");
                let (table, key_column, seconds_column) = if source == "vinyl" {
                    ("songs", "song_key", "measured_listen_seconds")
                } else { ("spotify_songs", "track_id", "listened_seconds") };
                let song = rows(&tx, &format!(
                    "SELECT artist,title,COALESCE(album,'') album,play_count,COALESCE({seconds_column},0) seconds FROM {table} WHERE {key_column}=?"
                ), [&entry.song_key])?.into_iter().next().context("song_not_found")?;
                let signature = format!("{}\n{}", normalize(song["artist"].as_str().unwrap_or("")),
                    canonical_title(song["title"].as_str().unwrap_or("")));
                if let Some(ref expected) = identity { ensure!(*expected == signature, "mixed_song_selection"); }
                identity = Some(signature);
                let lifetime = song["play_count"].as_i64().unwrap_or(0);
                ensure!(lifetime > 0, "song_has_no_history");
                original.insert((entry.source.clone(), entry.song_key.clone()), (
                    lifetime, song["seconds"].as_f64().unwrap_or(0.).max(0.),
                    song["album"].as_str().unwrap_or("").to_owned()
                ));
                let annual = rows(&tx,
                    "SELECT year,count FROM yearly_plays WHERE source=? AND song_key=? AND (? IS NULL OR year=?) AND count>0 ORDER BY year DESC",
                    params![source, entry.song_key, request.year, request.year])?;
                for row in annual {
                    let year = row["year"].as_i64().unwrap_or(0) as i32;
                    let count = row["count"].as_i64().unwrap_or(0);
                    let latest: i64 = tx.query_row(
                        "SELECT COALESCE(MAX(occurred_at),0) FROM playback_events WHERE source=? AND event_type='play' AND song_key=? AND CAST(strftime('%Y',occurred_at,'unixepoch','localtime') AS INTEGER)=?",
                        params![source, entry.song_key, year], |r| r.get(0))?;
                    total += count;
                    years.push((entry.source.clone(), entry.song_key.clone(), year, count, latest));
                }
            }
            ensure!(total == request.expected_count, "play_count_changed_reload_library");
            let mut to_remove = total - request.new_count;
            // Newest year and newest known event first. Imported legacy counts
            // have no timestamps and are consumed only as aggregate counters.
            years.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.4.cmp(&a.4)));
            let mut removed_per_song: HashMap<(String, String), i64> = HashMap::new();
            let mut removed_seconds_per_song: HashMap<(String, String), f64> = HashMap::new();
            let mut tracked_totals: HashMap<(String, String), f64> = HashMap::new();
            for (source, key, _, _, _) in &years {
                let identity = (source.clone(), key.clone());
                if tracked_totals.contains_key(&identity) { continue; }
                let tracked: f64 = tx.query_row(
                    "SELECT COALESCE(SUM(seconds),0) FROM yearly_song_seconds WHERE source=? AND song_key=?",
                    params![source, key], |r| r.get(0))?;
                tracked_totals.insert(identity, tracked.max(0.));
            }
            for (source, key, year, year_count, _) in &years {
                if to_remove == 0 { break; }
                let removed = to_remove.min(*year_count);
                to_remove -= removed;
                let identity = (source.clone(), key.clone());
                let (lifetime, old_seconds, _) = original.get(&identity).context("song_not_found")?;
                *removed_per_song.entry(identity.clone()).or_default() += removed;
                tx.execute("UPDATE yearly_plays SET count=count-? WHERE source=? AND year=? AND song_key=?",
                    params![removed, source, year, key])?;
                tx.execute("DELETE FROM yearly_plays WHERE source=? AND year=? AND song_key=? AND count=0",
                    params![source, year, key])?;

                // Listening seconds are measured across samples, not recorded
                // per-event. Remove the corresponding fraction of the chosen
                // year's attributed time, plus the proportion of older imports
                // with no year-specific attribution.
                let tracked: f64 = tx.query_row(
                    "SELECT COALESCE(seconds,0) FROM yearly_song_seconds WHERE source=? AND year=? AND song_key=?",
                    params![source, year, key], |r| r.get(0)).optional()?.unwrap_or(0.);
                let tracked_debit = (tracked * removed as f64 / *year_count as f64).max(0.);
                let legacy = (old_seconds - tracked_totals.get(&identity).copied().unwrap_or(0.)).max(0.);
                let legacy_debit = legacy * removed as f64 / *lifetime as f64;
                let debit = tracked_debit + legacy_debit;
                *removed_seconds_per_song.entry(identity).or_default() += debit;
                tx.execute("UPDATE yearly_song_seconds SET seconds=MAX(0,seconds-?) WHERE source=? AND year=? AND song_key=?",
                    params![tracked_debit, source, year, key])?;
                tx.execute("DELETE FROM yearly_song_seconds WHERE source=? AND year=? AND song_key=? AND seconds<0.000001",
                    params![source, year, key])?;
                tx.execute("UPDATE yearly_usage SET seconds=MAX(0,seconds-?) WHERE source=? AND year=? AND kind='listening'",
                    params![debit, source, year])?;

                let ids = rows(&tx,
                    "SELECT id FROM playback_events WHERE source=? AND event_type='play' AND song_key=? AND CAST(strftime('%Y',occurred_at,'unixepoch','localtime') AS INTEGER)=? ORDER BY occurred_at DESC,id DESC LIMIT ?",
                    params![source, key, year, removed])?;
                for row in ids {
                    tx.execute("DELETE FROM playback_events WHERE id=?", [row["id"].as_i64().unwrap_or(0)])?;
                }
            }
            ensure!(to_remove == 0, "play_count_changed_reload_library");
            let mut vinyl_albums = HashSet::new();
            for ((source, key), removed) in &removed_per_song {
                let (lifetime, old_seconds, album) = original.get(&(source.clone(), key.clone())).context("song_not_found")?;
                let debit = removed_seconds_per_song.get(&(source.clone(), key.clone())).copied().unwrap_or(0.).min(*old_seconds);
                let (table, key_column, seconds_column, totals) = if source == "vinyl" {
                    ("songs", "song_key", "measured_listen_seconds", "listening_totals")
                } else { ("spotify_songs", "track_id", "listened_seconds", "spotify_listening_totals") };
                tx.execute(&format!("UPDATE {table} SET play_count=play_count-?, {seconds_column}=MAX(0,COALESCE({seconds_column},0)-?), updated_at=strftime('%s','now') WHERE {key_column}=?"),
                    params![removed, debit, key])?;
                tx.execute(&format!("UPDATE {totals} SET total_seconds=MAX(0,total_seconds-?) WHERE id=1"), [debit])?;
                if source == "vinyl" && !album.is_empty() { vinyl_albums.insert(album.clone()); }
                if removed == lifetime {
                    if source == "vinyl" {
                        tx.execute("UPDATE playback_events SET song_key=NULL WHERE source='vinyl' AND event_type='album_session' AND song_key=?", [key])?;
                    }
                    tx.execute("DELETE FROM yearly_song_seconds WHERE source=? AND song_key=?", params![source,key])?;
                    tx.execute("DELETE FROM yearly_plays WHERE source=? AND song_key=?", params![source,key])?;
                    tx.execute("DELETE FROM playback_events WHERE source=? AND event_type='play' AND song_key=?",params![source,key])?;
                    tx.execute(&format!("DELETE FROM {table} WHERE {key_column}=?"), [key])?;
                }
            }
            // Rebuild derived counters from primary rows to avoid drifting
            // from earlier edits or from concurrent recognition writes.
            tx.execute_batch("DELETE FROM artist_totals;
                INSERT INTO artist_totals(artist,play_count) SELECT artist,SUM(play_count) FROM songs WHERE play_count>0 GROUP BY artist;
                DELETE FROM spotify_artist_totals;
                INSERT INTO spotify_artist_totals(artist,play_count) SELECT artist,SUM(play_count) FROM spotify_songs WHERE play_count>0 GROUP BY artist;
                UPDATE spotify_album_totals SET play_count=COALESCE((SELECT SUM(play_count) FROM spotify_songs WHERE spotify_songs.album=spotify_album_totals.album),0);
                DELETE FROM spotify_album_totals WHERE play_count<=0;
                INSERT OR IGNORE INTO spotify_album_totals(album,artist,cover_url,play_count)
                    SELECT album,MAX(artist),MAX(cover_url),SUM(play_count) FROM spotify_songs
                    WHERE album IS NOT NULL AND trim(album)!='' AND play_count>0 GROUP BY album;
                DELETE FROM yearly_albums WHERE source='spotify';
                INSERT INTO yearly_albums(source,year,album,count)
                    SELECT 'spotify',year,album,SUM(count) FROM yearly_plays
                    WHERE source='spotify' AND album IS NOT NULL AND trim(album)!='' GROUP BY year,album;
                DELETE FROM yearly_albums WHERE count<=0;")?;
            for album in vinyl_albums {
                let remaining: i64 = tx.query_row("SELECT COALESCE(SUM(play_count),0) FROM songs WHERE album=?", [&album], |r| r.get(0))?;
                if remaining == 0 {
                    tx.execute("DELETE FROM album_sessions WHERE album=?", [&album])?;
                    tx.execute("DELETE FROM album_covers WHERE album=?", [&album])?;
                    tx.execute("DELETE FROM yearly_albums WHERE source='vinyl' AND album=?", [&album])?;
                    tx.execute("DELETE FROM playback_events WHERE source='vinyl' AND event_type='album_session' AND album=?", [&album])?;
                }
            }
            tx.commit()?;
            Ok(json!({"ok":true,"old_count":total,"new_count":request.new_count,
                "removed_plays":total-request.new_count}))
        })
    }

    /// Paginated real playback events. Imported legacy aggregates without
    /// timestamps cannot be shown here as fabricated dated plays.
    pub fn recent_plays(&self, scope: &str, offset: usize, limit: usize) -> Result<Value> {
        ensure!(["vinyl", "spotify", "combined"].contains(&scope), "invalid_scope");
        ensure!(offset <= 100_000 && (1..=100).contains(&limit), "invalid_pagination");
        self.with(|c| {
            let mut events = rows(c, "SELECT e.id,e.source,e.occurred_at,e.artist,e.title,e.album,
                    COALESCE(e.recognition_source, CASE WHEN e.source='vinyl' THEN 'shazam' ELSE 'spotify' END) recognition_source,
                    e.event_type='play' counted_in_stats,
                    COALESCE(CASE WHEN e.source='vinyl' THEN s.cover_url ELSE sp.cover_url END,e.cover_url,'') cover_url
                FROM playback_events e
                LEFT JOIN songs s ON e.source='vinyl' AND e.song_key=s.song_key
                LEFT JOIN spotify_songs sp ON e.source='spotify' AND e.song_key=sp.track_id
                WHERE e.event_type IN ('play','prediction') AND (?='combined' OR e.source=?)
                ORDER BY e.occurred_at DESC,e.id DESC LIMIT ? OFFSET ?",
                params![scope,scope,limit+1,offset])?;
            let has_more = events.len() > limit;
            events.truncate(limit);
            Ok(json!({"ok":true,"items":events,"offset":offset,"has_more":has_more,
                "note":"Older imported history has no individual play timestamps."}))
        })
    }

    pub fn seconds(&self, mode: Mode, key: Option<&str>, seconds: f64, pickup: bool) -> Result<()> {
        ensure!(
            seconds.is_finite() && (0.0..=1800.).contains(&seconds),
            "Invalid listening increment"
        );
        let table = if pickup {
            "pickup_usage_totals"
        } else if mode == Mode::Spotify {
            "spotify_listening_totals"
        } else {
            "listening_totals"
        };
        self.with(|c|{let tx=c.transaction()?;tx.execute(&format!("UPDATE {table} SET total_seconds=total_seconds+? WHERE id=1"),[seconds])?;
            tx.execute("INSERT INTO yearly_usage(source,year,kind,seconds) VALUES(?,?,?,?) ON CONFLICT(source,year,kind) DO UPDATE SET seconds=seconds+excluded.seconds",params![mode.as_str(),Local::now().year(),if pickup{"pickup"}else{"listening"},seconds])?;
            if let Some(key)=key{
                if !pickup {
                    tx.execute("INSERT INTO yearly_song_seconds(source,year,song_key,seconds) VALUES(?,?,?,?) ON CONFLICT(source,year,song_key) DO UPDATE SET seconds=seconds+excluded.seconds",params![mode.as_str(),Local::now().year(),key,seconds])?;
                }
                if mode==Mode::Spotify{tx.execute("UPDATE spotify_songs SET listened_seconds=listened_seconds+? WHERE track_id=?",params![seconds,key])?;}else{tx.execute("UPDATE songs SET measured_listen_seconds=COALESCE(measured_listen_seconds,0)+? WHERE song_key=?",params![seconds,key])?;}}
            tx.commit()?;Ok(())})
    }
    /// Return the last successfully recognized track for this source, not the
    /// currently visible fallback/waiting state.
    pub fn last_status(&self, mode: Mode) -> Result<Option<Value>> {
        if mode == Mode::Off { return Ok(None); }
        self.with(|c| {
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
            // Existing Python databases have song history but no source_status.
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
        self.with(|c|{c.execute("INSERT INTO source_status(source,status_json) VALUES(?,?) ON CONFLICT(source) DO UPDATE SET status_json=excluded.status_json,updated_at=strftime('%s','now')",params![mode.as_str(),v.to_string()])?;Ok(())})
    }
    pub fn stats(&self, scope: &str, year: Option<i32>) -> Result<Value> {
        ensure!(
            ["vinyl", "spotify", "combined"].contains(&scope),
            "Invalid scope"
        );
        self.with(|c|{
            let filter="(?='combined' OR source=?) AND (? IS NULL OR year=?)";
            let args=params![scope,scope,year,year];
            let songs=rows(c,"WITH metadata AS(SELECT 'vinyl' source,song_key,cover_url,genre FROM songs UNION ALL SELECT 'spotify',track_id,cover_url,genre FROM spotify_songs) SELECT p.artist,p.title,MAX(p.album) album,MAX(m.cover_url) cover_url,MAX(m.genre) genre,SUM(p.count) count FROM yearly_plays p LEFT JOIN metadata m ON p.source=m.source AND p.song_key=m.song_key WHERE (?='combined' OR p.source=?) AND (? IS NULL OR year=?) GROUP BY lower(p.artist),lower(p.title) ORDER BY count DESC,p.title LIMIT 10",args)?;
            let artists=rows(c,&format!("SELECT artist name,SUM(count) count FROM yearly_plays WHERE {filter} GROUP BY lower(artist) ORDER BY count DESC,name LIMIT 10"),args)?;
            // Preserve per-source album/artist metadata until after we merge
            // edition aliases. Never LIMIT before grouping: a "Meddle" session
            // must be added to existing "Meddle (2016 Remaster)" sessions.
            let album_rows=rows(c,r#"
                SELECT y.source, y.album name, SUM(y.count) count,
                    CASE WHEN y.source='vinyl' THEN
                        COALESCE(
                            (SELECT artist FROM album_covers WHERE lower(album)=lower(y.album) LIMIT 1),
                            (SELECT artist FROM songs WHERE lower(album)=lower(y.album) ORDER BY play_count DESC LIMIT 1),
                            (SELECT artist FROM yearly_plays WHERE source=y.source AND lower(album)=lower(y.album)
                             GROUP BY artist ORDER BY SUM(count) DESC LIMIT 1), '')
                    ELSE COALESCE(
                            (SELECT artist FROM spotify_album_totals WHERE lower(album)=lower(y.album) LIMIT 1),
                            (SELECT artist FROM spotify_songs WHERE lower(album)=lower(y.album) ORDER BY play_count DESC LIMIT 1),
                            (SELECT artist FROM yearly_plays WHERE source=y.source AND lower(album)=lower(y.album)
                             GROUP BY artist ORDER BY SUM(count) DESC LIMIT 1), '') END artist,
                    CASE WHEN y.source='vinyl' THEN
                        COALESCE(
                            (SELECT cover_url FROM album_covers WHERE lower(album)=lower(y.album)
                             AND trim(COALESCE(cover_url,''))!='' LIMIT 1),
                            (SELECT cover_url FROM songs WHERE lower(album)=lower(y.album)
                             AND trim(COALESCE(cover_url,''))!='' ORDER BY play_count DESC LIMIT 1))
                    ELSE COALESCE(
                            (SELECT cover_url FROM spotify_album_totals WHERE lower(album)=lower(y.album)
                             AND trim(COALESCE(cover_url,''))!='' LIMIT 1),
                            (SELECT cover_url FROM spotify_songs WHERE lower(album)=lower(y.album)
                             AND trim(COALESCE(cover_url,''))!='' ORDER BY play_count DESC LIMIT 1)) END cover_url
                FROM yearly_albums y
                WHERE (?='combined' OR y.source=?) AND (? IS NULL OR y.year=?)
                GROUP BY y.source, lower(y.album)
            "#,args)?;
            let albums=rank_albums(album_rows);
            // The ranked album list may contain legacy sessions without cover art.
            // The image gallery only shows albums for which artwork is known.
            let album_covers = albums.iter().filter(|album| album["cover_url"].as_str().is_some_and(|url| !url.is_empty())).cloned().collect::<Vec<_>>();
            let genres=rows(c,"WITH m AS(SELECT 'vinyl' source,song_key,genre FROM songs UNION ALL SELECT 'spotify',track_id,genre FROM spotify_songs) SELECT m.genre name,SUM(p.count) count FROM yearly_plays p JOIN m ON p.source=m.source AND p.song_key=m.song_key WHERE (?='combined' OR p.source=?) AND (? IS NULL OR year=?) AND m.genre IS NOT NULL AND trim(m.genre)!='' GROUP BY lower(m.genre) ORDER BY count DESC LIMIT 10",args)?;
            let usage=rows(c,&format!("SELECT kind,SUM(seconds) seconds FROM yearly_usage WHERE {filter} GROUP BY kind"),args)?;
            let get=|kind:&str|usage.iter().find(|v|v["kind"]==kind).and_then(|v|v["seconds"].as_f64()).unwrap_or(0.);
            let coverage=rows(c,"WITH m AS(SELECT 'vinyl' source,song_key,genre,shazam_track_id FROM songs UNION ALL SELECT 'spotify',track_id,genre,NULL FROM spotify_songs) SELECT COUNT(DISTINCT p.source||p.song_key) songs_total,COUNT(DISTINCT CASE WHEN m.genre IS NOT NULL AND trim(m.genre)!='' THEN p.source||p.song_key END) songs_with_genre,COUNT(DISTINCT CASE WHEN m.shazam_track_id IS NOT NULL THEN p.source||p.song_key END) songs_with_shazam_id FROM yearly_plays p LEFT JOIN m ON p.source=m.source AND p.song_key=m.song_key WHERE (?='combined' OR p.source=?) AND (? IS NULL OR year=?)",args)?;
            Ok(json!({"scope":scope,"year":year,"top_songs":songs,"top_artists":artists,"top_albums":albums,"top_album_covers":album_covers,"top_genres":genres,"radar_genres":genres.iter().take(6).collect::<Vec<_>>(),"total_minutes_listened":(get("listening")/60.) as i64,"pickup_usage_seconds":get("pickup"),"album_count_unit":if scope=="vinyl"{"session"}else{"listen"},"metadata_coverage":coverage.first()}))
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_song_history_restores_dashboard_status_without_a_pixoo_command() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("songs.db")).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO songs(song_key,artist,title,album,cover_url) VALUES('v','Vinyl Artist','Vinyl Song','Vinyl Album','https://example.com/v.jpg')", [])?;
            c.execute("INSERT INTO spotify_songs(track_id,artist,title,album,cover_url) VALUES('s','Spotify Artist','Spotify Song','Spotify Album','https://example.com/s.jpg')", [])?;
            Ok(())
        }).unwrap();
        let vinyl = db.last_status(Mode::Vinyl).unwrap().unwrap();
        assert_eq!(vinyl["album"], "Vinyl Album");
        assert_eq!(vinyl["cover_url"], "https://example.com/v.jpg");
        assert_eq!(vinyl["is_playing"], false);
        let spotify = db.last_status(Mode::Spotify).unwrap().unwrap();
        assert_eq!(spotify["title"], "Spotify Song");
        assert_eq!(spotify["is_playing"], false);
    }
    #[test]
    fn transactional_statistics_survive_restart() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("db");
        let db = Db::open(&p).unwrap();
        let t = Track {
            artist: "Artist".into(),
            title: "Song".into(),
            album: Some("Album".into()),
            ..Default::default()
        };
        db.record_play(Mode::Vinyl, &t, true).unwrap();
        db.seconds(Mode::Vinyl, None, 180., false).unwrap();
        drop(db);
        let db = Db::open(&p).unwrap();
        let v = db.stats("vinyl", None).unwrap();
        assert_eq!(v["top_songs"][0]["count"], 1);
        assert_eq!(v["total_minutes_listened"], 3);
        assert_eq!(v["top_albums"][0]["count"], 1);
    }
    #[test]
    fn remembers_tracks_separately_for_vinyl_and_spotify() {
        let d = tempfile::tempdir().unwrap();
        let db = Db::open(&d.path().join("db")).unwrap();
        db.save_status(Mode::Vinyl, &json!({"artist":"Vinyl artist","title":"A"})).unwrap();
        db.save_status(Mode::Spotify, &json!({"artist":"Spotify artist","title":"B"})).unwrap();
        drop(db);
        let db = Db::open(&d.path().join("db")).unwrap();
        assert_eq!(db.last_status(Mode::Vinyl).unwrap().unwrap()["title"], "A");
        assert_eq!(db.last_status(Mode::Spotify).unwrap().unwrap()["title"], "B");
        assert!(db.last_status(Mode::Off).unwrap().is_none());
    }
    #[test]
    fn seeds_legacy_totals_once_without_fabricated_events() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("db");
        let c = Connection::open(&p).unwrap();
        c.execute_batch(include_str!("../migrations/001_compatible.sql"))
            .unwrap();
        c.execute(
            "INSERT INTO songs(song_key,artist,title,play_count) VALUES('a','a','a',8)",
            [],
        )
        .unwrap();
        drop(c);
        for _ in 0..2 {
            let db = Db::open(&p).unwrap();
            assert_eq!(
                db.stats("vinyl", Some(2026)).unwrap()["top_songs"][0]["count"],
                8
            );
            assert!(
                db.query("SELECT * FROM playback_events", [])
                    .unwrap()
                    .is_empty()
            );
        }
    }
}

#[cfg(test)]
mod prediction_history_tests {
    use super::*;

    #[test]
    fn history_only_predictions_and_counted_predictions_upgrade_once() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("predictions.db")).unwrap();
        let track = Track { artist: "Artist".into(), title: "First prediction".into(), album: Some("Album".into()), ..Default::default() };
        let event = db.record_prediction(&track, false).unwrap();
        let recent = db.recent_plays("vinyl", 0, 10).unwrap();
        assert_eq!(recent["items"][0]["recognition_source"], "predicted");
        assert_eq!(recent["items"][0]["counted_in_stats"], 0);
        assert!(db.query("SELECT * FROM songs", []).unwrap().is_empty());
        assert!(db.confirm_prediction(&track, false, event).unwrap());
        let recent = db.recent_plays("vinyl", 0, 10).unwrap();
        assert_eq!(recent["items"].as_array().unwrap().len(), 1);
        assert_eq!(recent["items"][0]["recognition_source"], "predicted_confirmed");
        assert_eq!(recent["items"][0]["counted_in_stats"], 1);
        let second = Track { title: "Second prediction".into(), ..track };
        let event = db.record_prediction(&second, true).unwrap();
        assert!(!db.confirm_prediction(&second, false, event).unwrap());
        let recent = db.recent_plays("vinyl", 0, 10).unwrap();
        assert_eq!(recent["items"].as_array().unwrap().len(), 2);
        assert_eq!(db.query("SELECT SUM(play_count) n FROM songs", []).unwrap()[0]["n"], 2);
    }
}
