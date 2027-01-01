use super::{
    Engine, Observation, Services,
    confirmation::Confirmation,
    playback::{ConfirmationCheckpoint, PlaybackResume},
    standby::Wake,
};
use crate::{
    audio::{analysis::AudioState, service::AudioService},
    config::Config,
    display::Content,
    model::{Mode, Track},
    prediction::{Anchor, DurationResolver, Prediction, estimated_start, fill_cached},
};
use anyhow::Result;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

use crate::audio::analysis::Snapshot;
mod alexa;
mod matched;
mod missed;
mod predictions;
mod refresh;
mod status;
use status::PlaybackStatus;

pub(super) struct SpotifySample {
    identity: String,
    progress_ms: i64,
    observed: Instant,
}
#[derive(Default)]
pub(super) struct SessionState {
    pub(super) confirmation: Confirmation,
    pub(super) resume: Option<PlaybackResume>,
    pub(super) last: Option<Track>,
    pub(super) last_generation: Option<u64>,
    pub(super) spotify_previous: Option<SpotifySample>,
}
#[derive(Default)]
pub(super) struct MissState {
    pub(super) failures: usize,
    pub(super) first_failed_capture: Option<Instant>,
    pub(super) fallback_since: Option<Instant>,
    pub(super) runout_shown: bool,
}
#[derive(Default)]
pub(super) struct PredictionState {
    pub(super) anchor: Option<Anchor>,
    pub(super) predicted: Option<Prediction>,
    pub(super) recent_predictions: Vec<Prediction>,
}
#[derive(Default)]
pub(super) struct RetryState {
    pub(super) unavailable: u32,
    pub(super) audio_warning_last_logged: Option<Instant>,
}
pub(super) struct LoopState {
    pub(super) session: SessionState,
    pub(super) miss: MissState,
    pub(super) prediction: PredictionState,
    pub(super) retry: RetryState,
    pub(super) duration_resolver: DurationResolver,
    pub(super) wake: Wake,
    pub(super) manual: bool,
    pub(super) display_fallback: bool,
    pub(super) next: tokio::time::Instant,
}

impl Default for LoopState {
    fn default() -> Self {
        Self {
            session: Default::default(),
            miss: Default::default(),
            prediction: Default::default(),
            retry: Default::default(),
            duration_resolver: Default::default(),
            manual: false,
            display_fallback: true,
            wake: Wake {
                armed: true,
                ..Default::default()
            },
            next: tokio::time::Instant::now(),
        }
    }
}
pub(super) struct ObservationContext<'a> {
    pub engine: &'a Engine,
    pub mode: Mode,
    pub cfg: &'a Config,
    pub services: &'a Services,
    pub audio: &'a AudioService,
    pub seconds: f64,
    pub calibrating: bool,
}

impl LoopState {
    pub(super) fn reset_session(&mut self, resume: Option<PlaybackResume>) {
        self.session = SessionState {
            resume,
            ..Default::default()
        };
        self.prediction = Default::default();
        self.miss = Default::default();
        self.display_fallback = true;
    }

    pub(super) async fn handle_observation(
        &mut self,
        ctx: ObservationContext<'_>,
        result: Result<Observation>,
    ) {
        let mode = ctx.mode;
        let cfg = ctx.cfg;
        let scheduled_capture = self.next.into_std();
        self.next = tokio::time::Instant::now()
            + Duration::from_secs_f64(if mode == Mode::Spotify {
                cfg.spotify.poll_seconds
            } else if mode == Mode::Alexa {
                cfg.alexa.poll_seconds
            } else if mode == Mode::Off {
                0.02
            } else {
                cfg.behavior.loop_delay_seconds
            });

        let observation = match result {
            Err(e) => return self.input_error(&ctx, scheduled_capture, e),
            Ok(value) => value,
        };
        if let Observation::Alexa(track) = observation {
            self.handle_alexa(&ctx, track);
            return;
        }

        let s = ctx.services;
        if self.retry.unavailable > 1 && mode == Mode::Vinyl {
            s.db.log("INFO", "Vinyl USB audio capture recovered");
        }
        self.retry.unavailable = 0;
        self.retry.audio_warning_last_logged = None;

        let snapshot = ctx.audio.snapshot();
        let (track, started, seconds) = match observation {
            Observation::Level(level) => return self.wake_on_audio(&ctx, level).await,
            Observation::Vinyl { track, timing } => (track, timing.started, timing.seconds),
            Observation::Spotify(track) => (track, scheduled_capture, ctx.seconds),
            Observation::Alexa(_) => unreachable!("Alexa handled separately"),
            Observation::Inactive => (None, scheduled_capture, ctx.seconds),
        };
        match track {
            Some(t)
                if mode == Mode::Spotify
                    && t.extra.get("is_playing") == Some(&Value::Bool(false)) =>
            {
                self.missed(&ctx, snapshot, started, Some(t)).await
            }
            Some(t) => self.matched(&ctx, snapshot, t, seconds),
            None => self.missed(&ctx, snapshot, started, None).await,
        }
    }
    async fn wake_on_audio(&mut self, ctx: &ObservationContext<'_>, level: f64) {
        let ObservationContext {
            services: s,
            audio: audio_service,
            seconds,
            cfg,
            calibrating,
            ..
        } = *ctx;
        if calibrating || audio_service.calibration.borrow().is_some() {
            return;
        }
        if self.wake.observe(level, seconds, cfg) && ctx.engine.change(Mode::Vinyl, s).await.is_ok()
        {
            self.manual = false;
            let resume = PlaybackResume::from_db(&s.db, Mode::Vinyl).unwrap_or_else(|e| {
                s.db.log(
                    "WARNING",
                    &format!("Unable to restore playback continuity: {e}"),
                );
                None
            });
            self.reset_session(resume);
            self.next = tokio::time::Instant::now();
        }
    }
    fn input_error(
        &mut self,
        ctx: &ObservationContext<'_>,
        scheduled_capture: Instant,
        e: anyhow::Error,
    ) {
        let ObservationContext {
            services: s,
            mode,
            cfg,
            ..
        } = *ctx;
        if mode == Mode::Alexa {
            self.next = tokio::time::Instant::now() + Duration::from_secs(10);
            let mut status = ctx.engine.status.borrow().clone();
            status["source"] = json!("alexa");
            status["is_playing"] = json!(false);
            status["error"] = json!(format!("Home Assistant unavailable: {e}"));
            status["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
            ctx.engine.status.send_replace(status);
            s.display.show(Content::Fallback(false));
            self.display_fallback = true;
            return;
        }
        self.miss.first_failed_capture = None;
        if mode != Mode::Off && self.miss.fallback_since.is_none() {
            self.miss.fallback_since = Some(scheduled_capture);
        }
        self.retry.unavailable = (self.retry.unavailable + 1).min(6);
        let delay = (5u64 << self.retry.unavailable.saturating_sub(1)).min(300);
        self.next = tokio::time::Instant::now() + Duration::from_secs(delay);
        // Persist a warning for the first failure of an outage,
        // then at most once every 15 minutes. Retry details
        // stay at DEBUG instead of flooding the mobile Logs
        // page with 5/10/20/40-second warning duplicates.
        let should_log_warning = mode == Mode::Spotify
            || self
                .retry
                .audio_warning_last_logged
                .is_none_or(|at| at.elapsed() >= Duration::from_secs(900));
        if should_log_warning {
            let hint = if mode == Mode::Off {
                " (disable both Vinyl auto wake and Pickup usage to stop background audio probing)"
            } else {
                ""
            };
            s.db.log(
                if mode == Mode::Off { "INFO" } else { "WARNING" },
                &format!(
                    "{} audio input unavailable; retry in {delay}s: {e}{hint}",
                    mode.as_str()
                ),
            );
            self.retry.audio_warning_last_logged = Some(Instant::now());
        } else if cfg.debug.logs {
            s.db.log(
                "DEBUG",
                &format!("{} ALSA capture retry in {delay}s: {e}", mode.as_str()),
            );
        }
        if mode != Mode::Off {
            let mut status = ctx.engine.status.borrow().clone();
            status["error"] = json!(e.to_string());
            if mode == Mode::Spotify {
                status["is_playing"] = json!(false);
                status["progress_ms"] = Value::Null;
                status["playback_observed_at"] = Value::Null;
            }
            if mode == Mode::Vinyl {
                let due = self.miss.fallback_since.is_some_and(|start| {
                    start.elapsed().as_secs_f64() >= cfg.fallback.after_seconds
                });
                status["is_playing"] = json!(keep_vinyl_clock(&status, self.display_fallback, due));
            }
            ctx.engine.status.send_replace(status);
        }
        self.session.confirmation.failure();
        self.session.spotify_previous = None;
    }
}
// A missed capture is not a pause. Keep the last Shazam clock until the
// display changes to fallback. Never restart a stopped or restored clock.
fn keep_vinyl_clock(status: &Value, display_fallback: bool, fallback_due: bool) -> bool {
    !display_fallback
        && !fallback_due
        && status["source"] == "vinyl"
        && status["recognition_source"] == "shazam"
        && status["is_playing"] == true
        && status["restored"] != true
        && status["progress_ms"].is_number()
        && status["playback_observed_at"].is_number()
}

fn side_flip_fields(v: &mut Value, last: Option<&Track>, side: &str) {
    v["side_flip_to_side"] = json!(side);
    for (field, key) in [
        ("side_flip_from_side", "discogs_side"),
        ("side_flip_next_title", "discogs_expected_next_title"),
        ("side_flip_next_position", "discogs_expected_next_position"),
    ] {
        v[field] = last
            .and_then(|t| t.extra.get(key))
            .cloned()
            .unwrap_or(Value::Null);
    }
}

// Do not treat the physical RMS classifier as proof of the end of a record.
// A successful match restarts this independent evidence window.
pub(super) fn runout_ready(
    cfg: &Config,
    state: AudioState,
    failures: usize,
    failed_seconds: f64,
    side: Option<&str>,
) -> bool {
    cfg.behavior.runout_enabled
        && state == AudioState::Runout
        && failures >= 2
        && failed_seconds >= cfg.behavior.runout_confirm_seconds
        && side.is_some()
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn misses_do_not_stop_or_restart_the_clock_before_fallback() {
        let mut status = json!({"source":"vinyl","recognition_source":"shazam",
            "is_playing":true,"progress_ms":67105,"playback_observed_at":1000});
        for _ in 0..3 {
            status["is_playing"] = json!(keep_vinyl_clock(&status, false, false));
            assert_eq!(status["is_playing"], true);
        }
        assert!(!keep_vinyl_clock(&status, true, false));
        assert!(!keep_vinyl_clock(&status, false, true));
        status["is_playing"] = json!(false);
        assert!(!keep_vinyl_clock(&status, false, false));
    }
}
