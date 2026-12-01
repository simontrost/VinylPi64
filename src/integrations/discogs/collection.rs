use super::*;

impl Discogs {
    pub async fn sync(self: Arc<Self>, cfg: Config, cancel: CancellationToken) -> Result<bool> {
        let Ok(_guard) = self.sync.try_lock() else {
            return Ok(false);
        };
        self.db.with(|c|{c.execute("UPDATE discogs_sync_state SET status='syncing',last_error=NULL,message='Loading collection' WHERE id=1",[])?;Ok(())})?;
        let result = tokio::select! {_ = cancel.cancelled()=>Err(anyhow::anyhow!("Discogs sync interrupted; existing data retained")),r=self.sync_inner(&cfg)=>r};
        if let Err(e) = result {
            self.db.with(|c|{c.execute("UPDATE discogs_sync_state SET status='error',last_error=?,message='Previous collection retained' WHERE id=1",[e.to_string()])?;Ok(())})?;
            return Err(e);
        };
        Ok(true)
    }
    async fn sync_inner(&self, cfg: &Config) -> Result<()> {
        let identity = self.get("/oauth/identity").await?;
        let username = identity["username"]
            .as_str()
            .context("Discogs username missing")?;
        let encoded = url::form_urlencoded::byte_serialize(username.as_bytes()).collect::<String>();
        let mut releases = vec![];
        let mut page = 1;
        loop {
            let v = self
                .get(&format!(
                    "/users/{encoded}/collection/folders/0/releases?per_page=100&page={page}"
                ))
                .await?;
            let entries = v["releases"]
                .as_array()
                .context("Discogs collection missing releases")?;
            for r in entries {
                if cfg.discogs.vinyl_only
                    && !r["basic_information"]["formats"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|f| f["name"] == "Vinyl")
                {
                    continue;
                };
                releases.push(r.clone());
            }
            ensure!(releases.len() <= 20000, "Collection exceeds safe sync size");
            let pages = v["pagination"]["pages"]
                .as_u64()
                .context("Discogs pagination missing")?;
            if page >= pages {
                break;
            };
            page += 1;
            ensure!(page <= 500, "Too many Discogs pages");
        }
        // Stage the entire replacement in memory; no deletion or partial collection
        // becomes visible if a page or release request fails.
        let mut details = Vec::with_capacity(releases.len());
        let mut bytes = releases.iter().map(|v| v.to_string().len()).sum::<usize>();
        for (i, r) in releases.iter().enumerate() {
            let id = r["id"].as_i64().context("Release missing id")?;
            let cache_key = format!("discogs-release:{id}");
            let detail = if let Some(cached) = self.db.cache(&cache_key)? {
                cached
            } else {
                let v = self.get(&format!("/releases/{id}")).await?;
                self.db.put_cache(&cache_key, &v, 30 * 86400)?;
                v
            };
            bytes += detail.to_string().len();
            ensure!(
                bytes <= 32 * 1024 * 1024,
                "Collection exceeds the 32 MiB staging limit; previous collection retained"
            );
            details.push(detail);
            self.db.with(|c| {
                c.execute(
                    "UPDATE discogs_sync_state SET message=? WHERE id=1",
                    [format!("Loaded {} / {} releases", i + 1, releases.len())],
                )?;
                Ok(())
            })?;
        }
        self.db.with(|c|{let tx=c.transaction()?;tx.execute("DELETE FROM discogs_tracks",[])?;tx.execute("DELETE FROM discogs_releases",[])?;let mut total=0;
            for (summary,detail) in releases.iter().zip(&details){let basic=&summary["basic_information"];let id=summary["id"].as_i64().context("Release id")?;let artist=artists(&detail["artists"]);let title=text(detail,"title");let cover=detail["images"][0]["uri"].as_str().or(basic["cover_image"].as_str());let format=basic["formats"].as_array().into_iter().flatten().filter_map(|f|f["name"].as_str()).collect::<Vec<_>>().join(", ");
                tx.execute("INSERT INTO discogs_releases(release_id,instance_id,folder_id,title,artist,year,country,label,catalog_number,format_text,thumb_url,cover_url,date_added,details_loaded) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,1)",params![id,summary["instance_id"].as_i64(),summary["folder_id"].as_i64(),title,artist,detail["year"].as_i64(),detail["country"].as_str(),detail["labels"][0]["name"].as_str(),detail["labels"][0]["catno"].as_str(),format,basic["thumb"].as_str(),cover,summary["date_added"].as_str()])?;
                let mut index=0;
                for t in release_track_entries(detail) {
                    index += 1;
                    let position = effective_track_position(t).unwrap_or_default();
                    let side = side_for_position(&position);
                    let title = text(t, "title");
                    let a = artists(&t["artists"]);
                    let a = if a.is_empty() { artist.clone() } else { a };
                    let duration = entry_duration_seconds(t);
                    tx.execute("INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,duration_seconds,normalized_title,normalized_artist) VALUES(?,?,?,?,?,?,?,?,?)",params![id,index,position,side,title,a,duration,normalized(&title),normalized(&a)])?;
                    total += 1;
                }
            }
            tx.execute("UPDATE discogs_sync_state SET username=?,status='ready',message='Collection synchronized',last_error=NULL,releases_count=?,tracks_count=?,failed_releases=0,last_synced_at=strftime('%s','now'),updated_at=strftime('%s','now') WHERE id=1",params![username,releases.len() as i64,total])?;tx.commit()?;Ok(())})
    }
}
