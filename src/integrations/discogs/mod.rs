mod addition;
mod collection;
mod enrichment;
mod matching;
mod parsing;
mod tracklist;
pub(crate) use collection::SelectedRecord;
pub use matching::normalized;
use matching::*;
pub use parsing::side_flip_target;
use parsing::*;
#[cfg(test)]
mod tests;

use crate::{config::Config, db::Db, model::Track, net};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub struct Discogs {
    client: reqwest::Client,
    pub db: Db,
    sync: Mutex<()>,
    rate: Mutex<tokio::time::Instant>,
}
impl Discogs {
    pub fn new(client: reqwest::Client, db: Db) -> Self {
        Self {
            client,
            db,
            sync: Mutex::new(()),
            rate: Mutex::new(tokio::time::Instant::now()),
        }
    }
    pub async fn get(&self, path: &str) -> Result<Value> {
        self.send(reqwest::Method::GET, path).await
    }

    async fn send(&self, method: reqwest::Method, path: &str) -> Result<Value> {
        let token = std::env::var("DISCOGS_API_TOKEN").unwrap_or_default();
        ensure!(
            !token.trim().is_empty(),
            "Set DISCOGS_API_TOKEN in vinylpi.env"
        );
        let mut last = self.rate.lock().await;
        tokio::time::sleep_until(*last).await;
        *last = tokio::time::Instant::now() + Duration::from_millis(1100);
        let r = self
            .client
            .request(method, format!("https://api.discogs.com{path}"))
            .header("Authorization", format!("Discogs token={token}"))
            .send()
            .await?;
        ensure!(
            r.status() != 429,
            "Discogs rate limit reached; retry sync later"
        );
        Ok(serde_json::from_slice(
            &net::bytes(r, 8 * 1024 * 1024).await?,
        )?)
    }
    pub fn status(&self, cfg: &Config) -> Result<Value> {
        let mut v = self
            .db
            .query("SELECT * FROM discogs_sync_state WHERE id=1", [])?
            .into_iter()
            .next()
            .unwrap_or(json!({}));
        let token_configured = !std::env::var("DISCOGS_API_TOKEN")
            .unwrap_or_default()
            .trim()
            .is_empty();
        let releases_count = self
            .db
            .query("SELECT count(*) n FROM discogs_releases", [])?;
        let tracks_count = self.db.query("SELECT count(*) n FROM discogs_tracks", [])?;
        let sync_status = v.get("status").cloned().unwrap_or(Value::Null);
        v["ok"] = json!(true);
        v["enabled"] = json!(cfg.discogs.enabled);
        v["token_configured"] = json!(token_configured);
        // The settings UI reads `connected`; the old endpoint omitted this field.
        v["connected"] = json!(token_configured);
        v["username"] = json!(&cfg.discogs.username);
        v["syncing"] = json!(self.sync.try_lock().is_err());
        v["sync_status"] = sync_status;
        // Use the actual database counts, including imported Python collections.
        v["collection_releases"] = releases_count[0]["n"].clone();
        v["releases_count"] = releases_count[0]["n"].clone();
        v["tracks_count"] = tracks_count[0]["n"].clone();
        Ok(v)
    }
    pub async fn folders(&self, username: &str) -> Result<Value> {
        let local = self.local_folders()?;
        if !username.is_empty() {
            let cache_key = format!("discogs-folders:{username}");
            if self.db.cache(&cache_key)?.is_none() {
                let user =
                    url::form_urlencoded::byte_serialize(username.as_bytes()).collect::<String>();
                if let Ok(v) = self.get(&format!("/users/{user}/collection/folders")).await {
                    self.db.with(|c|{let tx=c.transaction()?;for f in v["folders"].as_array().into_iter().flatten(){tx.execute("INSERT OR REPLACE INTO discogs_folders(folder_id,username,name,fetched_at) VALUES(?,?,?,?)",params![f["id"].as_i64(),username,f["name"].as_str(),chrono::Utc::now().timestamp()])?;}tx.commit()?;Ok(())})?;
                    self.db.put_cache(&cache_key, &json!(true), 86400)?;
                    return Ok(json!({"ok":true,"folders":self.local_folders()?}));
                }
            }
        }
        Ok(json!({"ok":true,"folders":local}))
    }
    fn local_folders(&self) -> Result<Vec<Value>> {
        let mut folders = self.db.query(
            "SELECT 0 id,'All records' name,COUNT(*) count FROM discogs_releases",
            [],
        )?;
        folders.extend(self.db.query("SELECT r.folder_id id,COALESCE(f.name,'Folder '||r.folder_id) name,COUNT(*) count FROM discogs_releases r LEFT JOIN discogs_folders f ON r.folder_id=f.folder_id WHERE r.folder_id!=0 GROUP BY r.folder_id ORDER BY name",[])?);
        Ok(folders)
    }
    pub fn random(&self, exclude: Option<i64>, folder: Option<i64>) -> Result<Value> {
        let query = "SELECT *,release_id AS id,'https://www.discogs.com/release/'||release_id url FROM discogs_releases WHERE (? IS NULL OR folder_id=?) AND (? IS NULL OR release_id!=?) ORDER BY RANDOM() LIMIT 1";
        let mut found = self
            .db
            .query(query, params![folder, folder, exclude, exclude])?;
        if found.is_empty() && exclude.is_some() {
            found = self.db.query(
                query,
                params![folder, folder, Option::<i64>::None, Option::<i64>::None],
            )?;
        }
        if let Some(release) = found.first_mut() {
            release["collection_count"] = self.db.query(
                "SELECT COUNT(*) n FROM discogs_releases WHERE ? IS NULL OR folder_id=?",
                params![folder, folder],
            )?[0]["n"]
                .clone();
        }
        Ok(json!({"ok":true,"release":found.first()}))
    }
}
