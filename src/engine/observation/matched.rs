use super::*;
impl LoopState {
    pub(super) fn matched(
        &mut self,
        ctx: &ObservationContext<'_>,
        snapshot: Snapshot,
        mut t: Track,
        captured_seconds: f64,
    ) {
        let ObservationContext {
            services: s,
            mode,
            cfg,
            ..
        } = *ctx;
        // publish_match replaces the complete status and displays the cover.
        // Do not queue a normal fallback frame between the prompt and the track.
        self.miss.runout_shown = false;
        let threshold = if mode == Mode::Spotify {
            1
        } else {
            cfg.behavior.stats_min_consecutive as usize
        };
        self.session.last_generation = Some(snapshot.generation);
        if mode == Mode::Vinyl && cfg.behavior.predictive_recognition_enabled && cfg.discogs.enabled
        {
            fill_cached(&s.db, &mut t);
            self.duration_resolver
                .request(&t, &s.discogs, &s.metadata, &s.db);
        }
        self.miss.failures = 0;
        self.miss.first_failed_capture = None;
        self.miss.fallback_since = None;
        if mode == Mode::Vinyl
            && t.duration_ms.is_none()
            && let Some(p) = self
                .prediction
                .predicted
                .iter()
                .chain(self.prediction.recent_predictions.iter())
                .find(|p| p.matches(&t, snapshot, Instant::now()))
        {
            t.duration_ms = p.track.duration_ms;
        }
        let id = t.identity();
        let was_predicted = self
            .prediction
            .predicted
            .as_ref()
            .is_some_and(|p| p.visible);
        if let Some(p) = self.prediction.predicted.as_mut() {
            p.visible = false;
            p.chain_allowed = false;
        }
        let changed = was_predicted
            || self.session.last.as_ref().is_none_or(|old| {
                old.identity() != id
                    || (t.extra.get("discogs_match_source").and_then(Value::as_str)
                        == Some("selected_release")
                        && old.extra.get("discogs_release_id") != t.extra.get("discogs_release_id"))
            });

        self.resume_playback(ctx, &t, &id, threshold);
        if mode == Mode::Spotify {
            self.spotify_progress(s, &t, &id);
        }
        self.confirm(ctx, &t, snapshot, threshold);
        if mode == Mode::Vinyl
            && self.session.confirmation.counted == id
            && t.duration_ms.is_none()
            && let Err(e) =
                s.db.seconds(mode, Some(&t.key(mode)), captured_seconds, false)
        {
            s.db.log("ERROR", &e.to_string());
        }

        self.update_anchor(ctx, &t, snapshot, self.session.confirmation.counted == id);
        self.publish_match(ctx, t, changed);
    }
    fn resume_playback(
        &mut self,
        ctx: &ObservationContext<'_>,
        t: &Track,
        id: &str,
        threshold: usize,
    ) {
        let ObservationContext {
            services: s, mode, ..
        } = *ctx;
        // Do not discard the restart guard because
        // of one stray Shazam match. A *different* song
        // must reach the usual confirmation threshold.
        let confirmed_different = if self.session.confirmation.candidate == id {
            self.session.confirmation.consecutive + 1 >= threshold
        } else {
            threshold <= 1
        };
        let apply_resume = self
            .session
            .resume
            .as_ref()
            .is_some_and(|guard| guard.matches_song(t, mode) || confirmed_different);
        if apply_resume
            && let Some(guard) = self.session.resume.take()
            && guard.resume(
                t,
                mode,
                chrono::Utc::now().timestamp_millis(),
                &mut self.session.confirmation,
            )
        {
            s.db.log("INFO", &format!("Continuing already counted playback after restart: {} – {} [{}]; duplicate statistics suppressed", t.artist, t.title, mode.as_str()));
        }
    }
    fn spotify_progress(&mut self, s: &Services, t: &Track, id: &str) {
        let mode = Mode::Spotify;
        let progress = t.progress_ms.unwrap_or(0);
        let now = Instant::now();
        if let Some(SpotifySample {
            identity: previous,
            progress_ms: p,
            observed: at,
        }) = &self.session.spotify_previous
        {
            let delta = progress - *p;
            let elapsed = now.duration_since(*at).as_secs_f64();
            if previous == id
                && delta >= 0
                && (delta as f64 / 1000. - elapsed).abs() <= 3.
                && delta <= 15000
                && let Err(e) = s.db.account_seconds(
                    mode,
                    Some(&t.key(mode)),
                    delta as f64 / 1000.,
                    false,
                    t.extra.get("spotify_account_id").and_then(Value::as_str),
                )
            {
                s.db.log("ERROR", &e.to_string());
            }
            if previous == id && progress + 30000 < *p && progress < 10000 {
                self.session.confirmation.counted.clear();
            }
        }

        self.session.spotify_previous = Some(SpotifySample {
            identity: id.to_owned(),
            progress_ms: progress,
            observed: now,
        });
    }
    fn confirm(
        &mut self,
        ctx: &ObservationContext<'_>,
        t: &Track,
        snapshot: Snapshot,
        threshold: usize,
    ) {
        let ObservationContext {
            services: s, mode, ..
        } = *ctx;
        // Confirmations gate play history/statistics, not live display updates.
        // A failed SQLite transaction must not consume a
        // confirmation or lose a pending album session.
        let before_confirmation = self.session.confirmation.clone();
        let (count, new_album) = self.session.confirmation.observe(t, threshold);
        if count {
            s.db.log(
                "INFO",
                &format!(
                    "Play confirmed: {} – {} [{}]{}",
                    t.artist,
                    t.title,
                    mode.as_str(),
                    if new_album {
                        "; album session recorded"
                    } else {
                        ""
                    }
                ),
            );
            let matching_prediction = self
                .prediction
                .predicted
                .iter()
                .chain(self.prediction.recent_predictions.iter())
                .find(|p| mode == Mode::Vinyl && p.matches(t, snapshot, Instant::now()));
            let matching_id = matching_prediction.map(|p| p.event_id);
            let missing_predicted_duration =
                matching_prediction.is_some_and(|p| p.counted_in_stats && !p.duration_counted);
            let duration_key = matching_prediction
                .filter(|p| p.counted_in_stats)
                .map_or_else(|| t.key(mode), |p| p.track.key(mode));
            let recorded = if let Some(p) = matching_prediction {
                s.db.confirm_prediction(t, new_album, p.event_id)
            } else {
                s.db.record_play(mode, t, new_album).map(|_| true)
            };
            match recorded {
                Err(e) => {
                    s.db.log("ERROR", &format!("Statistics write failed: {e}"));
                    self.session.confirmation = before_confirmation;
                }
                Ok(new_count) => {
                    if let Some(p) = self.prediction.predicted.take()
                        && Some(p.event_id) != matching_id
                        && p.confirmable(snapshot, Instant::now())
                    {
                        self.prediction.recent_predictions.push(p);
                    }
                    self.prediction
                        .recent_predictions
                        .retain(|p| Some(p.event_id) != matching_id);
                    if (new_count || missing_predicted_duration)
                        && mode == Mode::Vinyl
                        && let Some(duration) = t.duration_ms
                        && let Err(e) =
                            s.db.seconds(mode, Some(&duration_key), duration as f64 / 1000., false)
                    {
                        s.db.log("ERROR", &e.to_string());
                    }
                }
            }
        }
    }
    fn update_anchor(
        &mut self,
        ctx: &ObservationContext<'_>,
        t: &Track,
        snapshot: Snapshot,
        confirmed: bool,
    ) {
        let ObservationContext { mode, cfg, .. } = *ctx;
        if mode == Mode::Vinyl
            && cfg.behavior.predictive_recognition_enabled
            && cfg.discogs.enabled
            && t.extra
                .get("discogs_release_id")
                .and_then(Value::as_i64)
                .is_some()
        {
            if let Some(a) = self
                .prediction
                .anchor
                .as_mut()
                .filter(|a| a.same_track(t, snapshot))
            {
                a.refresh(t, snapshot, Instant::now());
                a.confirmed |= confirmed;
            } else if confirmed || !self.prediction.anchor.as_ref().is_some_and(|a| a.confirmed) {
                let mut a = Anchor::new(t.clone(), snapshot, Instant::now());
                a.confirmed = confirmed;
                self.prediction.anchor = Some(a);
            } else if let Some(a) = self.prediction.anchor.as_mut() {
                // A real mismatch wins immediately; do not predict again
                // until a different match has been confirmed.
                a.used = true;
            }
        } else {
            self.prediction.anchor = None;
        }
    }
    fn publish_match(&mut self, ctx: &ObservationContext<'_>, t: Track, changed: bool) {
        let ObservationContext {
            services: s,
            mode,
            cfg,
            ..
        } = *ctx;

        let status = PlaybackStatus::playing(
            &t,
            mode,
            cfg.spotify.poll_seconds,
            &ctx.engine.status.borrow(),
        );
        let updated_at = status.updated_at;
        let v = status.into_json();
        if let Err(e) = s.db.save_status(mode, &v) {
            s.db.log("ERROR", &e.to_string());
        }
        // A single unconfirmed mismatching match must
        // not overwrite the prior restart checkpoint.
        if self.session.resume.is_none()
            && let Err(e) = ConfirmationCheckpoint::save(
                &s.db,
                mode,
                &t,
                &self.session.confirmation,
                updated_at,
            )
        {
            s.db.log(
                "WARNING",
                &format!("Unable to persist recognition checkpoint: {e}"),
            );
        }
        // Publish the first successful match, independently of the play count.
        ctx.engine.status.send_replace(v);
        if changed || self.display_fallback {
            s.display.show(Content::Track(Box::new(t.clone())));
            self.display_fallback = false;
            s.db.log(
                "INFO",
                &format!("{}: {} – {}", mode.as_str(), t.title, t.artist),
            );
        }
        self.session.last = Some(t);
    }
}
