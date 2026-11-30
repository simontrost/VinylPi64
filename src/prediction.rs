//! Tracklist inference anchored to a confirmed collection match.
use crate::{audio_analysis::{AudioState, Snapshot}, model::Track};
use std::time::{Duration, Instant};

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
        Self { track, first: now, last: now, snapshot, used: false, confirmed: false }
    }
    pub fn same_track(&self, track: &Track, snapshot: Snapshot) -> bool {
        self.snapshot.generation == snapshot.generation
            && self.track.identity() == track.identity()
            && self.track.extra.get("discogs_release_id") == track.extra.get("discogs_release_id")
            && self.track.extra.get("discogs_track_index") == track.extra.get("discogs_track_index")
    }
    pub fn refresh(&mut self, snapshot: Snapshot, now: Instant) {
        self.snapshot = snapshot;
        self.last = now;
    }
    pub fn eligible(&self, snapshot: Snapshot, now: Instant) -> bool {
        if !self.confirmed || self.used || snapshot.state != AudioState::Music
            || snapshot.generation != self.snapshot.generation
            || now.duration_since(self.last) > Duration::from_secs(60) {
            return false;
        }
        let elapsed = now.duration_since(self.first).as_secs_f64();
        let duration = self.track.duration_ms.filter(|d| *d > 0).map(|d| d as f64 / 1000.);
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
    generation: u64,
    expires: Instant,
}
impl Prediction {
    pub fn new(track: Track, event_id: i64, snapshot: Snapshot, now: Instant) -> Self {
        let duration = track.duration_ms.map_or(60., |d| (d as f64 / 1000.).clamp(1., 1800.));
        Self { track, event_id, visible: true, chain_allowed: true, generation: snapshot.generation,
            expires: now + Duration::from_secs_f64(duration) }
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
    pub fn can_advance(&self, snapshot: Snapshot, now: Instant) -> bool {
        self.chain_allowed && self.same_session(snapshot)
            && snapshot.state == AudioState::Music
            && self.track.duration_ms.is_some_and(|d| d > 0)
            && now >= self.expires && now <= self.expires + Duration::from_secs(45)
    }
    pub fn valid(&self, snapshot: Snapshot, now: Instant) -> bool {
        self.same_session(snapshot) && now < self.expires
            && matches!(snapshot.state, AudioState::Music | AudioState::Quiet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sequential_prediction_requires_duration_music_and_same_session() {
        let now = Instant::now();
        let music = Snapshot { state: AudioState::Music, ..Default::default() };
        let mut p = Prediction::new(Track { duration_ms: Some(60_000), ..Default::default() }, 1, music, now);
        assert!(!p.can_advance(music, now + Duration::from_secs(59)));
        assert!(p.can_advance(music, now + Duration::from_secs(60)));
        assert!(!p.can_advance(Snapshot { state: AudioState::Runout, ..music }, now + Duration::from_secs(60)));
        assert!(!p.can_advance(Snapshot { generation: 1, ..music }, now + Duration::from_secs(60)));
        p.chain_allowed = false;
        assert!(!p.can_advance(music, now + Duration::from_secs(60)));
        let unknown = Prediction::new(Track::default(), 2, music, now);
        assert!(!unknown.can_advance(music, now + Duration::from_secs(60)));
    }
    #[test]
    fn requires_boundary_or_duration_music_and_same_contact_session() {
        let now = Instant::now();
        let music = Snapshot { state: AudioState::Music, ..Default::default() };
        let mut a = Anchor::new(Track { duration_ms: Some(60_000), ..Default::default() }, music, now);
        assert!(!a.eligible(music, now + Duration::from_secs(60)));
        a.confirmed = true;
        assert!(!a.eligible(music, now + Duration::from_secs(10)));
        let transition = Snapshot { transition: 1, ..music };
        assert!(a.eligible(transition, now + Duration::from_secs(25)));
        assert!(!a.eligible(Snapshot { state: AudioState::Runout, ..transition }, now + Duration::from_secs(25)));
        assert!(!a.eligible(Snapshot { generation: 1, ..transition }, now + Duration::from_secs(25)));
        a.refresh(music, now + Duration::from_secs(50));
        assert!(a.eligible(music, now + Duration::from_secs(60)));
        a.used = true;
        assert!(!a.eligible(transition, now + Duration::from_secs(60)));
    }
}
