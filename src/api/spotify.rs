use super::App;
use super::error::ApiResult;
use super::error::gateway;
use super::error::ok;
use crate::model::Mode;
use anyhow::Context;
use axum::extract::Query;
use axum::extract::State;
use axum::response::IntoResponse;
use axum::response::Redirect;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn spotify_status(State(app): State<Arc<App>>) -> ApiResult {
    ok(app.spotify.status()?)
}

pub(super) async fn spotify_auth_url(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    ok(app
        .spotify
        .auth_url(
            q.get("return_to").is_some_and(|v| v == "settings"),
            q.get("force").is_some_and(|v| v == "1" || v == "true"),
        )
        .await?)
}

pub(super) async fn spotify_callback(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let state = q.get("state").context("Missing OAuth state")?;
    let code = q.get("code").context("Spotify authorization cancelled")?;
    let (path, enable) = app.spotify.callback(state, code).await.map_err(gateway)?;
    if enable {
        app.engine.set_mode(Mode::Spotify).await?;
    }
    Ok(Redirect::to(&format!("{path}?spotify=connected")).into_response())
}

pub(super) async fn spotify_disconnect(State(app): State<Arc<App>>) -> ApiResult {
    if app.engine.get_mode() == Mode::Spotify {
        app.engine.set_mode(Mode::Off).await?;
    }
    app.spotify.disconnect().await?;
    ok(app.spotify.status()?)
}
