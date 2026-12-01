use crate::{
    audio::service::{CapturedSample, ProgressiveCapture},
    config::ProgressiveRecognition,
};
use anyhow::Result;

/// One logical observation. Requests are serial, while collection continues
/// during preprocessing and network I/O. Use the newest accumulated prefix
/// instead of replaying missed milestones after a slow request.
pub(super) async fn search<T, F, Fut>(
    mut capture: ProgressiveCapture,
    settings: &ProgressiveRecognition,
    mut attempt: F,
) -> Result<(Option<T>, f64, f64)>
where
    F: FnMut(CapturedSample) -> Fut,
    Fut: std::future::Future<Output = Result<(Option<T>, f64)>>,
{
    capture.collect_until(settings.min_seconds).await?;
    loop {
        let sample = capture.sample()?;
        let seconds = sample.seconds();
        let final_attempt = capture.is_full();
        let request = attempt(sample);
        tokio::pin!(request);
        let (found, level) = if final_attempt {
            request.await?
        } else {
            tokio::select! {
                biased;
                result = &mut request => result?,
                collected = capture.collect_until(settings.max_seconds) => {
                    collected?;
                    request.await?
                }
            }
        };
        if found.is_some() || final_attempt {
            return Ok((found, level, seconds));
        }
        capture
            .collect_until((seconds + settings.retry_interval_seconds).min(settings.max_seconds))
            .await?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        audio::{AudioFrame, service::AudioService},
        config::{Audio, Config},
    };
    use std::future::ready;

    fn inject(audio: &AudioService, cfg: &Audio, sequence: u64) {
        audio.inject_test_frame(
            cfg,
            AudioFrame {
                sequence,
                rate: 16000,
                channels: 1,
                samples: vec![sequence as i16; 8000],
                level: -30.,
            },
        );
    }

    fn settings() -> Audio {
        let mut cfg = Config::default().audio;
        cfg.progressive.min_seconds = 2.;
        cfg.progressive.max_seconds = 4.;
        cfg.progressive.retry_interval_seconds = 1.;
        cfg
    }

    #[tokio::test]
    async fn stops_on_match() {
        let audio = AudioService::new();
        let cfg = settings();
        let capture = audio.progressive_capture(&cfg, cfg.progressive.max_seconds);
        for seq in 0..4 {
            inject(&audio, &cfg, seq);
        }
        let mut calls = 0;
        let result = search(capture, &cfg.progressive, |sample| {
            calls += 1;
            assert_eq!(sample.seconds(), 2.);
            ready(Ok((Some("match"), -30.)))
        })
        .await
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(result, (Some("match"), -30., 2.));
    }

    #[tokio::test]
    async fn extends_contiguous_sample() {
        let audio = AudioService::new();
        let cfg = settings();
        let capture = audio.progressive_capture(&cfg, cfg.progressive.max_seconds);
        for seq in 0..8 {
            inject(&audio, &cfg, seq);
        }
        let mut lengths = Vec::new();
        let result = search(capture, &cfg.progressive, |sample| {
            lengths.push(sample.seconds());
            async move {
                let (pcm, level) = sample.prepare(String::new()).await?;
                // Each new attempt must retain every frame from the previous one.
                for (i, chunk) in pcm.as_chunks::<8000>().0.iter().enumerate() {
                    assert!(chunk.iter().all(|&x| x == i as i16));
                }
                Ok((None::<()>, level))
            }
        })
        .await
        .unwrap();
        assert_eq!(result.0, None);
        assert_eq!(result.2, 4.);
        assert_eq!(lengths.first(), Some(&2.));
        assert_eq!(lengths.last(), Some(&4.));
        assert!(lengths.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[tokio::test]
    async fn retries_until_match() {
        let audio = AudioService::new();
        let cfg = settings();
        let capture = audio.progressive_capture(&cfg, cfg.progressive.max_seconds);
        for seq in 0..8 {
            inject(&audio, &cfg, seq);
        }
        let mut lengths = Vec::new();
        let result = search(capture, &cfg.progressive, |sample| {
            lengths.push(sample.seconds());
            ready(Ok(((lengths.len() == 2).then_some("match"), -30.)))
        })
        .await
        .unwrap();
        assert_eq!(lengths, vec![2., 3.]);
        assert_eq!(result, (Some("match"), -30., 3.));
    }

    #[tokio::test]
    async fn collects_during_request() {
        let audio = AudioService::new();
        let cfg = settings();
        let capture = audio.progressive_capture(&cfg, cfg.progressive.max_seconds);
        for seq in 0..8 {
            inject(&audio, &cfg, seq);
        }
        let mut lengths = Vec::new();
        let result = search(capture, &cfg.progressive, |sample| {
            lengths.push(sample.seconds());
            async move {
                // The first request yields while further PCM is ready. The next
                // request should use the entire accumulated window, not 3s again.
                tokio::task::yield_now().await;
                Ok((None::<()>, -30.))
            }
        })
        .await
        .unwrap();
        assert_eq!(lengths, vec![2., 4.]);
        assert_eq!(result.2, 4.);
    }

    #[tokio::test]
    async fn rejects_discontinuity() {
        let audio = AudioService::new();
        let cfg = settings();
        let capture = audio.progressive_capture(&cfg, cfg.progressive.max_seconds);
        for seq in [0, 1, 3, 4] {
            inject(&audio, &cfg, seq);
        }
        let result = search(capture, &cfg.progressive, |_| ready(Ok((Some(()), -30.)))).await;
        assert!(result.is_err());
    }
}
