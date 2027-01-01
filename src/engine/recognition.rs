mod progressive;

use super::{Observation, Services};
use crate::{
    audio::service::AudioService,
    config::{Config, RecognitionMode},
    model::{Mode, Track},
    prediction::fill_cached,
};
use anyhow::Result;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

#[derive(Clone, Copy)]
pub(super) struct CaptureTiming {
    pub started: Instant,
    pub seconds: f64,
}

pub(super) struct Capture<'a> {
    pub mode: Mode,
    pub cfg: &'a Config,
    pub audio: &'a AudioService,
    pub services: &'a Services,
    pub last: Option<&'a Track>,
    pub selected_release: Option<i64>,
    pub seconds: f64,
    pub next: tokio::time::Instant,
    pub calibrating: bool,
    pub cancel: &'a CancellationToken,
}

impl Capture<'_> {
    pub(super) async fn observe(self) -> Result<Observation> {
        let Self {
            mode,
            cfg,
            audio: audio_service,
            services: s,
            last,
            selected_release,
            seconds,
            next,
            calibrating,
            cancel,
        } = self;
        if calibrating {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep_until(next).await;
        if mode == Mode::Spotify {
            return Ok(Observation::Spotify(s.spotify.current().await?));
        }
        if mode == Mode::Alexa {
            return Ok(Observation::Alexa(s.alexa.current(&cfg.alexa).await?));
        }
        if mode == Mode::Off
            && (!cfg.behavior.vinyl_auto_wake_enabled || !cfg!(target_os = "linux"))
        {
            cancel.cancelled().await;
            return Ok(Observation::Inactive);
        }
        if mode == Mode::Off {
            return Ok(Observation::Level(audio_service.level(&cfg.audio).await?));
        }
        let capture_started = Instant::now();
        let (mut track, _level, captured_seconds) = match cfg.audio.recognition_mode {
            RecognitionMode::Sampling => {
                let (samples, level) = audio_service
                    .capture(&cfg.audio, seconds, cfg.debug.wav_path.clone())
                    .await?;
                let track = recognize(s, cfg, samples, level).await?;
                (track, level, seconds)
            }
            RecognitionMode::Progressive => {
                let settings = &cfg.audio.progressive;
                let capture = audio_service.progressive_capture(&cfg.audio, settings.max_seconds);
                progressive::search(capture, settings, |sample| async move {
                    let (samples, level) = sample.prepare(cfg.debug.wav_path.clone()).await?;
                    Ok((recognize(s, cfg, samples, level).await?, level))
                })
                .await?
            }
        };
        // Progressive requests use growing prefixes of the same recording.
        // Count elapsed time once, including capture, retries and network latency.
        let elapsed_ms = capture_started.elapsed().as_millis() as i64;
        if let Some(t) = &mut track {
            set_vinyl_clock(
                t,
                elapsed_ms,
                chrono::Utc::now().timestamp_millis(),
                cfg.behavior.loop_delay_seconds + captured_seconds,
            );
        }
        if cfg.debug.logs {
            let message = track
                .as_ref()
                .map_or_else(|| "Shazam: No match".to_owned(), recognition_summary);
            s.db.log("DEBUG", &message);
        }
        if let Some(t) = &mut track {
            let discogs_match = if selected_release.is_some() {
                s.discogs
                    .enrich_with_selection(t, cfg, last, selected_release)
            } else {
                s.discogs.enrich(t, cfg, last)
            };
            if let Err(e) = discogs_match {
                // Matching is optional enrichment. Never discard a valid
                // Shazam result because the local Discogs database failed.
                s.db.log("WARNING", &format!("Discogs matching unavailable: {e}"));
            }
            if cfg.behavior.predictive_recognition_enabled && cfg.discogs.enabled {
                fill_cached(&s.db, t);
            }
            if let Err(e) = s.metadata.enrich(t).await {
                s.db.log("WARNING", &format!("Metadata enrichment unavailable: {e}"));
            }
        }
        Ok(Observation::Vinyl {
            track,
            timing: CaptureTiming {
                started: capture_started,
                seconds: captured_seconds,
            },
        })
    }
}

fn recognition_summary(track: &Track) -> String {
    let mut message = format!("Shazam: {} – {}", track.title, track.artist);
    if let Some(position) = track.progress_ms {
        let seconds = position / 1000;
        message.push_str(&format!(" · {}:{:02}", seconds / 60, seconds % 60));
    }
    message
}

async fn recognize(
    s: &Services,
    cfg: &Config,
    samples: Vec<i16>,
    level: f64,
) -> Result<Option<Track>> {
    // Match the calibration and pickup RMS calculation, before resampling.
    if cfg.behavior.vinyl_audio_sleep_enabled
        && level < cfg.behavior.vinyl_audio_sleep_threshold_dbfs
    {
        return Ok(None);
    }
    crate::net::recognize(&s.client, samples, cfg.shazam.timeout_seconds).await
}

// Use the sample start as the reference, not the end of the HTTP request.
// The dashboard accounts for further time spent resolving metadata or sending status.
fn set_vinyl_clock(t: &mut Track, elapsed_ms: i64, observed_at: i64, poll_seconds: f64) {
    let Some(offset) = t
        .extra
        .get("shazam_offset_seconds")
        .and_then(serde_json::Value::as_f64)
    else {
        return;
    };
    if !(0.0..86_400.0).contains(&offset) {
        return;
    }
    let position = (offset * 1000.).round() as i64 + elapsed_ms;
    if t.duration_ms
        .is_some_and(|duration| duration > 0 && position >= duration)
    {
        return;
    }
    t.progress_ms = Some(position);
    t.extra
        .insert("playback_observed_at".into(), observed_at.into());
    t.extra
        .insert("playback_poll_ms".into(), (poll_seconds * 1000.).into());
}

#[cfg(test)]
mod clock_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compact_log_uses_minutes_and_seconds() {
        let mut track = Track {
            title: "Time".into(),
            artist: "Pink Floyd".into(),
            ..Track::default()
        };
        assert_eq!(recognition_summary(&track), "Shazam: Time – Pink Floyd");
        track.progress_ms = Some(67105);
        assert_eq!(
            recognition_summary(&track),
            "Shazam: Time – Pink Floyd · 1:07"
        );
    }

    #[test]
    fn shazam_clock_uses_first_match_and_includes_elapsed_once() {
        let mut t = Track::from_shazam(&json!({
            "matches": [{"offset": 83.4}, {"offset": 99}],
            "track": {"title": "Song", "subtitle": "Artist"}
        }))
        .unwrap();
        set_vinyl_clock(&mut t, 4350, 100000, 5.);
        assert_eq!(t.progress_ms, Some(87750));
        assert_eq!(t.extra["playback_observed_at"], 100000);
        assert_eq!(t.extra["playback_poll_ms"], 5000.);
    }

    #[test]
    fn invalid_offset_keeps_recognition_without_clock() {
        for matches in [
            json!([]),
            json!([{"offset":null}]),
            json!([{"offset":"wrong"}]),
            json!([{"offset":-1}]),
            json!([{"offset":99}]),
            json!([{"offset":1e30}]),
        ] {
            let mut t = Track::from_shazam(&json!({
                "matches": matches, "track": {"title": "Song", "subtitle": "Artist", "durationInMillis":100000}
            })).unwrap();
            set_vinyl_clock(&mut t, 4000, 100000, 5.);
            assert!(t.progress_ms.is_none());
            assert!(!t.extra.contains_key("playback_observed_at"));
        }
    }
}
