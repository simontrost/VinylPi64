use super::*;
struct Predecessor {
    track: Track,
    start: Instant,
    evidence: &'static str,
}
impl LoopState {
    pub(super) fn try_prediction(
        &mut self,
        ctx: &ObservationContext<'_>,
        snapshot: Snapshot,
    ) -> bool {
        let ObservationContext {
            services: s,
            mode,
            cfg,
            ..
        } = *ctx;

        if mode != Mode::Vinyl
            || !cfg.behavior.predictive_recognition_enabled
            || !cfg.discogs.enabled
        {
            return false;
        }
        let now = Instant::now();
        if self
            .prediction
            .predicted
            .as_ref()
            .is_some_and(|p| p.visible && p.valid(snapshot, now))
        {
            // A guessed title never disables real recognition. Keep it until
            // its conservative expiry or a real Shazam match.
            return true;
        }

        if let Some(previous) = self.predecessor(cfg, snapshot, now)
            && self.advance(ctx, snapshot, now, previous)
        {
            return true;
        }
        // If a valid chain is awaiting music or additional failed
        // samples, keep the current content rather than flashing fallback.
        if cfg.behavior.prediction_multiple
            && self
                .prediction
                .predicted
                .as_ref()
                .is_some_and(|p| p.visible && p.awaiting_advance(snapshot, now))
        {
            return true;
        }
        if let Some(p) = self
            .prediction
            .predicted
            .as_mut()
            .filter(|p| p.visible && !p.valid(snapshot, now))
        {
            p.visible = false;
            let mut v = ctx.engine.status.borrow().clone();
            v["is_playing"] = json!(false);
            v["recognition_source"] = json!("unconfirmed");
            ctx.engine.status.send_replace(v);
            s.db.log(
                "INFO",
                &format!(
                    "Prediction ended: {} – {} ({})",
                    p.track.artist,
                    p.track.title,
                    p.end_reason(snapshot, now)
                ),
            );
            s.display.show(Content::Fallback(false));
            self.display_fallback = true;
        }

        false
    }
    fn predecessor(
        &mut self,
        cfg: &Config,
        snapshot: Snapshot,
        now: Instant,
    ) -> Option<Predecessor> {
        if self.miss.failures < cfg.behavior.prediction_min_failures as usize {
            None
        } else if cfg.behavior.prediction_multiple
            && let Some(p) = self
                .prediction
                .predicted
                .as_mut()
                .filter(|p| p.can_advance(snapshot, now))
        {
            let (start, evidence) = p.next_start(snapshot, now);
            p.chain_allowed = false;
            Some(Predecessor {
                track: p.track.clone(),
                start,
                evidence,
            })
        } else if let Some(a) = self
            .prediction
            .anchor
            .as_mut()
            .filter(|a| a.eligible(snapshot, now))
        {
            a.used = true;
            let (start, evidence) =
                estimated_start(self.miss.first_failed_capture.unwrap_or(now), snapshot, now);
            Some(Predecessor {
                track: a.track.clone(),
                start,
                evidence,
            })
        } else {
            None
        }
    }
    fn advance(
        &mut self,
        ctx: &ObservationContext<'_>,
        snapshot: Snapshot,
        now: Instant,
        previous: Predecessor,
    ) -> bool {
        let ObservationContext {
            services: s,
            mode,
            cfg,
            ..
        } = *ctx;

        let Predecessor {
            track,
            start,
            evidence,
        } = previous;
        let mut t = match s.discogs.predicted_next(&track) {
            Ok(Some(t)) => t,
            Ok(None) => {
                s.db.log(
                    "DEBUG",
                    "Prediction chain stopped: no next track on the same side",
                );
                return false;
            }
            Err(e) => {
                s.db.log("WARNING", &format!("Track prediction unavailable: {e}"));
                return false;
            }
        };
        fill_cached(&s.db, &mut t);
        self.duration_resolver
            .request(&t, &s.discogs, &s.metadata, &s.db);
        if t.duration_ms.is_some() && !t.extra.contains_key("duration_source") {
            t.extra
                .insert("duration_source".into(), json!("Discogs release"));
            t.extra.insert("duration_approximate".into(), json!(false));
        }
        let elapsed = now.saturating_duration_since(start).as_secs_f64();
        let duration = t.duration_ms.map(|d| d as f64 / 1000.);
        let limit = duration.unwrap_or(cfg.behavior.prediction_unknown_max_seconds);
        // Never insert a history entry for a candidate whose
        // entire estimated duration already elapsed (e.g. skit).
        if elapsed >= limit {
            s.db.log("INFO", &format!("Prediction skipped: {} – {} (estimated start {:.1}s ago exceeds duration/limit {:.1}s)", t.artist, t.title, elapsed, limit));

            return false;
        }
        let event_id = match s
            .db
            .record_prediction(&t, cfg.behavior.prediction_count_stats)
        {
            Ok(id) => id,
            Err(e) => {
                s.db.log("ERROR", &format!("Prediction history write failed: {e}"));
                return false;
            }
        };
        let mut duration_counted = false;
        if cfg.behavior.prediction_count_stats
            && let Some(duration) = t.duration_ms
        {
            match s
                .db
                .seconds(mode, Some(&t.key(mode)), duration as f64 / 1000., false)
            {
                Ok(()) => duration_counted = true,
                Err(e) => s.db.log("ERROR", &e.to_string()),
            }
        }

        let v = PlaybackStatus::predicted(&t, elapsed).into_json();
        ctx.engine.status.send_replace(v);
        s.display.show(Content::Track(Box::new(t.clone())));
        self.display_fallback = false;
        s.db.log(
            "INFO",
            &format!("Predicted collection track: {} – {}", t.artist, t.title),
        );
        s.db.log("DEBUG", &format!("Prediction timeline: duration {}, estimated elapsed {:.1}s ({evidence}), remaining {:.1}s, {} failed samples", duration.map_or_else(|| format!("unknown; safety limit {:.0}s", limit), |d| format!("{d:.1}s ({})", t.extra["duration_source"].as_str().unwrap_or("metadata"))), elapsed, limit - elapsed, self.miss.failures));
        if let Some(p) = self.prediction.predicted.replace(Prediction::new(
            t,
            event_id,
            snapshot,
            start,
            cfg.behavior.prediction_unknown_max_seconds,
            cfg.behavior.prediction_count_stats,
            duration_counted,
        )) && p.confirmable(snapshot, now)
        {
            self.prediction.recent_predictions.push(p);
        }
        self.miss.failures = 0;
        self.miss.first_failed_capture = None;

        true
    }
}
