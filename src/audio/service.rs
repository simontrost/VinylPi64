//! One continuous PCM stream shared by recognition, wake and pickup tracking.
mod progressive;
#[cfg(any(target_os = "linux", test))]
use crate::config::Config;
use crate::{
    audio::analysis::Snapshot,
    audio::{self, AudioFrame},
    config::{Audio, ConfigStore},
    db::Db,
    model::Mode,
};
use anyhow::{Context, Result, bail, ensure};
pub(crate) use progressive::{CapturedSample, ProgressiveCapture};
use std::{sync::Arc, time::Duration};
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

type InputKey = (String, u32, usize);
fn input_key(cfg: &Audio) -> InputKey {
    (
        cfg.device_name_contains.clone(),
        cfg.sample_rate as u32,
        cfg.channels as usize,
    )
}

#[derive(Clone, Debug)]
enum Event {
    // Events are produced by the Linux monitor or synthetic test streams.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    Frame(Arc<InputKey>, Arc<AudioFrame>),
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    Interrupted(String),
}

pub(crate) struct AudioService {
    events: broadcast::Sender<Event>,
    pub(crate) analysis: watch::Sender<Snapshot>,
    pub(crate) calibration: watch::Sender<Option<uuid::Uuid>>,
    measurement: tokio::sync::Mutex<()>,
}

impl AudioService {
    pub fn new() -> Arc<Self> {
        let (events, _) = broadcast::channel(16);
        let (analysis, _) = watch::channel(Snapshot::default());
        let (calibration, _) = watch::channel(None);
        Arc::new(Self {
            events,
            analysis,
            calibration,
            measurement: tokio::sync::Mutex::new(()),
        })
    }

    pub fn snapshot(&self) -> Snapshot {
        *self.analysis.borrow()
    }

    pub fn start_calibration(self: &Arc<Self>) -> Result<uuid::Uuid> {
        let id = uuid::Uuid::new_v4();
        ensure!(
            self.calibration.send_if_modified(|active| {
                if active.is_some() {
                    return false;
                }
                *active = Some(id);
                true
            }),
            "Another calibration session is active"
        );
        let service = self.clone();
        // Bound abandoned browser sessions; no permanent configuration changes.
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(900)).await;
            service.end_calibration(id);
        });
        Ok(id)
    }

    pub fn end_calibration(&self, id: uuid::Uuid) {
        self.calibration.send_if_modified(|active| {
            if *active != Some(id) {
                return false;
            }
            *active = None;
            true
        });
    }

    pub async fn measure(&self, id: uuid::Uuid, cfg: &Audio, seconds: u64) -> Result<Vec<f64>> {
        ensure!(
            (10..=60).contains(&seconds),
            "Measurement must be 10–60 seconds"
        );
        let _lock = self
            .measurement
            .try_lock()
            .context("Another measurement is running")?;
        let mut session = self.calibration.subscribe();
        ensure!(
            *session.borrow_and_update() == Some(id),
            "Calibration session expired"
        );
        let mut rx = self.events.subscribe();
        let key = input_key(cfg);
        tokio::time::timeout(Duration::from_secs(seconds + 12), async {
            let mut levels = Vec::new();
            let mut duration = 0.;
            let mut previous = None;
            while duration < seconds as f64 {
                let frame = tokio::select! {
                    result = Self::frame(&mut rx, &key) => result?,
                    _ = session.changed() => bail!("Calibration cancelled"),
                };
                ensure!(
                    previous.is_none_or(|seq| frame.sequence == seq + 1),
                    "Audio discontinuity; retry this step"
                );
                previous = Some(frame.sequence);
                duration += frame.samples.len() as f64 / frame.rate as f64 / frame.channels as f64;
                levels.push(frame.level);
            }
            Ok(levels)
        })
        .await
        .context("Calibration measurement timed out")?
    }

    async fn frame(rx: &mut broadcast::Receiver<Event>, key: &InputKey) -> Result<Arc<AudioFrame>> {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                match rx
                    .recv()
                    .await
                    .context("Continuous audio stream interrupted")?
                {
                    Event::Frame(k, frame) if k.as_ref() == key => return Ok(frame),
                    Event::Frame(..) => continue,
                    Event::Interrupted(error) => bail!("{error}"),
                }
            }
        })
        .await
        .context("Timed out waiting for USB audio")?
    }

    pub async fn level(&self, cfg: &Audio) -> Result<f64> {
        let frame = Self::frame(&mut self.events.subscribe(), &input_key(cfg)).await?;
        Ok(frame.level)
    }

    /// Collect a fresh recognition sample (not stale pre-mode-change audio).
    /// A missing block aborts the sample rather than joining unrelated PCM.
    pub async fn capture(
        &self,
        cfg: &Audio,
        seconds: f64,
        wav_path: String,
    ) -> Result<(Vec<i16>, f64)> {
        let (pcm, rate, channels) =
            tokio::time::timeout(Duration::from_secs_f64(seconds + 8.), async {
                let mut rx = self.events.subscribe();
                let key = input_key(cfg);
                let first = Self::frame(&mut rx, &key).await?;
                let rate = first.rate;
                let channels = first.channels;
                let wanted = (seconds * rate as f64) as usize * channels;
                let mut pcm = Vec::with_capacity(wanted);
                pcm.extend_from_slice(&first.samples[..first.samples.len().min(wanted)]);
                let mut seq = first.sequence;
                while pcm.len() < wanted {
                    let frame = Self::frame(&mut rx, &key).await?;
                    ensure!(
                        frame.sequence == seq + 1
                            && frame.rate == rate
                            && frame.channels == channels,
                        "Audio sample contains a capture discontinuity"
                    );
                    seq = frame.sequence;
                    let take = frame.samples.len().min(wanted - pcm.len());
                    pcm.extend_from_slice(&frame.samples[..take]);
                }
                Ok::<_, anyhow::Error>((pcm, rate, channels))
            })
            .await
            .context("USB recognition capture timed out")??;
        prepare_pcm(pcm, rate, channels, wav_path).await
    }
}

async fn prepare_pcm(
    pcm: Vec<i16>,
    rate: u32,
    channels: usize,
    wav_path: String,
) -> Result<(Vec<i16>, f64)> {
    tokio::task::spawn_blocking(move || {
        if !wav_path.is_empty()
            && let Err(error) = audio::write_debug_wav(&wav_path, &pcm, rate, channels as u16)
        {
            tracing::warn!(%error, "Unable to write debug WAV");
        }
        let level = audio::dbfs(&pcm);
        (audio::mono_16k(&pcm, rate, channels), level)
    })
    .await
    .context("Audio resampling task failed")
}

#[cfg(any(target_os = "linux", test))]
fn needed(cfg: &Config, mode: Mode) -> bool {
    cfg.audio.pickup_usage.enabled
        || mode == Mode::Vinyl
        || (mode == Mode::Off && cfg.behavior.vinyl_auto_wake_enabled)
}

#[cfg(target_os = "linux")]
fn pickup_key(cfg: &Audio) -> (bool, f64, f64, f64, f64) {
    let p = &cfg.pickup_usage;
    (
        p.enabled,
        p.start_threshold_dbfs,
        p.stop_threshold_dbfs,
        p.start_confirm_seconds,
        p.stop_confirm_seconds,
    )
}

#[cfg(target_os = "linux")]
#[derive(Default)]
struct PickupMeter {
    pickup: crate::pickup::Pickup,
    previous: Option<u64>,
}

#[cfg(target_os = "linux")]
impl PickupMeter {
    fn observe(&mut self, frame: &AudioFrame, cfg: &crate::config::AudioPickupUsage) -> f64 {
        if self.previous.is_some_and(|seq| frame.sequence != seq + 1) {
            self.pickup.reset();
        }
        self.previous = Some(frame.sequence);
        self.pickup.observe(frame.level, frame.seconds(), cfg)
    }
}

#[cfg(target_os = "linux")]
fn flush(db: &Db, pending: &mut f64) {
    while *pending > 0. {
        let seconds = (*pending).min(1800.);
        if let Err(e) = db.seconds(Mode::Vinyl, None, seconds, true) {
            tracing::warn!(%e, "Unable to save pickup usage; retaining pending seconds");
            break;
        }
        *pending -= seconds;
    }
}

#[cfg(target_os = "linux")]
impl AudioService {
    pub async fn run(
        self: Arc<Self>,
        config: Arc<ConfigStore>,
        db: Db,
        mut mode: watch::Receiver<Mode>,
        cancel: CancellationToken,
    ) {
        use tokio::sync::mpsc;
        let mut changes = config.tx.subscribe();
        let mut calibration = self.calibration.subscribe();
        let mut analysis = crate::audio::analysis::Analysis::default();
        let mut analysis_config = None;
        let mut previous_frame = None;
        let mut pending = 0.;
        let mut failures = 0u32;
        let mut last_warning: Option<std::time::Instant> = None;
        // Retry pending database increments even while the input is idle.
        let mut ticker = tokio::time::interval(Duration::from_secs(5));
        'service: loop {
            if cancel.is_cancelled() {
                break;
            }
            let cfg = changes.borrow_and_update().clone();
            let current_mode = *mode.borrow_and_update();
            let calibrating = calibration.borrow_and_update().is_some();
            if !needed(&cfg, current_mode) && !calibrating {
                failures = 0;
                last_warning = None;
                tokio::select! {
                    _ = cancel.cancelled() => break,
                    _ = changes.changed() => {},
                    _ = mode.changed() => {},
                    _ = calibration.changed() => {},
                    _ = ticker.tick() => flush(&db, &mut pending),
                }
                continue;
            }
            let key = Arc::new(input_key(&cfg.audio));
            let mut pickup_config = pickup_key(&cfg.audio);
            let worker_cancel = cancel.child_token();
            let token = worker_cancel.clone();
            let _guard = worker_cancel.clone().drop_guard();
            let (tx, mut rx) = mpsc::channel(32);
            let mut worker =
                tokio::task::spawn_blocking(move || audio::monitor(&cfg.audio, &token, tx));
            let mut pickup = PickupMeter::default();
            let mut worker_finished = false;
            let mut error = None;
            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => break,
                    _ = changes.changed() => {
                        let cfg = changes.borrow_and_update().clone();
                        if (!needed(&cfg, *mode.borrow()) && calibration.borrow().is_none()) || input_key(&cfg.audio) != *key {
                            break;
                        }
                        let updated = pickup_key(&cfg.audio);
                        if updated != pickup_config {
                            pickup = PickupMeter::default();
                            pickup_config = updated;
                            // Discard any queued frames recorded under old settings.
                            while rx.try_recv().is_ok() {}
                            flush(&db, &mut pending);
                        }
                    },
                    _ = mode.changed() => {
                        if !needed(&changes.borrow(), *mode.borrow_and_update()) && calibration.borrow().is_none() { break; }
                        // A source change alone must not reset pickup or reopen USB.
                    },
                    _ = calibration.changed() => {
                        let active = calibration.borrow_and_update().is_some();
                        analysis.reset();
                        self.analysis.send_replace(analysis.snapshot);
                        previous_frame = None;
                        analysis_config = None;
                        pickup = PickupMeter::default();
                        flush(&db, &mut pending);
                        if !active && !needed(&changes.borrow(), *mode.borrow()) { break; }
                    },
                    result = &mut worker => {
                        worker_finished = true;
                        if !cancel.is_cancelled() {
                            error = Some(match result {
                                Ok(Err(e)) => format!("{e:#}"),
                                Err(e) => format!("Audio worker failed: {e}"),
                                Ok(Ok(())) => "USB audio stream closed".to_owned(),
                            });
                        }
                        break;
                    },
                    Some(frame) = rx.recv() => {
                        let cfg = changes.borrow().clone();
                        let behavior = &cfg.behavior;
                        let key_analysis = (behavior.runout_enabled, behavior.runout_min_dbfs, behavior.runout_max_dbfs, behavior.runout_confirm_seconds, behavior.vinyl_audio_sleep_threshold_dbfs, behavior.vinyl_audio_sleep_confirm_seconds);
                        if analysis_config != Some(key_analysis) || previous_frame.is_some_and(|seq| frame.sequence != seq + 1) {
                            analysis.reset();
                            analysis_config = Some(key_analysis);
                        }
                        previous_frame = Some(frame.sequence);
                        let snapshot = analysis.observe(frame.level, frame.seconds(), behavior);
                        self.analysis.send_if_modified(|old| {
                            if *old == snapshot { return false; }
                            *old = snapshot;
                            true
                        });
                        if calibration.borrow().is_none() {
                            pending += pickup.observe(&frame, &cfg.audio.pickup_usage);
                        }
                        let _ = self.events.send(Event::Frame(key.clone(), Arc::new(frame)));
                        failures = 0;
                        last_warning = None;
                    },
                    _ = ticker.tick() => flush(&db, &mut pending),
                }
            }
            worker_cancel.cancel();
            // No new capture can own the endpoint while this worker is stuck
            // in a kernel ioctl: audio::monitor still holds the capture lock.
            if !worker_finished
                && tokio::time::timeout(Duration::from_secs(2), &mut worker)
                    .await
                    .is_err()
            {
                tracing::warn!("Timed out waiting for ALSA stream to release USB input");
            }
            analysis.reset();
            previous_frame = None;
            self.analysis.send_replace(analysis.snapshot);
            // Don't count unresolved grace time or unknown capture gaps.
            flush(&db, &mut pending);
            if cancel.is_cancelled() {
                break;
            }
            let _ = self.events.send(Event::Interrupted(
                error
                    .clone()
                    .unwrap_or_else(|| "Audio input configuration changed".into()),
            ));
            if let Some(error) = error {
                failures = (failures + 1).min(6);
                let delay = Duration::from_secs((5u64 << failures.saturating_sub(1)).min(300));
                if last_warning.is_none_or(|t| t.elapsed() >= Duration::from_secs(900)) {
                    db.log(
                        if *mode.borrow() == Mode::Vinyl {
                            "WARNING"
                        } else {
                            "INFO"
                        },
                        &format!(
                            "USB audio monitor unavailable; retry in {}s: {error}",
                            delay.as_secs()
                        ),
                    );
                    last_warning = Some(std::time::Instant::now());
                }
                let until = tokio::time::Instant::now() + delay;
                loop {
                    tokio::select! {
                        _ = cancel.cancelled() => break 'service,
                        _ = changes.changed() => break,
                        _ = mode.changed() => break,
                        _ = calibration.changed() => break,
                        _ = tokio::time::sleep_until(until) => break,
                        _ = ticker.tick() => flush(&db, &mut pending),
                    }
                }
            } else {
                failures = 0;
            }
        }
        flush(&db, &mut pending);
    }
}

#[cfg(not(target_os = "linux"))]
impl AudioService {
    pub async fn run(
        self: Arc<Self>,
        _config: Arc<ConfigStore>,
        _db: Db,
        _mode: watch::Receiver<Mode>,
        cancel: CancellationToken,
    ) {
        cancel.cancelled().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_stream_lifecycle() {
        let mut cfg = Config::default();
        cfg.behavior.vinyl_auto_wake_enabled = false;
        cfg.audio.pickup_usage.enabled = true;
        for mode in [Mode::Off, Mode::Vinyl, Mode::Spotify] {
            assert!(needed(&cfg, mode));
        }
        cfg.audio.pickup_usage.enabled = false;
        assert!(!needed(&cfg, Mode::Off));
        assert!(!needed(&cfg, Mode::Spotify));
        assert!(needed(&cfg, Mode::Vinyl));
        cfg.behavior.vinyl_auto_wake_enabled = true;
        assert!(needed(&cfg, Mode::Off));
        assert!(!needed(&cfg, Mode::Spotify));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pickup_persists_usage() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("test.db")).unwrap();
        let mut cfg = Config::default();
        cfg.behavior.vinyl_auto_wake_enabled = false;
        let settings = &mut cfg.audio.pickup_usage;
        settings.enabled = true;
        settings.start_threshold_dbfs = -57.;
        settings.stop_threshold_dbfs = -61.;
        settings.start_confirm_seconds = 3.;
        settings.stop_confirm_seconds = 5.;
        let mut pickup = PickupMeter::default();
        let mut pending = 0.;
        let frame = |sequence, level| AudioFrame {
            sequence,
            rate: 16000,
            channels: 1,
            samples: vec![0; 8000],
            level,
        };
        // Six half-second observations in Off, then Vinyl, then Spotify.
        // The meter is not recreated when the recognition source changes.
        for (i, mode) in [Mode::Off, Mode::Vinyl, Mode::Spotify]
            .into_iter()
            .enumerate()
        {
            assert!(needed(&cfg, mode));
            for j in 0..6 {
                let seq = (i * 6 + j) as u64;
                pending += pickup.observe(&frame(seq, -45.), &cfg.audio.pickup_usage);
            }
        }
        assert_eq!(pending, 9.);
        // A missing frame sequence forces a fresh start confirmation.
        pending += pickup.observe(&frame(30, -45.), &cfg.audio.pickup_usage);
        assert_eq!(pending, 9.);
        flush(&db, &mut pending);
        assert_eq!(pending, 0.);
        assert_eq!(db.stats("vinyl", None).unwrap()["pickup_usage_seconds"], 9.);
        assert_eq!(
            db.stats("vinyl", None).unwrap()["total_minutes_listened"],
            0
        );
        // No repeated increments from a second flush.
        flush(&db, &mut pending);
        assert_eq!(db.stats("vinyl", None).unwrap()["pickup_usage_seconds"], 9.);
    }

    #[tokio::test]
    async fn recognition_receives_fresh_contiguous_pcm() {
        let service = AudioService::new();
        let cfg = Config::default().audio;
        let key = Arc::new(input_key(&cfg));
        let task = tokio::spawn({
            let service = service.clone();
            async move { service.capture(&cfg, 1., String::new()).await }
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while service.events.receiver_count() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        for sequence in 0..2 {
            let _ = service.events.send(Event::Frame(
                key.clone(),
                Arc::new(AudioFrame {
                    sequence,
                    rate: 16000,
                    channels: 1,
                    samples: vec![123; 8000],
                    level: -48.,
                }),
            ));
        }
        let result = task.await.unwrap().unwrap();
        assert_eq!(result.0, vec![123; 16000]);
    }

    #[tokio::test]
    async fn rejects_interrupted_stream() {
        let service = AudioService::new();
        let key = input_key(&Config::default().audio);
        let mut rx = service.events.subscribe();
        service
            .events
            .send(Event::Interrupted("USB audio disconnected".into()))
            .unwrap();
        let error = AudioService::frame(&mut rx, &key).await.unwrap_err();
        assert_eq!(error.to_string(), "USB audio disconnected");
    }

    #[tokio::test]
    async fn recognition_rejects_missing_pcm() {
        let service = AudioService::new();
        let cfg = Config::default().audio;
        let key = Arc::new(input_key(&cfg));
        let task = tokio::spawn({
            let service = service.clone();
            async move { service.capture(&cfg, 1., String::new()).await }
        });
        tokio::time::timeout(Duration::from_secs(2), async {
            while service.events.receiver_count() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        for sequence in [0, 2] {
            let _ = service.events.send(Event::Frame(
                key.clone(),
                Arc::new(AudioFrame {
                    sequence,
                    rate: 16000,
                    channels: 1,
                    samples: vec![123; 8000],
                    level: -48.,
                }),
            ));
        }
        assert!(task.await.unwrap().is_err());
    }
}
