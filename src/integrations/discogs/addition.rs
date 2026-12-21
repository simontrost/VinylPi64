use super::*;

fn user_path(user: &str) -> Result<String> {
    ensure!(!user.trim().is_empty(), "Connect Discogs in Settings first");
    let name = url::form_urlencoded::byte_serialize(user.as_bytes()).collect::<String>();
    Ok(format!("/users/{name}/collection"))
}

fn vinyl(detail: &Value) -> Result<&Value> {
    detail["formats"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|f| f["name"] == "Vinyl")
        .context("Not a vinyl release")
}

impl Discogs {
    async fn destinations(&self, user: &str) -> Result<Vec<Value>> {
        let path = user_path(user)?;
        let data = self.get(&format!("{path}/folders")).await?;
        let folders: Vec<_> = data["folders"]
            .as_array()
            .context("No Discogs folders")?
            .iter()
            .filter(|f| f["id"].as_i64().is_some_and(|id| id > 0) && f["name"].is_string())
            .map(|f| json!({"id":f["id"], "name":f["name"]}))
            .collect();
        ensure!(!folders.is_empty(), "No writable Discogs folders");
        Ok(folders)
    }

    pub(crate) async fn preview_add(&self, user: &str, id: i64) -> Result<Value> {
        let folders = self.destinations(user).await?;
        let detail = self.release_payload(id).await?;
        let format = vinyl(&detail)?;
        Ok(json!({
            "username":user, "folders":folders, "id":id,
            "title":format!("{} — {}", artists(&detail["artists"]), text(&detail,"title")),
            "cover":detail["images"][0]["uri"], "year":detail["year"],
            "country":detail["country"], "catalog":detail["labels"][0]["catno"],
            "variant":format["text"], "format":format["descriptions"],
        }))
    }

    // Check all folders, including copies added outside VinylPi since the last sync.
    async fn existing_copy(&self, path: &str, id: i64) -> Result<Option<Value>> {
        for page in 1..=500 {
            let data = self
                .get(&format!(
                    "{path}/folders/0/releases?per_page=100&page={page}"
                ))
                .await?;
            let rows = data["releases"].as_array().context("Missing collection")?;
            for row in rows {
                if row["id"].as_i64().context("Missing release ID")? == id {
                    return Ok(Some(row.clone()));
                }
            }
            let pages = data["pagination"]["pages"]
                .as_u64()
                .context("Missing pagination")?;
            if page >= pages {
                return Ok(None);
            }
        }
        anyhow::bail!("Could not verify collection")
    }

    pub(crate) async fn add_release(&self, user: &str, id: i64, folder: i64) -> Result<Value> {
        let _guard = self.sync.try_lock().context("Collection busy")?;
        let path = user_path(user)?;
        let local = self.db.query(
            "SELECT release_id FROM discogs_releases WHERE release_id=?",
            [id],
        )?;
        if !local.is_empty() {
            return Ok(json!({"state":"owned","local":true}));
        }
        let identity = self.get("/oauth/identity").await?;
        ensure!(identity["username"] == user, "Discogs account changed");
        let synced = self
            .db
            .query("SELECT username FROM discogs_sync_state WHERE id=1", [])?;
        if let Some(name) = synced.first().and_then(|v| v["username"].as_str()) {
            ensure!(name.is_empty() || name == user, "Sync this account first");
        }
        let folders = self.destinations(user).await?;
        ensure!(folders.iter().any(|f| f["id"] == folder), "Invalid folder");
        let detail = self.release_payload(id).await?;
        ensure!(detail["id"] == id, "Wrong release");
        vinyl(&detail)?;
        let existing = self.existing_copy(&path, id).await?;
        let (state, summary) = if let Some(row) = existing {
            ("owned", row)
        } else {
            // Never retry a write with an unknown outcome.
            let endpoint = format!("{path}/folders/{folder}/releases/{id}");
            let posted = self.send(reqwest::Method::POST, &endpoint).await;
            let instance = posted.ok().and_then(|v| v["instance_id"].as_i64());
            let Some(instance) = instance.filter(|i| *i > 0) else {
                return Ok(json!({"state":"unknown"}));
            };
            let row = json!({
                "id":id, "instance_id":instance, "folder_id":folder,
                "date_added":chrono::Utc::now().to_rfc3339(),
                "basic_information":{"thumb":detail["thumb"],"formats":detail["formats"]}
            });
            ("added", row)
        };
        let saved = self.db.with(|conn| {
            let tx = conn.transaction()?;
            collection::insert_release(&tx, &summary, &detail)?;
            for f in &folders {
                tx.execute(
                    "INSERT OR REPLACE INTO discogs_folders(folder_id,username,name,fetched_at)
                     VALUES(?,?,?,strftime('%s','now'))",
                    params![f["id"].as_i64(), user, f["name"].as_str()],
                )?;
            }
            tx.execute(
                "UPDATE discogs_sync_state SET username=?,
                 releases_count=(SELECT count(*) FROM discogs_releases),
                 tracks_count=(SELECT count(*) FROM discogs_tracks) WHERE id=1",
                [user],
            )?;
            tx.commit()?;
            Ok(())
        });
        if let Err(e) = &saved {
            self.db.log("ERROR", &format!("Local import failed: {e}"));
        }
        Ok(json!({"state":state,"local":saved.is_ok()}))
    }
}
