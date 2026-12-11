use crate::{db::Db, model::Track, net};
use anyhow::{Context, Result, ensure};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;
struct OAuthState {
    created: Instant,
    return_path: String,
    auto_enable: bool,
}
pub struct Spotify {
    client: reqwest::Client,
    db: Db,
    token: Mutex<HashMap<String, (String, Instant)>>,
    states: Mutex<HashMap<String, OAuthState>>,
}
fn env(k: &str) -> String {
    std::env::var(k).unwrap_or_default().trim().to_owned()
}
impl Spotify {
    pub fn new(client: reqwest::Client, db: Db) -> Self {
        Self {
            client,
            db,
            token: Mutex::new(HashMap::new()),
            states: Mutex::new(HashMap::new()),
        }
    }
    pub fn status(&self) -> Result<Value> {
        let accounts = self.db.query("SELECT account_id,spotify_user_id,display_name,external_url,connected_at FROM spotify_accounts WHERE refresh_token IS NOT NULL ORDER BY connected_at,account_id", [])?;
        let active = self.active_account()?;
        let account = accounts
            .iter()
            .find(|a| a["account_id"].as_str() == active.as_deref());
        let configured = !env("SPOTIFY_CLIENT_ID").is_empty()
            && !env("SPOTIFY_CLIENT_SECRET").is_empty()
            && !env("SPOTIFY_REDIRECT_URI").is_empty();
        Ok(
            json!({"ok":true,"configured":configured,"connected":account.is_some(),"account":account,"accounts":accounts,"active_account_id":active,"redirect_uri":env("SPOTIFY_REDIRECT_URI"),"missing": (["SPOTIFY_CLIENT_ID","SPOTIFY_CLIENT_SECRET","SPOTIFY_REDIRECT_URI"].iter().filter(|k|env(k).is_empty()).collect::<Vec<_>>())}),
        )
    }
    pub async fn auth_url(&self, settings: bool, force: bool) -> Result<Value> {
        ensure!(
            self.status()?["configured"] == true,
            "Set Spotify app credentials and SPOTIFY_REDIRECT_URI in vinylpi.env"
        );
        let state = format!(
            "{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        let mut states = self.states.lock().await;
        states.retain(|_, s| s.created.elapsed() < Duration::from_secs(600));
        ensure!(states.len() < 32, "Too many pending authorizations");
        states.insert(
            state.clone(),
            OAuthState {
                created: Instant::now(),
                return_path: if settings { "/settings.html" } else { "/" }.into(),
                auto_enable: !settings,
            },
        );
        let redirect = env("SPOTIFY_REDIRECT_URI");
        let mut u = url::Url::parse("https://accounts.spotify.com/authorize")?;
        u.query_pairs_mut().extend_pairs([
            ("client_id", env("SPOTIFY_CLIENT_ID")),
            ("response_type", "code".into()),
            ("redirect_uri", redirect.clone()),
            (
                "scope",
                "user-read-currently-playing user-read-playback-state user-read-private".into(),
            ),
            ("state", state),
            ("show_dialog", force.to_string()),
        ]);
        Ok(json!({"ok":true,"auth_url":u.to_string(),"redirect_uri":redirect}))
    }
    async fn exchange(&self, fields: &[(&str, &str)]) -> Result<Value> {
        net::json(
            self.client
                .post("https://accounts.spotify.com/api/token")
                .basic_auth(env("SPOTIFY_CLIENT_ID"), Some(env("SPOTIFY_CLIENT_SECRET")))
                .form(fields),
        )
        .await
        .context("Spotify authorization failed")
    }
    pub async fn callback(&self, state: &str, code: &str) -> Result<(String, bool)> {
        let s = self
            .states
            .lock()
            .await
            .remove(state)
            .context("Invalid OAuth state")?;
        ensure!(
            s.created.elapsed() < Duration::from_secs(600),
            "Expired OAuth state"
        );
        let redirect = env("SPOTIFY_REDIRECT_URI");
        let v = self
            .exchange(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &redirect),
            ])
            .await?;
        let refresh = v["refresh_token"]
            .as_str()
            .context("Spotify did not return refresh token")?;
        let access = v["access_token"]
            .as_str()
            .context("Spotify did not return access token")?;
        let user = net::json(
            self.client
                .get("https://api.spotify.com/v1/me")
                .bearer_auth(access),
        )
        .await?;
        let stable = user["account_id"].as_str().filter(|id| !id.is_empty());
        let username = user["id"].as_str().filter(|id| !id.is_empty());
        let identity = stable.or(username).context("Spotify account has no ID")?;
        let mut tokens = self.token.lock().await;
        let id = self.db.with(|c| {
            let tx = c.transaction()?;
            let existing: Option<String> = tx.query_row("SELECT account_id FROM spotify_accounts WHERE spotify_account_key=? OR (spotify_account_key IS NULL AND (spotify_user_id=? OR account_id=?)) ORDER BY spotify_account_key IS NULL LIMIT 1", params![stable,username,username], |r| r.get(0)).optional()?;
            let id = existing.unwrap_or_else(|| identity.to_owned());
            tx.execute("INSERT INTO spotify_accounts(account_id,refresh_token,spotify_account_key,spotify_user_id,display_name,external_url) VALUES(?,?,?,?,?,?) ON CONFLICT(account_id) DO UPDATE SET refresh_token=excluded.refresh_token,spotify_account_key=COALESCE(excluded.spotify_account_key,spotify_accounts.spotify_account_key),spotify_user_id=COALESCE(excluded.spotify_user_id,spotify_accounts.spotify_user_id),display_name=excluded.display_name,external_url=excluded.external_url", params![id,refresh,stable,username,user["display_name"].as_str(),user["external_urls"]["spotify"].as_str()])?;
            tx.execute("INSERT INTO meta(key,value) VALUES('spotify_active_account',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value WHERE NOT EXISTS(SELECT 1 FROM spotify_accounts WHERE account_id=meta.value AND refresh_token IS NOT NULL)", [&id])?;
            tx.commit()?;
            Ok(id)
        })?;
        tokens.insert(
            id,
            (
                access.to_owned(),
                Instant::now()
                    + Duration::from_secs(
                        v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60),
                    ),
            ),
        );
        Ok((s.return_path, s.auto_enable))
    }
    pub fn active_account(&self) -> Result<Option<String>> {
        self.db.with(|c| Ok(c.query_row("SELECT a.account_id FROM spotify_accounts a JOIN meta m ON m.key='spotify_active_account' AND m.value=a.account_id WHERE a.refresh_token IS NOT NULL", [], |r| r.get(0)).optional()?))
    }
    async fn access(&self, id: &str) -> Result<String> {
        let mut guard = self.token.lock().await;
        if let Some((token, until)) = guard.get(id)
            && *until > Instant::now()
        {
            return Ok(token.clone());
        }
        let refresh: String = self.db.with(|c| Ok(c.query_row("SELECT refresh_token FROM spotify_accounts WHERE account_id=? AND refresh_token IS NOT NULL", [id], |r| r.get(0)).optional()?))?.context("Spotify is not connected")?;
        let v = self
            .exchange(&[("grant_type", "refresh_token"), ("refresh_token", &refresh)])
            .await?;
        let access = v["access_token"]
            .as_str()
            .context("Missing access token")?
            .to_owned();
        if let Some(refresh) = v["refresh_token"].as_str() {
            self.db.with(|c| { c.execute("UPDATE spotify_accounts SET refresh_token=? WHERE account_id=? AND refresh_token IS NOT NULL", params![refresh,id])?; Ok(()) })?;
        }
        guard.insert(
            id.to_owned(),
            (
                access.clone(),
                Instant::now()
                    + Duration::from_secs(
                        v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60),
                    ),
            ),
        );
        Ok(access)
    }
    // Called only by the recognition engine, which cancels the outstanding poll first.
    pub async fn change_account(&self, id: &str, disconnect: bool) -> Result<bool> {
        let mut tokens = self.token.lock().await;
        let before = self.active_account()?;
        self.db.with(|c| {
            let tx = c.transaction()?;
            let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM spotify_accounts WHERE account_id=? AND refresh_token IS NOT NULL)", [id], |r| r.get(0))?;
            ensure!(exists, "Spotify account is not connected");
            if disconnect {
                tx.execute("UPDATE spotify_accounts SET refresh_token=NULL WHERE account_id=?", [id])?;
                if before.as_deref() == Some(id) {
                    tx.execute("DELETE FROM meta WHERE key='spotify_active_account'", [])?;
                    tx.execute("INSERT INTO meta(key,value) SELECT 'spotify_active_account',account_id FROM spotify_accounts WHERE refresh_token IS NOT NULL ORDER BY connected_at,account_id LIMIT 1", [])?;
                }
            } else {
                tx.execute("INSERT OR REPLACE INTO meta(key,value) VALUES('spotify_active_account',?)", [id])?;
            }
            tx.commit()?;
            Ok(())
        })?;
        if disconnect {
            tokens.remove(id);
        }
        Ok(before != self.active_account()?)
    }
    pub(crate) async fn album_tracks(&self, account: &str, album_id: &str) -> Result<Value> {
        ensure!(
            album_id.len() == 22 && album_id.bytes().all(|c| c.is_ascii_alphanumeric()),
            "Invalid Spotify album ID"
        );
        let mut access = self.access(account).await?;
        let mut refreshed = false;
        let mut offset = 0;
        let mut tracks = Vec::new();
        loop {
            let response = self
                .client
                .get(format!(
                    "https://api.spotify.com/v1/albums/{album_id}/tracks"
                ))
                .query(&[("limit", 50), ("offset", offset)])
                .bearer_auth(&access)
                .send()
                .await?;
            match response.status().as_u16() {
                401 if !refreshed => {
                    let mut tokens = self.token.lock().await;
                    if tokens
                        .get(account)
                        .is_some_and(|(token, _)| token == &access)
                    {
                        tokens.remove(account);
                    }
                    drop(tokens);
                    access = self.access(account).await?;
                    refreshed = true;
                    continue;
                }
                403 => anyhow::bail!("This Spotify account could not access the album tracklist"),
                429 => anyhow::bail!("Spotify is rate limiting requests. Try again shortly"),
                _ => {}
            }
            let page: Value = serde_json::from_slice(&net::bytes(response, 1024 * 1024).await?)?;
            let items = page["items"]
                .as_array()
                .context("Spotify album tracks missing")?;
            tracks.extend(items.iter().filter_map(album_track));
            if page["next"].is_null() {
                break;
            }
            offset += items.len();
            ensure!(
                !items.is_empty()
                    && page["total"]
                        .as_u64()
                        .is_some_and(|total| (offset as u64) < total),
                "Invalid Spotify album pagination"
            );
        }
        Ok(json!({"ok":true,"tracks":tracks}))
    }

    pub async fn current(&self) -> Result<Option<Track>> {
        let id = self.active_account()?.context("Spotify is not connected")?;
        let access = self.access(&id).await?;
        let response = self
            .client
            .get("https://api.spotify.com/v1/me/player/currently-playing")
            .bearer_auth(&access)
            .send()
            .await?;
        if response.status() == 204 {
            return Ok(None);
        };
        if response.status() == 401 {
            self.token.lock().await.remove(&id);
            anyhow::bail!("Spotify authorization expired; retrying refresh")
        };
        if response.status() == 429 {
            let retry = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(30)
                .clamp(1, 300);
            anyhow::bail!("Spotify rate limited; retry after {retry} seconds")
        };
        let v: Value = serde_json::from_slice(&net::bytes(response, 1024 * 1024).await?)?;
        if v["item"].is_null() || v["is_playing"].as_bool().is_none() {
            return Ok(None);
        };
        let t = &v["item"];
        let text = |p: &str| t.pointer(p).and_then(Value::as_str).map(str::to_owned);
        Ok(Some(Track {
            artist: artist_names(&t["artists"]),
            title: text("/name").context("Spotify track missing name")?,
            album: text("/album/name"),
            cover_url: text("/album/images/0/url"),
            track_id: text("/id"),
            artist_id: text("/artists/0/id"),
            duration_ms: t["duration_ms"].as_i64(),
            progress_ms: v["progress_ms"].as_i64(),
            spotify_url: text("/external_urls/spotify"),
            extra: serde_json::Map::from_iter([
                ("is_playing".to_owned(), v["is_playing"].clone()),
                ("spotify_account_id".to_owned(), json!(id)),
                ("spotify_album_id".to_owned(), json!(text("/album/id"))),
                (
                    "spotify_album_artist".to_owned(),
                    json!(artist_names(&t["album"]["artists"])),
                ),
                (
                    "spotify_album_track_count".to_owned(),
                    t["album"]["total_tracks"].clone(),
                ),
                ("spotify_disc_number".to_owned(), t["disc_number"].clone()),
                ("spotify_track_number".to_owned(), t["track_number"].clone()),
                (
                    "playback_observed_at".to_owned(),
                    json!(chrono::Utc::now().timestamp_millis()),
                ),
            ]),
            ..Default::default()
        }))
    }
}

fn artist_names(artists: &Value) -> String {
    artists
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|artist| artist["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn album_track(track: &Value) -> Option<Value> {
    let title = track["name"].as_str()?;
    Some(json!({
        "title": title,
        "artist": artist_names(&track["artists"]),
        "track_id": track["id"].as_str(),
        "disc_number": track["disc_number"].as_u64(),
        "track_number": track["track_number"].as_u64(),
        "duration_seconds": track["duration_ms"].as_u64().map(|ms| ms as f64 / 1000.),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_track_keeps_disc_position_and_exact_duration() {
        let row = album_track(&json!({
            "name":"Test song",
            "artists":[{"name":"Example Artist"},{"name":"Guest"}],
            "id":"some-track-id","disc_number":2,"track_number":1,"duration_ms":217495
        }));
        assert_eq!(
            row,
            Some(json!({
                "title":"Test song","artist":"Example Artist, Guest",
                "track_id":"some-track-id","disc_number":2,"track_number":1,"duration_seconds":217.495
            }))
        );
        assert!(album_track(&Value::Null).is_none());
    }

    #[tokio::test]
    async fn manual_account_selection_survives_disconnect_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        let db = Db::open(&path).unwrap();
        db.with(|c| {
            c.execute_batch("INSERT INTO spotify_accounts(account_id,refresh_token) VALUES('a','token-a'),('b','token-b'); INSERT INTO meta(key,value) VALUES('spotify_active_account','a');")?;
            Ok(())
        }).unwrap();
        let spotify = Spotify::new(reqwest::Client::new(), db.clone());
        assert_eq!(spotify.active_account().unwrap().as_deref(), Some("a"));
        assert!(spotify.change_account("b", false).await.unwrap());
        assert!(!spotify.change_account("b", false).await.unwrap());
        assert!(spotify.change_account("unknown", false).await.is_err());
        assert_eq!(spotify.active_account().unwrap().as_deref(), Some("b"));
        assert!(!spotify.change_account("a", true).await.unwrap());
        let reopened = Spotify::new(reqwest::Client::new(), Db::open(&path).unwrap());
        assert_eq!(reopened.active_account().unwrap().as_deref(), Some("b"));
        assert!(reopened.change_account("b", true).await.unwrap());
        assert!(reopened.active_account().unwrap().is_none());
        assert_eq!(reopened.status().unwrap()["accounts"], json!([]));
    }
}
