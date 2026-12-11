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
        if cfg.debug.logs {
            let method = match cfg.audio.recognition_mode {
                RecognitionMode::Sampling => "Sampling",
                RecognitionMode::Progressive => "Progressive recognition",
            };
            let result = track.as_ref().map_or_else(
                || "No match".to_owned(),
                |t| format!("{} – {}", t.title, t.artist),
            );
            s.db.log(
                "DEBUG",
                &format!("{method}: {result} after {captured_seconds:.1}s"),
            );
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
    crate::net::recognize(&s.client, samples, cfg.shazam.timeout_seconds).await
}
