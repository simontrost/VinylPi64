use super::{
    App,
    error::{ApiError, ApiResult, gateway, ok},
};
use crate::model::Mode;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde_json::json;
use std::sync::Arc;
use subtle::ConstantTimeEq;

enum Action {
    Mode(Mode),
    Power(bool),
}

async fn apply(app: Arc<App>, headers: HeaderMap, action: Action) -> ApiResult {
    let expected = std::env::var("VINYLPI_API_TOKEN").unwrap_or_default();
    let supplied = headers
        .get("X-Api-Token")
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if expected.is_empty() || !bool::from(expected.as_bytes().ct_eq(supplied.as_bytes())) {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "Invalid API token".into(),
        ));
    }
    let started = match action {
        Action::Mode(mode) => {
            app.engine.set_mode(mode).await?;
            mode == Mode::Vinyl
        }
        Action::Power(on) => {
            app.display
                .pixoo
                .command(
                    json!({"Command":"Channel/SetBrightness","Brightness":if on {100} else {0}}),
                )
                .await
                .map_err(gateway)?;
            on
        }
    };
    ok(json!({"ok":true,"started":started,"stopped":!started}))
}

pub(super) async fn mode_on(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult {
    apply(app, headers, Action::Mode(Mode::Vinyl)).await
}
pub(super) async fn mode_off(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult {
    apply(app, headers, Action::Mode(Mode::Off)).await
}
pub(super) async fn power_on(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult {
    apply(app, headers, Action::Power(true)).await
}
pub(super) async fn power_off(State(app): State<Arc<App>>, headers: HeaderMap) -> ApiResult {
    apply(app, headers, Action::Power(false)).await
}
