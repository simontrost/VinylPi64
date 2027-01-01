use super::*;
use chrono::Utc;

impl LoopState {
    pub(super) fn handle_alexa(
        &mut self,
        ctx: &ObservationContext<'_>,
        track: Option<Track>,
    ) {
        let now = Utc::now().timestamp_millis();

        match track {
            Some(t) => {
                let previous = ctx.engine.status.borrow().clone();

                let changed =
                    previous["source"] != "alexa"
                    || previous["artist"] != t.artist
                    || previous["title"] != t.title
                    || previous["cover_url"] != serde_json::json!(t.cover_url)
                    || previous["is_playing"] != true;

                let mut status = json!({
                    "source": "alexa",
                    "recognition_source": "alexa",
                    "artist": t.artist,
                    "title": t.title,
                    "album": t.album,
                    "cover_url": t.cover_url,
                    "duration_ms": t.duration_ms,
                    "progress_ms": t.progress_ms,
                    "is_playing": true,
                    "updated_at": now,
                    "playback_observed_at": now,
                    "playback_poll_ms": ctx.cfg.alexa.poll_seconds * 1000.0,
                    "bg_color": [30, 30, 30]
                });

                if let Some(obj) = status.as_object_mut() {
                    obj.insert(
                        "alexa_entity".into(),
                        t.extra.get("alexa_entity").cloned().unwrap_or(Value::Null),
                    );
                }

                ctx.engine.status.send_replace(status);

                if changed || self.display_fallback {
                    ctx.services.display.show(Content::Track(Box::new(t)));
                    self.display_fallback = false;
                }
            }
            None => {
                let previous = ctx.engine.status.borrow().clone();

                if previous["is_playing"] == true || !self.display_fallback {
                    ctx.services.display.show(Content::Fallback(false));
                    self.display_fallback = true;
                }

                ctx.engine.status.send_replace(json!({
                    "source": "alexa",
                    "artist": "",
                    "title": "Waiting for Alexa…",
                    "is_playing": false,
                    "updated_at": now,
                    "bg_color": [0, 0, 0]
                }));
            }
        }
    }
}
