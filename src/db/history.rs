use super::{Db, rows};
use crate::model::{Mode, Track, canonical_title, normalize};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Local, Utc};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

impl Db {
    pub fn record_play(&self, mode: Mode, t: &Track, new_album: bool) -> Result<()> {
        self.record_play_event(mode, t, new_album, None, false)
            .map(|_| ())
    }
    pub(crate) fn record_prediction(&self, t: &Track, count: bool) -> Result<i64> {
        if count {
            return self
                .record_play_event(Mode::Vinyl, t, false, None, true)
                .map(|(id, _)| id);
        }
        self.with(|c| {
            c.execute("INSERT INTO playback_events(source,event_type,occurred_at,song_key,artist,title,album,recognition_source,cover_url) VALUES('vinyl','prediction',?,?,?,?,?,'predicted',?)", params![Utc::now().timestamp(),t.key(Mode::Vinyl),t.artist,t.title,t.album,t.cover_url])?;
            Ok(c.last_insert_rowid())
        })
    }
    /// Upgrade an event only after the normal consecutive Shazam confirmation.
    /// Return whether this confirmation newly added a play (and its duration).
    pub(crate) fn confirm_prediction(&self, t: &Track, new_album: bool, id: i64) -> Result<bool> {
        self.record_play_event(Mode::Vinyl, t, new_album, Some(id), false)
            .map(|(_, counted)| counted)
    }
    fn record_play_event(
        &self,
        mode: Mode,
        t: &Track,
        new_album: bool,
        prediction_id: Option<i64>,
        predicted: bool,
    ) -> Result<(i64, bool)> {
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
                tx.execute("INSERT INTO spotify_songs(track_id,artist,title,artist_id,album,cover_url,genre,duration_ms,play_count) VALUES(?,?,?,?,?,?,?,?,1) ON CONFLICT(track_id) DO UPDATE SET play_count=play_count+1,artist_id=COALESCE(excluded.artist_id,spotify_songs.artist_id),cover_url=COALESCE(excluded.cover_url,spotify_songs.cover_url),genre=COALESCE(excluded.genre,spotify_songs.genre),updated_at=strftime('%s','now')",params![key,t.artist,t.title,t.artist_id,t.album,t.cover_url,t.genre,t.duration_ms])?;
                tx.execute("INSERT INTO spotify_artist_totals(artist,play_count) VALUES(?,1) ON CONFLICT(artist) DO UPDATE SET play_count=play_count+1",[&t.artist])?;
                // Album IDs are optional metadata. Older installations can still read this database.
                if let Some(album) = &t.album
                    && let Some(id) = t.extra.get("spotify_album_id").and_then(Value::as_str)
                    && id.len() == 22 && id.bytes().all(|c| c.is_ascii_alphanumeric())
                {
                    tx.execute(
                        "INSERT OR REPLACE INTO meta(key,value) VALUES('spotify_album_id:' || json_array(lower(?),lower(?)),?)",
                        params![t.artist, album, id],
                    )?;
                }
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
                tx.execute("INSERT INTO playback_events(source,event_type,occurred_at,song_key,artist,title,album,recognition_source,cover_url,spotify_account_id) VALUES(?,'play',?,?,?,?,?,?,?,?)",params![source,now,key,t.artist,t.title,t.album,if predicted { "predicted" } else if mode==Mode::Vinyl { "shazam" } else { "spotify" },t.cover_url,if mode==Mode::Spotify { t.extra.get("spotify_account_id").and_then(Value::as_str) } else { None }])?;
                tx.last_insert_rowid()
            };
            let release = t.extra.get("discogs_release_id").and_then(Value::as_i64);
            let link = |id: i64| -> Result<()> {
                if mode == Mode::Vinyl && let Some(release) = release.filter(|id| *id > 0) {
                    tx.execute("INSERT OR REPLACE INTO vinyl_event_releases(event_id,release_id) VALUES(?,?)", params![id,release])?;
                }
                Ok(())
            };
            link(event_id)?;
            if (new_album || mode==Mode::Spotify) && let Some(a)=&t.album {
                tx.execute("INSERT INTO yearly_albums(source,year,album,count) VALUES(?,?,?,1) ON CONFLICT(source,year,album) DO UPDATE SET count=count+1",params![source,year,a])?;
                if mode==Mode::Vinyl{tx.execute("INSERT INTO playback_events(source,event_type,occurred_at,album,song_key) VALUES('vinyl','album_session',?,?,?)",params![now,a,key])?;link(tx.last_insert_rowid())?;}
            }
            tx.commit()?;Ok((event_id, !already_counted))
        })
    }
    /// Delete exactly the persisted source-specific song identities selected in
    /// the Library. All counter updates are committed atomically. A Discogs
    /// release/track is never removed by this operation.
    pub fn delete_song_history(
        &self,
        entries: &[crate::stats_search::DeleteEntry],
    ) -> Result<Value> {
        ensure!(
            !entries.is_empty() && entries.len() <= 100,
            "invalid_delete_selection"
        );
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
    pub fn reduce_song_history(
        &self,
        request: &crate::stats_search::ReduceRequest,
    ) -> Result<Value> {
        use std::collections::{HashMap, HashSet};
        ensure!(
            !request.entries.is_empty() && request.entries.len() <= 100,
            "invalid_edit_selection"
        );
        ensure!(
            request.expected_count > 0
                && request.new_count >= 0
                && request.new_count < request.expected_count,
            "play_count_can_only_decrease"
        );
        ensure!(
            request
                .year
                .is_none_or(|year| (2000..=2100).contains(&year)),
            "invalid_year"
        );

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
        self.recent_plays_for_year(scope, None, offset, limit)
    }

    pub(crate) fn recent_plays_for_year(
        &self,
        scope: &str,
        year: Option<i32>,
        offset: usize,
        limit: usize,
    ) -> Result<Value> {
        ensure!(
            ["vinyl", "spotify", "combined"].contains(&scope),
            "invalid_scope"
        );
        ensure!(
            offset <= 100_000 && (1..=100).contains(&limit),
            "invalid_pagination"
        );
        let sql_limit = i64::try_from(limit + 1)?;
        let sql_offset = i64::try_from(offset)?;
        self.with(|c| {
            let mut events = rows(c, "SELECT e.id,e.source,e.occurred_at,e.artist,e.title,e.album,v.release_id,
                    CASE WHEN e.source='spotify' THEN e.song_key END spotify_id,
                    COALESCE(e.recognition_source, CASE WHEN e.source='vinyl' THEN 'shazam' ELSE 'spotify' END) recognition_source,
                    e.event_type='play' counted_in_stats,
                    COALESCE(CASE WHEN e.source='vinyl' THEN s.cover_url ELSE sp.cover_url END,e.cover_url,'') cover_url
                FROM playback_events e
                LEFT JOIN vinyl_event_releases v ON v.event_id=e.id
                LEFT JOIN songs s ON e.source='vinyl' AND e.song_key=s.song_key
                LEFT JOIN spotify_songs sp ON e.source='spotify' AND e.song_key=sp.track_id
                WHERE e.event_type IN ('play','prediction') AND (?1='combined' OR e.source=?1)
                  AND (?2 IS NULL OR (e.occurred_at >= unixepoch(?2 || '-01-01', 'utc')
                       AND e.occurred_at < unixepoch((?2 + 1) || '-01-01', 'utc')))
                ORDER BY e.occurred_at DESC,e.id DESC LIMIT ? OFFSET ?",
                params![scope, year, sql_limit, sql_offset])?;
            let has_more = events.len() > limit;
            events.truncate(limit);
            Ok(json!({"ok":true,"items":events,"offset":offset,"has_more":has_more,
                "note":"Older imported history has no individual play timestamps."}))
        })
    }
}
