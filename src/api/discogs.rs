use super::App;
use super::error::ApiResult;
use super::error::ensure_api;
use super::error::gateway;
use super::error::ok;
use crate::model::Mode;
use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use axum::Json;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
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
    ensure_api(
        app.engine.get_mode() != Mode::Spotify,
        "Switch to Vinyl or Off to choose a record",
    )?;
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
