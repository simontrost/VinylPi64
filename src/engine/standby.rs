use crate::{config::Config, model::Mode};

#[derive(Default)]
pub(super) struct Wake {
    pub(super) armed: bool,
    pub(super) above: f64,
    pub(super) below: f64,
}
impl Wake {
    pub(super) fn observe(&mut self, level: f64, seconds: f64, cfg: &Config) -> bool {
        if !cfg.behavior.vinyl_auto_wake_enabled {
            return false;
        };
        let threshold = cfg.behavior.vinyl_auto_wake_threshold_dbfs;
        if !self.armed {
            if level <= threshold - 3. {
                self.below += seconds;
                if self.below >= 1. {
                    self.armed = true;
                    self.below = 0.;
                }
            } else {
                self.below = 0.;
            }
            self.above = 0.;
        } else if level >= threshold {
            self.above += seconds
        } else {
            self.above = 0.
        };
        if self.above >= cfg.behavior.vinyl_auto_wake_confirm_seconds {
            self.above = 0.;
            true
        } else {
            false
        }
    }
}

pub(super) fn sample_seconds(cfg: &Config, mode: Mode, failures: usize) -> f64 {
    if mode == Mode::Off {
        0.5
    } else if cfg.audio.adaptive_sample.enabled && failures > 0 {
        cfg.audio
            .adaptive_sample
            .failure_durations_seconds
            .get(failures - 1)
            .or_else(|| cfg.audio.adaptive_sample.failure_durations_seconds.last())
            .copied()
            .unwrap_or(cfg.audio.sample_seconds)
    } else {
        cfg.audio.sample_seconds
    }
}
