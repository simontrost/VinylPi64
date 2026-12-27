use super::{Db, rows};
use crate::model::{Mode, album_identity, canonical_album_name};
use anyhow::{Result, ensure};
use chrono::{Datelike, Local};
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::HashMap;

const ALBUM_ROWS: &str = r#"
SELECT y.source, y.album name, SUM(y.count) count,
    CASE WHEN y.source='spotify' THEN
        (SELECT m.value FROM spotify_album_totals a JOIN meta m
         ON m.key='spotify_album_id:' || json_array(lower(a.artist),lower(a.album))
         WHERE a.album=y.album) END spotify_id,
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
"#;

/// Group album editions without rewriting stored listening history.
fn rank_albums(rows: Vec<Value>) -> Vec<Value> {
    struct Album {
        name: String,
        artist: String,
        cover_url: Option<String>,
        spotify_id: Option<String>,
        count: i64,
    }
    let mut by_identity: HashMap<String, Album> = HashMap::new();
    for row in rows {
        let Some(raw_name) = row["name"].as_str() else {
            continue;
        };
        let name = canonical_album_name(raw_name);
        if name.is_empty() {
            continue;
        }
        let artist = row["artist"].as_str().unwrap_or("");
        let count = row["count"].as_i64().unwrap_or(0);
        if count <= 0 {
            continue;
        }
        let cover = row["cover_url"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let entry = by_identity
            .entry(album_identity(artist, raw_name))
            .or_insert_with(|| Album {
                name,
                artist: artist.to_owned(),
                cover_url: None,
                spotify_id: None,
                count: 0,
            });
        entry.count += count;
        if entry.spotify_id.is_none() {
            entry.spotify_id = row["spotify_id"].as_str().map(str::to_owned);
        }
        if entry.cover_url.is_none() {
            entry.cover_url = cover;
        }
    }
    let mut result = by_identity.into_values().collect::<Vec<_>>();
    result.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    result
        .into_iter()
        .map(|a| {
            json!({
                "name": a.name,
                "artist": a.artist,
                "cover_url": a.cover_url,
                "spotify_id": a.spotify_id,
                "count": a.count,
            })
        })
        .collect()
}

impl Db {
    /// Album totals include imported aggregates. Only linked events belong to a pressing.
    pub(crate) fn vinyl_listening(&self, id: i64, artist: &str, album: &str) -> Result<Value> {
        let key = album_identity(artist, album);
        let same_album = |row: &Value| {
            let artist = row["artist"].as_str().unwrap_or_default();
            let name = row["name"].as_str().unwrap_or_default();
            !key.is_empty() && album_identity(artist, name) == key
        };
        let args = params!["vinyl", "vinyl", None::<i32>, None::<i32>];
        let albums = self.query(ALBUM_ROWS, args)?;
        let sessions = rank_albums(albums)
            .iter()
            .filter(|row| same_album(row))
            .filter_map(|row| row["count"].as_i64())
            .sum::<i64>();
        let tracks = self
            .query(
                "SELECT artist,album name,SUM(count) plays FROM yearly_plays
                 WHERE source='vinyl' GROUP BY artist,album",
                [],
            )?
            .iter()
            .filter(|row| same_album(row))
            .filter_map(|row| row["plays"].as_i64())
            .sum::<i64>();
        let last = self
            .query(
                "SELECT artist,album name,MAX(occurred_at) played FROM playback_events
                 WHERE source='vinyl' AND event_type='play' GROUP BY artist,album",
                [],
            )?
            .iter()
            .filter(|row| same_album(row))
            .filter_map(|row| row["played"].as_i64())
            .max();
        let exact = self
            .query(include_str!("../integrations/discogs/listening.sql"), [id])?
            .pop()
            .unwrap_or_default();
        Ok(json!({
            "sessions": sessions,
            "tracks": tracks,
            "last_played": last,
            "pressing": exact,
        }))
    }

    pub fn seconds(&self, mode: Mode, key: Option<&str>, seconds: f64, pickup: bool) -> Result<()> {
        self.account_seconds(mode, key, seconds, pickup, None)
    }
    pub fn account_seconds(
        &self,
        mode: Mode,
        key: Option<&str>,
        seconds: f64,
        pickup: bool,
        account: Option<&str>,
    ) -> Result<()> {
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
            if mode==Mode::Spotify && !pickup && let (Some(id),Some(key))=(account,key) {
                tx.execute("INSERT INTO spotify_account_seconds(account_id,year,song_key,seconds) VALUES(?,?,?,?) ON CONFLICT(account_id,year,song_key) DO UPDATE SET seconds=seconds+excluded.seconds",params![id,Local::now().year(),key,seconds])?;
            }
            tx.commit()?;Ok(())})
    }
    /// Return the last successfully recognized track for this source, not the
    /// currently visible fallback/waiting state.
    pub fn stats(&self, scope: &str, year: Option<i32>) -> Result<Value> {
        self.stats_for_account(scope, year, None)
    }
    pub fn stats_for_account(
        &self,
        scope: &str,
        year: Option<i32>,
        account: Option<&str>,
    ) -> Result<Value> {
        let account = account.filter(|_| scope != "vinyl");
        ensure!(
            ["vinyl", "spotify", "combined"].contains(&scope),
            "Invalid scope"
        );
        self.with(|c|{
            let filter="(?='combined' OR source=?) AND (? IS NULL OR year=?)";
            let query = |sql: &str| -> Result<Vec<Value>> {
                if let Some(id) = account {
                    // Shadow the aggregate tables only for this query. Vinyl remains
                    // shared in Combined; Spotify uses the selected account's events.
                    let prefix = r#"WITH yearly_plays AS (
                        SELECT source,year,song_key,artist,title,album,count FROM main.yearly_plays WHERE source='vinyl'
                        UNION ALL SELECT 'spotify',CAST(strftime('%Y',occurred_at,'unixepoch','localtime') AS INTEGER),song_key,MAX(artist),MAX(title),MAX(album),COUNT(*) FROM playback_events WHERE source='spotify' AND event_type='play' AND spotify_account_id=?5 GROUP BY 2,song_key
                    ), yearly_albums AS (
                        SELECT source,year,album,count FROM main.yearly_albums WHERE source='vinyl'
                        UNION ALL SELECT 'spotify',year,album,SUM(count) FROM yearly_plays WHERE source='spotify' AND album IS NOT NULL GROUP BY year,album
                    ), yearly_usage AS (
                        SELECT source,year,kind,seconds FROM main.yearly_usage WHERE source='vinyl'
                        UNION ALL SELECT 'spotify',year,'listening',SUM(seconds) FROM spotify_account_seconds WHERE account_id=?5 GROUP BY year
                    )"#;
                    let mut numbered = String::new();
                    let mut index = 0;
                    for ch in sql.chars() {
                        numbered.push(ch);
                        if ch == '?' { index += 1; numbered.push_str(&index.to_string()); }
                    }
                    let sql = numbered.as_str();
                    let sql = if let Some(rest) = sql.strip_prefix("WITH ") { format!("{prefix}, {rest}") } else { format!("{prefix} {sql}") };
                    rows(c, &sql, params![scope,scope,year,year,id])
                } else {
                    rows(c, sql, params![scope,scope,year,year])
                }
            };
            let songs=query("WITH metadata AS(SELECT 'vinyl' source,song_key,cover_url,genre FROM songs UNION ALL SELECT 'spotify',track_id,cover_url,genre FROM spotify_songs) SELECT p.artist,p.title,MAX(CASE WHEN p.source='spotify' AND length(p.song_key)=22 THEN p.song_key END) spotify_id,MAX(p.album) album,MAX(m.cover_url) cover_url,MAX(m.genre) genre,SUM(p.count) count FROM yearly_plays p LEFT JOIN metadata m ON p.source=m.source AND p.song_key=m.song_key WHERE (?='combined' OR p.source=?) AND (? IS NULL OR year=?) GROUP BY lower(p.artist),lower(p.title) ORDER BY count DESC,p.title LIMIT 10")?;
            let artists=query(&format!("SELECT p.artist name,MAX(sp.artist_id) spotify_id,SUM(p.count) count FROM yearly_plays p LEFT JOIN spotify_songs sp ON p.source='spotify' AND sp.track_id=p.song_key WHERE {filter} GROUP BY lower(p.artist) ORDER BY count DESC,name LIMIT 10"))?;
            // Preserve per-source album/artist metadata until after we merge
            // edition aliases. Never LIMIT before grouping: a "Meddle" session
            // must be added to existing "Meddle (2016 Remaster)" sessions.
            let mut albums=rank_albums(query(ALBUM_ROWS)?);
            albums.truncate(10);
            // The ranked album list may contain legacy sessions without cover art.
            // The image gallery only shows albums for which artwork is known.
            let album_covers = albums.iter().filter(|album| album["cover_url"].as_str().is_some_and(|url| !url.is_empty())).cloned().collect::<Vec<_>>();
            let genres=query("WITH m AS(SELECT 'vinyl' source,song_key,genre FROM songs UNION ALL SELECT 'spotify',track_id,genre FROM spotify_songs) SELECT m.genre name,SUM(p.count) count FROM yearly_plays p JOIN m ON p.source=m.source AND p.song_key=m.song_key WHERE (?='combined' OR p.source=?) AND (? IS NULL OR year=?) AND m.genre IS NOT NULL AND trim(m.genre)!='' GROUP BY lower(m.genre) ORDER BY count DESC LIMIT 10")?;
            let usage=query(&format!("SELECT kind,SUM(seconds) seconds FROM yearly_usage WHERE {filter} GROUP BY kind"))?;
            let get=|kind:&str|usage.iter().find(|v|v["kind"]==kind).and_then(|v|v["seconds"].as_f64()).unwrap_or(0.);
            let coverage=query("WITH m AS(SELECT 'vinyl' source,song_key,genre,shazam_track_id FROM songs UNION ALL SELECT 'spotify',track_id,genre,NULL FROM spotify_songs) SELECT COUNT(DISTINCT p.source||p.song_key) songs_total,COUNT(DISTINCT CASE WHEN m.genre IS NOT NULL AND trim(m.genre)!='' THEN p.source||p.song_key END) songs_with_genre,COUNT(DISTINCT CASE WHEN m.shazam_track_id IS NOT NULL THEN p.source||p.song_key END) songs_with_shazam_id FROM yearly_plays p LEFT JOIN m ON p.source=m.source AND p.song_key=m.song_key WHERE (?='combined' OR p.source=?) AND (? IS NULL OR year=?)")?;
            Ok(json!({"scope":scope,"year":year,"account_id":account,"top_songs":songs,"top_artists":artists,"top_albums":albums,"top_album_covers":album_covers,"top_genres":genres,"radar_genres":genres.iter().take(6).collect::<Vec<_>>(),"total_minutes_listened":(get("listening")/60.) as i64,"pickup_usage_seconds":get("pickup"),"album_count_unit":if scope=="vinyl"{"session"}else{"listen"},"metadata_coverage":coverage.first()}))
        })
    }
}
