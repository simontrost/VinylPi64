use axum::{
    Json,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

pub struct ApiError(pub(super) StatusCode, pub(super) String);
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        if e.downcast_ref::<rusqlite::Error>().is_some()
            || e.downcast_ref::<tokio::task::JoinError>().is_some()
        {
            tracing::error!(error = %e, "Internal operation failed");
            return Self(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal operation failed".into(),
            );
        }
        Self(StatusCode::BAD_REQUEST, e.to_string())
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"ok":false,"error":self.1}))).into_response()
    }
}
pub(super) type ApiResult = std::result::Result<Response, ApiError>;
pub(super) fn ok(v: impl serde::Serialize) -> ApiResult {
    Ok(Json(v).into_response())
}
pub(super) fn gateway(e: anyhow::Error) -> ApiError {
    ApiError(StatusCode::BAD_GATEWAY, e.to_string())
}
pub(super) fn binary(data: Vec<u8>, mime: &'static str) -> ApiResult {
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        data,
    )
        .into_response())
}

pub(super) fn ensure_api(condition: bool, message: &str) -> std::result::Result<(), ApiError> {
    if condition {
        Ok(())
    } else {
        Err(ApiError(StatusCode::BAD_REQUEST, message.into()))
    }
}

pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(anyhow::Error::from)?
        .map_err(ApiError::from)
}
