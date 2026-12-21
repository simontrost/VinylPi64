use super::App;
use super::error::ensure_api;
use super::error::gateway;
use super::error::ok;
use super::error::{ApiError, ApiResult, blocking};
use super::request::parse_body;
use crate::model::Mode;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use axum::Json;
use axum::extract::Path;
use axum::extract::State;
use axum::extract::{Query, Request};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn discogs_status(State(app): State<Arc<App>>) -> ApiResult {
    ok(app.discogs.status(&app.config.get())?)
}

pub(super) async fn discogs_connect(State(app): State<Arc<App>>) -> ApiResult {
    let v = app.discogs.get("/oauth/identity").await.map_err(gateway)?;
    let name = v["username"]
        .as_str()
        .context("Discogs account name missing")?;
    app.config
        .update(json!({"discogs":{"enabled":true,"username":name}}), false)?;
    ok(json!({"ok":true,"username":name}))
}

pub(super) async fn discogs_sync(State(app): State<Arc<App>>) -> ApiResult {
    ensure_api(
        !std::env::var("DISCOGS_API_TOKEN")
            .unwrap_or_default()
            .is_empty(),
        "Set DISCOGS_API_TOKEN in vinylpi.env",
    )?;
    let cfg = app
        .config
        .update(json!({"discogs":{"enabled":true}}), false)?;
    if app.discogs.status(&cfg)?["syncing"] == true {
        return ok(json!({"ok":true,"started":false}));
    };
    let d = app.discogs.clone();
    let db = app.db.clone();
    let cancel = app.cancel.clone();
    app.tasks.spawn(async move {
        if let Err(e) = d.sync(cfg, cancel).await {
            db.log("ERROR", &format!("Discogs sync failed: {e}"));
        }
    });
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({"ok":true,"started":true})),
    )
        .into_response())
}

pub(super) async fn discogs_folders(State(app): State<Arc<App>>) -> ApiResult {
    ok(app
        .discogs
        .folders(&app.config.get().discogs.username)
        .await
        .map_err(gateway)?)
}

pub(super) async fn discogs_random(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    ensure_api(
        app.engine.get_mode() != Mode::Spotify,
        "Switch to Vinyl or Off to choose a record",
    )?;
    let parse = |key: &str| -> Result<Option<i64>> {
        q.get(key)
            .map(|s| {
                let n = s.parse::<i64>()?;
                ensure!(n >= if key == "folder_id" { 0 } else { 1 }, "Invalid ID");
                Ok(n)
            })
            .transpose()
    };
    ok(app.discogs.random(
        parse("exclude_release_id")?,
        parse("folder_id")?.filter(|n| *n != 0),
    )?)
}

pub(super) async fn release_tracklist(
    State(app): State<Arc<App>>,
    Path(id): Path<String>,
) -> ApiResult {
    let id = id.parse::<i64>().map_err(anyhow::Error::from)?;
    ok(crate::prediction::resolved_tracklist(&app.discogs, &app.db, id).await?)
}

pub(super) async fn shelf_pressing(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    ensure_api(id > 0, "Invalid release ID")?;
    let expanded = query.get("details").is_some_and(|v| v == "1");
    let pressing = app
        .discogs
        .shelf_pressing(id, app.config.get().discogs.enabled, expanded)
        .await?
        .ok_or_else(|| {
            ApiError(
                StatusCode::NOT_FOUND,
                "Release is not in this collection".into(),
            )
        })?;
    ok(pressing)
}

#[derive(serde::Deserialize)]
struct Personal {
    rating: u8,
    notes: String,
    color: String,
}

pub(super) async fn save_personal(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult {
    let input: Personal = parse_body(request).await?;
    ensure_api(id > 0 && input.rating <= 5, "Invalid release or rating")?;
    ensure_api(input.notes.chars().count() <= 2000, "Notes too long")?;
    ensure_api(
        input.color.is_empty()
            || (input.color.len() == 7
                && input.color.starts_with('#')
                && input.color[1..].bytes().all(|b| b.is_ascii_hexdigit())),
        "Invalid vinyl color",
    )?;
    let db = app.db.clone();
    let changed = blocking(move || {
        db.with(|c| {
            Ok(c.execute(
                "INSERT OR REPLACE INTO record_preferences(release_id,rating,notes,color)
                 SELECT release_id,?,?,? FROM discogs_releases WHERE release_id=?",
                rusqlite::params![input.rating, input.notes, input.color, id],
            )?)
        })
    })
    .await?;
    ensure_api(changed == 1, "Release is not in this collection")?;
    ok(json!({"ok":true}))
}

pub(super) async fn discogs_collection(
    State(app): State<Arc<App>>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    let enabled = app.config.get().discogs.enabled;
    let discogs = app.discogs.clone();
    let (records, matches) = blocking(move || {
        let mut matches = Vec::new();
        if let Some(title) = query.get("track") {
            let artist = query.get("artist").map_or("", String::as_str);
            matches = discogs.db.query(
                "SELECT DISTINCT t.release_id FROM discogs_tracks t
                 WHERE t.normalized_title=?1 AND (?2='' OR t.normalized_artist=?2)",
                [
                    crate::discogs::normalized(title),
                    crate::discogs::normalized(artist),
                ],
            )?;
        }
        Ok((discogs.collection()?, matches))
    })
    .await?;
    ok(json!({"ok":true,"enabled":enabled,"records":records,"matches":matches}))
}

#[derive(serde::Deserialize)]
struct RecordInput {
    release_id: i64,
}

pub(super) async fn select_record(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let input: RecordInput = parse_body(request).await?;
    ensure_api(input.release_id > 0, "Invalid release ID")?;
    app.engine.select_record(input.release_id).await?;
    ok(json!({"ok":true}))
}

#[derive(serde::Deserialize)]
pub(super) struct SelectionQuery {
    selection_id: Option<i64>,
}

pub(super) async fn accept_record(
    State(app): State<Arc<App>>,
    Path(selection): Path<i64>,
) -> ApiResult {
    ensure_api(
        app.engine.acknowledge_record(selection),
        "Record selection changed",
    )?;
    ok(json!({"ok":true}))
}

pub(super) async fn clear_record(
    State(app): State<Arc<App>>,
    Query(query): Query<SelectionQuery>,
) -> ApiResult {
    app.engine.clear_record(query.selection_id).await?;
    ok(json!({"ok":true}))
}

// Fetch only on demand. Never chain a price lookup for every record at sync.
pub(super) async fn collection_value(State(app): State<Arc<App>>) -> ApiResult {
    let identity = app.discogs.get("/oauth/identity").await.map_err(gateway)?;
    let name = identity["username"].as_str().context("Missing username")?;
    let encoded: String = url::form_urlencoded::byte_serialize(name.as_bytes()).collect();
    let path = format!("/users/{encoded}/collection/value");
    let value = app.discogs.get(&path).await.map_err(gateway)?;
    ok(json!({
        "minimum": value["minimum"],
        "median": value["median"],
        "maximum": value["maximum"],
    }))
}

pub(super) async fn record_value(State(app): State<Arc<App>>, Path(id): Path<i64>) -> ApiResult {
    let found = app.db.query(
        "SELECT release_id FROM discogs_releases WHERE release_id=?",
        [id],
    )?;
    ensure_api(!found.is_empty(), "Release is not in this collection")?;
    let prices = format!("/marketplace/price_suggestions/{id}");
    let suggestions = app.discogs.get(&prices).await.map_err(gateway)?;
    ok(json!({"suggestions":suggestions}))
}

pub(super) async fn preview_add(State(app): State<Arc<App>>, Path(id): Path<i64>) -> ApiResult {
    ensure_api(id > 0, "Invalid release")?;
    let user = app.config.get().discogs.username;
    ok(app.discogs.preview_add(&user, id).await.map_err(gateway)?)
}

#[derive(serde::Deserialize)]
struct Addition {
    folder_id: i64,
    username: String,
}

pub(super) async fn add_release(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult {
    let input: Addition = parse_body(request).await?;
    ensure_api(id > 0 && input.folder_id > 0, "Invalid release or folder")?;
    let user = app.config.get().discogs.username;
    ensure_api(user == input.username, "Discogs account changed")?;
    ok(app
        .discogs
        .add_release(&user, id, input.folder_id)
        .await
        .map_err(gateway)?)
}

pub(super) async fn barcode(State(app): State<Arc<App>>, Path(code): Path<String>) -> ApiResult {
    ensure_api(
        matches!(code.len(), 8 | 12 | 13) && code.bytes().all(|b| b.is_ascii_digit()),
        "Invalid barcode",
    )?;
    let path = format!("/database/search?type=release&format=Vinyl&barcode={code}&per_page=50");
    let data = app.discogs.get(&path).await.map_err(gateway)?;
    let results = data["results"].as_array().context("Invalid response")?;
    let matches: Vec<_> = results
        .iter()
        .map(|r| {
            json!({
                "id": r["id"], "title": r["title"], "year": r["year"],
                "country": r["country"], "catalog": r["catno"],
                "thumb": r["thumb"], "cover": r["cover_image"],
                "formats": r["formats"],
                "format": r["format"], "master_id": r["master_id"],
            })
        })
        .collect();
    ok(json!({"results":matches,"total":data["pagination"]["items"]}))
}
