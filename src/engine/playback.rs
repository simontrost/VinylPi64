use super::confirmation::Confirmation;
use crate::{
    db::Db,
    model::{Mode, Track, album_identity},
};
use anyhow::Result;

/// Checkpoints preserve the exact confirmed-track and album-session guards.
/// The last-recognized track is stored alongside them so a new song can never
/// accidentally inherit an old song's count protection.
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ConfirmationCheckpoint {
    pub(super) seen_ms: i64,
    pub(super) track: Track,
    pub(super) state: Confirmation,
}
impl ConfirmationCheckpoint {
    pub(super) fn key(mode: Mode) -> &'static str {
        match mode {
            Mode::Vinyl => "recognition_checkpoint_vinyl_v1",
            Mode::Spotify => "recognition_checkpoint_spotify_v1",
            Mode::Off => "recognition_checkpoint_off_v1",
            Mode::Alexa => "recognition_checkpoint_alexa_v1",
        }
    }
    fn storage_key(db: &Db, mode: Mode) -> Result<String> {
        if mode == Mode::Spotify {
            let id = db.query(
                "SELECT value FROM meta WHERE key='spotify_active_account'",
                [],
            )?;
            if let Some(id) = id.first().and_then(|r| r["value"].as_str()) {
                return Ok(format!("{}:{}", Self::key(mode), id));
            }
        }
        Ok(Self::key(mode).to_owned())
    }
    pub(super) fn load(db: &Db, mode: Mode) -> Result<Option<Self>> {
        let rows = db.query(
            "SELECT value FROM meta WHERE key=?",
            [Self::storage_key(db, mode)?],
        )?;
        rows.first()
            .and_then(|r| r["value"].as_str())
            .map(serde_json::from_str::<Self>)
            .transpose()
            .map_err(Into::into)
    }
    pub(super) fn save(
        db: &Db,
        mode: Mode,
        track: &Track,
        state: &Confirmation,
        at: i64,
    ) -> Result<()> {
        let value = serde_json::to_string(&Self {
            seen_ms: at,
            track: track.clone(),
            state: state.clone(),
        })?;
        let key = Self::storage_key(db, mode)?;
        db.with(|conn| {
            conn.execute("INSERT INTO meta(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value", [key.as_str(), value.as_str()])?;
            Ok(())
        })
    }
    pub(super) fn restore(
        &self,
        current: &Track,
        mode: Mode,
        now_ms: i64,
        state: &mut Confirmation,
    ) -> bool {
        if !(0..=PlaybackResume::STATUS_MAX_AGE_MS).contains(&(now_ms - self.seen_ms)) {
            return false;
        }
        let same_song = self.track.identity() == current.identity()
            && (mode != Mode::Spotify || self.track.key(mode) == current.key(mode));
        if mode == Mode::Vinyl {
            let album = current
                .album
                .as_deref()
                .map(|name| album_identity(&current.artist, name))
                .unwrap_or_default();
            if !album.is_empty() && (album == self.state.album || album == self.state.pending_album)
            {
                // Even if the needle has reached the NEXT song during the
                // deployment, retain the confirmed album and any pending
                // transition without counting a second album session.
                state.album = self.state.album.clone();
                state.album_tracks = self.state.album_tracks.clone();
                state.album_recorded = self.state.album_recorded;
                state.pending_album = self.state.pending_album.clone();
                state.pending_tracks = self.state.pending_tracks.clone();
            }
        }
        if !same_song {
            return false;
        }
        if mode == Mode::Spotify
            && let (Some(old), Some(new)) = (self.track.progress_ms, current.progress_ms)
            && (new + 1500 < old || new > old.saturating_add(now_ms - self.seen_ms + 30_000))
        {
            return false;
        }
        *state = self.state.clone();
        // An interrupted partial run of confirmations does not count as
        // three consecutive results, but already confirmed plays stay counted.
        state.failure();
        true
    }
}

/// A short service restart may interrupt an already counted playback. The
/// most recent confirmed event and the continuously updated source status are
/// persisted in SQLite, so we can resume that one song without recording it
/// (and its artist/full duration) for a second time.
pub(super) struct PlaybackResume {
    pub(super) checkpoint: Option<ConfirmationCheckpoint>,
    pub(super) previous: Track,
    pub(super) last_seen_ms: i64,
    pub(super) counted_track: Option<String>,
    pub(super) last_counted_at: i64,
    pub(super) last_album_track: Option<String>,
    pub(super) last_album_session: Option<(String, String, i64)>,
}
impl PlaybackResume {
    pub(super) const STATUS_MAX_AGE_MS: i64 = 120_000;

    pub(super) fn from_db(db: &Db, mode: Mode) -> Result<Option<Self>> {
        if mode == Mode::Off {
            return Ok(None);
        }
        if let Some(checkpoint) = ConfirmationCheckpoint::load(db, mode)? {
            let now_ms = chrono::Utc::now().timestamp_millis();
            if (0..=Self::STATUS_MAX_AGE_MS).contains(&(now_ms - checkpoint.seen_ms)) {
                return Ok(Some(Self {
                    previous: checkpoint.track.clone(),
                    last_seen_ms: checkpoint.seen_ms,
                    counted_track: None,
                    last_counted_at: 0,
                    last_album_track: None,
                    last_album_session: None,
                    checkpoint: Some(checkpoint),
                }));
            }
        }
        if mode == Mode::Spotify
            && !db
                .query(
                    "SELECT value FROM meta WHERE key='spotify_active_account'",
                    [],
                )?
                .is_empty()
        {
            return Ok(None);
        }
        let Some(status) = db.last_status(mode)? else {
            return Ok(None);
        };
        let Some(last_seen_ms) = status["updated_at"].as_i64() else {
            return Ok(None);
        };
        let now_ms = chrono::Utc::now().timestamp_millis();
        if !(0..=Self::STATUS_MAX_AGE_MS).contains(&(now_ms - last_seen_ms)) {
            return Ok(None);
        }
        let previous: Track = serde_json::from_value(status)?;
        if previous.artist.is_empty() || previous.title.is_empty() {
            return Ok(None);
        }
        let last = db.query(
            "SELECT artist,title,album,song_key,occurred_at FROM playback_events WHERE source=? AND event_type='play' ORDER BY id DESC LIMIT 1",
            [mode.as_str()],
        )?;
        let last_counted_at = last
            .first()
            .and_then(|r| r["occurred_at"].as_i64())
            .unwrap_or(0);
        let last_album_track = last.first().and_then(|r| {
            let name = r["album"].as_str()?;
            let artist = r["artist"].as_str()?;
            let title = r["title"].as_str()?;
            let current_album = previous.album.as_deref()?;
            (album_identity(artist, name) == album_identity(&previous.artist, current_album)).then(
                || {
                    Track {
                        artist: artist.into(),
                        title: title.into(),
                        ..Default::default()
                    }
                    .identity()
                },
            )
        });
        let counted_track = last.first().and_then(|r| {
            if mode == Mode::Spotify {
                return r["song_key"].as_str().map(str::to_owned);
            }
            let artist = r["artist"].as_str()?;
            let title = r["title"].as_str()?;
            Some(
                Track {
                    artist: artist.into(),
                    title: title.into(),
                    ..Default::default()
                }
                .identity(),
            )
        });
        let last_album_session = if mode == Mode::Vinyl {
            db.query(
                "SELECT a.album,a.occurred_at,(SELECT p.artist FROM playback_events p WHERE p.source='vinyl' AND p.event_type='play' AND p.album=a.album AND p.occurred_at=a.occurred_at AND p.id<a.id ORDER BY p.id DESC LIMIT 1) artist FROM playback_events a WHERE a.source='vinyl' AND a.event_type='album_session' ORDER BY a.id DESC LIMIT 1",
                [],
            )?.first().and_then(|r| Some((r["album"].as_str()?.to_owned(), r["artist"].as_str()?.to_owned(), r["occurred_at"].as_i64()?)))
        } else {
            None
        };
        Ok(Some(Self {
            checkpoint: None,
            previous,
            last_seen_ms,
            counted_track,
            last_counted_at,
            last_album_track,
            last_album_session,
        }))
    }

    pub(super) fn matches_song(&self, track: &Track, mode: Mode) -> bool {
        self.previous.identity() == track.identity()
            && (mode != Mode::Spotify || self.previous.key(mode) == track.key(mode))
    }

    /// Reuse the previous state on a matching song, or carry just the album
    /// state once a different song has passed its full confirmation threshold.
    pub(super) fn resume(
        &self,
        current: &Track,
        mode: Mode,
        now_ms: i64,
        state: &mut Confirmation,
    ) -> bool {
        if let Some(checkpoint) = &self.checkpoint {
            // Return true only if this playback was already counted.
            return checkpoint.restore(current, mode, now_ms, state)
                && state.counted == current.identity();
        }
        if !(0..=Self::STATUS_MAX_AGE_MS).contains(&(now_ms - self.last_seen_ms)) {
            return false;
        }
        let now = now_ms / 1000;
        let album = current
            .album
            .as_deref()
            .map(|a| album_identity(&current.artist, a))
            .unwrap_or_default();
        let previous_album = self
            .previous
            .album
            .as_deref()
            .map(|a| album_identity(&self.previous.artist, a))
            .unwrap_or_default();
        if mode == Mode::Vinyl && !album.is_empty() && album == previous_album {
            // Preserve the already counted album session across the restart,
            // preventing a second session on the next two confirmed tracks.
            if let Some((name, artist, at)) = &self.last_album_session
                && (0..=7200).contains(&(now - at))
                && album == album_identity(artist, name)
            {
                state.album = album.clone();
                state.album_recorded = true;
            }
            if let Some(id) = &self.last_album_track
                && (0..=7200).contains(&(now - self.last_counted_at))
            {
                state.album = album;
                state.album_tracks.insert(id.clone());
            }
        }
        if current.identity() != self.previous.identity()
            || (mode == Mode::Spotify && current.key(mode) != self.previous.key(mode))
        {
            return false;
        }
        let counted_key = if mode == Mode::Spotify {
            current.key(mode)
        } else {
            current.identity()
        };
        if self.counted_track.as_deref() != Some(counted_key.as_str()) {
            return false;
        }
        let duration_ms = current.duration_ms.or(self.previous.duration_ms);
        // Allow enough time for the current track to finish, but never treat
        // an arbitrarily old play as a continuation. Unknown lengths use a
        // bounded 10-minute window. This is a heuristic, not audio position.
        let window_secs = duration_ms
            .filter(|ms| *ms > 0)
            .map(|ms| (ms / 1000 + 60).clamp(90, 1800))
            .unwrap_or(600);
        if !(0..=window_secs).contains(&(now - self.last_counted_at)) {
            return false;
        }
        if mode == Mode::Spotify {
            // Spotify exposes track progress. If it restarted at position 0,
            // this is a real replay, not a process-restart continuation.
            if let (Some(previous), Some(current)) =
                (self.previous.progress_ms, current.progress_ms)
            {
                let gap_ms = now_ms - self.last_seen_ms;
                if current + 1500 < previous || current > previous.saturating_add(gap_ms + 30_000) {
                    return false;
                }
            }
        }
        state.counted = current.identity();
        true
    }
}
