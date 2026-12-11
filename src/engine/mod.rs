mod confirmation;
mod observation;
mod playback;
mod recognition;
mod standby;
#[cfg(test)]
mod tests;
use confirmation::Confirmation;
use playback::PlaybackResume;
use standby::Wake;

use crate::{
    audio,
    audio::analysis::AudioState,
    audio::service::AudioService,
    config::ConfigStore,
    db::Db,
    discogs::{Discogs, SelectedRecord},
    display::{Content, Display},
    metadata::Metadata,
    model::{Mode, Track},
    prediction::{Anchor, DurationResolver, Prediction, fill_cached},
    spotify::Spotify,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, oneshot, watch};
use tokio_util::sync::CancellationToken;

// Timing describes the actual recognition window, not the HTTP response time.
type Observation = (
    Option<Track>,
    Option<f64>,
    Option<recognition::CaptureTiming>,
);
fn fallback_deadline(
    since: Option<Instant>,
    next_capture: tokio::time::Instant,
    seconds: f64,
) -> tokio::time::Instant {
    since
        .map(tokio::time::Instant::from_std)
        .unwrap_or(next_capture)
        + Duration::from_secs_f64(seconds)
}

enum EngineEvent {
    Stop,
    Command(Option<ModeCommand>),
    ConfigChanged,
    CalibrationChanged,
    PowerOff,
    RecordSelectionExpired,
    Observation(Box<Result<Observation>>),
}
enum CommandAction {
    Source(Mode),
    SpotifyAccount(String, bool),
    SelectRecord(i64),
    ClearRecord,
}

pub struct ModeCommand {
    action: CommandAction,
    reply: oneshot::Sender<Result<()>>,
}
pub struct Engine {
    commands: mpsc::Sender<ModeCommand>,
    record_selection: watch::Sender<Option<(SelectedRecord, tokio::time::Instant)>>,
    pub status: watch::Sender<Value>,
    pub mode: watch::Sender<Mode>,
    pub(crate) audio_service: Arc<AudioService>,
}
pub struct Services {
    pub config: Arc<ConfigStore>,
    pub db: Db,
    pub display: Arc<Display>,
    pub spotify: Arc<Spotify>,
    pub discogs: Arc<Discogs>,
    pub metadata: Arc<Metadata>,
    pub client: reqwest::Client,
}
impl Engine {
    pub fn new() -> (Arc<Self>, mpsc::Receiver<ModeCommand>) {
        let (tx, rx) = mpsc::channel(16);
        let (status, _) = watch::channel(
            json!({"source":"off","artist":"","title":"Recognition off","updated_at":chrono::Utc::now().timestamp_millis(),"bg_color":[0,0,0]}),
        );
        let (mode, _) = watch::channel(Mode::Off);
        (
            Arc::new(Self {
                commands: tx,
                record_selection: watch::channel(None).0,
                status,
                mode,
                audio_service: AudioService::new(),
            }),
            rx,
        )
    }
    pub fn get_mode(&self) -> Mode {
        *self.mode.borrow()
    }
    pub async fn set_mode(&self, mode: Mode) -> Result<()> {
        ensure!(
            mode == Mode::Off || self.audio_service.calibration.borrow().is_none(),
            "Finish audio calibration before starting recognition"
        );
        self.send(CommandAction::Source(mode)).await
    }
    pub async fn change_spotify_account(&self, id: String, disconnect: bool) -> Result<()> {
        self.send(CommandAction::SpotifyAccount(id, disconnect))
            .await
    }
    pub(crate) async fn select_record(&self, release_id: i64) -> Result<()> {
        self.send(CommandAction::SelectRecord(release_id)).await
    }
    pub(crate) async fn clear_record(&self) -> Result<()> {
        self.send(CommandAction::ClearRecord).await
    }
    async fn send(&self, action: CommandAction) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(ModeCommand { action, reply: tx })
            .await
            .context("Recognition engine stopped")?;
        rx.await.context("Recognition engine stopped")?
    }
    pub(crate) fn selected_record(&self) -> Option<SelectedRecord> {
        self.record_selection
            .borrow()
            .as_ref()
            .filter(|(_, deadline)| *deadline > tokio::time::Instant::now())
            .map(|(record, _)| record.clone())
    }
    fn forget_record(&self) {
        if self.record_selection.send_replace(None).is_some() {
            self.status.send_modify(|_| {});
        }
    }
    async fn start_record(&self, id: i64, s: &Services) -> Result<()> {
        ensure!(
            self.audio_service.calibration.borrow().is_none(),
            "Finish audio calibration before starting recognition"
        );
        ensure!(
            s.config.get().discogs.enabled,
            "Enable Discogs matching in Settings"
        );
        let record = s.discogs.selectable_record(id)?;
        self.change(Mode::Vinyl, s).await?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60 * 60);
        self.record_selection.send_replace(Some((record, deadline)));
        self.status.send_modify(|_| {});
        Ok(())
    }
    fn clear_side_flip(&self, s: &Services) {
        let mut v = self.status.borrow().clone();
        v["runout_detected"] = json!(false);
        v["side_flip_prompt_active"] = json!(false);
        if let Some(fields) = v.as_object_mut() {
            for key in [
                "side_flip_to_side",
                "side_flip_from_side",
                "side_flip_next_title",
                "side_flip_next_position",
            ] {
                fields.remove(key);
            }
        }
        self.status.send_replace(v);
        s.display.show(Content::Fallback(false));
    }

    fn waiting(&self, mode: Mode, last: Option<Value>) {
        if let Some(mut status) = last.filter(|s| {
            s["artist"].as_str().is_some_and(|v| !v.is_empty())
                && s["title"].as_str().is_some_and(|v| !v.is_empty())
        }) {
            status["source"] = json!(mode);
            status["is_playing"] = json!(false);
            status["restored"] = json!(true);
            if let Some(v) = status.as_object_mut() {
                for key in [
                    "error",
                    "side_flip_prompt_active",
                    "side_flip_from_side",
                    "side_flip_to_side",
                    "side_flip_next_title",
                    "side_flip_next_position",
                    "runout_detected",
                    "recognition_source",
                ] {
                    v.remove(key);
                }
            }
            self.status.send_replace(status);
        } else {
            self.status.send_replace(json!({"source":mode,"artist":"","title":match mode{Mode::Off=>"Recognition off",Mode::Vinyl=>"Waiting for vinyl…",Mode::Spotify=>"Waiting for Spotify…"},"is_playing":false,"updated_at":chrono::Utc::now().timestamp_millis(),"bg_color":[0,0,0]}));
        }
    }
    async fn change(&self, mode: Mode, s: &Services) -> Result<()> {
        if mode == self.get_mode() {
            return Ok(());
        };
        if mode == Mode::Spotify {
            ensure!(
                s.spotify.status()?["connected"] == true,
                "Connect Spotify in Settings first"
            );
            // A paused player, expired access token or temporary Spotify API
            // outage must not prevent choosing the source or showing its last
            // cached song. The polling loop handles network failures/retries.
        }
        if mode == Mode::Vinyl {
            audio::devices()?;
        }
        let cfg = s.config.get();
        let old = self.get_mode();
        let remembered = s.db.last_status(mode)?;
        self.mode.send_replace(mode);
        self.waiting(mode, remembered.clone());
        // The dashboard may show the last recognized track while waiting.
        // On the physical Pixoo, immediately replace any old album art or
        // standby GIF with the normal fallback image when Vinyl or Spotify
        // starts. Do not wait for the recognition timeout.
        // Fallback(false) is intentionally independent of fallback.enabled:
        // that setting only governs the later failure-triggered fallback.
        s.display.show(Content::Fallback(false));
        if mode != Mode::Off {
            if cfg.fallback.image_path.is_empty() {
                s.db.log("WARNING", "Pixoo startup fallback image is not configured");
            } else {
                s.db.log(
                    "INFO",
                    &format!("Pixoo startup fallback queued for {}", mode.as_str()),
                );
            }
        }
        if mode == Mode::Off && old != Mode::Off {
            match cfg.pixoo_automations.off_action.as_str() {
                "brightness_off" => {
                    s.display.show(Content::Hold);
                    if let Err(e) = s
                        .display
                        .pixoo
                        .command(json!({"Command":"Channel/SetBrightness","Brightness":0}))
                        .await
                    {
                        s.db.log("WARNING", &format!("Pixoo off automation: {e}"));
                    }
                }
                "community_gif" if !cfg.pixoo_automations.stop_gif_file_id.is_empty() => {
                    s.display.show(Content::Hold);
                    if let Err(e)=s.display.pixoo.command(json!({"Command":"Draw/SendRemote","FileId":cfg.pixoo_automations.stop_gif_file_id})).await{s.db.log("WARNING",&format!("Pixoo stop GIF: {e}"));}
                }
                _ => {}
            }
        }
        if mode != Mode::Off
            && cfg.pixoo_automations.turn_on_on_start
            && let Err(e) = s
                .display
                .pixoo
                .command(json!({"Command":"Channel/SetBrightness","Brightness":100}))
                .await
        {
            s.db.log("WARNING", &format!("Pixoo start automation: {e}"));
        }
        s.db.log("INFO", &format!("Source changed to {}", mode.as_str()));
        Ok(())
    }
    pub async fn run(
        self: Arc<Self>,
        mut commands: mpsc::Receiver<ModeCommand>,
        s: Services,
        cancel: CancellationToken,
    ) {
        let mut confirmation = Confirmation::default();
        let mut resume: Option<PlaybackResume> = None;
        let mut last: Option<Track> = None;
        let mut last_generation: Option<u64> = None;
        let mut failures = 0usize;
        let mut first_failed_capture: Option<Instant> = None;
        let mut fallback_since: Option<Instant> = None;
        let mut duration_resolver = DurationResolver::default();
        let mut wake = Wake {
            armed: true,
            ..Default::default()
        };
        let mut manual = false;
        let audio_service = self.audio_service.clone();
        let mut analysis_rx = audio_service.analysis.subscribe();
        let mut calibration_rx = audio_service.calibration.subscribe();
        let mut anchor: Option<Anchor> = None;
        let mut predicted: Option<Prediction> = None;
        // When multi-track mode advances, keep the recent guess available for
        // a real match that arrives late (e.g. a slightly inaccurate duration).
        let mut recent_predictions: Vec<Prediction> = Vec::new();
        let mut runout_shown = false;
        let audio_cancel = cancel.child_token();
        let _audio_guard = audio_cancel.clone().drop_guard();
        let audio_task = tokio::spawn(audio_service.clone().run(
            s.config.clone(),
            s.db.clone(),
            self.mode.subscribe(),
            audio_cancel.clone(),
        ));
        let mut display_fallback = true;
        let mut next = tokio::time::Instant::now();
        let mut spotify_previous: Option<(String, i64, Instant)> = None;
        let mut unavailable = 0u32;
        let mut audio_warning_last_logged: Option<Instant> = None;
        let mut config_rx = s.config.tx.subscribe();
        loop {
            let mode = self.get_mode();
            let cfg = s.config.get();
            let snapshot = audio_service.snapshot();
            let calibrating = calibration_rx.borrow_and_update().is_some();
            let sleep_allowed = mode == Mode::Vinyl
                && cfg.behavior.vinyl_audio_sleep_enabled
                && (!manual || !cfg.behavior.vinyl_manual_shutdown_only)
                && !calibrating;
            if anchor
                .as_ref()
                .is_some_and(|a| !a.same_track(&a.track, snapshot))
            {
                anchor = None;
            }
            let prediction_now = Instant::now();
            // Apply background results to the active prediction without restarting
            // its timeline or animation. A newly discovered length is measured
            // from the original estimated start, not from the lookup completion.
            if mode == Mode::Vinyl
                && cfg.behavior.predictive_recognition_enabled
                && cfg.discogs.enabled
                && let Some(p) = predicted
                    .as_mut()
                    .filter(|p| p.visible && p.same_session(snapshot))
            {
                if p.track.duration_ms.is_none() {
                    duration_resolver.request(&p.track, &s.discogs, &s.metadata, &s.db);
                    if fill_cached(&s.db, &mut p.track) {
                        p.refresh_duration(cfg.behavior.prediction_unknown_max_seconds);
                        if p.counted_in_stats
                            && !p.duration_counted
                            && let Some(duration) = p.track.duration_ms
                        {
                            match s.db.seconds(
                                mode,
                                Some(&p.track.key(mode)),
                                duration as f64 / 1000.,
                                false,
                            ) {
                                Ok(()) => p.duration_counted = true,
                                Err(e) => s.db.log(
                                    "ERROR",
                                    &format!("Prediction duration statistics write failed: {e}"),
                                ),
                            }
                        }
                        let mut v = self.status.borrow().clone();
                        v["duration_ms"] = json!(p.track.duration_ms);
                        v["duration_source"] = p.track.extra["duration_source"].clone();
                        v["duration_approximate"] = p.track.extra["duration_approximate"].clone();
                        v["prediction_elapsed_ms"] =
                            json!(p.elapsed(prediction_now).as_millis() as u64);
                        self.status.send_replace(v);
                        s.db.log("INFO", &format!("Prediction duration resolved: {} – {} ({:.1}s, {}); elapsed {:.1}s, remaining {:.1}s", p.track.artist, p.track.title, p.track.duration_ms.unwrap_or_default() as f64 / 1000., p.track.extra["duration_source"].as_str().unwrap_or("unknown source"), p.elapsed(prediction_now).as_secs_f64(), p.remaining(prediction_now).as_secs_f64()));
                    }
                }
                // Also apply a changed safety setting while a length is unknown.
                if p.track.duration_ms.is_none() {
                    p.refresh_duration(cfg.behavior.prediction_unknown_max_seconds);
                }
            }
            if let Some(a) = anchor.as_mut().filter(|a| a.track.duration_ms.is_none()) {
                fill_cached(&s.db, &mut a.track);
            }
            if let Some(p) = predicted.as_mut()
                && p.visible
                && (!cfg.behavior.predictive_recognition_enabled
                    || !cfg.discogs.enabled
                    || !(p.valid(snapshot, prediction_now)
                        || (cfg.behavior.prediction_multiple
                            && p.awaiting_advance(snapshot, prediction_now))))
            {
                let reason = if !cfg.behavior.predictive_recognition_enabled || !cfg.discogs.enabled
                {
                    "prediction disabled"
                } else {
                    p.end_reason(snapshot, prediction_now)
                };
                s.db.log(
                    "INFO",
                    &format!(
                        "Prediction ended: {} – {} ({reason}; elapsed {:.1}s)",
                        p.track.artist,
                        p.track.title,
                        p.elapsed(prediction_now).as_secs_f64()
                    ),
                );
                p.visible = false;
                let mut v = self.status.borrow().clone();
                v["is_playing"] = json!(false);
                v["recognition_source"] = json!("unconfirmed");
                self.status.send_replace(v);
                if !runout_shown {
                    s.display.show(Content::Fallback(false));
                }
                display_fallback = true;
            }
            if predicted
                .as_ref()
                .is_some_and(|p| !p.same_session(snapshot))
            {
                predicted = None;
            }
            recent_predictions.retain(|p| p.confirmable(snapshot, Instant::now()));
            if (!cfg.behavior.predictive_recognition_enabled
                || !cfg.behavior.prediction_multiple
                || !cfg.discogs.enabled)
                && let Some(p) = predicted.as_mut()
            {
                p.chain_allowed = false;
            }
            let (selected_release, selection_deadline) = self
                .record_selection
                .borrow()
                .as_ref()
                .map_or((None, None), |(record, deadline)| {
                    (Some(record.release_id), Some(*deadline))
                });
            let seconds = standby::sample_seconds(&cfg, mode, failures);
            // Keep the in-flight capture alive when the fallback deadline expires.
            // In particular, do not restart progressive collection at the deadline.
            let event = {
                let operation = recognition::Capture {
                    mode,
                    cfg: &cfg,
                    audio: &audio_service,
                    services: &s,
                    last: last.as_ref(),
                    selected_release,
                    seconds,
                    next,
                    calibrating,
                    cancel: &cancel,
                }
                .observe();
                tokio::pin!(operation);
                let deadline = fallback_deadline(fallback_since, next, cfg.fallback.after_seconds);
                loop {
                    let timed_fallback = mode != Mode::Off
                        && !calibrating
                        && cfg.fallback.enabled
                        && !display_fallback
                        && !runout_shown
                        && !predicted.as_ref().is_some_and(|p| p.visible);
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => break EngineEvent::Stop,
                        command = commands.recv() => break EngineEvent::Command(command),
                        _ = config_rx.changed() => break EngineEvent::ConfigChanged,
                        _ = calibration_rx.changed() => break EngineEvent::CalibrationChanged,
                        _ = tokio::time::sleep_until(selection_deadline.unwrap_or(next)), if selection_deadline.is_some() => {
                            break EngineEvent::RecordSelectionExpired;
                        }
                        result = analysis_rx.wait_for(|x| (sleep_allowed && x.power_off_for(&cfg.behavior))
                            || (runout_shown && x.state != AudioState::Runout)), if sleep_allowed || runout_shown => {
                            match result {
                                Ok(state) if sleep_allowed && state.power_off_for(&cfg.behavior) => break EngineEvent::PowerOff,
                                Ok(_) => {
                                    runout_shown = false;
                                    last_generation = None;
                                    failures = 0;
                                    first_failed_capture = None;
                                    self.clear_side_flip(&s);
                                }
                                Err(_) => break EngineEvent::Stop,
                            }
                        }
                        result = &mut operation => break EngineEvent::Observation(Box::new(result)),
                        _ = tokio::time::sleep_until(deadline), if timed_fallback => {
                            s.display.show(Content::Fallback(false));
                            display_fallback = true;
                            let mut v = self.status.borrow().clone();
                            v["is_playing"] = json!(false);
                            v["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
                            if mode == Mode::Vinyl && v["recognition_source"] != "unconfirmed"
                                && let Err(e) = s.db.save_status(mode, &v)
                            {
                                s.db.log("WARNING", &format!("Saving fallback status failed: {e}"));
                            }
                            self.status.send_replace(v);
                            s.db.log("INFO", &format!("No recognition for {:.0}s; showing fallback", cfg.fallback.after_seconds));
                        }
                    }
                }
            };
            match event {
                EngineEvent::Stop => break,
                EngineEvent::RecordSelectionExpired => self.forget_record(),
                EngineEvent::ConfigChanged => {
                    wake.above = 0.;
                    wake.below = 0.;
                    // Re-evaluate wake enable/device settings immediately.
                    let updated = s.config.get();
                    if !updated.discogs.enabled {
                        self.forget_record();
                    }
                    if runout_shown
                        && (!updated.behavior.runout_enabled
                            || !updated.discogs.enabled
                            || !updated.fallback.side_flip_enabled)
                    {
                        runout_shown = false;
                        self.clear_side_flip(&s);
                    }
                    next = tokio::time::Instant::now();
                }
                EngineEvent::CalibrationChanged => {
                    first_failed_capture = None;
                    fallback_since = None;
                    last_generation = None;
                    if runout_shown {
                        runout_shown = false;
                        self.clear_side_flip(&s);
                    }
                    anchor = None;
                    predicted = None;
                    recent_predictions.clear();
                    wake = Wake {
                        armed: true,
                        ..Default::default()
                    };
                    next = tokio::time::Instant::now();
                }
                EngineEvent::PowerOff => {
                    s.db.log(
                        "INFO",
                        "Vinyl auto sleep: turntable power-off level confirmed",
                    );
                    if let Err(e) = self.change(Mode::Off, &s).await {
                        s.db.log("WARNING", &format!("Unable to enter standby: {e}"));
                        // Avoid an immediate retry loop if the status DB is unavailable.
                        tokio::time::sleep(Duration::from_secs(1)).await;
                    } else {
                        wake = Wake {
                            armed: true,
                            ..Default::default()
                        };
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
                        manual = false;
                        display_fallback = true;
                    }
                    next = tokio::time::Instant::now();
                }
                EngineEvent::Command(command) => {
                    let Some(command) = command else { break };
                    let mut target = mode;
                    let mut changed = false;
                    let result = match command.action {
                        CommandAction::Source(source) => {
                            target = source;
                            changed = target != mode;
                            let result = self.change(target, &s).await;
                            if result.is_ok() && target != Mode::Vinyl {
                                self.forget_record();
                            }
                            result
                        }
                        CommandAction::SpotifyAccount(id, disconnect) => {
                            match s.spotify.change_account(&id, disconnect).await {
                                Ok(active_changed) if active_changed && mode == Mode::Spotify => {
                                    changed = true;
                                    if s.spotify.active_account().ok().flatten().is_none() {
                                        target = Mode::Off;
                                        self.change(target, &s).await
                                    } else {
                                        self.waiting(
                                            Mode::Spotify,
                                            s.db.last_status(Mode::Spotify).ok().flatten(),
                                        );
                                        s.display.show(Content::Fallback(false));
                                        Ok(())
                                    }
                                }
                                Ok(_) => Ok(()),
                                Err(e) => Err(e),
                            }
                        }
                        CommandAction::SelectRecord(id) => {
                            target = Mode::Vinyl;
                            changed = target != mode;
                            let result = self.start_record(id, &s).await;
                            if result.is_ok() {
                                next = tokio::time::Instant::now();
                            }
                            result
                        }
                        CommandAction::ClearRecord => {
                            self.forget_record();
                            Ok(())
                        }
                    };
                    if result.is_ok() && changed {
                        resume = match PlaybackResume::from_db(&s.db, target) {
                            Ok(guard) => guard,
                            Err(e) => {
                                s.db.log(
                                    "WARNING",
                                    &format!("Unable to restore playback continuity: {e}"),
                                );
                                None
                            }
                        };
                        confirmation = Confirmation::default();
                        last = None;
                        last_generation = None;
                        anchor = None;
                        predicted = None;
                        recent_predictions.clear();
                        runout_shown = false;
                        failures = 0;
                        first_failed_capture = None;
                        fallback_since = None;
                        manual = target == Mode::Vinyl;
                        display_fallback = true;
                        spotify_previous = None;
                        unavailable = 0;
                        audio_warning_last_logged = None;
                        wake = Wake::default();
                        next = tokio::time::Instant::now() + Duration::from_millis(50);
                    }
                    let _ = command.reply.send(result);
                }
                EngineEvent::Observation(result) => {
                    let state = observation::LoopState {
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
                    };
                    observation::LoopState {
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
                    } = self
                        .handle_observation(
                            state,
                            observation::ObservationContext {
                                mode,
                                cfg: &cfg,
                                services: &s,
                                audio: &audio_service,
                                seconds,
                                calibrating,
                            },
                            *result,
                        )
                        .await;
                }
            }
        }
        audio_cancel.cancel();
        if let Err(error) = audio_task.await {
            tracing::warn!(%error, "Audio service stopped unexpectedly");
        }
        self.mode.send_replace(Mode::Off);
        s.db.log("INFO", "Recognition engine stopped");
    }
}
