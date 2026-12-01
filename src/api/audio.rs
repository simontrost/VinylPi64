use super::App;
use super::error::ApiError;
use super::error::ApiResult;
use super::error::{blocking, ok};
use super::request::parse_body;
use crate::model::Mode;
use axum::extract::Request;
use axum::extract::State;
use axum::http::StatusCode;
use serde_json::json;
use std::sync::Arc;

#[derive(serde::Deserialize)]
struct MeasureInput {
    session: String,
    seconds: u64,
}

#[derive(serde::Deserialize)]
struct SessionInput {
    session: String,
}

pub(super) async fn audio_calibration_start(State(app): State<Arc<App>>) -> ApiResult {
    if !cfg!(target_os = "linux") {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "Audio calibration requires Linux/ALSA".into(),
        ));
    }
    let id = app.engine.audio_service.start_calibration()?;
    if let Err(e) = app.engine.set_mode(Mode::Off).await {
        app.engine.audio_service.end_calibration(id);
        return Err(e.into());
    }
    ok(json!({"ok":true,"session":id.to_string()}))
}

pub(super) async fn audio_calibration_measure(
    State(app): State<Arc<App>>,
    request: Request,
) -> ApiResult {
    let body: MeasureInput = parse_body(request).await?;
    let id = uuid::Uuid::parse_str(&body.session).map_err(anyhow::Error::from)?;
    let seconds = body.seconds;
    let cfg = app.config.get();
    let levels = app
        .engine
        .audio_service
        .measure(id, &cfg.audio, seconds)
        .await?;
    // Reject measurements if the audio input was changed during the step.
    let current = app.config.get();
    if current.audio.device_name_contains != cfg.audio.device_name_contains
        || current.audio.sample_rate != cfg.audio.sample_rate
        || current.audio.channels != cfg.audio.channels
    {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Audio input changed; repeat calibration".into(),
        ));
    }
    ok(
        json!({"ok":true,"levels":levels,"device":cfg.audio.device_name_contains,"sample_rate":cfg.audio.sample_rate,"channels":cfg.audio.channels}),
    )
}

pub(super) async fn audio_calibration_end(
    State(app): State<Arc<App>>,
    request: Request,
) -> ApiResult {
    let body: SessionInput = parse_body(request).await?;
    let id = uuid::Uuid::parse_str(&body.session).map_err(anyhow::Error::from)?;
    app.engine.audio_service.end_calibration(id);
    ok(json!({"ok":true}))
}

pub(super) async fn audio_devices() -> ApiResult {
    ok(
        json!({"ok":true,"devices":blocking(crate::audio::devices).await.map_err(|e|ApiError(StatusCode::SERVICE_UNAVAILABLE,e.1))?}),
    )
}
