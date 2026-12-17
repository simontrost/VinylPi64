use super::*;
impl LoopState {
    pub(super) async fn missed(
        &mut self,
        ctx: &ObservationContext<'_>,
        snapshot: Snapshot,
        started: Instant,
        paused: Option<Track>,
    ) {
        let ObservationContext {
            services: s,
            mode,
            cfg,
            ..
        } = *ctx;
        self.miss.failures += 1;
        self.miss.first_failed_capture.get_or_insert(started);
        self.miss.fallback_since.get_or_insert(started);
        self.session.confirmation.failure();
        self.session.spotify_previous = None;
        let flip = if mode == Mode::Vinyl
            && cfg.discogs.enabled
            && cfg.fallback.side_flip_enabled
            && self.session.last_generation == Some(snapshot.generation)
        {
            self.session
                .confirmation
                .side_flip_target(self.session.last.as_ref())
        } else {
            None
        };

        if self.runout(ctx, snapshot, flip.as_deref()) || self.try_prediction(ctx, snapshot) {
            return;
        }
        let fallback_due = self
            .miss
            .fallback_since
            .is_some_and(|started| started.elapsed().as_secs_f64() >= cfg.fallback.after_seconds);
        let flip = flip.filter(|_| !cfg.behavior.runout_enabled);
        let active_flip = fallback_due && flip.is_some();
        let already_flip = ctx.engine.status.borrow()["side_flip_prompt_active"] == true;
        let newly_fallback = fallback_due && !self.display_fallback;
        if let Some(side) = flip.as_ref().filter(|_| active_flip && !already_flip) {
            s.display.show(Content::SideFlip(side.clone()));
            self.display_fallback = true;
            s.db.log(
                "INFO",
                &format!("Recognition timeout; turn record to side {side}"),
            );
        } else if already_flip && !active_flip {
            ctx.engine.clear_side_flip(s);
            self.display_fallback = true;
        } else if newly_fallback && cfg.fallback.enabled {
            s.display.show(Content::Fallback(false));
            self.display_fallback = true;
            s.db.log(
                "INFO",
                &format!(
                    "No recognition for {:.0}s; showing fallback",
                    cfg.fallback.after_seconds
                ),
            );
        }
        // Vinyl standby is driven exclusively by confirmed power-off
        // audio levels, never by unsuccessful recognition attempts.
        let sleep = mode == Mode::Spotify
            && cfg.spotify.auto_sleep_enabled
            && self.miss.failures >= cfg.spotify.auto_sleep_iterations as usize;
        if sleep {
            s.db.log(
                "INFO",
                &format!(
                    "{} auto sleep: playback inactivity threshold reached",
                    mode.as_str()
                ),
            );
            let _ = ctx.engine.change(Mode::Off, s).await;
            self.wake = Wake::default();

            self.reset_session(None);
            return;
        }
        let mut v = ctx.engine.status.borrow().clone();
        if mode == Mode::Spotify {
            if let Some(t) = paused {
                v = PlaybackStatus::paused(&t, cfg.spotify.poll_seconds, &v).into_json();
            } else {
                v["progress_ms"] = Value::Null;
                v["playback_observed_at"] = Value::Null;
            }
        }
        v["is_playing"] =
            json!(mode == Mode::Vinyl && keep_vinyl_clock(&v, self.display_fallback, fallback_due));
        v["side_flip_prompt_active"] = json!(active_flip);
        if active_flip {
            let side = flip.as_deref().unwrap_or_default();
            side_flip_fields(&mut v, self.session.last.as_ref(), side);
        }
        v["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
        if newly_fallback
            && mode == Mode::Vinyl
            && v["recognition_source"] != "unconfirmed"
            && let Err(e) = s.db.save_status(mode, &v)
        {
            s.db.log("WARNING", &format!("Saving fallback status failed: {e}"));
        }
        ctx.engine.status.send_replace(v);
    }
    fn runout(
        &mut self,
        ctx: &ObservationContext<'_>,
        snapshot: Snapshot,
        flip: Option<&str>,
    ) -> bool {
        let ObservationContext {
            services: s, cfg, ..
        } = *ctx;
        // A quiet groove alone is not evidence that the side ended.
        // Require two independent unsuccessful captures after the last
        // accepted match, and a known adjacent Discogs side.
        let failed_seconds = self
            .miss
            .first_failed_capture
            .map_or(0., |started| started.elapsed().as_secs_f64());
        if runout_ready(
            cfg,
            snapshot.state,
            self.miss.failures,
            failed_seconds,
            flip,
        ) && let Some(side) = flip
        {
            if !self.miss.runout_shown {
                self.miss.runout_shown = true;
                self.display_fallback = true;
                self.prediction.anchor = None;
                self.prediction.predicted = None;
                self.prediction.recent_predictions.clear();
                s.display.show(Content::SideFlip(side.to_owned()));
                s.db.log(
                    "INFO",
                    &format!("Run-out groove confirmed; turn record to side {side}"),
                );
                let mut v = ctx.engine.status.borrow().clone();
                v["is_playing"] = json!(false);
                v["runout_detected"] = json!(true);
                v["recognition_source"] = json!("unconfirmed");
                v["side_flip_prompt_active"] = json!(true);
                side_flip_fields(&mut v, self.session.last.as_ref(), side);
                v["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
                ctx.engine.status.send_replace(v);
            }
            return true;
        }
        if self.miss.runout_shown {
            self.miss.runout_shown = false;
            self.session.last_generation = None;
            ctx.engine.clear_side_flip(s);
        }

        false
    }
}
