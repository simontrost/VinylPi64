use super::App;
use super::error::ApiResult;
use super::error::gateway;
use super::error::ok;
use axum::extract::Query;
use axum::extract::State;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn lyrics(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    ok(app
        .metadata
        .lyrics(
            q.get("artist").map(String::as_str).unwrap_or(""),
            q.get("title").map(String::as_str).unwrap_or(""),
            q.get("album").map(String::as_str).unwrap_or(""),
            q.get("duration_ms").and_then(|v| v.parse::<i64>().ok()),
        )
        .await
        .map_err(gateway)?)
}

pub(super) async fn shazam_info(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    ok(app
        .metadata
        .shazam_info(
            q.get("track_id").map(String::as_str),
            q.get("artist_id").map(String::as_str),
        )
        .await
        .map_err(gateway)?)
}
