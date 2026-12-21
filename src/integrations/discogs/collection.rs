use super::*;

#[derive(Clone, serde::Serialize)]
pub(crate) struct SelectedRecord {
    pub(crate) selection_id: i64,
    pub(crate) acknowledged: bool,
    pub(crate) release_id: i64,
    pub(crate) title: String,
    pub(crate) artist: String,
}

impl Discogs {
    pub(crate) fn collection(&self) -> Result<Vec<Value>> {
        use crate::model::album_identity;
        use std::collections::HashMap;

        let mut records = self.db.query(include_str!("crates.sql"), [])?;
        let mut activity = HashMap::<String, (i64, i64, i64)>::new();
        for row in self.db.query(include_str!("activity.sql"), [])? {
            let artist = row["artist"].as_str().unwrap_or_default();
            let album = row["album"].as_str().unwrap_or_default();
            let key = album_identity(artist, album);
            if key.is_empty() {
                continue;
            }
            let entry = activity.entry(key).or_default();
            entry.0 += row["plays"].as_i64().unwrap_or_default();
            entry.1 = entry.1.max(row["last_played"].as_i64().unwrap_or_default());
            entry.2 += row["recent"].as_i64().unwrap_or_default();
        }
        for row in &mut records {
            let artist = row["artist"].as_str().unwrap_or_default();
            let album = row["title"].as_str().unwrap_or_default();
            let key = album_identity(artist, album);
            let (plays, last, recent) = activity.get(&key).copied().unwrap_or_default();
            row["plays"] = json!(plays);
            row["last_played"] = json!(last);
            row["recent"] = json!(recent);
        }
        Ok(records)
    }

    pub(crate) async fn shelf_pressing(
        &self,
        id: i64,
        allow_fetch: bool,
        expanded: bool,
    ) -> Result<Option<Value>> {
        let Some(record) = self
            .db
            .query(
                "SELECT r.artist,r.title,r.year,r.country,r.label,r.catalog_number,r.format_text,c.payload
                 FROM discogs_releases r
                 LEFT JOIN rust_cache c ON c.key='discogs-release:' || r.release_id
                 WHERE r.release_id=?",
                [id],
            )?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };

        // Read the snapshot already used by the local collection and tracklist.
        // Older imports may only have the basic release row.
        let cached = record["payload"]
            .as_str()
            .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
        let detail = match cached {
            Some(detail) => detail,
            None if allow_fetch => {
                tokio::time::timeout(Duration::from_secs(3), self.release_payload(id))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(Value::Null)
            }
            None => Value::Null,
        };
        let year = record["year"]
            .as_i64()
            .filter(|year| *year > 0)
            .or_else(|| detail["year"].as_i64().filter(|year| *year > 0));
        let format = detail["formats"].as_array().and_then(|formats| {
            formats
                .iter()
                .find(|format| format["name"] == "Vinyl")
                .or_else(|| formats.first())
        });
        let (medium, edition, variant) = format.map(pressing_format).unwrap_or_default();

        let mut pressing = json!({
            "year": year,
            "country": present_text(&record["country"]).or_else(|| present_text(&detail["country"])),
            "label": present_text(&record["label"]).or_else(|| present_text(&detail["labels"][0]["name"])),
            "catalog_number": present_text(&record["catalog_number"])
                .or_else(|| present_text(&detail["labels"][0]["catno"])),
            "format": medium.or_else(|| present_text(&record["format_text"]).map(str::to_owned)),
            "edition": edition,
            "variant": variant,
            "genre": first_text(&detail["genres"]),
            "style": first_text(&detail["styles"]),
        });
        if expanded {
            let db = self.db.clone();
            let artist = record["artist"].as_str().unwrap_or_default().to_owned();
            let title = record["title"].as_str().unwrap_or_default().to_owned();
            let task = move || db.vinyl_listening(id, &artist, &title);
            pressing["listening"] = tokio::task::spawn_blocking(task).await??;
            pressing["personal"] = self
                .db
                .query(
                    "SELECT rating,notes,color FROM record_preferences WHERE release_id=?",
                    [id],
                )?
                .pop()
                .unwrap_or_default();
            let fields = ["genres", "styles", "formats", "released", "labels"];
            pressing["tracklist"] = detail["tracklist"].clone();
            for field in fields {
                pressing[field] = detail[field].clone();
            }
            if pressing["tracklist"].as_array().is_none_or(Vec::is_empty) {
                pressing["tracklist"] = json!(self.db.query(
                    "SELECT position,title,artist,duration_seconds FROM discogs_tracks
                     WHERE release_id=? ORDER BY track_index",
                    [id],
                )?);
            }
        }
        Ok(Some(pressing))
    }

    pub(super) async fn release_payload(&self, id: i64) -> Result<Value> {
        let key = format!("discogs-release:{id}");
        if let Some(cached) = self.db.cache(&key)? {
            return Ok(cached);
        }
        let release = self.get(&format!("/releases/{id}")).await?;
        self.db.put_cache(&key, &release, 30 * 86400)?;
        Ok(release)
    }

    pub(crate) fn selectable_record(&self, id: i64) -> Result<SelectedRecord> {
        self.db.with(|conn| {
            let record = conn.query_row(
                "SELECT release_id,title,artist,EXISTS(
                    SELECT 1 FROM discogs_tracks WHERE release_id=r.release_id
                 ) FROM discogs_releases r WHERE release_id=?",
                [id],
                |row| {
                    Ok((
                        SelectedRecord {
                            selection_id: chrono::Utc::now().timestamp_micros(),
                            acknowledged: false,
                            release_id: row.get(0)?,
                            title: row.get(1)?,
                            artist: row.get(2)?,
                        },
                        row.get::<_, bool>(3)?,
                    ))
                },
            );
            match record {
                Ok((record, true)) => Ok(record),
                Ok((_, false)) => anyhow::bail!("This release has no tracklist for recognition"),
                Err(rusqlite::Error::QueryReturnedNoRows) => {
                    anyhow::bail!("This release is no longer in the synced collection")
                }
                Err(error) => Err(error.into()),
            }
        })
    }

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
            let detail = self.release_payload(id).await?;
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
        self.db.with(|c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM discogs_tracks", [])?;
            tx.execute("DELETE FROM discogs_releases", [])?;
            let mut total = 0;
            for (summary, detail) in releases.iter().zip(&details) {
                total += insert_release(&tx, summary, detail)?;
            }
            tx.execute("UPDATE discogs_sync_state SET username=?,status='ready',message='Collection synchronized',last_error=NULL,releases_count=?,tracks_count=?,failed_releases=0,last_synced_at=strftime('%s','now'),updated_at=strftime('%s','now') WHERE id=1",params![username,releases.len() as i64,total])?;
            tx.commit()?;
            Ok(())
        })
    }
}

pub(super) fn insert_release(
    tx: &rusqlite::Transaction<'_>,
    summary: &Value,
    detail: &Value,
) -> Result<i64> {
    let basic = &summary["basic_information"];
    let id = summary["id"].as_i64().context("Release id")?;
    let artist = artists(&detail["artists"]);
    let title = text(detail, "title");
    let cover = detail["images"][0]["uri"]
        .as_str()
        .or(basic["cover_image"].as_str());
    let format = basic["formats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f["name"].as_str())
        .collect::<Vec<_>>()
        .join(", ");
    tx.execute(
        "INSERT INTO discogs_releases(release_id,instance_id,folder_id,title,artist,year,country,label,catalog_number,format_text,thumb_url,cover_url,date_added,details_loaded)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,1)",
        params![
            id,
            summary["instance_id"].as_i64(),
            summary["folder_id"].as_i64(),
            title,
            artist,
            detail["year"].as_i64(),
            detail["country"].as_str(),
            detail["labels"][0]["name"].as_str(),
            detail["labels"][0]["catno"].as_str(),
            format,
            basic["thumb"].as_str(),
            cover,
            summary["date_added"].as_str(),
        ],
    )?;
    let mut index = 0_i64;
    for t in release_track_entries(detail) {
        index += 1;
        let position = effective_track_position(t).unwrap_or_default();
        let side = side_for_position(&position);
        let title = text(t, "title");
        let a = artists(&t["artists"]);
        let a = if a.is_empty() { artist.clone() } else { a };
        let duration = entry_duration_seconds(t);
        tx.execute(
            "INSERT INTO discogs_tracks(release_id,track_index,position,side,title,artist,duration_seconds,normalized_title,normalized_artist)
             VALUES(?,?,?,?,?,?,?,?,?)",
            params![
                id,
                index,
                position,
                side,
                title,
                a,
                duration,
                normalized(&title),
                normalized(&a),
            ],
        )?;
    }
    Ok(index)
}

fn present_text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn first_text(list: &Value) -> Option<&str> {
    list.as_array()?.iter().find_map(present_text)
}

fn pressing_format(format: &Value) -> (Option<String>, Option<&str>, Option<&str>) {
    let descriptions = format["descriptions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(present_text)
        .collect::<Vec<_>>();
    let size = descriptions
        .iter()
        .copied()
        .find(|s| matches!(*s, "LP" | "7\"" | "10\"" | "12\""));
    let speed = descriptions.iter().copied().find(|s| s.ends_with(" RPM"));
    let edition = descriptions.iter().copied().find(|s| {
        matches!(
            *s,
            "Reissue"
                | "Repress"
                | "Remastered"
                | "Limited Edition"
                | "Picture Disc"
                | "Test Pressing"
                | "Club Edition"
                | "Promo"
                | "Numbered"
                | "Unofficial Release"
        )
    });
    let count = present_text(&format["qty"])
        .and_then(|s| s.parse::<u32>().ok())
        .or_else(|| format["qty"].as_u64().and_then(|n| u32::try_from(n).ok()));
    let medium = size
        .or_else(|| present_text(&format["name"]))
        .map(|medium| {
            let medium = match count {
                Some(qty) if qty > 1 => format!("{qty}× {medium}"),
                _ => medium.to_owned(),
            };
            match speed {
                Some(speed) => format!("{medium} · {speed}"),
                None => medium,
            }
        });
    (medium, edition, present_text(&format["text"]))
}
