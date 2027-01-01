mod confirmation;
mod observation;
mod playback;
mod recognition;
mod standby;
#[cfg(test)]
mod tests;
use playback::PlaybackResume;
use standby::Wake;

#[cfg(test)]
use crate::audio::analysis::AudioState;
use crate::{
    audio,
    audio::service::AudioService,
    config::ConfigStore,
    db::Db,
    discogs::{Discogs, SelectedRecord},
    display::{Content, Display},
    metadata::Metadata,
    model::{Mode, Track},
    spotify::Spotify,
    integrations::alexa::Alexa,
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
enum Observation {
    Inactive,
    Level(f64),
    Spotify(Option<Track>),
    Alexa(Option<Track>),
    Vinyl {
        track: Option<Track>,
        timing: recognition::CaptureTiming,
    },
}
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
    ClearRecord(Option<i64>),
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
    pub alexa: Arc<Alexa>,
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
    pub(crate) async fn clear_record(&self, selection: Option<i64>) -> Result<()> {
        self.send(CommandAction::ClearRecord(selection)).await
    }
    pub(crate) fn acknowledge_record(&self, selection: i64) -> bool {
        // Acknowledgement changes only the dashboard, never the active capture or deadline.
        let accepted = self.record_selection.send_if_modified(|slot| {
            let Some((record, deadline)) = slot else {
                return false;
            };
            if record.selection_id != selection || *deadline <= tokio::time::Instant::now() {
                return false;
            }
            record.acknowledged = true;
            true
        });
        if accepted {
            self.status.send_modify(|_| {});
        }
        accepted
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
            self.status.send_replace(json!({"source":mode,"artist":"","title":match mode{Mode::Off=>"Recognition off",Mode::Vinyl=>"Waiting for vinyl…",Mode::Spotify=>"Waiting for Spotify…",Mode::Alexa=>"Waiting for Alexa…"},"is_playing":false,"updated_at":chrono::Utc::now().timestamp_millis(),"bg_color":[0,0,0]}));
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
        if mode == Mode::Alexa {
            let cfg = s.config.get();
            ensure!(cfg.alexa.enabled, "Enable Alexa in Settings first");
            ensure!(
                std::env::var("VINYLPI_HA_TOKEN")
                    .is_ok_and(|v| !v.trim().is_empty()),
                "Configure VINYLPI_HA_TOKEN before selecting Alexa"
            );
        }
        if mode == Mode::Vinyl {
            audio::devices()?;
        }
        let cfg = s.config.get();
        let old = self.get_mode();
        let remembered = if mode == Mode::Alexa {
            None
        } else {
            s.db.last_status(mode)?
        };
        self.mode.send_replace(mode);
        self.waiting(mode, remembered);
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
        let mut state = observation::LoopState::default();
        let audio_service = self.audio_service.clone();
        let mut analysis_rx = audio_service.analysis.subscribe();
        let mut calibration_rx = audio_service.calibration.subscribe();
        let audio_cancel = cancel.child_token();
        let _audio_guard = audio_cancel.clone().drop_guard();
        let audio_task = tokio::spawn(audio_service.clone().run(
            s.config.clone(),
            s.db.clone(),
            self.mode.subscribe(),
            audio_cancel.clone(),
        ));
        let mut config_rx = s.config.tx.subscribe();
        loop {
            let mode = self.get_mode();
            let cfg = s.config.get();
            let snapshot = audio_service.snapshot();
            let calibrating = calibration_rx.borrow_and_update().is_some();
            let sleep_allowed = mode == Mode::Vinyl
                && cfg.behavior.vinyl_audio_sleep_enabled
                && (!state.manual || !cfg.behavior.vinyl_manual_shutdown_only)
                && !calibrating;
            state.refresh_predictions(self.as_ref(), &s, &cfg, mode, snapshot);
            let (selected_release, selection_deadline) = self
                .record_selection
                .borrow()
                .as_ref()
                .map_or((None, None), |(record, deadline)| {
                    (Some(record.release_id), Some(*deadline))
                });
            let seconds = standby::sample_seconds(&cfg, mode, state.miss.failures);
            // Keep the in-flight capture alive when the fallback deadline expires.
            // In particular, do not restart progressive collection at the deadline.
            let event = {
                let operation = recognition::Capture {
                    mode,
                    cfg: &cfg,
                    audio: &audio_service,
                    services: &s,
                    last: state.session.last.as_ref(),
                    selected_release,
                    seconds,
                    next: state.next,
                    calibrating,
                    cancel: &cancel,
                }
                .observe();
                tokio::pin!(operation);
                let deadline = fallback_deadline(
                    state.miss.fallback_since,
                    state.next,
                    cfg.fallback.after_seconds,
                );
                loop {
                    let timed_fallback = mode != Mode::Off
                        && !calibrating
                        && cfg.fallback.enabled
                        && !state.display_fallback
                        && !state.miss.runout_shown
                        && !state
                            .prediction
                            .predicted
                            .as_ref()
                            .is_some_and(|p| p.visible);
                    tokio::select! {
                        biased;
                        _ = cancel.cancelled() => break EngineEvent::Stop,
                        command = commands.recv() => break EngineEvent::Command(command),
                        _ = config_rx.changed() => break EngineEvent::ConfigChanged,
                        _ = calibration_rx.changed() => break EngineEvent::CalibrationChanged,
                        _ = tokio::time::sleep_until(selection_deadline.unwrap_or(state.next)), if selection_deadline.is_some() => {
                            break EngineEvent::RecordSelectionExpired;
                        }
                        // Lifting the stylus ends the groove signal, not the turn prompt.
                        result = analysis_rx.wait_for(|x| x.power_off_for(&cfg.behavior)), if sleep_allowed => {
                            match result {
                                Ok(_) => break EngineEvent::PowerOff,
                                Err(_) => break EngineEvent::Stop,
                            }
                        }
                        result = &mut operation => break EngineEvent::Observation(Box::new(result)),
                        _ = tokio::time::sleep_until(deadline), if timed_fallback => {
                            s.display.show(Content::Fallback(false));
                            state.display_fallback = true;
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
                    state.wake.above = 0.;
                    state.wake.below = 0.;
                    // Re-evaluate wake enable/device settings immediately.
                    let updated = s.config.get();
                    if !updated.discogs.enabled {
                        self.forget_record();
                    }
                    if state.miss.runout_shown
                        && (!updated.behavior.runout_enabled
                            || !updated.discogs.enabled
                            || !updated.fallback.side_flip_enabled)
                    {
                        state.miss.runout_shown = false;
                        self.clear_side_flip(&s);
                    }
                    state.next = tokio::time::Instant::now();
                }
                EngineEvent::CalibrationChanged => {
                    state.miss.first_failed_capture = None;
                    state.miss.fallback_since = None;
                    state.session.last_generation = None;
                    if state.miss.runout_shown {
                        state.miss.runout_shown = false;
                        self.clear_side_flip(&s);
                    }
                    state.prediction.anchor = None;
                    state.prediction.predicted = None;
                    state.prediction.recent_predictions.clear();
                    state.wake = Wake {
                        armed: true,
                        ..Default::default()
                    };
                    state.next = tokio::time::Instant::now();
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
                        state.wake = Wake {
                            armed: true,
                            ..Default::default()
                        };
                        state.reset_session(None);
                        state.manual = false;
                    }
                    state.next = tokio::time::Instant::now();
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
                                state.next = tokio::time::Instant::now();
                            }
                            result
                        }
                        CommandAction::ClearRecord(selection) => {
                            let active = self.selected_record().map(|record| record.selection_id);
                            if selection.is_none() || selection == active {
                                self.forget_record();
                                Ok(())
                            } else {
                                Err(anyhow::anyhow!("Record selection changed"))
                            }
                        }
                    };
                    if result.is_ok() && changed {
                        let resume = if target == Mode::Alexa {
                            None
                        } else {
                            match PlaybackResume::from_db(&s.db, target) {
                            Ok(guard) => guard,
                            Err(e) => {
                                s.db.log(
                                    "WARNING",
                                    &format!("Unable to restore playback continuity: {e}"),
                                );
                                None
                            }
                        }
                        };
                        state.reset_session(resume);
                        state.manual = target == Mode::Vinyl;
                        state.retry = Default::default();
                        state.wake = Wake::default();
                        state.next = tokio::time::Instant::now() + Duration::from_millis(50);
                    }
                    let _ = command.reply.send(result);
                }
                EngineEvent::Observation(result) => {
                    state
                        .handle_observation(
                            observation::ObservationContext {
                                engine: self.as_ref(),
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
