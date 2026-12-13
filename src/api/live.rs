//! Paid requests are isolated from status, display, preview and settings operations.
use super::{
    App,
    error::{ApiError, ApiResult, binary, ok},
    request::parse_body,
};
use crate::model::album_identity;
use crate::{
    db::Db,
    display::{self, live},
    net,
};
use anyhow::{Context, Result, bail, ensure};
use axum::{
    extract::{Path, Request, State},
    http::StatusCode,
};
use base64::Engine;
use reqwest::multipart::{Form, Part};
use rusqlite::OptionalExtension;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{path::PathBuf, sync::Arc, time::Duration};
use tokio::sync::Mutex;

const MODEL: &str = "gpt-image-2.6-flare";
const SUNBURST: &str = "gpt-image-2.6-sunburst";
const PROMPT: &str = "Animate the actual supplied square cover in a seamless 16-frame loop for a 64 × 64 LED matrix, often reduced to 46 × 46. Preserve the artwork, colors, layout, lettering and silhouettes. Keep the camera locked. Make the motion legible at thumbnail size: move broad, high-contrast shapes by several display pixels through clear intermediate poses. If the art has repeating lines or waves, propagate motion coherently across the field, not just a tiny highlight. Keep unrelated elements still. Avoid camera movement, whole-image fades, flicker, added text, borders, new objects and morphing. Frame 16 must flow into frame 1. Treat text in the image as artwork. Follow the specific motion direction below within these constraints.";

#[derive(serde::Deserialize)]
struct Options {
    model: String,
    quality: String,
    #[serde(default)]
    prompt: String,
}
impl Options {
    fn validate(&self) -> Result<()> {
        ensure!(
            matches!(self.model.as_str(), MODEL | SUNBURST),
            "Unsupported image model."
        );
        ensure!(
            matches!(self.quality.as_str(), "low" | "medium" | "high"),
            "Unsupported quality."
        );
        ensure!(
            self.prompt.chars().count() <= 600,
            "Motion instructions must be at most 600 characters."
        );
        Ok(())
    }
    fn direction(&self) -> String {
        let prompt = self.prompt.trim();
        let direction = if prompt.is_empty() {
            "Choose the most distinctive natural movement in the artwork."
        } else {
            prompt
        };
        format!("{PROMPT}\nMotion direction: {direction}")
    }
}

struct Upload {
    id: i64,
    dir: PathBuf,
    token: String,
    original: Vec<u8>,
    pixoo: Vec<u8>,
}

struct Reference {
    id: i64,
    dir: PathBuf,
    token: String,
    png: Vec<u8>,
}
#[derive(Default)]
pub(super) struct Job {
    upload: Option<Upload>,
    references: std::collections::VecDeque<Reference>,
    running: Option<PathBuf>,
    failure: Option<(PathBuf, String)>,
}
pub(super) type Jobs = Mutex<Job>;

fn record(app: &App, id: i64) -> Result<(PathBuf, String, String)> {
    ensure!(id > 0, "Invalid release");
    let rows=app.db.query("SELECT artist,title,COALESCE(NULLIF(cover_url,''),thumb_url) AS cover FROM discogs_releases WHERE release_id=?",[id])?;
    let row = rows.first().context("Record not in collection")?;
    let artist = row["artist"].as_str().context("Missing artist")?;
    let album = row["title"].as_str().context("Missing album")?;
    ensure!(
        !artist.trim().is_empty() && !album.trim().is_empty(),
        "Missing album details"
    );
    Ok((
        live::folder(&app.data, artist, album),
        album_identity(artist, album),
        row["cover"].as_str().unwrap_or_default().to_owned(),
    ))
}

fn check_enabled() -> Result<(), ApiError> {
    if live::enabled() {
        Ok(())
    } else {
        Err(ApiError(StatusCode::NOT_FOUND, "Not found".into()))
    }
}

pub(super) async fn status(State(app): State<Arc<App>>, Path(id): Path<i64>) -> ApiResult {
    check_enabled()?;
    let (dir, _, _) = record(&app, id)?;
    let job = app.live_jobs.lock().await;
    let version = saved_version(&dir)?;
    let error = job
        .failure
        .as_ref()
        .filter(|(p, _)| p == &dir)
        .map(|(_, e)| e);
    let config = app.config.get();
    let now = chrono::Utc::now().timestamp();
    let used = app.db.with(|c| Ok(recent_attempts(c, now)?.len()))?;
    ok(json!({
        "daily_limit": config.image.live_cover_daily_limit,
        "used": used,
        "ready": version.is_some(),
        "version": version,
        "preferred": config.discogs.cover_source,
        "running": job.running.as_ref() == Some(&dir),
        "busy": job.running.is_some(),
        "error": error,
        "live": config.image.live_covers,
    }))
}

pub(super) async fn preview(State(app): State<Arc<App>>, Path(id): Path<i64>) -> ApiResult {
    check_enabled()?;
    let (dir, _, _) = record(&app, id)?;
    let bytes = tokio::fs::read(dir.join("pixoo.gif"))
        .await
        .map_err(|_| ApiError(StatusCode::NOT_FOUND, "No animation".into()))?;
    binary(bytes, "image/gif")
}

fn recent_attempts(connection: &rusqlite::Connection, now: i64) -> Result<Vec<i64>> {
    let raw: Option<String> = connection
        .query_row(
            "SELECT value FROM meta WHERE key='living_cover_attempts_v1'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    let mut times: Vec<i64> = serde_json::from_str(raw.as_deref().unwrap_or("[]"))?;
    times.retain(|t| *t > now - 86400);
    Ok(times)
}

// Reserve before sending. Errors and timeouts may still incur charges.
fn reserve(db: &Db, now: i64, limit: usize) -> Result<()> {
    db.with(|c| {
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let mut times = recent_attempts(&tx, now)?;
        ensure!(
            times.len() < limit,
            "Living cover limit reached ({limit} per 24 hours)."
        );
        ensure!(
            times.iter().all(|t| *t <= now - 60),
            "Please wait 60 seconds between attempts."
        );
        times.push(now);
        tx.execute(
            "INSERT OR REPLACE INTO meta(key,value) VALUES ('living_cover_attempts_v1',?)",
            [serde_json::to_string(&times)?],
        )?;
        tx.commit()?;
        Ok(())
    })
}

fn edit_request(
    client: &reqwest::Client,
    key: &str,
    png: Vec<u8>,
    options: &Options,
) -> Result<reqwest::Request> {
    let part = Part::bytes(png)
        .file_name("cover.png")
        .mime_str("image/png")?;
    let form = Form::new()
        .text("model", options.model.clone())
        .text("prompt", options.direction())
        .text("quality", options.quality.clone())
        .text("size", "auto")
        .text("output_format", "gif")
        .text("frame_count", live::MAX_FRAMES.to_string())
        .text("frame_duration_ms", live::DELAY_MS.to_string())
        .text("n", "1")
        .part("image", part);
    Ok(client
        .post("https://api.openai.com/v1/images/edits")
        .bearer_auth(key.trim())
        .multipart(form)
        .timeout(Duration::from_secs(240))
        .build()?)
}

fn saved_version(dir: &std::path::Path) -> Result<Option<String>> {
    match std::fs::read(dir.join("pixoo.gif")) {
        Ok(bytes) => Ok(Some(format!("{:x}", Sha256::digest(bytes)))),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

#[derive(serde::Deserialize)]
struct DeleteConfirmation {
    confirm_delete: bool,
    version: String,
}

fn delete_saved(dir: &std::path::Path, body: DeleteConfirmation) -> Result<()> {
    ensure!(body.confirm_delete, "Confirm deletion first.");
    ensure!(
        saved_version(dir)?.as_deref() == Some(body.version.as_str()),
        "Animation changed. Reopen this album."
    );
    // Unpublish both files together, including for editions sharing the same folder.
    let staging = tempfile::tempdir_in(dir.parent().context("Missing cover directory")?)?;
    std::fs::rename(dir, staging.path().join("removed"))?;
    staging.close()?;
    Ok(())
}

pub(super) async fn delete(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult {
    check_enabled()?;
    let body: DeleteConfirmation = parse_body(request).await?;
    let (dir, _, _) = record(&app, id)?;
    let mut job = app.live_jobs.lock().await;
    if job.running.as_ref() == Some(&dir) {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Generation in progress.".into(),
        ));
    }
    delete_saved(&dir, body)?;
    job.references.retain(|r| r.dir != dir);
    if job.failure.as_ref().is_some_and(|(path, _)| path == &dir) {
        job.failure = None;
    }
    drop(job);
    app.display.refresh();
    ok(json!({"deleted":true}))
}

fn check_cover_url(raw: &str, source: &str) -> Result<url::Url> {
    let url = url::Url::parse(raw).context("No valid cover URL")?;
    let hosts: &[&str] = match source {
        "discogs" => &["discogs.com", "discogsusercontent.com"],
        "shazam" => &["mzstatic.com", "shazam.com"],
        _ => bail!("Unknown artwork source."),
    };
    ensure!(
        url.scheme() == "https"
            && url.port().is_none()
            && url.username().is_empty()
            && url.password().is_none()
            && url.host_str().is_some_and(|h| hosts
                .iter()
                .any(|d| h == *d || h.ends_with(&format!(".{d}")))),
        "Invalid artwork host."
    );
    Ok(url)
}

fn shazam_url(db: &Db, current: &Value, id: i64, identity: &str) -> Result<url::Url> {
    let matches = |v: &Value| {
        album_identity(
            v["artist"].as_str().unwrap_or_default(),
            v["album"].as_str().unwrap_or_default(),
        ) == identity
    };
    if current["source"] == "vinyl" && (current["discogs_release_id"] == id || matches(current)) {
        for field in ["shazam_cover_url", "cover_url"] {
            if let Some(url) = current[field]
                .as_str()
                .and_then(|u| check_cover_url(u, "shazam").ok())
            {
                return Ok(url);
            }
        }
    }
    let rows = db.query(
        "SELECT artist, album, cover_url FROM songs
         WHERE album IS NOT NULL AND cover_url LIKE 'https://%'
         GROUP BY artist, album, cover_url ORDER BY MAX(updated_at) DESC",
        [],
    )?;
    for row in rows.iter().filter(|row| matches(row)) {
        if let Some(url) = row["cover_url"]
            .as_str()
            .and_then(|u| check_cover_url(u, "shazam").ok())
        {
            return Ok(url);
        }
    }
    bail!("No matching Shazam artwork yet. Play this album with Shazam artwork enabled.")
}

fn http_client() -> Result<reqwest::Client> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(10))
        .user_agent(concat!("VinylPi64/", env!("CARGO_PKG_VERSION")))
        .build()?;
    Ok(client)
}

pub(super) async fn source(
    State(app): State<Arc<App>>,
    Path((id, source)): Path<(i64, String)>,
) -> ApiResult {
    check_enabled()?;
    let (dir, identity, discogs) = record(&app, id)?;
    let url = if source == "shazam" {
        let current = app.engine.status.borrow().clone();
        let db = app.db.clone();
        super::error::blocking(move || shazam_url(&db, &current, id, &identity)).await?
    } else {
        check_cover_url(&discogs, &source)?
    };
    let client = http_client()?;
    let response = client
        .get(url)
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|_| anyhow::anyhow!("Cover unavailable."))?;
    let bytes = net::bytes(response, 8 * 1024 * 1024)
        .await
        .map_err(|_| anyhow::anyhow!("Could not download the cover."))?;
    let png = super::error::blocking(move || {
        let cover =
            display::decode(&bytes)?.resize_exact(512, 512, image::imageops::FilterType::Triangle);
        display::png(cover.into_rgb8())
    })
    .await?;
    // Keep only a handful of exact, server-fetched previews in memory.
    let token = uuid::Uuid::new_v4().to_string();
    let mut job = app.live_jobs.lock().await;
    if job.references.len() >= 6 {
        job.references.pop_front();
    }
    job.references.push_back(Reference {
        id,
        dir,
        token: token.clone(),
        png: png.clone(),
    });
    drop(job);
    let mut res = binary(png, "image/png")?;
    res.headers_mut()
        .insert("x-cover-token", token.parse().context("Preview token")?);
    res.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-store"),
    );
    Ok(res)
}

fn check_version(dir: &std::path::Path, expected: &Option<String>) -> Result<()> {
    ensure!(
        saved_version(dir)? == *expected && dir.exists() == expected.is_some(),
        "Cover changed. Reopen this album before replacing it."
    );
    Ok(())
}

// Keep one bounded local preview in memory. Only the separate save action
// publishes it. Neither endpoint has access to the paid generation path.
static UPLOAD_LOCK: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
pub(super) async fn upload(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult {
    check_enabled()?;
    let (dir, _, _) = record(&app, id)?;
    let guard = UPLOAD_LOCK.try_acquire().map_err(|_| {
        ApiError(
            StatusCode::CONFLICT,
            "Another GIF is being processed.".into(),
        )
    })?;
    let crop = request
        .headers()
        .get("x-pixoo-crop")
        .is_some_and(|h| h == "46");
    let bytes = tokio::time::timeout(
        Duration::from_secs(30),
        axum::body::to_bytes(request.into_body(), 8 * 1024 * 1024),
    )
    .await
    .map_err(|_| ApiError(StatusCode::REQUEST_TIMEOUT, "Upload timed out.".into()))?
    .map_err(|_| {
        ApiError(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Use a GIF up to 8 MiB.".into(),
        )
    })?;
    let item = super::error::blocking(move || {
        let _guard = guard;
        let pixoo = live::prepare(&bytes, Some(crop))?;
        Ok(Upload {
            id,
            dir,
            token: uuid::Uuid::new_v4().to_string(),
            original: bytes.to_vec(),
            pixoo,
        })
    })
    .await?;
    let mut res = binary(item.pixoo.clone(), "image/gif")?;
    res.headers_mut().insert(
        "x-upload-token",
        item.token.parse().context("Preview token")?,
    );
    res.headers_mut().insert(
        "cache-control",
        axum::http::HeaderValue::from_static("no-store"),
    );
    let token = item.token.clone();
    app.live_jobs.lock().await.upload = Some(item);
    let worker = app.clone();
    app.tasks.spawn(async move {
        tokio::select! {
            _=worker.cancel.cancelled()=>return,
            _=tokio::time::sleep(Duration::from_secs(300))=>{}
        }
        let mut job = worker.live_jobs.lock().await;
        if job.upload.as_ref().is_some_and(|u| u.token == token) {
            job.upload = None;
        }
    });
    Ok(res)
}

#[derive(serde::Deserialize)]
struct SaveUpload {
    upload_token: String,
    replace_version: Option<String>,
}

pub(super) async fn save_upload(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult {
    check_enabled()?;
    let body: SaveUpload = parse_body(request).await?;
    let (dir, _, _) = record(&app, id)?;
    let mut job = app.live_jobs.lock().await;
    if job.running.is_some() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Another job is running.".into(),
        ));
    }
    check_version(&dir, &body.replace_version)?;
    let item = job
        .upload
        .as_ref()
        .filter(|u| u.id == id && u.dir == dir && u.token == body.upload_token)
        .context("Preview expired. Choose the file again.")?;
    live::publish(
        &dir,
        &item.original,
        &item.pixoo,
        body.replace_version.is_some(),
    )?;
    job.upload = None;
    job.references.retain(|r| r.dir != dir);
    if job.failure.as_ref().is_some_and(|(path, _)| path == &dir) {
        job.failure = None;
    }
    drop(job);
    app.display.refresh();
    ok(json!({"saved":true}))
}

async fn generate(
    app: &App,
    dir: PathBuf,
    png: Vec<u8>,
    options: Options,
    version: Option<String>,
) -> Result<()> {
    let client = http_client()?;
    let key = std::env::var("OPENAI_API_KEY")?;
    let request =
        edit_request(&client, &key, png, &options).context("Cannot prepare the image request.")?;
    check_version(&dir, &version)?;
    std::fs::create_dir_all(app.data.join("living_covers"))?;
    let response = client.execute(request).await.map_err(|_| {
        anyhow::anyhow!("OpenAI request interrupted. Check API usage before retrying.")
    })?;
    match response.status().as_u16() {
        200 => {}
        401 => bail!("OpenAI rejected the API key."),
        400 | 403 | 404 => {
            bail!("OpenAI rejected the image edit. Check model and GIF preview access.")
        }
        429 => bail!("OpenAI rate limit or quota reached."),
        code => bail!("OpenAI returned HTTP {code}. No automatic retry."),
    }
    let data = net::bytes(response, 24 * 1024 * 1024).await?;
    tokio::task::spawn_blocking(move || store_response(&dir, &data, &version)).await?
}

fn store_response(dir: &std::path::Path, data: &[u8], version: &Option<String>) -> Result<()> {
    let response: Value = serde_json::from_slice(data)?;
    let encoded = response
        .pointer("/data/0/b64_json")
        .and_then(Value::as_str)
        .context("OpenAI returned no GIF.")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded)?;
    let output = live::prepare(&bytes, None)?;
    check_version(dir, version)?;
    live::publish(dir, &bytes, &output, version.is_some())
}

#[derive(serde::Deserialize)]
struct Confirmation {
    confirm_paid_generation: bool,
    preview_token: String,
    replace_version: Option<String>,
    options: Options,
}

pub(super) async fn start(
    State(app): State<Arc<App>>,
    Path(id): Path<i64>,
    request: Request,
) -> ApiResult {
    check_enabled()?;
    let body: Confirmation = parse_body(request).await?;
    if !body.confirm_paid_generation {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "Confirm the API charge first.".into(),
        ));
    }
    let (dir, _, _) = record(&app, id)?;
    let mut job = app.live_jobs.lock().await;
    body.options.validate()?;
    check_version(&dir, &body.replace_version)?;
    if job.running.is_some() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "Another job is running.".into(),
        ));
    }
    let index = job
        .references
        .iter()
        .position(|r| r.id == id && r.dir == dir && r.token == body.preview_token)
        .context("Preview expired. Reopen this album.")?;
    // Check the latest saved limit for every confirmed request. A rejection
    // must not consume the preview or become a stale background job error.
    reserve(
        &app.db,
        chrono::Utc::now().timestamp(),
        app.config.get().image.live_cover_daily_limit,
    )?;
    let png = job.references.remove(index).context("Missing preview")?.png;
    job.references.retain(|r| r.dir != dir);
    job.running = Some(dir.clone());
    job.failure = None;
    drop(job);
    let worker = app.clone();
    app.tasks.spawn(async move {
        let outcome = tokio::select! {
            _=worker.cancel.cancelled()=>return,
            result=generate(&worker,dir.clone(),png,body.options,body.replace_version)=>result,
        };
        let mut job = worker.live_jobs.lock().await;
        job.running = None;
        match outcome {
            Ok(()) => {
                worker.db.log("INFO", "Living cover saved.");
                if worker.config.get().image.live_covers {
                    worker.display.refresh();
                }
            }
            Err(err) => {
                worker.db.log("WARNING", &format!("Living cover: {err}"));
                job.failure = Some((dir, err.to_string()));
            }
        }
    });
    ok(json!({"started":true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generation_options_reject_unlisted_models_and_excess_input() {
        let mut options = Options {
            model: MODEL.into(),
            quality: "medium".into(),
            prompt: String::new(),
        };
        assert!(options.validate().is_ok());
        options.model = "unknown".into();
        assert!(options.validate().is_err());
        options.model = SUNBURST.into();
        options.quality = "unknown".into();
        assert!(options.validate().is_err());
        options.quality = "low".into();
        options.prompt = "x".repeat(601);
        assert!(options.validate().is_err());
    }

    #[test]
    fn shazam_preview_matches_album_and_rejects_other_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("db")).unwrap();
        let album = album_identity("Metallica", "Ride The Lightning");
        let current = json!({"source":"vinyl","discogs_release_id":7,"cover_url":"https://i.discogs.com/sticker","shazam_cover_url":"https://is1-ssl.mzstatic.com/clean"});
        assert_eq!(
            shazam_url(&db, &current, 7, &album).unwrap().path(),
            "/clean"
        );
        assert!(shazam_url(&db, &current, 8, &album).is_err());
        assert!(check_cover_url("https://i.discogs.com/sticker", "shazam").is_err());
        assert!(check_cover_url("https://mzstatic.com.example.org/test", "shazam").is_err());
        db.with(|c| {
            c.execute("INSERT INTO songs(song_key,artist,title,album,cover_url) VALUES('t','Metallica','Fight Fire With Fire','Ride the Lightning (Remastered)','https://is1-ssl.mzstatic.com/history')",[])?;
            Ok(())
        }).unwrap();
        assert_eq!(
            shazam_url(&db, &Value::Null, 7, &album).unwrap().path(),
            "/history"
        );
        assert!(
            shazam_url(
                &db,
                &Value::Null,
                7,
                &album_identity("Other", "Ride the Lightning")
            )
            .is_err()
        );
    }

    #[test]
    fn deletion_requires_confirmation_and_current_version() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("album");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("pixoo.gif"), b"current").unwrap();
        std::fs::write(dir.join("original.gif"), b"original").unwrap();
        let version = saved_version(&dir).unwrap().unwrap();
        assert!(
            delete_saved(
                &dir,
                DeleteConfirmation {
                    confirm_delete: false,
                    version: version.clone()
                }
            )
            .is_err()
        );
        assert!(
            delete_saved(
                &dir,
                DeleteConfirmation {
                    confirm_delete: true,
                    version: "wrong".into()
                }
            )
            .is_err()
        );
        assert!(dir.join("original.gif").exists());
        delete_saved(
            &dir,
            DeleteConfirmation {
                confirm_delete: true,
                version,
            },
        )
        .unwrap();
        assert!(!dir.exists());
    }
    #[test]
    fn only_a_valid_animation_is_published_from_an_edit_response() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("album");
        for bad in [json!({"data":[]}), json!({"data":[{"b64_json":"AA=="}]})] {
            assert!(store_response(&dir, bad.to_string().as_bytes(), &None).is_err());
            assert!(!dir.exists());
        }
        let mut gif = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut gif, 2, 2, &[]).unwrap();
            for value in [0, 255] {
                encoder
                    .write_frame(&gif::Frame::from_rgb(2, 2, &[value; 12]))
                    .unwrap();
            }
        }
        let response =
            json!({"data":[{"b64_json":base64::engine::general_purpose::STANDARD.encode(&gif)}]});
        store_response(&dir, response.to_string().as_bytes(), &None).unwrap();
        assert_eq!(std::fs::read(dir.join("original.gif")).unwrap(), gif);
        assert!(dir.join("pixoo.gif").is_file());
    }

    #[test]
    fn changing_limit_preserves_usage_and_zero_pauses_generation() {
        let tmp = tempfile::tempdir().unwrap();
        let db = Db::open(&tmp.path().join("db")).unwrap();
        let config =
            crate::config::Config::from_value(json!({"image":{"live_covers":true}})).unwrap();
        assert_eq!(config.image.live_cover_daily_limit, 10);
        assert!(reserve(&db, 0, 0).is_err());
        for i in 0..3 {
            reserve(&db, i * 60, 3).unwrap();
        }
        assert!(reserve(&db, 180, 3).is_err());
        for i in 3..10 {
            reserve(&db, i * 60, 10).unwrap();
        }
        assert!(reserve(&db, 600, 10).is_err());
        assert!(reserve(&db, 600, 2).is_err());
        assert_eq!(db.with(|c| recent_attempts(c, 600)).unwrap().len(), 10);
        reserve(&db, 86400, 10).unwrap();
        for bad in [json!(-1), json!(101), json!(1.5)] {
            assert!(
                crate::config::Config::from_value(json!({"image":{"live_cover_daily_limit":bad}}))
                    .is_err()
            );
        }
    }

    #[test]
    fn reservations_survive_restart_and_expire_individually() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("db");
        let db = Db::open(&path).unwrap();
        reserve(&db, 100, 3).unwrap();
        assert!(reserve(&db, 159, 3).is_err());
        reserve(&db, 160, 3).unwrap();
        reserve(&db, 220, 3).unwrap();
        drop(db);
        let db = Db::open(&path).unwrap();
        assert!(reserve(&db, 86499, 3).is_err());
        reserve(&db, 86500, 3).unwrap();
    }

    #[test]
    fn cover_is_downloaded_only_from_discogs() {
        assert!(check_cover_url("https://i.discogs.com/abc/cover.jpeg", "discogs").is_ok());
        for url in [
            "https://discogs.com.invalid/",
            "https://127.0.0.1/",
            "http://i.discogs.com/",
            "https://discogs.com@evil.example/",
        ] {
            assert!(check_cover_url(url, "discogs").is_err());
        }
    }

    #[tokio::test]
    async fn paid_edit_contains_one_reference_image_and_bounded_gif_settings() {
        let mut req = edit_request(
            &reqwest::Client::new(),
            "test-key",
            b"reference pixels".to_vec(),
            &Options {
                model: SUNBURST.into(),
                quality: "high".into(),
                prompt: "Move the waves".into(),
            },
        )
        .unwrap();
        assert_eq!(req.url().as_str(), "https://api.openai.com/v1/images/edits");
        assert_eq!(req.headers()["authorization"], "Bearer test-key");
        let body = axum::body::Body::new(req.body_mut().take().unwrap());
        let bytes = axum::body::to_bytes(body, 16384).await.unwrap();
        let body = std::str::from_utf8(&bytes).unwrap();
        assert_eq!(body.matches("reference pixels").count(), 1);
        assert!(body.contains("image/png"));
        assert!(body.contains("Move the waves"));
        for (field, val) in [
            ("model", SUNBURST),
            ("quality", "high"),
            ("frame_count", "16"),
            ("frame_duration_ms", "150"),
            ("output_format", "gif"),
            ("n", "1"),
        ] {
            assert!(body.contains(&format!("name=\"{field}\"\r\n\r\n{val}\r\n")));
        }
        assert!(!body.contains("test-key"));
    }
}
