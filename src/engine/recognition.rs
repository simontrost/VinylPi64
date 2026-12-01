mod progressive;

use super::{Observation, Services};
use crate::{
    audio::analysis::AudioState,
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
        let capture_started = Instant::now();
        let (mut track, level, captured_seconds) = match cfg.audio.recognition_mode {
            RecognitionMode::Sampling => {
                if cfg.debug.logs {
                    s.db.log(
                        "DEBUG",
                        &format!("Recording vinyl audio sample ({seconds:.1}s)…"),
                    );
                }
                let (samples, level) = audio_service
                    .capture(&cfg.audio, seconds, cfg.debug.wav_path.clone())
                    .await?;
                let track = recognize(s, cfg, samples, level).await?;
                (track, level, seconds)
            }
            RecognitionMode::Progressive => {
                let settings = &cfg.audio.progressive;
                let capture = audio_service.progressive_capture(&cfg.audio, settings.max_seconds);
                if cfg.debug.logs {
                    s.db.log(
                        "DEBUG",
                        &format!(
                            "Progressive recognition ({:.1}–{:.1}s)…",
                            settings.min_seconds, settings.max_seconds
                        ),
                    );
                }
                progressive::search(capture, settings, |sample| async move {
                    let seconds = sample.seconds();
                    let (samples, level) = sample.prepare(cfg.debug.wav_path.clone()).await?;
                    if cfg.debug.logs {
                        s.db.log(
                            "DEBUG",
                            &format!("Progressive recognition attempt ({seconds:.1}s of audio)"),
                        );
                    }
                    Ok((recognize(s, cfg, samples, level).await?, level))
                })
                .await?
            }
        };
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
        Ok((
            track,
            Some(level),
            Some(CaptureTiming {
                started: capture_started,
                seconds: captured_seconds,
            }),
        ))
    }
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
    if cfg.debug.logs {
        s.db.log(
            "DEBUG",
            "Audio sample recorded; starting Shazam recognition…",
        );
    }
    crate::net::recognize(&s.client, samples, cfg.shazam.timeout_seconds).await
}
