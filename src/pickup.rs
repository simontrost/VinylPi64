use crate::config::AudioPickupUsage;

/// Count observed audio time, not time between recognition requests. Quiet
/// windows are held provisionally: include short gaps only if contact resumes;
/// discard a confirmed lift's grace period instead of counting idle time.
#[derive(Default)]
pub struct Pickup {
    active: bool,
    candidate: f64,
    below: f64,
}

impl Pickup {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn observe(&mut self, level: f64, seconds: f64, c: &AudioPickupUsage) -> f64 {
        if !c.enabled || !level.is_finite() || !seconds.is_finite() || seconds <= 0. {
            self.reset();
            return 0.;
        }
        if !self.active {
            if level < c.start_threshold_dbfs {
                self.candidate = 0.;
                return 0.;
            }
            self.candidate += seconds;
            if self.candidate >= c.start_confirm_seconds {
                self.active = true;
                return std::mem::take(&mut self.candidate);
            }
            return 0.;
        }
        if level <= c.stop_threshold_dbfs {
            self.below += seconds;
            if self.below >= c.stop_confirm_seconds {
                self.reset();
            }
            return 0.;
        }
        seconds + std::mem::take(&mut self.below)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> AudioPickupUsage {
        let mut c = crate::config::Config::default().audio.pickup_usage;
        c.enabled = true;
        c.start_threshold_dbfs = -57.;
        c.stop_threshold_dbfs = -61.;
        c.start_confirm_seconds = 3.;
        c.stop_confirm_seconds = 5.;
        c
    }

    #[test]
    fn music_and_runout_count_but_lift_and_power_on_do_not() {
        let c = config();
        let mut p = Pickup::default();
        for level in [-90., -65.] {
            for _ in 0..20 { assert_eq!(p.observe(level, 0.5, &c), 0.); }
        }
        // A short switch-on transient is insufficient to confirm contact.
        assert_eq!(p.observe(-6., 0.5, &c), 0.);
        assert_eq!(p.observe(-65., 0.5, &c), 0.);
        for _ in 0..5 { assert_eq!(p.observe(-18., 0.5, &c), 0.); }
        assert_eq!(p.observe(-18., 0.5, &c), 3.);
        for level in [-45., -49., -59., -25.] {
            assert_eq!(p.observe(level, 0.5, &c), 0.5);
        }
        for _ in 0..20 { assert_eq!(p.observe(-65., 0.5, &c), 0.); }
        assert!(!p.active);
        // Starting directly in the run-out groove is also possible.
        for _ in 0..5 { assert_eq!(p.observe(-49., 0.5, &c), 0.); }
        assert_eq!(p.observe(-49., 0.5, &c), 3.);
    }

    #[test]
    fn short_quiet_passage_is_backfilled_only_when_audio_returns() {
        let c = config();
        let mut p = Pickup::default();
        assert_eq!(p.observe(-30., 3., &c), 3.);
        assert_eq!(p.observe(-70., 2., &c), 0.);
        assert_eq!(p.observe(-55., 0.5, &c), 2.5);
        assert_eq!(p.observe(-70., 5., &c), 0.);
        assert_eq!(p.observe(-59., 0.5, &c), 0.);
    }

    #[test]
    fn capture_gap_or_disabled_tracking_does_not_count_unobserved_time() {
        let mut c = config();
        let mut p = Pickup::default();
        assert_eq!(p.observe(-30., 2.5, &c), 0.);
        p.reset();
        assert_eq!(p.observe(-30., 0.5, &c), 0.);
        assert_eq!(p.observe(-30., 2.5, &c), 3.);
        c.enabled = false;
        assert_eq!(p.observe(-30., 0.5, &c), 0.);
        c.enabled = true;
        assert_eq!(p.observe(-30., 0.5, &c), 0.);
    }
}
