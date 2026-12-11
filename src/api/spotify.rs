use super::App;
use super::error::ApiResult;
use super::error::ok;
use super::error::{ensure_api, gateway};
use crate::model::Mode;
use anyhow::Context;
use axum::extract::State;
use axum::extract::{Path, Query};
use axum::response::IntoResponse;
use axum::response::Redirect;
use std::collections::HashMap;
use std::sync::Arc;

pub(super) async fn spotify_status(State(app): State<Arc<App>>) -> ApiResult {
    ok(app.spotify.status()?)
}

pub(super) async fn spotify_album_tracks(
    State(app): State<Arc<App>>,
    Path(album_id): Path<String>,
) -> ApiResult {
    ensure_api(
        app.engine.get_mode() == Mode::Spotify,
        "Spotify mode is inactive",
    )?;
    let account = {
        let status = app.engine.status.borrow();
        ensure_api(
            status["spotify_album_id"].as_str() == Some(album_id.as_str()),
            "Spotify album changed or is unavailable",
        )?;
        status["spotify_account_id"]
            .as_str()
            .context("Spotify account is unavailable")?
            .to_owned()
    };
    ensure_api(
        app.spotify.active_account()?.as_deref() == Some(account.as_str()),
        "Spotify account changed",
    )?;
    ok(app
        .spotify
        .album_tracks(&account, &album_id)
        .await
        .map_err(gateway)?)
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

#[derive(serde::Deserialize)]
pub(super) struct AccountInput {
    account_id: String,
}

pub(super) async fn spotify_select(
    State(app): State<Arc<App>>,
    request: axum::extract::Request,
) -> ApiResult {
    let body: AccountInput = super::request::parse_body(request).await?;
    app.engine
        .change_spotify_account(body.account_id, false)
        .await?;
    ok(app.source()?)
}

pub(super) async fn spotify_disconnect(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let id = q
        .get("account_id")
        .cloned()
        .or(app.spotify.active_account()?)
        .context("Spotify is not connected")?;
    app.engine.change_spotify_account(id, true).await?;
    ok(app.spotify.status()?)
}
