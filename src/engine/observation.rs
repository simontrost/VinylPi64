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

pub(super) struct LoopState {
    pub(super) confirmation: Confirmation,
    pub(super) resume: Option<PlaybackResume>,
    pub(super) last: Option<Track>,
    pub(super) last_generation: Option<u64>,
    pub(super) failures: usize,
    pub(super) first_failed_capture: Option<Instant>,
    pub(super) fallback_since: Option<Instant>,
    pub(super) duration_resolver: DurationResolver,
    pub(super) wake: Wake,
    pub(super) manual: bool,
    pub(super) anchor: Option<Anchor>,
    pub(super) predicted: Option<Prediction>,
    pub(super) recent_predictions: Vec<Prediction>,
    pub(super) runout_shown: bool,
    pub(super) display_fallback: bool,
    pub(super) next: tokio::time::Instant,
    pub(super) spotify_previous: Option<(String, i64, Instant)>,
    pub(super) unavailable: u32,
    pub(super) audio_warning_last_logged: Option<Instant>,
}

pub(super) struct ObservationContext<'a> {
    pub mode: Mode,
    pub cfg: &'a Config,
    pub services: &'a Services,
    pub audio: &'a AudioService,
    pub seconds: f64,
    pub calibrating: bool,
}

impl Engine {
    pub(super) async fn handle_observation(
        &self,
        state: LoopState,
        context: ObservationContext<'_>,
        result: Result<Observation>,
    ) -> LoopState {
        let ObservationContext {
            mode,
            cfg,
            services: s,
            audio: audio_service,
            seconds,
            calibrating,
        } = context;
        let LoopState {
            mut confirmation,
            mut resume,
            mut last,
            mut last_generation,
            mut failures,
            mut first_failed_capture,
            mut fallback_since,
            mut duration_resolver,
            mut wake,
            mut manual,
            mut anchor,
            mut predicted,
            mut recent_predictions,
            mut runout_shown,
            mut display_fallback,
            next: scheduled_capture,
            mut spotify_previous,
            mut unavailable,
            mut audio_warning_last_logged,
        } = state;
        let mut next = tokio::time::Instant::now()
            + Duration::from_secs_f64(if mode == Mode::Spotify {
                cfg.spotify.poll_seconds
            } else if mode == Mode::Off {
                0.02
            } else {
                cfg.behavior.loop_delay_seconds
            });
        'observation: {
            match result {
                Err(e) => {
                    first_failed_capture = None;
                    if mode != Mode::Off && fallback_since.is_none() {
                        fallback_since = Some(scheduled_capture.into_std());
                    }
                    unavailable = (unavailable + 1).min(6);
                    let delay = (5u64 << unavailable.saturating_sub(1)).min(300);
                    next = tokio::time::Instant::now() + Duration::from_secs(delay);
                    // Persist a warning for the first failure of an outage,
                    // then at most once every 15 minutes. Retry details
                    // stay at DEBUG instead of flooding the mobile Logs
                    // page with 5/10/20/40-second warning duplicates.
                    let should_log_warning = mode == Mode::Spotify
                        || audio_warning_last_logged
                            .is_none_or(|last| last.elapsed() >= Duration::from_secs(900));
                    if should_log_warning {
                        s.db.log(
                            if mode == Mode::Off { "INFO" } else { "WARNING" },
                            &format!(
                                "{} audio input unavailable; retry in {delay}s: {e}{}",
                                mode.as_str(),
                                if mode == Mode::Off { " (disable both Vinyl auto wake and Pickup usage to stop background audio probing)" } else { "" },
                            ),
                        );
                        audio_warning_last_logged = Some(Instant::now());
                    } else if cfg.debug.logs {
                        s.db.log(
                            "DEBUG",
                            &format!("{} ALSA capture retry in {delay}s: {e}", mode.as_str()),
                        );
                    }
                    if mode != Mode::Off {
                        let mut status = self.status.borrow().clone();
                        status["error"] = json!(e.to_string());
                        if mode == Mode::Spotify {
                            status["is_playing"] = json!(false);
                            status["progress_ms"] = Value::Null;
                            status["playback_observed_at"] = Value::Null;
                        }
                        if mode == Mode::Vinyl {
                            let due = fallback_since.is_some_and(|start| {
                                start.elapsed().as_secs_f64() >= cfg.fallback.after_seconds
                            });
                            status["is_playing"] =
                                json!(keep_vinyl_clock(&status, display_fallback, due));
                        }
                        self.status.send_replace(status);
                    }
                    confirmation.failure();
                    spotify_previous = None;
                }
                Ok((track, level, capture)) => {
                    let capture_started = capture.map(|timing| timing.started);
                    let captured_seconds = capture.map_or(seconds, |timing| timing.seconds);
                    if unavailable > 1 && mode == Mode::Vinyl {
                        s.db.log("INFO", "Vinyl USB audio capture recovered");
                    }
                    unavailable = 0;
                    audio_warning_last_logged = None;
                    let snapshot = audio_service.snapshot();
                    if mode == Mode::Off
                        && let Some(level) = level
                    {
                        if calibrating || audio_service.calibration.borrow().is_some() {
                            break 'observation;
                        }
                        if wake.observe(level, seconds, cfg)
                            && self.change(Mode::Vinyl, s).await.is_ok()
                        {
                            manual = false;
                            resume =
                                PlaybackResume::from_db(&s.db, Mode::Vinyl).unwrap_or_else(|e| {
                                    s.db.log(
                                        "WARNING",
                                        &format!("Unable to restore playback continuity: {e}"),
                                    );
                                    None
                                });
                            confirmation = Confirmation::default();
                            failures = 0;
                            first_failed_capture = None;
                            fallback_since = None;
                            display_fallback = true;
                            last = None;
                            last_generation = None;
                            anchor = None;
                            predicted = None;
                            recent_predictions.clear();
                            runout_shown = false;
                            next = tokio::time::Instant::now();
                        }
                        break 'observation;
                    }
                    // Paused Spotify tracks carry useful position metadata, but must
                    // follow the existing inactivity path (no play counting).
                    let (paused, track) = match track {
                        Some(t)
                            if mode == Mode::Spotify
                                && t.extra.get("is_playing").and_then(Value::as_bool)
                                    == Some(false) =>
                        {
                            (Some(t), None)
                        }
                        track => (None, track),
                    };
                    if let Some(mut t) = track {
                        if runout_shown || self.status.borrow()["side_flip_prompt_active"] == true {
                            runout_shown = false;
                            self.clear_side_flip(s);
                        }
                        let threshold = if mode == Mode::Spotify {
                            1
                        } else {
                            cfg.behavior.stats_min_consecutive as usize
                        };
                        last_generation = Some(snapshot.generation);
                        if mode == Mode::Vinyl
                            && cfg.behavior.predictive_recognition_enabled
                            && cfg.discogs.enabled
                        {
                            fill_cached(&s.db, &mut t);
                            duration_resolver.request(&t, &s.discogs, &s.metadata, &s.db);
                        }
                        failures = 0;
                        first_failed_capture = None;
                        fallback_since = None;
                        if mode == Mode::Vinyl
                            && t.duration_ms.is_none()
                            && let Some(p) = predicted
                                .iter()
                                .chain(recent_predictions.iter())
                                .find(|p| p.matches(&t, snapshot, Instant::now()))
                        {
                            t.duration_ms = p.track.duration_ms;
                        }
                        let id = t.identity();
                        let was_predicted = predicted.as_ref().is_some_and(|p| p.visible);
                        if let Some(p) = predicted.as_mut() {
                            p.visible = false;
                            p.chain_allowed = false;
                        }
                        let changed = was_predicted
                            || last.as_ref().is_none_or(|old| {
                                old.identity() != id
                                    || (t.extra.get("discogs_match_source").and_then(Value::as_str)
                                        == Some("selected_release")
                                        && old.extra.get("discogs_release_id")
                                            != t.extra.get("discogs_release_id"))
                            });
                        // Do not discard the restart guard because
                        // of one stray Shazam match. A *different* song
                        // must reach the usual confirmation threshold.
                        let confirmed_different = if confirmation.candidate == id {
                            confirmation.consecutive + 1 >= threshold
                        } else {
                            threshold <= 1
                        };
                        let apply_resume = resume.as_ref().is_some_and(|guard| {
                            guard.matches_song(&t, mode) || confirmed_different
                        });
                        if apply_resume
                            && let Some(guard) = resume.take()
                            && guard.resume(
                                &t,
                                mode,
                                chrono::Utc::now().timestamp_millis(),
                                &mut confirmation,
                            )
                        {
                            s.db.log("INFO", &format!("Continuing already counted playback after restart: {} – {} [{}]; duplicate statistics suppressed", t.artist, t.title, mode.as_str()));
                        }
                        if mode == Mode::Spotify {
                            let progress = t.progress_ms.unwrap_or(0);
                            let now = Instant::now();
                            if let Some((previous, p, at)) = &spotify_previous {
                                let delta = progress - *p;
                                let elapsed = now.duration_since(*at).as_secs_f64();
                                if previous == &id
                                    && delta >= 0
                                    && (delta as f64 / 1000. - elapsed).abs() <= 3.
                                    && delta <= 15000
                                    && let Err(e) = s.db.account_seconds(
                                        mode,
                                        Some(&t.key(mode)),
                                        delta as f64 / 1000.,
                                        false,
                                        t.extra.get("spotify_account_id").and_then(Value::as_str),
                                    )
                                {
                                    s.db.log("ERROR", &e.to_string());
                                }
                                if previous == &id && progress + 30000 < *p && progress < 10000 {
                                    confirmation.counted.clear();
                                }
                            }
                            spotify_previous = Some((id.clone(), progress, now));
                        }
                        // Confirmations gate play history/statistics, not live display updates.
                        // A failed SQLite transaction must not consume a
                        // confirmation or lose a pending album session.
                        let before_confirmation = confirmation.clone();
                        let (count, new_album) = confirmation.observe(&t, threshold);
                        if count {
                            s.db.log(
                                "INFO",
                                &format!(
                                    "Play confirmed: {} – {} [{}]{}",
                                    t.artist,
                                    t.title,
                                    mode.as_str(),
                                    if new_album {
                                        "; album session recorded"
                                    } else {
                                        ""
                                    }
                                ),
                            );
                            let matching_prediction =
                                predicted.iter().chain(recent_predictions.iter()).find(|p| {
                                    mode == Mode::Vinyl && p.matches(&t, snapshot, Instant::now())
                                });
                            let matching_id = matching_prediction.map(|p| p.event_id);
                            let missing_predicted_duration = matching_prediction
                                .is_some_and(|p| p.counted_in_stats && !p.duration_counted);
                            let duration_key = matching_prediction
                                .filter(|p| p.counted_in_stats)
                                .map_or_else(|| t.key(mode), |p| p.track.key(mode));
                            let recorded = if let Some(p) = matching_prediction {
                                s.db.confirm_prediction(&t, new_album, p.event_id)
                            } else {
                                s.db.record_play(mode, &t, new_album).map(|_| true)
                            };
                            match recorded {
                                Err(e) => {
                                    s.db.log("ERROR", &format!("Statistics write failed: {e}"));
                                    confirmation = before_confirmation;
                                }
                                Ok(new_count) => {
                                    if let Some(p) = predicted.take()
                                        && Some(p.event_id) != matching_id
                                        && p.confirmable(snapshot, Instant::now())
                                    {
                                        recent_predictions.push(p);
                                    }
                                    recent_predictions.retain(|p| Some(p.event_id) != matching_id);
                                    if (new_count || missing_predicted_duration)
                                        && mode == Mode::Vinyl
                                        && let Some(duration) = t.duration_ms
                                        && let Err(e) = s.db.seconds(
                                            mode,
                                            Some(&duration_key),
                                            duration as f64 / 1000.,
                                            false,
                                        )
                                    {
                                        s.db.log("ERROR", &e.to_string());
                                    }
                                }
                            }
                        }
                        if mode == Mode::Vinyl
                            && confirmation.counted == id
                            && t.duration_ms.is_none()
                            && let Err(e) =
                                s.db.seconds(mode, Some(&t.key(mode)), captured_seconds, false)
                        {
                            s.db.log("ERROR", &e.to_string());
                        }
                        if mode == Mode::Vinyl
                            && cfg.behavior.predictive_recognition_enabled
                            && cfg.discogs.enabled
                            && t.extra
                                .get("discogs_release_id")
                                .and_then(Value::as_i64)
                                .is_some()
                        {
                            if let Some(a) = anchor.as_mut().filter(|a| a.same_track(&t, snapshot))
                            {
                                a.refresh(&t, snapshot, Instant::now());
                                a.confirmed |= confirmation.counted == id;
                            } else if confirmation.counted == id
                                || !anchor.as_ref().is_some_and(|a| a.confirmed)
                            {
                                let mut a = Anchor::new(t.clone(), snapshot, Instant::now());
                                a.confirmed = confirmation.counted == id;
                                anchor = Some(a);
                            } else if let Some(a) = anchor.as_mut() {
                                // A real mismatch wins immediately; do not predict again
                                // until a different match has been confirmed.
                                a.used = true;
                            }
                        } else {
                            anchor = None;
                        }
                        let mut v = serde_json::to_value(&t).expect("Track serialization");
                        v["recognition_source"] = json!(if mode == Mode::Vinyl {
                            "shazam"
                        } else {
                            "spotify"
                        });
                        v["source"] = json!(mode);
                        v["is_playing"] = json!(true);
                        if mode == Mode::Spotify {
                            v["playback_poll_ms"] = json!(cfg.spotify.poll_seconds * 1000.);
                        }
                        v["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
                        let previous = self.status.borrow().clone();
                        let keep_existing_color = previous["source"] == json!(mode)
                            && previous["artist"] == json!(t.artist)
                            && previous["title"] == json!(t.title)
                            && previous.get("bg_color").is_some();
                        v["bg_color"] = if keep_existing_color {
                            previous["bg_color"].clone()
                        } else {
                            json!([30, 30, 30])
                        };
                        if let Err(e) = s.db.save_status(mode, &v) {
                            s.db.log("ERROR", &e.to_string());
                        }
                        // A single unconfirmed mismatching match must
                        // not overwrite the prior restart checkpoint.
                        if resume.is_none()
                            && let Err(e) = ConfirmationCheckpoint::save(
                                &s.db,
                                mode,
                                &t,
                                &confirmation,
                                v["updated_at"].as_i64().unwrap_or_default(),
                            )
                        {
                            s.db.log(
                                "WARNING",
                                &format!("Unable to persist recognition checkpoint: {e}"),
                            );
                        }
                        // Publish the first successful match, independently of the play count.
                        self.status.send_replace(v);
                        let returning_from_fallback = display_fallback;
                        if changed || returning_from_fallback {
                            s.display.show(Content::Track(Box::new(t.clone())));
                            display_fallback = false;
                        }
                        if changed || returning_from_fallback {
                            s.db.log(
                                "INFO",
                                &format!("{}: {} – {}", mode.as_str(), t.title, t.artist),
                            );
                        }
                        last = Some(t);
                    } else {
                        failures += 1;
                        let started = capture_started.unwrap_or(scheduled_capture.into_std());
                        first_failed_capture.get_or_insert(started);
                        fallback_since.get_or_insert(started);
                        confirmation.failure();
                        spotify_previous = None;
                        let flip = if mode == Mode::Vinyl
                            && cfg.discogs.enabled
                            && cfg.fallback.side_flip_enabled
                            && last_generation == Some(snapshot.generation)
                        {
                            confirmation.side_flip_target(last.as_ref())
                        } else {
                            None
                        };
                        // A quiet groove alone is not evidence that the side ended.
                        // Require two independent unsuccessful captures after the last
                        // accepted match, and a known adjacent Discogs side.
                        let failed_seconds = first_failed_capture
                            .map_or(0., |started| started.elapsed().as_secs_f64());
                        if runout_ready(
                            cfg,
                            snapshot.state,
                            failures,
                            failed_seconds,
                            flip.as_deref(),
                        ) && let Some(side) = flip.as_deref()
                        {
                            if !runout_shown {
                                runout_shown = true;
                                display_fallback = true;
                                anchor = None;
                                predicted = None;
                                recent_predictions.clear();
                                s.display.show(Content::SideFlip(side.to_owned()));
                                s.db.log(
                                    "INFO",
                                    &format!(
                                        "Run-out groove confirmed; turn record to side {side}"
                                    ),
                                );
                                let mut v = self.status.borrow().clone();
                                v["is_playing"] = json!(false);
                                v["runout_detected"] = json!(true);
                                v["recognition_source"] = json!("unconfirmed");
                                v["side_flip_prompt_active"] = json!(true);
                                side_flip_fields(&mut v, last.as_ref(), side);
                                v["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
                                self.status.send_replace(v);
                            }
                            break 'observation;
                        }
                        if runout_shown {
                            runout_shown = false;
                            last_generation = None;
                            self.clear_side_flip(s);
                        }
                        if mode == Mode::Vinyl
                            && cfg.behavior.predictive_recognition_enabled
                            && cfg.discogs.enabled
                        {
                            let now = Instant::now();
                            if predicted
                                .as_ref()
                                .is_some_and(|p| p.visible && p.valid(snapshot, now))
                            {
                                // A guessed title never disables real recognition. Keep it until
                                // its conservative expiry or a real Shazam match.
                                break 'observation;
                            }
                            let predecessor =
                                if failures < cfg.behavior.prediction_min_failures as usize {
                                    None
                                } else if cfg.behavior.prediction_multiple
                                    && let Some(p) =
                                        predicted.as_mut().filter(|p| p.can_advance(snapshot, now))
                                {
                                    let (start, evidence) = p.next_start(snapshot, now);
                                    p.chain_allowed = false;
                                    Some((p.track.clone(), start, evidence))
                                } else if let Some(a) =
                                    anchor.as_mut().filter(|a| a.eligible(snapshot, now))
                                {
                                    a.used = true;
                                    let (start, evidence) = estimated_start(
                                        first_failed_capture.unwrap_or(now),
                                        snapshot,
                                        now,
                                    );
                                    Some((a.track.clone(), start, evidence))
                                } else {
                                    None
                                };
                            if let Some((previous, start, evidence)) = predecessor {
                                match s.discogs.predicted_next(&previous) {
                                    Ok(Some(mut t)) => {
                                        fill_cached(&s.db, &mut t);
                                        duration_resolver.request(
                                            &t,
                                            &s.discogs,
                                            &s.metadata,
                                            &s.db,
                                        );
                                        if t.duration_ms.is_some()
                                            && !t.extra.contains_key("duration_source")
                                        {
                                            t.extra.insert(
                                                "duration_source".into(),
                                                json!("Discogs release"),
                                            );
                                            t.extra.insert(
                                                "duration_approximate".into(),
                                                json!(false),
                                            );
                                        }
                                        let elapsed =
                                            now.saturating_duration_since(start).as_secs_f64();
                                        let duration = t.duration_ms.map(|d| d as f64 / 1000.);
                                        let limit = duration
                                            .unwrap_or(cfg.behavior.prediction_unknown_max_seconds);
                                        // Never insert a history entry for a candidate whose
                                        // entire estimated duration already elapsed (e.g. skit).
                                        if elapsed >= limit {
                                            s.db.log("INFO", &format!("Prediction skipped: {} – {} (estimated start {:.1}s ago exceeds duration/limit {:.1}s)", t.artist, t.title, elapsed, limit));
                                        } else {
                                            match s.db.record_prediction(
                                                &t,
                                                cfg.behavior.prediction_count_stats,
                                            ) {
                                                Ok(event_id) => {
                                                    let mut duration_counted = false;
                                                    if cfg.behavior.prediction_count_stats
                                                        && let Some(duration) = t.duration_ms
                                                    {
                                                        match s.db.seconds(
                                                            mode,
                                                            Some(&t.key(mode)),
                                                            duration as f64 / 1000.,
                                                            false,
                                                        ) {
                                                            Ok(()) => duration_counted = true,
                                                            Err(e) => {
                                                                s.db.log("ERROR", &e.to_string())
                                                            }
                                                        }
                                                    }
                                                    let mut v = serde_json::to_value(&t)
                                                        .expect("Track serialization");
                                                    v["source"] = json!(mode);
                                                    v["is_playing"] = json!(true);
                                                    v["updated_at"] = json!(
                                                        chrono::Utc::now().timestamp_millis()
                                                    );
                                                    v["prediction_elapsed_ms"] =
                                                        json!((elapsed * 1000.) as u64);
                                                    v["bg_color"] = json!([30, 30, 30]);
                                                    self.status.send_replace(v);
                                                    s.display
                                                        .show(Content::Track(Box::new(t.clone())));
                                                    display_fallback = false;
                                                    s.db.log(
                                                        "INFO",
                                                        &format!(
                                                            "Predicted collection track: {} – {}",
                                                            t.artist, t.title
                                                        ),
                                                    );
                                                    s.db.log("DEBUG", &format!("Prediction timeline: duration {}, estimated elapsed {:.1}s ({evidence}), remaining {:.1}s, {} failed samples", duration.map_or_else(|| format!("unknown; safety limit {:.0}s", limit), |d| format!("{d:.1}s ({})", t.extra["duration_source"].as_str().unwrap_or("metadata"))), elapsed, limit - elapsed, failures));
                                                    if let Some(p) =
                                                        predicted.replace(Prediction::new(
                                                            t,
                                                            event_id,
                                                            snapshot,
                                                            start,
                                                            cfg.behavior
                                                                .prediction_unknown_max_seconds,
                                                            cfg.behavior.prediction_count_stats,
                                                            duration_counted,
                                                        ))
                                                        && p.confirmable(snapshot, now)
                                                    {
                                                        recent_predictions.push(p);
                                                    }
                                                    failures = 0;
                                                    first_failed_capture = None;
                                                    break 'observation;
                                                }
                                                Err(e) => s.db.log(
                                                    "ERROR",
                                                    &format!(
                                                        "Prediction history write failed: {e}"
                                                    ),
                                                ),
                                            }
                                        }
                                    }
                                    Ok(None) => s.db.log(
                                        "DEBUG",
                                        "Prediction chain stopped: no next track on the same side",
                                    ),
                                    Err(e) => s.db.log(
                                        "WARNING",
                                        &format!("Track prediction unavailable: {e}"),
                                    ),
                                }
                            }
                            // If a valid chain is awaiting music or additional failed
                            // samples, keep the current content rather than flashing fallback.
                            if cfg.behavior.prediction_multiple
                                && predicted
                                    .as_ref()
                                    .is_some_and(|p| p.visible && p.awaiting_advance(snapshot, now))
                            {
                                break 'observation;
                            }
                            if let Some(p) = predicted
                                .as_mut()
                                .filter(|p| p.visible && !p.valid(snapshot, now))
                            {
                                p.visible = false;
                                let mut v = self.status.borrow().clone();
                                v["is_playing"] = json!(false);
                                v["recognition_source"] = json!("unconfirmed");
                                self.status.send_replace(v);
                                s.db.log(
                                    "INFO",
                                    &format!(
                                        "Prediction ended: {} – {} ({})",
                                        p.track.artist,
                                        p.track.title,
                                        p.end_reason(snapshot, now)
                                    ),
                                );
                                s.display.show(Content::Fallback(false));
                                display_fallback = true;
                            }
                        }
                        let fallback_due = fallback_since.is_some_and(|started| {
                            started.elapsed().as_secs_f64() >= cfg.fallback.after_seconds
                        });
                        let flip = flip.filter(|_| !cfg.behavior.runout_enabled);
                        let active_flip = fallback_due && flip.is_some();
                        let already_flip = self.status.borrow()["side_flip_prompt_active"] == true;
                        let newly_fallback = fallback_due && !display_fallback;
                        if let Some(side) = flip.as_ref().filter(|_| active_flip && !already_flip) {
                            s.display.show(Content::SideFlip(side.clone()));
                            display_fallback = true;
                            s.db.log(
                                "INFO",
                                &format!("Recognition timeout; turn record to side {side}"),
                            );
                        } else if already_flip && !active_flip {
                            self.clear_side_flip(s);
                            display_fallback = true;
                        } else if newly_fallback && cfg.fallback.enabled {
                            s.display.show(Content::Fallback(false));
                            display_fallback = true;
                            s.db.log(
                                "INFO",
                                &format!(
                                    "No recognition for {:.0}s; showing fallback",
                                    cfg.fallback.after_seconds
                                ),
                            );
                        }
                        // Vinyl standby is driven exclusively by confirmed power-off
                        // audio levels, never by unsuccessful recognition attempts.
                        let sleep = mode == Mode::Spotify
                            && cfg.spotify.auto_sleep_enabled
                            && failures >= cfg.spotify.auto_sleep_iterations as usize;
                        if sleep {
                            s.db.log(
                                "INFO",
                                &format!(
                                    "{} auto sleep: playback inactivity threshold reached",
                                    mode.as_str()
                                ),
                            );
                            let _ = self.change(Mode::Off, s).await;
                            wake = Wake::default();
                            confirmation = Confirmation::default();
                            resume = None;
                            last = None;
                            last_generation = None;
                            anchor = None;
                            predicted = None;
                            recent_predictions.clear();
                            runout_shown = false;
                            failures = 0;
                            first_failed_capture = None;
                            fallback_since = None;
                            display_fallback = true;
                        } else {
                            let mut v = self.status.borrow().clone();
                            if mode == Mode::Spotify {
                                if let Some(t) = paused {
                                    let previous = v;
                                    v = serde_json::to_value(&t).expect("Track serialization");
                                    v["source"] = json!(mode);
                                    v["recognition_source"] = json!("spotify");
                                    v["bg_color"] = if previous["track_id"] == v["track_id"]
                                        && previous["title"] == v["title"]
                                    {
                                        previous["bg_color"].clone()
                                    } else {
                                        json!([30, 30, 30])
                                    };
                                    v["playback_poll_ms"] = json!(cfg.spotify.poll_seconds * 1000.);
                                } else {
                                    v["progress_ms"] = Value::Null;
                                    v["playback_observed_at"] = Value::Null;
                                }
                            }
                            v["is_playing"] = json!(
                                mode == Mode::Vinyl
                                    && keep_vinyl_clock(&v, display_fallback, fallback_due)
                            );
                            v["side_flip_prompt_active"] = json!(active_flip);
                            if active_flip {
                                let side = flip.as_deref().unwrap_or_default();
                                side_flip_fields(&mut v, last.as_ref(), side);
                            }
                            v["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
                            if newly_fallback
                                && mode == Mode::Vinyl
                                && v["recognition_source"] != "unconfirmed"
                                && let Err(e) = s.db.save_status(mode, &v)
                            {
                                s.db.log("WARNING", &format!("Saving fallback status failed: {e}"));
                            }
                            self.status.send_replace(v);
                        }
                    }
                }
            }
        }
        LoopState {
            confirmation,
            resume,
            last,
            last_generation,
            failures,
            first_failed_capture,
            fallback_since,
            duration_resolver,
            wake,
            manual,
            anchor,
            predicted,
            recent_predictions,
            runout_shown,
            display_fallback,
            next,
            spotify_previous,
            unavailable,
            audio_warning_last_logged,
        }
    }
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
