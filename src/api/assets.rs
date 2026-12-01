use super::App;
use super::error::ApiError;
use super::error::ApiResult;
use super::error::binary;
use super::error::{blocking, ok};
use crate::uploads;
use axum::extract::Multipart;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn upload_file(
    State(app): State<Arc<App>>,
    Path(path): Path<String>,
) -> ApiResult {
    let root = app.root.join("assets/fallback");
    let file = path.clone();
    let bytes = blocking(move || uploads::read(&root, &file)).await?;
    let mime = if path.to_lowercase().ends_with(".png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    binary(bytes, mime)
}
async fn multipart(app: Arc<App>, mut m: Multipart, font: bool, k: &str) -> ApiResult {
    while let Some(field) = m.next_field().await.map_err(anyhow::Error::from)? {
        if field.name() != Some("file") {
            continue;
        };
        let filename = field.file_name().unwrap_or("").to_owned();
        let bytes = field.bytes().await.map_err(anyhow::Error::from)?;
        let root = app.root.clone();
        let k = k.to_owned();
        let v = tokio::task::spawn_blocking(move || {
            uploads::upload(&root, &bytes, &filename, font, &k)
        })
        .await
        .map_err(anyhow::Error::from)??;
        return ok(v);
    }
    Err(ApiError(StatusCode::BAD_REQUEST, "No file field".into()))
}
pub(super) async fn upload_font(State(app): State<Arc<App>>, m: Multipart) -> ApiResult {
    multipart(app, m, true, "normal").await
}
pub(super) async fn upload_image(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
    m: Multipart,
) -> ApiResult {
    multipart(
        app,
        m,
        false,
        q.get("kind").map(String::as_str).unwrap_or("normal"),
    )
    .await
}

pub(super) async fn fallback_images(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    ok(uploads::images(
        &app.root,
        &app.config,
        q.get("kind").map(String::as_str).unwrap_or("normal"),
    )?)
}

pub(super) async fn fonts(State(app): State<Arc<App>>) -> ApiResult {
    ok(uploads::fonts(&app.root, &app.config)?)
}

pub(super) async fn font_preview(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
) -> ApiResult {
    binary(uploads::font_preview(&app.root, &name)?, "image/png")
}

pub(super) async fn font_file(State(app): State<Arc<App>>, Path(name): Path<String>) -> ApiResult {
    binary(
        uploads::read(&app.root.join("assets/fonts"), &name)?,
        "font/ttf",
    )
}

pub(super) async fn delete_font(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
) -> ApiResult {
    let font = true;

    let state = app.clone();
    blocking(move || uploads::delete(&state.root, &state.config, &name, font)).await?;
    app.display.refresh();
    ok(json!({"ok":true}))
}

pub(super) async fn delete_image(
    State(app): State<Arc<App>>,
    Path(name): Path<String>,
) -> ApiResult {
    let font = false;

    let state = app.clone();
    blocking(move || uploads::delete(&state.root, &state.config, &name, font)).await?;
    app.display.refresh();
    ok(json!({"ok":true}))
}
