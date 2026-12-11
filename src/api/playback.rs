use super::App;
use super::error::ApiResult;
use super::error::ok;
use super::request::parse_body;
use crate::model::Mode;
use axum::extract::Request;
use axum::extract::State;
use serde_json::{Value, json};
use std::sync::Arc;

#[derive(serde::Deserialize)]
struct ModeInput {
    mode: Mode,
}

pub(super) fn status_snapshot(mut status: Value, engine: &crate::engine::Engine) -> Value {
    status["selected_record"] = json!(engine.selected_record());
    status["server_time_ms"] = json!(chrono::Utc::now().timestamp_millis());
    status
}

pub(super) async fn status(State(app): State<Arc<App>>) -> ApiResult {
    ok(status_snapshot(
        app.engine.status.borrow().clone(),
        &app.engine,
    ))
}

pub(super) async fn source_get(State(app): State<Arc<App>>) -> ApiResult {
    ok(app.source()?)
}

pub(super) async fn source_update(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let body: ModeInput = parse_body(request).await?;
    let mode = body.mode;
    app.engine.set_mode(mode).await?;
    ok(app.source()?)
}

pub(super) async fn recognizer_status(State(app): State<Arc<App>>) -> ApiResult {
    ok(json!({"running":app.engine.get_mode()==Mode::Vinyl}))
}

async fn set_recognizer(app: Arc<App>, start: bool) -> ApiResult {
    let before = app.engine.get_mode();
    app.engine
        .set_mode(if start { Mode::Vinyl } else { Mode::Off })
        .await?;
    ok(
        json!({"ok":true,"started":start&&before!=Mode::Vinyl,"stopped":!start&&before==Mode::Vinyl,"running":app.engine.get_mode()==Mode::Vinyl}),
    )
}

pub(super) async fn recognizer_start(State(app): State<Arc<App>>) -> ApiResult {
    set_recognizer(app, true).await
}
pub(super) async fn recognizer_stop(State(app): State<Arc<App>>) -> ApiResult {
    set_recognizer(app, false).await
}
