use super::{Observation, Services};
use crate::{
    audio::analysis::AudioState,
    audio::service::AudioService,
    config::Config,
    model::{Mode, Track},
    prediction::fill_cached,
};
use anyhow::Result;
use std::time::Instant;
use tokio_util::sync::CancellationToken;

pub(super) struct Capture<'a> {
    pub mode: Mode,
    pub cfg: &'a Config,
    pub audio: &'a AudioService,
    pub services: &'a Services,
    pub last: Option<&'a Track>,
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
            seconds,
            next,
            calibrating,
            cancel,
        } = self;
        if calibrating {
            std::future::pending::<()>().await;
        }
        tokio::time::sleep_until(next).await;
        if mode == Mode::Vinyl
            && cfg.behavior.runout_enabled
            && audio_service.snapshot().state == AudioState::Runout
        {
            return Ok((None, Some(audio_service.level(&cfg.audio).await?), None));
        }
        if mode == Mode::Spotify {
            return Ok::<_, anyhow::Error>((s.spotify.current().await?, None, None));
        };
        if mode == Mode::Off
            && (!cfg.behavior.vinyl_auto_wake_enabled || !cfg!(target_os = "linux"))
        {
            cancel.cancelled().await;
            return Ok((None, None, None));
        }
        if mode == Mode::Off {
            return Ok((None, Some(audio_service.level(&cfg.audio).await?), None));
        }
        if mode == Mode::Vinyl && cfg.debug.logs {
            s.db.log(
                "DEBUG",
                &format!("Recording vinyl audio sample ({seconds:.1}s)…"),
            );
        }
        let capture_started = Instant::now();
        let (samples, level) = audio_service
            .capture(&cfg.audio, seconds, cfg.debug.wav_path.clone())
            .await?;
        // Match the calibration and pickup RMS calculation, before resampling.
        if cfg.behavior.vinyl_audio_sleep_enabled
            && level < cfg.behavior.vinyl_audio_sleep_threshold_dbfs
        {
            return Ok((None, Some(level), Some(capture_started)));
        };
        if cfg.debug.logs {
            s.db.log(
                "DEBUG",
                "Audio sample recorded; starting Shazam recognition…",
            );
        }
        let mut track =
            crate::net::recognize(&s.client, samples, cfg.shazam.timeout_seconds).await?;
        if let Some(t) = &mut track {
            if let Err(e) = s.discogs.enrich(t, cfg, last) {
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
        Ok((track, Some(level), Some(capture_started)))
    }
}
