use super::App;
use super::error::ApiResult;
use super::error::{blocking, ok};
use super::request::parse_body;
use axum::extract::Request;
use axum::extract::State;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;

pub(super) async fn config_get(State(app): State<Arc<App>>) -> ApiResult {
    ok(app.config.get().public())
}

pub(super) async fn config_update(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: Value = parse_body(request).await?;
    let config = app.config.clone();
    blocking(move || config.update(body, false)).await?;
    app.display.refresh();
    ok(json!({"ok":true,"display_refresh_requested":true}))
}

pub(super) async fn config_reset(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: Value = parse_body(request).await?;
    let config = app.config.clone();
    blocking(move || config.update(body, true)).await?;
    app.display.refresh();
    ok(json!({"ok":true,"display_refresh_requested":true}))
}
