use super::error::ApiError;
use axum::{extract::Request, http::StatusCode};
use serde::de::DeserializeOwned;

/// The dashboard accepts an empty request body for optional JSON parameters.
pub(super) async fn parse_body<T: DeserializeOwned>(request: Request) -> Result<T, ApiError> {
    let bytes = axum::body::to_bytes(request.into_body(), 1024 * 1024)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Request body exceeds 1 MiB or cannot be read".into(),
            )
        })?;
    let payload = if bytes.is_empty() {
        b"{}".as_slice()
    } else {
        bytes.as_ref()
    };
    serde_json::from_slice(payload).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))
}
