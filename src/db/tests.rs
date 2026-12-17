use super::Db;
use crate::model::{Mode, Track};
use chrono::{Datelike, Local};
use rusqlite::Connection;
use serde_json::json;

#[test]
fn restore_status_from_history() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("songs.db")).unwrap();
    db.with(|c| {
        c.execute("INSERT INTO songs(song_key,artist,title,album,cover_url) VALUES('v','Vinyl Artist','Vinyl Song','Vinyl Album','https://example.com/v.jpg')", [])?;
        c.execute("INSERT INTO spotify_songs(track_id,artist,title,album,cover_url) VALUES('s','Spotify Artist','Spotify Song','Spotify Album','https://example.com/s.jpg')", [])?;
        Ok(())
    }).unwrap();
    let vinyl = db.last_status(Mode::Vinyl).unwrap().unwrap();
    assert_eq!(vinyl["album"], "Vinyl Album");
    assert_eq!(vinyl["cover_url"], "https://example.com/v.jpg");
    assert_eq!(vinyl["is_playing"], false);
    let spotify = db.last_status(Mode::Spotify).unwrap().unwrap();
    assert_eq!(spotify["title"], "Spotify Song");
    assert_eq!(spotify["is_playing"], false);
}
#[test]
fn source_status_isolation() {
    let d = tempfile::tempdir().unwrap();
    let db = Db::open(&d.path().join("db")).unwrap();
    db.save_status(Mode::Vinyl, &json!({"artist":"Vinyl artist","title":"A"}))
        .unwrap();
    db.save_status(
        Mode::Spotify,
        &json!({"artist":"Spotify artist","title":"B"}),
    )
    .unwrap();
    drop(db);
    let db = Db::open(&d.path().join("db")).unwrap();
    assert_eq!(db.last_status(Mode::Vinyl).unwrap().unwrap()["title"], "A");
    assert_eq!(
        db.last_status(Mode::Spotify).unwrap().unwrap()["title"],
        "B"
    );
    assert!(db.last_status(Mode::Off).unwrap().is_none());
}
#[test]
fn seed_historical_totals_once() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("db");
    let c = Connection::open(&p).unwrap();
    c.execute_batch(include_str!("../../migrations/001_compatible.sql"))
        .unwrap();
    c.execute(
        "INSERT INTO songs(song_key,artist,title,play_count) VALUES('a','a','a',8)",
        [],
    )
    .unwrap();
    drop(c);
    for _ in 0..2 {
        let db = Db::open(&p).unwrap();
        assert_eq!(
            db.stats("vinyl", Some(Local::now().year())).unwrap()["top_songs"][0]["count"],
            8
        );
        assert!(
            db.query("SELECT * FROM playback_events", [])
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn prediction_confirmation_once() {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("predictions.db")).unwrap();
    let track = Track {
        artist: "Artist".into(),
        title: "First prediction".into(),
        album: Some("Album".into()),
        ..Default::default()
    };
    let event = db.record_prediction(&track, false).unwrap();
    let recent = db.recent_plays("vinyl", 0, 10).unwrap();
    assert_eq!(recent["items"][0]["recognition_source"], "predicted");
    assert_eq!(recent["items"][0]["counted_in_stats"], 0);
    assert!(db.query("SELECT * FROM songs", []).unwrap().is_empty());
    assert!(db.confirm_prediction(&track, false, event).unwrap());
    let recent = db.recent_plays("vinyl", 0, 10).unwrap();
    assert_eq!(recent["items"].as_array().unwrap().len(), 1);
    assert_eq!(
        recent["items"][0]["recognition_source"],
        "predicted_confirmed"
    );
    assert_eq!(recent["items"][0]["counted_in_stats"], 1);
    let second = Track {
        title: "Second prediction".into(),
        ..track
    };
    let event = db.record_prediction(&second, true).unwrap();
    assert!(!db.confirm_prediction(&second, false, event).unwrap());
    let recent = db.recent_plays("vinyl", 0, 10).unwrap();
    assert_eq!(recent["items"].as_array().unwrap().len(), 2);
    assert_eq!(
        db.query("SELECT SUM(play_count) n FROM songs", []).unwrap()[0]["n"],
        2
    );
}

#[test]
fn spotify_accounts_keep_separate_statistics_and_legacy_totals() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("db");
    let legacy = Connection::open(&path).unwrap();
    legacy
        .execute_batch(include_str!("../../migrations/001_compatible.sql"))
        .unwrap();
    legacy.execute("INSERT INTO spotify_account(id,refresh_token,spotify_user_id,display_name) VALUES(1,'old-token','alice','Alice')", []).unwrap();
    drop(legacy);
    let db = Db::open(&path).unwrap();
    assert_eq!(
        db.query("SELECT account_id FROM spotify_accounts", [])
            .unwrap()[0]["account_id"],
        "alice"
    );
    let track = |id: Option<&str>| Track {
        artist: "Artist".into(),
        title: "Song".into(),
        album: Some("Album".into()),
        genre: Some("Rock".into()),
        track_id: Some("shared-song".into()),
        extra: id
            .map(|id| serde_json::Map::from_iter([("spotify_account_id".into(), json!(id))]))
            .unwrap_or_default(),
        ..Default::default()
    };
    for (id, seconds) in [(None, 60.), (Some("alice"), 120.), (Some("bob"), 180.)] {
        let t = track(id);
        db.record_play(Mode::Spotify, &t, false).unwrap();
        db.account_seconds(
            Mode::Spotify,
            Some(&t.key(Mode::Spotify)),
            seconds,
            false,
            id,
        )
        .unwrap();
    }
    let vinyl = track(None);
    db.record_play(Mode::Vinyl, &vinyl, true).unwrap();
    db.seconds(Mode::Vinyl, Some(&vinyl.key(Mode::Vinyl)), 60., false)
        .unwrap();
    for (scope, account, plays, minutes) in [
        ("spotify", Some("alice"), 1, 2),
        ("spotify", Some("bob"), 1, 3),
        ("spotify", None, 3, 6),
        ("combined", Some("alice"), 2, 3),
        ("vinyl", Some("bob"), 1, 1),
    ] {
        let stats = db.stats_for_account(scope, None, account).unwrap();
        assert_eq!(stats["total_minutes_listened"], minutes);
        assert_eq!(stats["top_songs"][0]["count"], plays);
        assert_eq!(stats["top_artists"][0]["count"], plays);
        assert_eq!(stats["top_albums"][0]["count"], plays);
        assert_eq!(stats["top_genres"][0]["count"], plays);
    }
    // A disconnected account is not silently resurrected by migration.
    db.with(|c| {
        c.execute(
            "UPDATE spotify_accounts SET refresh_token=NULL WHERE account_id='alice'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let db = Db::open(&path).unwrap();
    assert!(
        db.query(
            "SELECT refresh_token FROM spotify_accounts WHERE account_id='alice'",
            []
        )
        .unwrap()[0]["refresh_token"]
            .is_null()
    );
    assert_eq!(
        db.stats_for_account("spotify", None, Some("alice"))
            .unwrap()["total_minutes_listened"],
        2
    );
}
