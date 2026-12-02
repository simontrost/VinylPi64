//! Physical audio-state estimation, independent of Shazam requests.
use crate::config::Behavior;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AudioState {
    #[default]
    Unknown,
    // Produced by the Linux audio monitor or synthetic test samples.
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    Idle,
    Music,
    #[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
    Quiet,
    Runout,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    pub state: AudioState,
    /// Confirmed power-off level, independent of groove classification.
    pub power_off: bool,
    pub(crate) power_settings: (u64, u64),
    // Changes on loss of contact or discontinuity: invalidate prediction anchors.
    pub generation: u64,
    // A sustained quiet groove followed by music is possible track-boundary evidence.
    pub transition: u64,
    pub transition_at: Option<std::time::Instant>,
}

impl Snapshot {
    pub fn power_off_for(&self, cfg: &Behavior) -> bool {
        self.power_off
            && self.power_settings
                == (
                    cfg.vinyl_audio_sleep_threshold_dbfs.to_bits(),
                    cfg.vinyl_audio_sleep_confirm_seconds.to_bits(),
                )
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Default)]
pub(crate) struct Analysis {
    levels: std::collections::VecDeque<f64>,
    quiet_seconds: f64,
    power_below_seconds: f64,
    raw_music: bool,
    heard_music: bool,
    raw_quiet: f64,
    raw_return: f64,
    pub snapshot: Snapshot,
}

#[cfg(any(target_os = "linux", test))]
impl Analysis {
    pub fn reset(&mut self) {
        let generation = self.snapshot.generation.wrapping_add(1);
        *self = Self::default();
        self.snapshot.generation = generation;
    }

    pub fn observe(&mut self, level: f64, seconds: f64, cfg: &Behavior) -> Snapshot {
        if level < cfg.vinyl_audio_sleep_threshold_dbfs {
            self.power_below_seconds += seconds;
        } else {
            self.power_below_seconds = 0.;
        }
        self.snapshot.power_off = self.power_below_seconds >= cfg.vinyl_audio_sleep_confirm_seconds;
        self.snapshot.power_settings = (
            cfg.vinyl_audio_sleep_threshold_dbfs.to_bits(),
            cfg.vinyl_audio_sleep_confirm_seconds.to_bits(),
        );
        if level >= cfg.runout_max_dbfs {
            self.raw_return += seconds;
            if self.raw_return >= 1. {
                if self.raw_music && self.raw_quiet >= 1. {
                    self.snapshot.transition = self.snapshot.transition.wrapping_add(1);
                    self.snapshot.transition_at = std::time::Instant::now()
                        .checked_sub(std::time::Duration::from_secs_f64(self.raw_return));
                }
                self.raw_music = true;
                self.heard_music = true;
                self.quiet_seconds = 0.;
                self.raw_quiet = 0.;
            }
        } else if level >= cfg.runout_min_dbfs {
            self.raw_return = 0.;
            self.raw_quiet += seconds;
        } else {
            self.raw_return = 0.;
            self.raw_quiet = 0.;
            self.raw_music = false;
        }
        self.levels.push_back(level);
        if self.levels.len() > 10 {
            self.levels.pop_front();
        }
        // Do not infer a groove from a single click at the start of capture.
        if self.levels.len() < 10 {
            return self.snapshot;
        }
        let mut sorted = self.levels.iter().copied().collect::<Vec<_>>();
        sorted.sort_by(f64::total_cmp);
        let median = (sorted[4] + sorted[5]) / 2.;
        let state = if median < cfg.runout_min_dbfs {
            if self.snapshot.state != AudioState::Idle {
                self.snapshot.generation = self.snapshot.generation.wrapping_add(1);
            }
            self.raw_music = false;
            self.heard_music = false;
            self.raw_quiet = 0.;
            self.quiet_seconds = 0.;
            AudioState::Idle
        } else if median >= cfg.runout_max_dbfs {
            self.quiet_seconds = 0.;
            AudioState::Music
        } else {
            // The median can remain quiet even after music has returned.
            // Count only actual groove-level samples, not loud samples (or
            // below-groove silence). A sustained return resets the timer above;
            // isolated clicks merely pause it.
            if level >= cfg.runout_min_dbfs && level < cfg.runout_max_dbfs {
                self.quiet_seconds += seconds;
            }
            if cfg.runout_enabled
                && self.heard_music
                && self.quiet_seconds >= cfg.runout_confirm_seconds
            {
                self.raw_music = false;
                self.raw_quiet = 0.;
                AudioState::Runout
            } else {
                AudioState::Quiet
            }
        };
        self.snapshot.state = state;
        self.snapshot
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_power_off() {
        let mut cfg = crate::config::Config::default().behavior;
        cfg.vinyl_audio_sleep_threshold_dbfs = -80.;
        cfg.vinyl_audio_sleep_confirm_seconds = 3.;
        cfg.runout_enabled = true;
        let mut a = Analysis::default();
        for level in [-65., -47., -20.] {
            for _ in 0..60 {
                assert!(!a.observe(level, 0.5, &cfg).power_off);
            }
        }
        for _ in 0..5 {
            assert!(!a.observe(-90., 0.5, &cfg).power_off);
        }
        assert!(a.observe(-90., 0.5, &cfg).power_off_for(&cfg));
        let mut updated = cfg.clone();
        updated.vinyl_audio_sleep_threshold_dbfs = -95.;
        assert!(!a.snapshot.power_off_for(&updated));
        assert!(!a.observe(-65., 0.5, &cfg).power_off);
        a.reset();
        assert!(!a.snapshot.power_off);
    }
    #[test]
    fn lead_in_and_interrupted_quiet_are_not_runout() {
        let mut cfg = crate::config::Config::default().behavior;
        cfg.runout_enabled = true;
        cfg.runout_confirm_seconds = 5.;
        let mut a = Analysis::default();
        for _ in 0..60 {
            assert_ne!(a.observe(-47., 0.5, &cfg).state, AudioState::Runout);
        }
        assert_eq!(a.snapshot.state, AudioState::Quiet);
        for _ in 0..10 {
            a.observe(-20., 0.5, &cfg);
        }
        for _ in 0..4 {
            for _ in 0..8 {
                assert_ne!(a.observe(-47., 0.5, &cfg).state, AudioState::Runout);
            }
            for _ in 0..2 {
                assert_ne!(a.observe(-20., 0.5, &cfg).state, AudioState::Runout);
            }
        }
        for _ in 0..20 {
            a.observe(-47., 0.5, &cfg);
        }
        assert_eq!(a.snapshot.state, AudioState::Runout);
    }

    #[test]
    fn loud_samples_do_not_advance_runout_timer() {
        let mut cfg = crate::config::Config::default().behavior;
        cfg.runout_enabled = true;
        cfg.runout_confirm_seconds = 5.;
        let mut a = Analysis::default();
        for _ in 0..10 {
            a.observe(-20., 0.5, &cfg);
        }
        // Establish a quiet median, then approach the threshold precisely.
        for _ in 0..14 {
            assert_ne!(a.observe(-47., 0.5, &cfg).state, AudioState::Runout);
        }
        assert_eq!(a.quiet_seconds, 4.5);
        assert_ne!(a.observe(-20., 0.5, &cfg).state, AudioState::Runout);
        assert_eq!(a.quiet_seconds, 4.5);
        assert_ne!(a.observe(-20., 0.5, &cfg).state, AudioState::Runout);
        assert_eq!(a.quiet_seconds, 0.);
        for _ in 0..9 {
            assert_ne!(a.observe(-47., 0.5, &cfg).state, AudioState::Runout);
        }
        assert_eq!(a.observe(-47., 0.5, &cfg).state, AudioState::Runout);
    }

    #[test]
    fn classifies_audio_states() {
        let mut cfg = crate::config::Config::default().behavior;
        cfg.runout_enabled = true;
        cfg.runout_confirm_seconds = 5.;
        let mut a = Analysis::default();
        for _ in 0..10 {
            a.observe(-65., 0.5, &cfg);
        }
        assert_eq!(a.snapshot.state, AudioState::Idle);
        for _ in 0..10 {
            a.observe(-20., 0.5, &cfg);
        }
        assert_eq!(a.snapshot.state, AudioState::Music);
        for i in 0..20 {
            a.observe(if i % 5 == 0 { -25. } else { -47. }, 0.5, &cfg);
        }
        assert_eq!(a.snapshot.state, AudioState::Runout);
        for _ in 0..10 {
            a.observe(-65., 0.5, &cfg);
        }
        assert_eq!(a.snapshot.state, AudioState::Idle);
        cfg.runout_enabled = false;
        for _ in 0..30 {
            a.observe(-47., 0.5, &cfg);
        }
        assert_eq!(a.snapshot.state, AudioState::Quiet);
    }
}
