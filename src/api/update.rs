use super::App;
use super::error::ApiError;
use super::error::ApiResult;
use super::error::gateway;
use super::error::ok;
use super::request::parse_body;
use axum::extract::Request;
use axum::extract::State;
use axum::http::StatusCode;
use std::sync::Arc;

#[derive(serde::Deserialize)]
struct UpdateInput {
    commit: String,
}

pub(super) async fn installed_notes(State(app): State<Arc<App>>) -> ApiResult {
    let notes = crate::web_update::installed_notes(&app).await;
    ok(notes.map_err(gateway)?)
}

pub(super) async fn update_status(State(app): State<Arc<App>>) -> ApiResult {
    ok(crate::web_update::status(&app).await.map_err(gateway)?)
}

pub(super) async fn update_progress(State(app): State<Arc<App>>) -> ApiResult {
    ok(crate::web_update::progress(&app.data)?)
}

pub(super) async fn update_install(State(app): State<Arc<App>>, request: Request) -> ApiResult {
    let headers = request.headers().clone();
    if !crate::web_update::authorized(&app.data, &headers) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Invalid update token".into(),
        ));
    }
    let body: UpdateInput = parse_body(request).await?;
    let commit = body.commit.as_str();
    ok(crate::web_update::install(&app, commit).await?)
}
