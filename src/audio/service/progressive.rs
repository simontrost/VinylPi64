//! Bounded, contiguous capture windows for progressive recognition.
use super::{AudioService, Event, InputKey, input_key, prepare_pcm};
use crate::config::Audio;
use anyhow::{Context, Result, ensure};
use std::time::Duration;
use tokio::sync::broadcast;

pub(crate) struct ProgressiveCapture {
    rx: broadcast::Receiver<Event>,
    key: InputKey,
    max_seconds: f64,
    pcm: Vec<i16>,
    format: Option<(u32, usize)>,
    previous: Option<u64>,
}

pub(crate) struct CapturedSample {
    pcm: Vec<i16>,
    rate: u32,
    channels: usize,
}

impl CapturedSample {
    pub(crate) fn seconds(&self) -> f64 {
        self.pcm.len() as f64 / self.rate as f64 / self.channels as f64
    }

    pub(crate) async fn prepare(self, wav_path: String) -> Result<(Vec<i16>, f64)> {
        prepare_pcm(self.pcm, self.rate, self.channels, wav_path).await
    }
}

impl AudioService {
    pub(crate) fn progressive_capture(&self, cfg: &Audio, max_seconds: f64) -> ProgressiveCapture {
        ProgressiveCapture {
            rx: self.events.subscribe(),
            key: input_key(cfg),
            max_seconds,
            pcm: Vec::new(),
            format: None,
            previous: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn inject_test_frame(&self, cfg: &Audio, frame: crate::audio::AudioFrame) {
        use std::sync::Arc;
        self.events
            .send(Event::Frame(Arc::new(input_key(cfg)), Arc::new(frame)))
            .unwrap();
    }
}

impl ProgressiveCapture {
    fn sample_count(&self, seconds: f64) -> Option<usize> {
        self.format.map(|(rate, channels)| {
            (seconds.min(self.max_seconds) * f64::from(rate)).round() as usize * channels
        })
    }

    pub(crate) fn is_full(&self) -> bool {
        self.sample_count(self.max_seconds)
            .is_some_and(|wanted| self.pcm.len() >= wanted)
    }

    /// Cancellation-safe: every received frame is committed before the next await.
    /// Keep the entire last frame (up to the cap), so retries never lose its tail.
    pub(crate) async fn collect_until(&mut self, seconds: f64) -> Result<()> {
        tokio::time::timeout(Duration::from_secs_f64(self.max_seconds + 8.), async {
            while self
                .sample_count(seconds)
                .is_none_or(|wanted| self.pcm.len() < wanted)
            {
                let frame = AudioService::frame(&mut self.rx, &self.key).await?;
                ensure!(
                    frame.rate > 0
                        && frame.channels > 0
                        && !frame.samples.is_empty()
                        && frame.samples.len().is_multiple_of(frame.channels),
                    "Invalid PCM frame"
                );
                let format = (frame.rate, frame.channels);
                ensure!(
                    self.format.is_none_or(|old| old == format)
                        && self.previous.is_none_or(|seq| frame.sequence == seq + 1),
                    "Audio sample contains a capture discontinuity"
                );
                self.format = Some(format);
                self.previous = Some(frame.sequence);
                let remaining = self.sample_count(self.max_seconds).unwrap() - self.pcm.len();
                self.pcm
                    .extend_from_slice(&frame.samples[..frame.samples.len().min(remaining)]);
            }
            Ok::<_, anyhow::Error>(())
        })
        .await
        .context("USB progressive capture timed out")?
    }

    pub(crate) fn sample(&self) -> Result<CapturedSample> {
        let (rate, channels) = self.format.context("No captured audio")?;
        Ok(CapturedSample {
            pcm: self.pcm.clone(),
            rate,
            channels,
        })
    }
}
