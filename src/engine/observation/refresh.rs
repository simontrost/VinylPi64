use super::*;
impl LoopState {
    pub(in crate::engine) fn refresh_predictions(
        &mut self,
        engine: &Engine,
        s: &Services,
        cfg: &Config,
        mode: Mode,
        snapshot: Snapshot,
    ) {
        if self
            .prediction
            .anchor
            .as_ref()
            .is_some_and(|a| !a.same_track(&a.track, snapshot))
        {
            self.prediction.anchor = None;
        }
        let prediction_now = Instant::now();
        // Apply background results to the active prediction without restarting
        // its timeline or animation. A newly discovered length is measured
        // from the original estimated start, not from the lookup completion.
        if mode == Mode::Vinyl
            && cfg.behavior.predictive_recognition_enabled
            && cfg.discogs.enabled
            && let Some(p) = self
                .prediction
                .predicted
                .as_mut()
                .filter(|p| p.visible && p.same_session(snapshot))
        {
            if p.track.duration_ms.is_none() {
                self.duration_resolver
                    .request(&p.track, &s.discogs, &s.metadata, &s.db);
                if fill_cached(&s.db, &mut p.track) {
                    p.refresh_duration(cfg.behavior.prediction_unknown_max_seconds);
                    if p.counted_in_stats
                        && !p.duration_counted
                        && let Some(duration) = p.track.duration_ms
                    {
                        match s.db.seconds(
                            mode,
                            Some(&p.track.key(mode)),
                            duration as f64 / 1000.,
                            false,
                        ) {
                            Ok(()) => p.duration_counted = true,
                            Err(e) => s.db.log(
                                "ERROR",
                                &format!("Prediction duration statistics write failed: {e}"),
                            ),
                        }
                    }
                    let mut v = engine.status.borrow().clone();
                    v["duration_ms"] = json!(p.track.duration_ms);
                    v["duration_source"] = p.track.extra["duration_source"].clone();
                    v["duration_approximate"] = p.track.extra["duration_approximate"].clone();
                    v["prediction_elapsed_ms"] =
                        json!(p.elapsed(prediction_now).as_millis() as u64);
                    engine.status.send_replace(v);
                    s.db.log("INFO", &format!("Prediction duration resolved: {} – {} ({:.1}s, {}); elapsed {:.1}s, remaining {:.1}s", p.track.artist, p.track.title, p.track.duration_ms.unwrap_or_default() as f64 / 1000., p.track.extra["duration_source"].as_str().unwrap_or("unknown source"), p.elapsed(prediction_now).as_secs_f64(), p.remaining(prediction_now).as_secs_f64()));
                }
            }
            // Also apply a changed safety setting while a length is unknown.
            if p.track.duration_ms.is_none() {
                p.refresh_duration(cfg.behavior.prediction_unknown_max_seconds);
            }
        }
        if let Some(a) = self
            .prediction
            .anchor
            .as_mut()
            .filter(|a| a.track.duration_ms.is_none())
        {
            fill_cached(&s.db, &mut a.track);
        }
        if let Some(p) = self.prediction.predicted.as_mut()
            && p.visible
            && (!cfg.behavior.predictive_recognition_enabled
                || !cfg.discogs.enabled
                || !(p.valid(snapshot, prediction_now)
                    || (cfg.behavior.prediction_multiple
                        && p.awaiting_advance(snapshot, prediction_now))))
        {
            let reason = if !cfg.behavior.predictive_recognition_enabled || !cfg.discogs.enabled {
                "prediction disabled"
            } else {
                p.end_reason(snapshot, prediction_now)
            };
            s.db.log(
                "INFO",
                &format!(
                    "Prediction ended: {} – {} ({reason}; elapsed {:.1}s)",
                    p.track.artist,
                    p.track.title,
                    p.elapsed(prediction_now).as_secs_f64()
                ),
            );
            p.visible = false;
            let mut v = engine.status.borrow().clone();
            v["is_playing"] = json!(false);
            v["recognition_source"] = json!("unconfirmed");
            engine.status.send_replace(v);
            if !self.miss.runout_shown {
                s.display.show(Content::Fallback(false));
            }
            self.display_fallback = true;
        }
        if self
            .prediction
            .predicted
            .as_ref()
            .is_some_and(|p| !p.same_session(snapshot))
        {
            self.prediction.predicted = None;
        }
        self.prediction
            .recent_predictions
            .retain(|p| p.confirmable(snapshot, Instant::now()));
        if (!cfg.behavior.predictive_recognition_enabled
            || !cfg.behavior.prediction_multiple
            || !cfg.discogs.enabled)
            && let Some(p) = self.prediction.predicted.as_mut()
        {
            p.chain_allowed = false;
        }
    }
}
