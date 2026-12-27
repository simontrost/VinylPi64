//! Black-box contracts for the local server. No external accounts or hardware.
//! Assertions cover outcomes and data safety, not HTML text or CSS details.
use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc};
use tower::ServiceExt;
use vinylpi64::{
    api::{App, router},
    config::Config,
    model::{Mode, Track},
};

async fn app() -> (tempfile::TempDir, Arc<App>) {
    let tmp = tempfile::tempdir().unwrap();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // Tests must not probe local USB devices or accidentally trigger auto-wake.
    let mut config = Config::default();
    config.behavior.vinyl_auto_wake_enabled = false;
    config.audio.pickup_usage.enabled = false;
    std::fs::write(
        tmp.path().join("config.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    let app = App::new(root, tmp.path().to_owned(), 5000).unwrap();
    (tmp, app)
}

async fn request(
    app: &Arc<App>,
    method: &str,
    uri: &str,
    value: Option<Value>,
    headers: &[(&str, &str)],
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        builder = builder.header(header::HOST, "localhost:5000");
    }
    for &(name, value) in headers {
        builder = builder.header(name, value);
    }
    let body = value.map(|v| v.to_string()).unwrap_or_default();
    let response = router(app.clone())
        .oneshot(builder.body(Body::from(body)).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({"body":String::from_utf8_lossy(&bytes)}));
    (status, value)
}

async fn get(app: &Arc<App>, uri: &str) -> (StatusCode, Value) {
    request(app, "GET", uri, None, &[]).await
}
async fn post(app: &Arc<App>, uri: &str, body: Value) -> (StatusCode, Value) {
    request(
        app,
        "POST",
        uri,
        Some(body),
        &[("content-type", "application/json")],
    )
    .await
}

#[tokio::test]
async fn core_contracts() {
    let (_tmp, server) = app().await;
    let (status, health) = get(&server, "/api/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health["backend"], "rust");
    for (uri, field) in [
        ("/api/status", "title"),
        ("/api/source", "mode"),
        ("/api/config", "audio"),
        ("/api/stats", "top_songs"),
        ("/api/discogs/status", "status"),
        ("/api/spotify/status", "configured"),
        ("/api/logs", "entries"),
    ] {
        let (status, response) = get(&server, uri).await;
        assert_eq!(status, StatusCode::OK, "{uri}: {response}");
        assert!(response.get(field).is_some(), "{uri}: {response}");
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn spotify_album_tracklist_requires_active_spotify_playback() {
    let (_tmp, server) = app().await;
    let (status, data) = get(&server, "/api/spotify/albums/4aawyAB9vmqN3uQ7FjRGTy/tracks").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(data["error"], "Spotify mode is inactive");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn record_shelf_reads_cached_collection_and_validates_selection() {
    let (_tmp, server) = app().await;
    assert_eq!(get(&server, "/collection.html").await.0, StatusCode::OK);
    let (_, empty) = get(&server, "/api/discogs/collection").await;
    assert_eq!(empty["records"], json!([]));
    server
        .db
        .with(|conn| {
            conn.execute_batch(
                "INSERT INTO discogs_releases(release_id,title,artist,cover_url,thumb_url,folder_id)
                 VALUES (9,'First record','Alpha','','https://example.test/cover.jpg',4),
                        (2,'Another record','Zulu',NULL,NULL,NULL);
                 INSERT INTO discogs_tracks(release_id,track_index,title,artist,normalized_title,normalized_artist)
                 VALUES (2,1,'Echoes','Zulu','echoes','zulu');
                 INSERT INTO discogs_folders(folder_id,username,name,fetched_at)
                 VALUES (4,'example','Jazz',1);",
            )?;
            Ok(())
        })
        .unwrap();
    let (status, data) = get(&server, "/api/discogs/collection").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["records"][0]["release_id"], 9);
    assert_eq!(data["records"][1]["track_titles"], "Echoes");
    assert_eq!(data["records"][0]["track_titles"], Value::Null);
    assert_eq!(
        data["records"][0]["cover_url"],
        "https://example.test/cover.jpg"
    );
    assert_eq!(data["records"][1]["release_id"], 2);
    assert_eq!(data["records"][0]["folder_id"], 4);
    assert_eq!(data["records"][1]["folder_id"], 0);
    let (status, folders) = get(&server, "/api/discogs/folders").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        folders["folders"][1],
        json!({"id":4,"name":"Jazz","count":1})
    );

    server
        .config
        .update(json!({"discogs":{"enabled":true}}), false)
        .unwrap();
    for release_id in [0, 9, 999] {
        let (status, _) = post(
            &server,
            "/api/discogs/selection",
            json!({ "release_id": release_id }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let (_, state) = get(&server, "/api/status").await;
    assert_eq!(state["selected_record"], Value::Null);
    assert_eq!(state["source"], "off");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn record_shelf_pressing_uses_cached_release_and_falls_back_to_collection_fields() {
    let (_tmp, server) = app().await;
    server
        .db
        .with(|conn| {
            conn.execute_batch(
                "INSERT INTO discogs_releases(release_id,title,artist,year,country,label,catalog_number,format_text)
                 VALUES (9,'First record','Alpha',2024,'Europe','Example Label','CAT-009','Vinyl'),
                        (2,'Another record','Zulu',1982,'US',NULL,NULL,'Vinyl');",
            )?;
            Ok(())
        })
        .unwrap();
    server
        .db
        .put_cache(
            "discogs-release:9",
            &json!({
                "genres": ["Rock"], "styles": ["Grunge"],
                "formats": [
                    {"name":"CD","qty":"1"},
                    {"name":"Vinyl","qty":"2","descriptions":["LP","Album","Reissue","45 RPM"],"text":"Transparent Red"}
                ],
                "tracklist": [{"title":"Not used on the sleeve"}]
            }),
            86400,
        )
        .unwrap();

    let (status, data) = get(&server, "/api/discogs/releases/9/pressing").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        data,
        json!({
            "year":2024,"country":"Europe","label":"Example Label","catalog_number":"CAT-009",
            "genre":"Rock","style":"Grunge","format":"2× LP · 45 RPM",
            "edition":"Reissue","variant":"Transparent Red"
        })
    );

    let personal = json!({"rating":5,"notes":"First copy","color":"#da1122"});
    let url = "/api/discogs/releases/9/personal";
    assert_eq!(post(&server, url, personal.clone()).await.0, StatusCode::OK);
    let invalid = json!({"rating":6,"notes":"","color":""});
    assert_eq!(post(&server, url, invalid).await.0, StatusCode::BAD_REQUEST);
    let (status, full) = get(&server, "/api/discogs/releases/9/pressing?details=1").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(full["personal"], personal);
    assert_eq!(full["listening"]["sessions"], 0);
    let mut track = Track {
        artist: "Alpha".into(),
        title: "Test track".into(),
        album: Some("Other title".into()),
        ..Default::default()
    };
    track.extra.insert("discogs_release_id".into(), json!(9));
    server.db.record_play(Mode::Vinyl, &track, true).unwrap();
    let (_, played) = get(&server, "/api/discogs/releases/9/pressing?details=1").await;
    assert_eq!(played["listening"]["pressing"]["sessions"], 1);
    assert_eq!(played["listening"]["pressing"]["tracks"], 1);
    let history = server.db.recent_plays("vinyl", 0, 10).unwrap();
    assert_eq!(history["items"][0]["release_id"], 9);
    for album in ["First record", "First record (Remastered)"] {
        track.album = Some(album.into());
        track.title = album.into();
        track.extra.clear();
        server.db.record_play(Mode::Vinyl, &track, true).unwrap();
    }
    let (_, merged) = get(&server, "/api/discogs/releases/9/pressing?details=1").await;
    assert_eq!(merged["listening"]["sessions"], 2);
    assert_eq!(merged["listening"]["tracks"], 2);
    assert_eq!(merged["listening"]["pressing"]["sessions"], 1);
    let (_, collection) = get(&server, "/api/discogs/collection").await;
    let first = &collection["records"][0];
    assert_eq!(first["plays"], 2);
    assert_eq!(first["recent"], 2);
    assert_eq!(first["rating"], 5);
    assert_eq!(first["variant"], "Transparent Red");
    assert_eq!(first["vinyl_color"], "#da1122");
    assert_eq!(first["runtime"], Value::Null);
    let (bad_code, _) = get(&server, "/api/discogs/barcode/invalid").await;
    assert_eq!(bad_code, StatusCode::BAD_REQUEST);
    let (missing, _) = get(&server, "/api/discogs/releases/999/value").await;
    assert_eq!(missing, StatusCode::BAD_REQUEST);
    assert_eq!(full["tracklist"][0]["title"], "Not used on the sleeve");
    assert_eq!(full["formats"][1]["text"], "Transparent Red");

    let (status, basic) = get(&server, "/api/discogs/releases/2/pressing").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(basic["year"], 1982);
    assert_eq!(basic["format"], "Vinyl");
    assert_eq!(basic["genre"], Value::Null);
    assert_eq!(
        get(&server, "/api/discogs/releases/999/pressing").await.0,
        StatusCode::NOT_FOUND
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn config_lifecycle() {
    let (tmp, server) = app().await;
    let (_, original) = get(&server, "/api/config").await;
    assert_eq!(
        post(
            &server,
            "/api/config",
            json!({"audio":{"sample_seconds":7}})
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        post(
            &server,
            "/api/config",
            json!({"behavior":{"loop_delay_seconds":2}})
        )
        .await
        .0,
        StatusCode::OK
    );
    let (_, configured) = get(&server, "/api/config").await;
    assert_eq!(configured["audio"]["sample_seconds"].as_f64(), Some(7.0));
    assert_eq!(
        configured["behavior"]["loop_delay_seconds"].as_f64(),
        Some(2.0)
    );
    let persisted = std::fs::read(tmp.path().join("config.json")).unwrap();
    // Bad type, out-of-range value and path traversal must not modify the file.
    for invalid in [
        json!({"audio":{"sample_seconds":0}}),
        json!({"audio":{"channels":"two"}}),
        json!({"fallback":{"image_path":"../../outside.png"}}),
    ] {
        assert_eq!(
            post(&server, "/api/config", invalid).await.0,
            StatusCode::BAD_REQUEST
        );
        assert_eq!(
            std::fs::read(tmp.path().join("config.json")).unwrap(),
            persisted
        );
    }
    assert_eq!(
        post(&server, "/api/config/reset", json!({})).await.0,
        StatusCode::OK
    );
    let (_, reset) = get(&server, "/api/config").await;
    assert_eq!(
        reset["audio"]["sample_seconds"],
        original["audio"]["sample_seconds"]
    );
    assert_eq!(
        reset["behavior"]["loop_delay_seconds"],
        original["behavior"]["loop_delay_seconds"]
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejects_unavailable_source() {
    let (_tmp, server) = app().await;
    assert_eq!(get(&server, "/api/source").await.1["mode"], "off");
    assert_eq!(
        post(&server, "/api/source", json!({"mode":"invalid"}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    // No Spotify credentials are configured: the API must not report a successful switch.
    assert_eq!(
        post(&server, "/api/source", json!({"mode":"spotify"}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(get(&server, "/api/source").await.1["mode"], "off");
    assert_eq!(
        post(&server, "/api/source", json!({"mode":"off"})).await.0,
        StatusCode::OK
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn activity_groups_local_days_and_filters_accounts() {
    let (_tmp, server) = app().await;
    server
        .db
        .with(|conn| {
            conn.execute_batch(
                "INSERT INTO playback_events(source, event_type, occurred_at, spotify_account_id)
             VALUES ('vinyl','play',unixepoch('2024-02-29 23:59:59','utc'),NULL),
                    ('vinyl','album_session',unixepoch('2024-02-29','utc'),NULL),
                    ('vinyl','prediction',unixepoch('2024-02-29','utc'),NULL),
                    ('spotify','play',unixepoch('2024-02-29','utc'),'a'),
                    ('spotify','play',unixepoch('2024-03-01','utc'),'b'),
                    ('vinyl','play',unixepoch('2025-01-01','utc'),NULL);",
            )?;
            Ok(())
        })
        .unwrap();
    let (_, combined) = get(&server, "/api/stats?scope=combined&year=2024&account_id=a").await;
    assert_eq!(combined["activity"]["year"], 2024);
    assert_eq!(
        combined["activity"]["days"],
        json!([{"day":"2024-02-29","plays":2}])
    );
    let (_, spotify) = get(&server, "/api/stats?scope=spotify&year=2024&account_id=b").await;
    assert_eq!(
        spotify["activity"]["days"],
        json!([{"day":"2024-03-01","plays":1}])
    );
    let (_, all) = get(&server, "/api/stats?scope=combined&year=2024").await;
    assert_eq!(all["activity"]["days"].as_array().unwrap().len(), 2);
    let (_, default) = get(&server, "/api/stats").await;
    assert_eq!(
        default["activity"]["year"],
        chrono::Datelike::year(&chrono::Local::now())
    );
}

#[tokio::test]
async fn stats_filters() {
    let (_tmp, server) = app().await;
    let vinyl = Track {
        artist: "Vinyl group".into(),
        title: "Track one".into(),
        album: Some("Record".into()),
        genre: Some("Rock".into()),
        ..Default::default()
    };
    let spotify = Track {
        artist: "Streaming group".into(),
        title: "Track two".into(),
        album: Some("Stream".into()),
        track_id: Some("spotify:unique-track".into()),
        ..Default::default()
    };
    server.db.record_play(Mode::Vinyl, &vinyl, true).unwrap();
    server
        .db
        .record_play(Mode::Spotify, &spotify, false)
        .unwrap();
    let (_, v) = get(&server, "/api/stats?scope=vinyl").await;
    let (_, s) = get(&server, "/api/stats?scope=spotify").await;
    let (_, combined) = get(&server, "/api/stats?scope=combined").await;
    assert_eq!(v["top_songs"].as_array().unwrap().len(), 1);
    assert_eq!(v["top_songs"][0]["title"], "Track one");
    assert_eq!(s["top_songs"][0]["title"], "Track two");
    assert_eq!(combined["top_songs"].as_array().unwrap().len(), 2);
    let (_, events) = get(&server, "/api/stats/events?scope=combined").await;
    let current_year = chrono::Datelike::year(&chrono::Local::now());
    assert_eq!(events["legacy_year"], current_year);
    let (_, years) = get(&server, "/api/stats/years").await;
    assert!(
        years["years"]
            .as_array()
            .unwrap()
            .contains(&json!(current_year))
    );
    server
        .db
        .with(|c| {
            c.execute(
                "UPDATE meta SET value='2019' WHERE key='annual_seed_vinyl_v1'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    let (_, legacy) = get(&server, "/api/stats/events?scope=vinyl").await;
    assert_eq!(legacy["legacy_year"], 2019);
    assert!(legacy["note"].as_str().unwrap().contains("2019"));
    assert!(events["events"].as_array().unwrap().len() >= 2);
    assert_eq!(
        get(&server, "/api/stats?year=2000").await.1["top_songs"],
        json!([])
    );
    for uri in [
        "/api/stats?scope=invalid",
        "/api/stats?year=20x6",
        "/api/stats?year=1999",
    ] {
        assert_eq!(get(&server, uri).await.0, StatusCode::BAD_REQUEST);
    }
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn log_lifecycle() {
    let (_tmp, server) = app().await;
    let baseline = get(&server, "/api/logs/summary").await.1["unread"]
        .as_i64()
        .unwrap();
    server.db.log("WARNING", "unique diagnostic warning");
    server.db.log("ERROR", "unique diagnostic error");
    let (_, issues) = get(&server, "/api/logs?level=issues&limit=100&search=unique").await;
    assert_eq!(issues["entries"].as_array().unwrap().len(), 2);
    let first_id = issues["entries"][0]["id"].as_i64().unwrap();
    let (_, errors) = get(&server, "/api/logs?level=errors&search=unique").await;
    assert_eq!(errors["entries"].as_array().unwrap().len(), 1);
    assert_eq!(errors["entries"][0]["message"], "unique diagnostic error");
    let (_, next) = get(
        &server,
        &format!("/api/logs?level=issues&after={first_id}&search=unique"),
    )
    .await;
    assert_eq!(next["entries"].as_array().unwrap().len(), 1);
    assert_eq!(
        get(&server, "/api/logs?level=invalid").await.0,
        StatusCode::BAD_REQUEST
    );
    assert!(
        get(&server, "/api/logs/summary").await.1["unread"]
            .as_i64()
            .unwrap()
            >= baseline + 2
    );
    assert_eq!(
        post(&server, "/api/logs/clear", json!({})).await.0,
        StatusCode::OK
    );
    assert_eq!(get(&server, "/api/logs/summary").await.1["unread"], 0);
    assert_eq!(
        get(&server, "/api/logs?level=issues&search=unique").await.1["entries"],
        json!([])
    );
    assert_eq!(
        get(&server, "/api/logs?level=issues&history=1&search=unique")
            .await
            .1["entries"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejects_unsafe_requests() {
    let (_tmp, server) = app().await;
    for headers in [
        [("host", "attacker.example")],
        [("origin", "https://attacker.example")],
        [("sec-fetch-site", "cross-site")],
    ] {
        let (status, _) = request(
            &server,
            "POST",
            "/api/config",
            Some(json!({"audio":{"sample_seconds":8}})),
            &headers,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
    assert_eq!(
        request(
            &server,
            "POST",
            "/api/config",
            Some(json!({})),
            &[("content-type", "text/plain")]
        )
        .await
        .0,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert_eq!(
        post(&server, "/api/ha/music_mode/on", json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_ne!(
        get(&server, "/api/config").await.1["audio"]["sample_seconds"].as_f64(),
        Some(8.0)
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn sse_shutdown() {
    let (_tmp, server) = app().await;
    let response = router(server.clone())
        .oneshot(
            Request::builder()
                .uri("/api/events")
                .header("host", "localhost:5000")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CONTENT_TYPE],
        "text/event-stream"
    );
    let mut body = response.into_body();
    let frame = tokio::time::timeout(std::time::Duration::from_secs(3), body.frame())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(String::from_utf8_lossy(frame.data_ref().unwrap()).contains("event: status"));
    server.shutdown().await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while body.frame().await.is_some() {}
    })
    .await
    .expect("SSE must close on shutdown");
    assert!(server.tasks.is_empty());
}

#[tokio::test]
async fn library_delete() {
    let (_tmp, server) = app().await;
    let song = Track {
        artist: "Band".into(),
        title: "False hit".into(),
        album: Some("Album".into()),
        ..Default::default()
    };
    let other = Track {
        artist: "Band".into(),
        title: "Valid hit".into(),
        album: Some("Album".into()),
        ..Default::default()
    };
    server.db.record_play(Mode::Vinyl, &song, false).unwrap();
    server.db.record_play(Mode::Vinyl, &other, false).unwrap();
    server.db.record_play(Mode::Vinyl, &other, false).unwrap();
    let (_, search) = get(&server, "/api/stats/search?scope=vinyl&type=song&q=false").await;
    let entries = search["items"][0]["delete_entries"].clone();
    assert_eq!(entries[0]["source"], "vinyl");
    assert_eq!(
        post(&server, "/api/stats/song/delete", json!({"entries":[]}))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (status, result) = post(
        &server,
        "/api/stats/song/delete",
        json!({"entries":entries}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["removed_plays"], 1);
    assert_eq!(
        get(&server, "/api/stats?scope=vinyl").await.1["top_artists"][0]["count"],
        2
    );
    assert_eq!(
        get(&server, "/api/stats/search?scope=vinyl&type=song&q=false")
            .await
            .1["total"],
        0
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn history_edit() {
    let (_tmp, server) = app().await;
    assert_eq!(get(&server, "/recent.html").await.0, StatusCode::OK);
    assert_eq!(
        get(&server, "/library.html?q=Echoes").await.0,
        StatusCode::TEMPORARY_REDIRECT
    );
    let track = Track {
        artist: "Test artist".into(),
        title: "A track".into(),
        album: Some("Test album".into()),
        cover_url: Some("https://example.org/art.jpg".into()),
        ..Default::default()
    };
    for _ in 0..3 {
        server.db.record_play(Mode::Vinyl, &track, false).unwrap();
    }
    server
        .db
        .seconds(Mode::Vinyl, Some(&track.key(Mode::Vinyl)), 150., false)
        .unwrap();
    let (_, past) = get(&server, "/api/stats/recent?year=2000").await;
    assert_eq!(past["items"], serde_json::json!([]));
    let year = chrono::Local::now().format("%Y").to_string();
    let url = format!("/api/stats/recent?scope=vinyl&limit=2&year={year}");
    let (status, recent) = get(&server, &url).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(recent["items"].as_array().unwrap().len(), 2);
    assert_eq!(recent["has_more"], true);
    assert_eq!(
        recent["items"][0]["cover_url"],
        "https://example.org/art.jpg"
    );
    assert!(
        get(&server, "/api/stats/recent?scope=invalid")
            .await
            .0
            .is_client_error()
    );

    let (_, found) = get(
        &server,
        "/api/stats/search?scope=vinyl&type=song&q=A%20track",
    )
    .await;
    let edit = json!({"entries":found["items"][0]["delete_entries"],
        "expected_count":3,"new_count":1,"year":null});
    assert_eq!(
        post(&server, "/api/stats/song/edit", edit.clone()).await.0,
        StatusCode::OK
    );
    assert_eq!(
        get(&server, "/api/stats/recent?scope=vinyl").await.1["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        get(&server, "/api/stats?scope=vinyl").await.1["top_songs"][0]["count"],
        1
    );
    // 150 recorded seconds / 3 plays * 1 remaining play = 50 seconds.
    // The public total_minutes_listened is intentionally an integer of full minutes.
    assert_eq!(
        get(&server, "/api/stats?scope=vinyl").await.1["total_minutes_listened"],
        0
    );
    let lifetime = server
        .db
        .query("SELECT total_seconds FROM listening_totals WHERE id=1", [])
        .unwrap();
    assert!((lifetime[0]["total_seconds"].as_f64().unwrap() - 50.0).abs() < 0.001);
    let yearly = server
        .db
        .query(
            "SELECT seconds FROM yearly_usage WHERE source='vinyl' AND kind='listening'",
            [],
        )
        .unwrap();
    assert!((yearly[0]["seconds"].as_f64().unwrap() - 50.0).abs() < 0.001);
    // A submitted stale counter or a request to increase it cannot change history.
    assert_eq!(
        post(&server, "/api/stats/song/edit", edit).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&server, "/api/stats?scope=vinyl").await.1["top_songs"][0]["count"],
        1
    );
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn update_requires_token() {
    let (tmp, server) = app().await;
    let dir = tmp.path().join(".web-update");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("token"), "a".repeat(64)).unwrap();
    let (status, progress) = get(&server, "/api/update/progress").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(progress["state"], "idle");
    let body = json!({"commit":"b".repeat(40)});
    assert_eq!(
        post(&server, "/api/update/install", body.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, _) = request(
        &server,
        "POST",
        "/api/update/install",
        Some(body),
        &[
            ("content-type", "application/json"),
            ("x-vinylpi-update-token", "wrong"),
        ],
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(!dir.join("request").exists());
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejects_invalid_routes() {
    let (_tmp, server) = app().await;
    assert_eq!(get(&server, "/api/unknown").await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        post(&server, "/api/health", json!({})).await.0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(get(&server, "/api/source").await.1["mode"], "off");
    assert_eq!(
        get(&server, "/api/recognizer/start").await.0,
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(get(&server, "/api/source").await.1["mode"], "off");
    server.shutdown().await.unwrap();
}

#[tokio::test]
async fn rejects_invalid_payloads() {
    let (_tmp, server) = app().await;
    for (uri, body, expected) in [
        ("/api/source", "{broken".to_owned(), StatusCode::BAD_REQUEST),
        (
            "/api/pixoo/brightness",
            "{\"brightness\":101}".to_owned(),
            StatusCode::BAD_REQUEST,
        ),
        (
            "/api/source",
            "x".repeat(1024 * 1024 + 1),
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
    ] {
        let response = router(server.clone())
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(uri)
                    .header("host", "localhost:5000")
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), expected);
    }
    assert_eq!(get(&server, "/api/source").await.1["mode"], "off");
    server.shutdown().await.unwrap();
}
