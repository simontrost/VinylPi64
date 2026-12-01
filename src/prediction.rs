//! Tracklist inference anchored to a confirmed collection match.
use crate::{
    audio::analysis::{AudioState, Snapshot},
    model::Track,
};
use std::time::{Duration, Instant};
mod durations;
pub(crate) use durations::{DurationResolver, fill_cached, resolved_tracklist};

const CHAIN_GRACE: Duration = Duration::from_secs(45);

/// Prefer a recent observed transition; otherwise the first failed capture
/// is a conservative heuristic, not a measured song start.
pub(crate) fn estimated_start(
    first_failure: Instant,
    snapshot: Snapshot,
    now: Instant,
) -> (Instant, &'static str) {
    if let Some(at) = snapshot.transition_at
        && at <= now
        && at
            >= first_failure
                .checked_sub(Duration::from_secs(5))
                .unwrap_or(first_failure)
    {
        return (at, "audio transition");
    }
    (first_failure.min(now), "first failed audio capture")
}

pub(crate) struct Anchor {
    pub track: Track,
    first: Instant,
    last: Instant,
    snapshot: Snapshot,
    pub used: bool,
    pub confirmed: bool,
}

impl Anchor {
    pub fn new(track: Track, snapshot: Snapshot, now: Instant) -> Self {
        Self {
            track,
            first: now,
            last: now,
            snapshot,
            used: false,
            confirmed: false,
        }
    }
    pub fn same_track(&self, track: &Track, snapshot: Snapshot) -> bool {
        self.snapshot.generation == snapshot.generation
            && self.track.identity() == track.identity()
            && self.track.extra.get("discogs_release_id") == track.extra.get("discogs_release_id")
            && self.track.extra.get("discogs_track_index") == track.extra.get("discogs_track_index")
    }
    pub fn refresh(&mut self, track: &Track, snapshot: Snapshot, now: Instant) {
        if track.duration_ms.is_some() {
            self.track.duration_ms = track.duration_ms;
        }
        self.snapshot = snapshot;
        self.last = now;
    }
    pub fn eligible(&self, snapshot: Snapshot, now: Instant) -> bool {
        if !self.confirmed
            || self.used
            || snapshot.state != AudioState::Music
            || snapshot.generation != self.snapshot.generation
            || now.duration_since(self.last) > Duration::from_secs(60)
        {
            return false;
        }
        let elapsed = now.duration_since(self.first).as_secs_f64();
        let duration = self
            .track
            .duration_ms
            .filter(|d| *d > 0)
            .map(|d| d as f64 / 1000.);
        // First recognition is not the true track start. A quiet-to-music
        // transition provides independent evidence; otherwise require the full
        // known duration and a recent real match. Never jump across a side.
        let boundary = snapshot.transition != self.snapshot.transition
            && elapsed >= duration.map_or(15., |d| (d / 2.).clamp(5., 20.));
        let timed = duration.is_some_and(|d| elapsed >= d && elapsed <= d + 45.);
        boundary || timed
    }
}

pub(crate) struct Prediction {
    pub track: Track,
    pub event_id: i64,
    pub visible: bool,
    pub chain_allowed: bool,
    pub counted_in_stats: bool,
    pub duration_counted: bool,
    generation: u64,
    started: Instant,
    expires: Instant,
}
impl Prediction {
    pub fn new(
        track: Track,
        event_id: i64,
        snapshot: Snapshot,
        started: Instant,
        unknown_limit: f64,
        counted_in_stats: bool,
        duration_counted: bool,
    ) -> Self {
        let duration = track
            .duration_ms
            .filter(|d| *d > 0)
            .map_or(unknown_limit, |d| (d as f64 / 1000.).clamp(1., 1800.));
        Self {
            track,
            event_id,
            visible: true,
            chain_allowed: true,
            counted_in_stats,
            duration_counted,
            generation: snapshot.generation,
            started,
            expires: started + Duration::from_secs_f64(duration),
        }
    }
    pub fn matches(&self, track: &Track, snapshot: Snapshot, now: Instant) -> bool {
        self.confirmable(snapshot, now)
            && self.track.identity() == track.identity()
            && self.track.extra.get("discogs_release_id") == track.extra.get("discogs_release_id")
            && self.track.extra.get("discogs_track_index") == track.extra.get("discogs_track_index")
    }
    pub fn confirmable(&self, snapshot: Snapshot, now: Instant) -> bool {
        self.same_session(snapshot) && now < self.expires + Duration::from_secs(60)
    }
    pub fn same_session(&self, snapshot: Snapshot) -> bool {
        self.generation == snapshot.generation
    }
    pub fn awaiting_advance(&self, snapshot: Snapshot, now: Instant) -> bool {
        self.chain_allowed
            && self.same_session(snapshot)
            && matches!(snapshot.state, AudioState::Music | AudioState::Quiet)
            && self.track.duration_ms.is_some_and(|d| d > 0)
            && now >= self.expires
            && now <= self.expires + CHAIN_GRACE
    }
    pub fn can_advance(&self, snapshot: Snapshot, now: Instant) -> bool {
        self.awaiting_advance(snapshot, now) && snapshot.state == AudioState::Music
    }
    pub fn next_start(&self, snapshot: Snapshot, now: Instant) -> (Instant, &'static str) {
        // A transition close to the estimated boundary can resynchronize the
        // timeline. Never anchor a chain to the delayed recognition response.
        if let Some(at) = snapshot.transition_at
            && at <= now
            && at > self.started
            && at
                >= self
                    .expires
                    .checked_sub(Duration::from_secs(10))
                    .unwrap_or(self.started)
            && at <= self.expires + Duration::from_secs(10)
        {
            return (at, "audio transition near timeline boundary");
        }
        (self.expires, "previous estimated track end")
    }
    pub fn valid(&self, snapshot: Snapshot, now: Instant) -> bool {
        self.same_session(snapshot)
            && now < self.expires
            && matches!(snapshot.state, AudioState::Music | AudioState::Quiet)
    }
    pub fn refresh_duration(&mut self, unknown_limit: f64) {
        let seconds = self
            .track
            .duration_ms
            .filter(|d| *d > 0)
            .map_or(unknown_limit, |d| (d as f64 / 1000.).clamp(1., 1800.));
        self.expires = self.started + Duration::from_secs_f64(seconds);
    }
    pub fn elapsed(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.started)
    }
    pub fn remaining(&self, now: Instant) -> Duration {
        self.expires.saturating_duration_since(now)
    }
    pub fn end_reason(&self, snapshot: Snapshot, now: Instant) -> &'static str {
        if !self.same_session(snapshot) {
            "audio contact/session changed"
        } else if !matches!(snapshot.state, AudioState::Music | AudioState::Quiet) {
            "music/contact no longer detected"
        } else if now >= self.expires && self.track.duration_ms.is_none() {
            "unknown-duration safety limit reached"
        } else if now >= self.expires {
            "estimated track end reached; no valid continuation"
        } else {
            "prediction disabled"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_prediction() {
        let now = Instant::now();
        let music = Snapshot {
            state: AudioState::Music,
            ..Default::default()
        };
        let mut p = Prediction::new(
            Track {
                duration_ms: Some(60_000),
                ..Default::default()
            },
            1,
            music,
            now,
            300.,
            false,
            false,
        );
        assert!(!p.can_advance(music, now + Duration::from_secs(59)));
        assert!(p.can_advance(music, now + Duration::from_secs(60)));
        assert!(!p.can_advance(
            Snapshot {
                state: AudioState::Runout,
                ..music
            },
            now + Duration::from_secs(60)
        ));
        assert!(!p.can_advance(
            Snapshot {
                generation: 1,
                ..music
            },
            now + Duration::from_secs(60)
        ));
        p.chain_allowed = false;
        assert!(!p.can_advance(music, now + Duration::from_secs(60)));
        let unknown = Prediction::new(Track::default(), 2, music, now, 300., false, false);
        assert!(!unknown.can_advance(music, now + Duration::from_secs(60)));
    }
    #[test]
    fn prediction_timeline() {
        let start = Instant::now();
        let music = Snapshot {
            state: AudioState::Music,
            ..Default::default()
        };
        let now = start + Duration::from_secs(21);
        let (estimated, _) = estimated_start(start, music, now);
        let p = Prediction::new(
            Track {
                duration_ms: Some(180_000),
                ..Default::default()
            },
            1,
            music,
            estimated,
            300.,
            false,
            false,
        );
        assert_eq!(p.elapsed(now), Duration::from_secs(21));
        assert_eq!(p.remaining(now), Duration::from_secs(159));
        let later = start + Duration::from_secs(185);
        let (next, _) = p.next_start(music, later);
        assert_eq!(next, start + Duration::from_secs(180));
        let p2 = Prediction::new(
            Track {
                duration_ms: Some(120_000),
                ..Default::default()
            },
            2,
            music,
            next,
            300.,
            false,
            false,
        );
        assert_eq!(p2.remaining(later), Duration::from_secs(115));
    }
    #[test]
    fn prefers_audio_transition() {
        let capture = Instant::now();
        let boundary = capture + Duration::from_secs(2);
        let now = capture + Duration::from_secs(21);
        let snapshot = Snapshot {
            state: AudioState::Music,
            transition_at: Some(boundary),
            ..Default::default()
        };
        let (start, source) = estimated_start(capture, snapshot, now);
        assert_eq!(start, boundary);
        assert_eq!(source, "audio transition");
        let p = Prediction::new(
            Track {
                duration_ms: Some(120_000),
                ..Default::default()
            },
            1,
            snapshot,
            start,
            300.,
            false,
            false,
        );
        let near_end = boundary + Duration::from_secs(122);
        let next = Snapshot {
            transition_at: Some(near_end),
            ..snapshot
        };
        assert_eq!(p.next_start(next, near_end).0, near_end);
        assert!(!p.awaiting_advance(snapshot, boundary + Duration::from_secs(166)));
    }
    #[test]
    fn duration_resolution() {
        let start = Instant::now();
        let music = Snapshot {
            state: AudioState::Music,
            ..Default::default()
        };
        let mut p = Prediction::new(Track::default(), 1, music, start, 300., false, false);
        assert!(p.valid(music, start + Duration::from_secs(61)));
        assert!(!p.can_advance(music, start + Duration::from_secs(300)));
        assert!(!p.valid(music, start + Duration::from_secs(300)));
        p.track.duration_ms = Some(120_000);
        p.refresh_duration(300.);
        assert_eq!(
            p.remaining(start + Duration::from_secs(70)),
            Duration::from_secs(50)
        );
        assert!(p.awaiting_advance(
            Snapshot {
                state: AudioState::Quiet,
                ..music
            },
            start + Duration::from_secs(120)
        ));
        assert!(!p.can_advance(
            Snapshot {
                state: AudioState::Quiet,
                ..music
            },
            start + Duration::from_secs(120)
        ));
    }
    #[test]
    fn requires_session_boundary() {
        let now = Instant::now();
        let music = Snapshot {
            state: AudioState::Music,
            ..Default::default()
        };
        let mut a = Anchor::new(
            Track {
                duration_ms: Some(60_000),
                ..Default::default()
            },
            music,
            now,
        );
        assert!(!a.eligible(music, now + Duration::from_secs(60)));
        a.confirmed = true;
        assert!(!a.eligible(music, now + Duration::from_secs(10)));
        let transition = Snapshot {
            transition: 1,
            ..music
        };
        assert!(a.eligible(transition, now + Duration::from_secs(25)));
        assert!(!a.eligible(
            Snapshot {
                state: AudioState::Runout,
                ..transition
            },
            now + Duration::from_secs(25)
        ));
        assert!(!a.eligible(
            Snapshot {
                generation: 1,
                ..transition
            },
            now + Duration::from_secs(25)
        ));
        a.refresh(
            &Track {
                duration_ms: Some(60_000),
                ..Default::default()
            },
            music,
            now + Duration::from_secs(50),
        );
        assert!(a.eligible(music, now + Duration::from_secs(60)));
        a.used = true;
        assert!(!a.eligible(transition, now + Duration::from_secs(60)));
    }
}
