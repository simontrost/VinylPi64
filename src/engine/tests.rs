use super::observation::runout_ready;
use super::playback::ConfirmationCheckpoint;
use super::*;
use crate::config::Config;
fn track(title: &str) -> Track {
    Track {
        artist: "a".into(),
        title: title.into(),
        album: Some("album".into()),
        ..Default::default()
    }
}
#[test]
fn isolated_live_and_unrelated_matches_do_not_replace_display() {
    let mut c = Confirmation::default();
    let time = track("Time");
    let live = track("Time (Live)");
    let mut unrelated = track("Rita");
    unrelated.artist = "Capt.Pigment".into();
    for i in 1..=3 {
        assert_eq!(c.ready_for_display(&time, None, 3), i == 3);
        c.observe(&time, 3);
    }
    for candidate in [&live, &unrelated, &live] {
        assert!(!c.ready_for_display(candidate, Some(&time), 3));
        assert!(!c.observe(candidate, 3).0);
    }
    assert!(c.ready_for_display(&time, Some(&time), 3));
    assert!(!c.observe(&time, 3).0);
    let next = track("The Great Gig in the Sky");
    for i in 1..=3 {
        assert_eq!(c.ready_for_display(&next, Some(&time), 3), i == 3);
        c.observe(&next, 3);
    }
}

#[test]
fn turn_record_requires_confirmed_adjacent_side_and_sustained_failure() {
    let mut cfg = Config::default();
    cfg.behavior.runout_enabled = true;
    cfg.behavior.runout_confirm_seconds = 15.;
    let mut c = Confirmation::default();
    assert_eq!(c.side_flip_target(None), None);
    let mut final_track = track("Final track");
    final_track
        .extra
        .insert("discogs_release_id".into(), json!(42));
    final_track.extra.insert("discogs_side".into(), json!("A"));
    final_track
        .extra
        .insert("discogs_expected_next_side".into(), json!("A"));
    for _ in 0..3 {
        c.observe(&final_track, 3);
    }
    assert_eq!(c.side_flip_target(Some(&final_track)), None);
    final_track
        .extra
        .insert("discogs_expected_next_side".into(), json!("B"));
    let side = c.side_flip_target(Some(&final_track));
    assert_eq!(side.as_deref(), Some("B"));
    assert!(!runout_ready(&cfg, AudioState::Runout, 2, 20., None));
    assert!(!runout_ready(
        &cfg,
        AudioState::Runout,
        1,
        20.,
        side.as_deref()
    ));
    assert!(!runout_ready(
        &cfg,
        AudioState::Runout,
        2,
        14.,
        side.as_deref()
    ));
    assert!(!runout_ready(
        &cfg,
        AudioState::Music,
        2,
        20.,
        side.as_deref()
    ));
    assert!(runout_ready(
        &cfg,
        AudioState::Runout,
        2,
        15.,
        side.as_deref()
    ));
    cfg.behavior.runout_enabled = false;
    assert!(!runout_ready(
        &cfg,
        AudioState::Runout,
        2,
        20.,
        side.as_deref()
    ));
}

#[test]
fn fallback_deadline_does_not_depend_on_sample_length() {
    let first = tokio::time::Instant::now();
    let deadline = first + Duration::from_secs(15);
    assert_eq!(fallback_deadline(None, first, 15.), deadline);
    for next in [3, 5, 12, 24] {
        assert_eq!(
            fallback_deadline(
                Some(first.into_std()),
                first + Duration::from_secs(next),
                15.
            ),
            deadline
        );
    }
}

#[test]
fn confirms_song_switches() {
    let mut c = Confirmation::default();
    assert!(!c.observe(&track("one"), 2).0);
    assert_eq!(c.observe(&track("one"), 2), (true, false));
    c.failure();
    c.observe(&track("one"), 2);
    assert!(!c.observe(&track("one"), 2).0);
    c.observe(&track("two"), 2);
    assert_eq!(c.observe(&track("two"), 2), (true, true));
    c.observe(&track("one"), 2);
    assert!(c.observe(&track("one"), 2).0);
}
#[test]
fn confirms_album_session() {
    let mut c = Confirmation::default();
    let first = track("one");
    let mut second = track("two");
    second.album = Some("album (2016 Remaster)".into());
    assert_eq!(c.observe(&first, 3), (false, false));
    assert_eq!(c.observe(&first, 3), (false, false));
    assert_eq!(c.observe(&first, 3), (true, false));
    assert_eq!(c.observe(&second, 3), (false, false));
    c.failure();
    assert_eq!(c.observe(&second, 3), (false, false));
    assert_eq!(c.observe(&second, 3), (false, false));
    assert_eq!(c.observe(&second, 3), (true, true));
    let mut third = track("three");
    third.album = Some("album (Deluxe)".into());
    for _ in 0..3 {
        assert!(!c.observe(&third, 3).1);
    }
}

#[test]
fn ignores_album_outlier() {
    let mut c = Confirmation::default();
    for title in ["one", "two"] {
        c.observe(&track(title), 2);
        assert_eq!(c.observe(&track(title), 2).1, title == "two");
    }
    let mut wrong = track("other");
    wrong.artist = "different artist".into();
    wrong.album = Some("unrelated album".into());
    c.observe(&wrong, 2);
    assert_eq!(c.observe(&wrong, 2), (true, false));
    c.observe(&track("three"), 2);
    assert_eq!(c.observe(&track("three"), 2), (true, false));
    c.observe(&track("four"), 2);
    assert_eq!(c.observe(&track("four"), 2), (true, false));
}

#[test]
fn confirms_album_switch() {
    let mut c = Confirmation::default();
    c.observe(&track("one"), 2);
    assert_eq!(c.observe(&track("one"), 2), (true, false));
    c.observe(&track("two"), 2);
    assert_eq!(c.observe(&track("two"), 2), (true, true));
    let mut next = track("three");
    next.album = Some("another album".into());
    c.observe(&next, 2);
    assert_eq!(c.observe(&next, 2), (true, false));
    let mut later = track("four");
    later.album = Some("another album (2016 Remaster)".into());
    c.observe(&later, 2);
    assert_eq!(c.observe(&later, 2), (true, true));
    c.observe(&track("five"), 2);
    assert!(!c.observe(&track("five"), 2).1);
}

#[test]
fn restores_album_on_failure() {
    let mut c = Confirmation::default();
    c.observe(&track("one"), 2);
    assert_eq!(c.observe(&track("one"), 2), (true, false));
    c.observe(&track("two"), 2);
    let saved = c.clone();
    assert_eq!(c.observe(&track("two"), 2), (true, true));
    c = saved; // as engine does when the database transaction fails
    assert_eq!(c.observe(&track("two"), 2), (true, true));
}

#[test]
fn restart_prevents_double_count() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("continuity.sqlite")).unwrap();
    let mut first = track("Why Worry");
    first.duration_ms = Some(360_000);
    db.record_play(Mode::Vinyl, &first, true).unwrap();
    db.seconds(Mode::Vinyl, None, 360., false).unwrap();
    let mut status = serde_json::to_value(&first).unwrap();
    status["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
    db.save_status(Mode::Vinyl, &status).unwrap();
    drop(db);
    let db = Db::open(&dir.path().join("continuity.sqlite")).unwrap();
    let guard = PlaybackResume::from_db(&db, Mode::Vinyl).unwrap().unwrap();
    let mut confirmation = Confirmation::default();
    assert!(guard.resume(
        &first,
        Mode::Vinyl,
        chrono::Utc::now().timestamp_millis(),
        &mut confirmation
    ));
    for _ in 0..4 {
        assert_eq!(confirmation.observe(&first, 3), (false, false));
    }
    let second = track("The Man's Too Strong");
    confirmation.observe(&second, 3);
    confirmation.observe(&second, 3);
    assert_eq!(confirmation.observe(&second, 3), (true, false));
    assert_eq!(
        db.query(
            "SELECT count(*) n FROM playback_events WHERE event_type='play'",
            []
        )
        .unwrap()[0]["n"],
        1
    );
    assert_eq!(
        db.stats("vinyl", None).unwrap()["total_minutes_listened"],
        6
    );
}

#[test]
fn restart_rejects_stale_playback() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("continuity.sqlite")).unwrap();
    let previous = track("Why Worry");
    db.record_play(Mode::Vinyl, &previous, false).unwrap();
    let now = chrono::Utc::now().timestamp_millis();
    let mut status = serde_json::to_value(&previous).unwrap();
    status["updated_at"] = json!(now);
    db.save_status(Mode::Vinyl, &status).unwrap();
    let guard = PlaybackResume::from_db(&db, Mode::Vinyl).unwrap().unwrap();
    let mut confirmation = Confirmation::default();
    assert!(!guard.resume(
        &track("Different Song"),
        Mode::Vinyl,
        now,
        &mut confirmation
    ));
    assert_eq!(
        confirmation.observe(&track("Different Song"), 2),
        (false, false)
    );
    // The previous track was already counted before the restart. Once a
    // different song on the SAME album is confirmed, both distinct tracks
    // qualify for the album's first session. Resuming must not suppress it.
    assert_eq!(
        confirmation.observe(&track("Different Song"), 2),
        (true, true)
    );
    assert!(confirmation.album_recorded);
    let mut stale = Confirmation::default();
    assert!(!guard.resume(&previous, Mode::Vinyl, now + 121_000, &mut stale));
    assert_eq!(stale.observe(&previous, 2), (false, false));
    assert_eq!(stale.observe(&previous, 2), (true, false));
}

#[test]
fn checkpoint_preserves_session() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("checkpoint.sqlite")).unwrap();
    let a = track("A");
    let b = track("B");
    let mut before = Confirmation::default();
    for _ in 0..3 {
        before.observe(&a, 3);
    }
    for _ in 0..3 {
        before.observe(&b, 3);
    }
    assert!(before.album_recorded);
    assert_eq!(before.counted, b.identity());
    let now = chrono::Utc::now().timestamp_millis();
    ConfirmationCheckpoint::save(&db, Mode::Vinyl, &b, &before, now).unwrap();
    drop(db);
    let db = Db::open(&dir.path().join("checkpoint.sqlite")).unwrap();
    let mut after = Confirmation::default();
    let recovered = PlaybackResume::from_db(&db, Mode::Vinyl).unwrap().unwrap();
    assert!(recovered.resume(&b, Mode::Vinyl, now + 1000, &mut after));
    assert!(after.album_recorded);
    assert_eq!(after.album_tracks.len(), 2);
    for _ in 0..3 {
        assert_eq!(after.observe(&b, 3), (false, false));
    }
    let next = track("C");
    for _ in 0..2 {
        after.observe(&next, 3);
    }
    assert_eq!(after.observe(&next, 3), (true, false));
}

#[test]
fn checkpoint_resets_partial_match() {
    let now = chrono::Utc::now().timestamp_millis();
    let track = track("Uncounted");
    let mut before = Confirmation::default();
    assert_eq!(before.observe(&track, 3), (false, false));
    assert_eq!(before.observe(&track, 3), (false, false));
    let checkpoint = ConfirmationCheckpoint {
        seen_ms: now - 1_000,
        track: track.clone(),
        state: before,
    };
    let mut after = Confirmation::default();
    assert!(checkpoint.restore(&track, Mode::Vinyl, now, &mut after));
    assert_eq!(after.observe(&track, 3), (false, false));
    assert_eq!(after.observe(&track, 3), (false, false));
    assert_eq!(after.observe(&track, 3), (true, false));
}

#[test]
fn checkpoint_accepts_new_track() {
    let previous = track("Why Worry");
    let now = chrono::Utc::now().timestamp_millis();
    let mut old = Confirmation::default();
    for _ in 0..3 {
        old.observe(&previous, 3);
    }
    let checkpoint = ConfirmationCheckpoint {
        seen_ms: now,
        track: previous,
        state: old,
    };
    let mut state = Confirmation::default();
    let mut different = track("Ride Across the River");
    different.album = Some("Different album".into());
    assert!(!checkpoint.restore(&different, Mode::Vinyl, now + 1000, &mut state));
    assert_eq!(state.observe(&different, 3), (false, false));
    assert_eq!(state.observe(&different, 3), (false, false));
    assert_eq!(state.observe(&different, 3), (true, false));
}

#[test]
fn restart_preserves_album() {
    let now = chrono::Utc::now().timestamp_millis();
    let mut before = Confirmation::default();
    for name in ["one", "two"] {
        for _ in 0..3 {
            before.observe(&track(name), 3);
        }
    }
    assert!(before.album_recorded);
    let checkpoint = ConfirmationCheckpoint {
        seen_ms: now - 10_000,
        track: track("two"),
        state: before,
    };
    let mut after = Confirmation::default();
    let next = track("three");
    assert!(!checkpoint.restore(&next, Mode::Vinyl, now, &mut after));
    assert!(after.album_recorded);
    for _ in 0..2 {
        after.observe(&next, 3);
    }
    assert_eq!(after.observe(&next, 3), (true, false));
}

#[test]
fn checkpoint_expires() {
    let now = chrono::Utc::now().timestamp_millis();
    let mut previous = track("Repeat");
    previous.track_id = Some("spotify:test:123".into());
    previous.progress_ms = Some(180_000);
    let mut prior = Confirmation::default();
    assert!(prior.observe(&previous, 1).0);
    let checkpoint = ConfirmationCheckpoint {
        seen_ms: now - 20_000,
        track: previous.clone(),
        state: prior,
    };
    let mut repeated = previous;
    repeated.progress_ms = Some(2_000);
    let mut fresh = Confirmation::default();
    assert!(!checkpoint.restore(&repeated, Mode::Spotify, now, &mut fresh));
    assert!(fresh.observe(&repeated, 1).0);
    let mut after_gap = Confirmation::default();
    assert!(!checkpoint.restore(&repeated, Mode::Spotify, now + 121_000, &mut after_gap));
}

#[test]
fn spotify_rewind_counts() {
    let now = chrono::Utc::now().timestamp_millis();
    let mut previous = track("Repeat");
    previous.progress_ms = Some(153_000);
    let guard = PlaybackResume {
        checkpoint: None,
        previous: previous.clone(),
        last_seen_ms: now - 5_000,
        counted_track: Some(previous.identity()),
        last_counted_at: now / 1000 - 40,
        last_album_track: None,
        last_album_session: None,
    };
    let mut resumed = previous.clone();
    resumed.progress_ms = Some(156_000);
    let mut normal = Confirmation::default();
    assert!(guard.resume(&resumed, Mode::Spotify, now, &mut normal));
    assert!(!normal.observe(&resumed, 1).0);
    resumed.progress_ms = Some(1_000);
    let mut replay = Confirmation::default();
    assert!(!guard.resume(&resumed, Mode::Spotify, now, &mut replay));
    assert!(replay.observe(&resumed, 1).0);
}
#[test]
fn wake_on_power() {
    let mut cfg = Config::default();
    cfg.behavior.vinyl_auto_wake_threshold_dbfs = -75.;
    cfg.behavior.vinyl_auto_wake_confirm_seconds = 3.;
    let mut w = Wake {
        armed: true,
        ..Default::default()
    };
    for _ in 0..10 {
        assert!(!w.observe(-90., 0.5, &cfg));
    }
    for _ in 0..5 {
        assert!(!w.observe(-65., 0.5, &cfg));
    }
    assert!(w.observe(-65., 0.5, &cfg));
}
#[test]
fn wake_debounce() {
    let cfg = Config::default();
    let mut w = Wake::default();
    assert!(!w.observe(-30., 3., &cfg));
    assert!(!w.observe(-90., 1., &cfg));
    assert!(!w.observe(-30., 1., &cfg));
    assert!(w.observe(-30., 1., &cfg));
}
