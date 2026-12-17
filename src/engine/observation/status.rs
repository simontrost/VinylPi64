use super::*;
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Origin {
    Shazam,
    Spotify,
    Predicted,
}

// Keep provider-specific metadata flat for existing dashboard and HA clients.
// Authoritative playback fields are serialized after Track.extra.
#[derive(Serialize)]
pub(super) struct PlaybackStatus<'a> {
    #[serde(flatten)]
    track: &'a Track,
    source: Mode,
    recognition_source: Origin,
    is_playing: bool,
    pub(super) updated_at: i64,
    bg_color: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    playback_poll_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    prediction_elapsed_ms: Option<u64>,
}
impl<'a> PlaybackStatus<'a> {
    pub(super) fn playing(
        track: &'a Track,
        mode: Mode,
        poll_seconds: f64,
        previous: &Value,
    ) -> Self {
        let same = previous["source"] == mode.as_str()
            && previous["artist"] == track.artist
            && previous["title"] == track.title;
        Self {
            track,
            source: mode,
            recognition_source: if mode == Mode::Spotify {
                Origin::Spotify
            } else {
                Origin::Shazam
            },
            is_playing: true,
            updated_at: chrono::Utc::now().timestamp_millis(),
            bg_color: previous
                .get("bg_color")
                .filter(|_| same)
                .cloned()
                .unwrap_or_else(|| json!([30, 30, 30])),
            playback_poll_ms: (mode == Mode::Spotify).then_some(poll_seconds * 1000.),
            prediction_elapsed_ms: None,
        }
    }
    pub(super) fn paused(track: &'a Track, poll_seconds: f64, previous: &Value) -> Self {
        let same = previous["track_id"].as_str() == track.track_id.as_deref()
            && previous["title"] == track.title;
        Self {
            is_playing: false,
            bg_color: if same {
                previous["bg_color"].clone()
            } else {
                json!([30, 30, 30])
            },
            ..Self::playing(track, Mode::Spotify, poll_seconds, &Value::Null)
        }
    }

    pub(super) fn predicted(track: &'a Track, elapsed: f64) -> Self {
        Self {
            recognition_source: Origin::Predicted,
            prediction_elapsed_ms: Some((elapsed * 1000.) as u64),
            ..Self::playing(track, Mode::Vinyl, 0., &Value::Null)
        }
    }
    pub(super) fn into_json(self) -> Value {
        serde_json::to_value(self).expect("Playback status serialization")
    }
}
