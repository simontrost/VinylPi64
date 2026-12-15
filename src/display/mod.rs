mod debug_gif;
pub(crate) mod live;
mod pixoo;
mod render;
pub use pixoo::Pixoo;
pub(crate) use render::font_size_for_cap_height;
pub use render::{Composition, decode, dominant, font, png, text_sprite};
use render::{
    marquee_offset, rgb_animation_plan, side_flip_frame, time_to_next_pixel, write_pixoo_gif,
};
#[cfg(test)]
mod tests;

use crate::{
    config::Config,
    db::Db,
    model::{Mode, Track},
    net,
};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, RgbImage};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::watch;

#[derive(Clone)]
pub enum Content {
    Hold,
    Fallback(bool),
    SideFlip(String),
    Track(Box<Track>),
}
pub struct DisplayRuntime {
    pub root: PathBuf,
    pub data: PathBuf,
    pub port: u16,
    pub db: Db,
    pub status: watch::Sender<Value>,
    pub cancel: tokio_util::sync::CancellationToken,
}
fn save_debug_images(root: &std::path::Path, cfg: &Config, frame: &RgbImage) -> anyhow::Result<()> {
    for (name, scale) in [
        (cfg.debug.pixoo_frame_path.as_str(), 1u32),
        (
            cfg.debug.preview_path.as_str(),
            cfg.image.preview_scale as u32,
        ),
    ] {
        if name.is_empty() {
            continue;
        }
        anyhow::ensure!(
            crate::config::safe_relative(name) && name.starts_with("data/"),
            "Debug PNG must be a relative data/ path"
        );
        let path = root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let preview = if scale <= 1 {
            frame.clone()
        } else {
            image::imageops::resize(
                frame,
                64 * scale,
                64 * scale,
                image::imageops::FilterType::Nearest,
            )
        };
        preview.save(path)?;
    }
    Ok(())
}

pub struct Display {
    pub pixoo: Arc<Pixoo>,
    tx: watch::Sender<(u64, Content)>,
    generation: Arc<AtomicU64>,
}
impl Display {
    pub fn new(pixoo: Arc<Pixoo>) -> (Self, watch::Receiver<(u64, Content)>) {
        let (tx, rx) = watch::channel((0, Content::Hold));
        (
            Self {
                pixoo,
                tx,
                generation: Arc::new(AtomicU64::new(0)),
            },
            rx,
        )
    }
    pub fn show(&self, content: Content) {
        let n = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.tx.send_replace((n, content));
    }
    pub fn refresh(&self) {
        let content = self.tx.borrow().1.clone();
        self.show(content);
    }
    pub async fn run(
        self: Arc<Self>,
        mut rx: watch::Receiver<(u64, Content)>,
        runtime: DisplayRuntime,
    ) {
        let DisplayRuntime {
            root,
            data,
            port,
            db,
            status,
            cancel,
        } = runtime;
        // Retry transient Pixoo failures quickly, while backing off if the
        // device stays offline. A new display command resets the backoff.
        let mut retry_delay = Duration::from_secs(2);
        loop {
            let (revision, content) = rx.borrow_and_update().clone();
            let cfg = self.pixoo.cfg.get();
            let result = async {
                let mut composition = None;
                let mut still = None;
                match content {
                    Content::Hold => return Ok::<(), anyhow::Error>(()),
                    Content::Fallback(turn) => {
                        let p = if turn {
                            &cfg.fallback.side_flip_image_path
                        } else {
                            &cfg.fallback.image_path
                        };
                        if p.is_empty() {
                            return Ok(());
                        };
                        let path = root.join(p).canonicalize()?;
                        ensure!(
                            path.starts_with(root.join("assets").canonicalize()?),
                            "Fallback outside assets"
                        );
                        still = Some(
                            decode(&std::fs::read(path)?)?
                                .resize_exact(64, 64, image::imageops::FilterType::Triangle)
                                .to_rgb8(),
                        );
                    }
                    Content::SideFlip(next_side) => {
                        let path = root
                            .join(&cfg.fallback.side_flip_image_path)
                            .canonicalize()?;
                        ensure!(
                            path.starts_with(root.join("assets").canonicalize()?),
                            "Side-flip prompt outside assets"
                        );
                        let image = decode(&std::fs::read(path)?)?
                            .resize_exact(64, 64, image::imageops::FilterType::Nearest)
                            .to_rgb8();
                        still = Some(side_flip_frame(&root, image, &next_side)?);
                    }
                    Content::Track(t) => {
                        // Artwork is optional. A CDN outage or a broken URL must not
                        // suppress the Pixoo update for an otherwise valid song.
                        let frames = if cfg.image.live_covers
                            && cfg.image.show_cover
                            && live::enabled()
                            && let Some(dir) = live::for_track(&data, &db, &t)
                            && dir.join("pixoo.gif").is_file()
                        {
                            match tokio::task::spawn_blocking(move || live::load(&dir)).await? {
                                Ok(frames) => frames,
                                Err(e) => {
                                    db.log("WARNING", &format!("Using static artwork: {e}"));
                                    Vec::new()
                                }
                            }
                        } else {
                            Vec::new()
                        };
                        let cover = if let Some(first) = frames.first() {
                            DynamicImage::ImageRgb8(first.clone())
                        } else if let Some(url) = &t.cover_url {
                            let downloaded = async {
                                let u = url::Url::parse(url)?;
                                ensure!(
                                    ["https", "http"].contains(&u.scheme()),
                                    "Invalid cover URL"
                                );
                                let bytes = net::bytes(
                                    self.pixoo.client.get(u).send().await?,
                                    8 * 1024 * 1024,
                                )
                                .await?;
                                decode(&bytes)
                            }
                            .await;
                            match downloaded {
                                Ok(image) => image,
                                Err(e) => {
                                    db.log(
                                        "WARNING",
                                        &format!(
                                            "Album artwork unavailable; using blank cover: {e}"
                                        ),
                                    );
                                    DynamicImage::new_rgb8(64, 64)
                                }
                            }
                        } else {
                            DynamicImage::new_rgb8(64, 64)
                        };
                        let mut c = Composition::new(&root, &cfg, &t, cover)?;
                        c.set_live_frames(frames);
                        let mut persisted_status: Option<(Mode, Value)> = None;
                        status.send_if_modified(|v| {
                            if v["artist"] == t.artist && v["title"] == t.title {
                                v["bg_color"] = json!(c.background);
                                v["updated_at"] = json!(chrono::Utc::now().timestamp_millis());
                                let mode = match v["source"].as_str() {
                                    Some("vinyl") => Some(Mode::Vinyl),
                                    Some("spotify") => Some(Mode::Spotify),
                                    _ => None,
                                };
                                if let Some(mode) = mode {
                                    persisted_status = Some((mode, v.clone()));
                                }
                                true
                            } else {
                                false
                            }
                        });
                        if let Some((mode, value)) = persisted_status
                            && let Err(e) = db.save_status(mode, &value)
                        {
                            db.log(
                                "ERROR",
                                &format!("Saving tinted dashboard status failed: {e}"),
                            );
                        }
                        composition = Some(c);
                    }
                }
                if let Some(c) = &composition
                    && cfg.homeassistant.use_ha
                    && !cfg.homeassistant.base_url.is_empty()
                {
                    let [r, g, b] = c.background;
                    let url = format!(
                        "{}/api/webhook/{}",
                        cfg.homeassistant.base_url.trim_end_matches('/'),
                        cfg.homeassistant.webhook_id
                    );
                    if let Err(e) = self
                        .pixoo
                        .client
                        .post(url)
                        .timeout(Duration::from_secs(3))
                        .json(&json!({"r":r,"g":g,"b":b}))
                        .send()
                        .await
                        .and_then(reqwest::Response::error_for_status)
                    {
                        db.log(
                            "WARNING",
                            &format!("Home Assistant color sync failed: {}", e.without_url()),
                        );
                    }
                }
                // Preserve configured debug export options. One diagnostic PNG
                // per content revision, never one file per scrolling frame.
                if !cfg.debug.pixoo_frame_path.is_empty() || !cfg.debug.preview_path.is_empty() {
                    let diagnostic = composition
                        .as_ref()
                        .map(|c| c.frame(0))
                        .or_else(|| still.clone());
                    if let Some(frame) = diagnostic
                        && let Err(e) = save_debug_images(&root, &cfg, &frame)
                    {
                        db.log("WARNING", &format!("Debug image export failed: {e}"));
                    }
                }
                let export_gifs = |source: Option<PathBuf>| {
                    if !cfg.debug.save_pixoo_gif && !cfg.debug.save_preview_gif {
                        return;
                    }
                    let dir = root.join("data/debug");
                    let generation = self.generation.clone();
                    let db = db.clone();
                    let debug = cfg.debug.clone();
                    let speed = cfg.image.marquee_speed;
                    let content = source
                        .is_none()
                        .then(|| (composition.clone(), still.clone()));
                    tokio::task::spawn_blocking(move || {
                        let current = || generation.load(Ordering::SeqCst) == revision;
                        let result = debug_gif::export(&dir, &debug, current, |path| {
                            if let Some(source) = source {
                                std::fs::copy(source, path)?;
                            } else if let Some((track, image)) = content {
                                write_pixoo_gif(path, track.as_ref(), image.as_ref(), speed)?;
                            }
                            Ok(())
                        });
                        if let Err(e) = result {
                            db.log("WARNING", &format!("Debug GIF export failed: {e}"));
                        }
                    });
                };
                if cfg.divoom.animation_mode == "gif_url" {
                    // Static images must replace the device-side song GIF too.
                    // Draw/SendHttpGif alone can flash briefly, then the old
                    // URL-GIF resumes until the next 30-second refresh.
                    let token = uuid::Uuid::new_v4().simple().to_string();
                    let dir = data.join("animations");
                    std::fs::create_dir_all(&dir)?;
                    write_pixoo_gif(
                        &dir.join(format!("{token}.gif")),
                        composition.as_ref(),
                        still.as_ref(),
                        cfg.image.marquee_speed,
                    )?;
                    export_gifs(Some(dir.join(format!("{token}.gif"))));
                    // Keep disk use bounded; a previously served GIF may remain cached by Pixoo.
                    let mut files = std::fs::read_dir(&dir)?
                        .filter_map(Result::ok)
                        .filter(|e| e.path().extension().is_some_and(|x| x == "gif"))
                        .collect::<Vec<_>>();
                    files.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
                    let remove = files.len().saturating_sub(8);
                    for e in files.into_iter().take(remove) {
                        std::fs::remove_file(e.path())?;
                    }
                    let base = if let Ok(u) = std::env::var("VINYLPI_PUBLIC_URL") {
                        u
                    } else {
                        let sock = std::net::UdpSocket::bind("0.0.0.0:0")?;
                        sock.connect(format!("{}:80", self.pixoo.cfg.get().divoom.ip))?;
                        format!("http://{}:{port}", sock.local_addr()?.ip())
                    };
                    let url = format!(
                        "{}/api/pixoo/animation/{token}.gif",
                        base.trim_end_matches('/')
                    );
                    ensure!(url.len() <= 255, "Pixoo GIF URL too long");
                    self.pixoo
                        .command_if_current(
                            json!({"Command":"Device/PlayTFGif","FileType":2,"FileName":url}),
                            revision,
                            &self.generation,
                        )
                        .await?;
                    return Ok(());
                }
                export_gifs(None);
                if cfg.divoom.animation_mode == "rgb_animation" {
                    let started = Instant::now();
                    self.pixoo
                        .rgb_animation(
                            composition.as_ref(),
                            still.as_ref(),
                            cfg.image.marquee_speed,
                            revision,
                            &self.generation,
                        )
                        .await?;
                    if self.generation.load(Ordering::SeqCst) == revision {
                        let (offsets, delay_ms) =
                            rgb_animation_plan(composition.as_ref(), cfg.image.marquee_speed);
                        db.log("DEBUG", &format!(
                            "Pixoo RGB animation uploaded: {} frame(s), {} ms/frame, upload {:.0} ms",
                            offsets.len(), delay_ms, started.elapsed().as_secs_f64() * 1000.0
                        ));
                    }
                    return Ok(());
                }
                let animated = composition.as_ref().is_some_and(Composition::animated);
                let scroll_started = Instant::now();
                let mut last_sent_offset = None;
                // Optional, low-overhead diagnostics. Enable on the Pi using
                // VINYLPI_PERF_LOG=1 to report *actual* successful Pixoo FPS.
                let perf_enabled = std::env::var_os("VINYLPI_PERF_LOG").is_some();
                let mut perf_started = Instant::now();
                let mut perf_frames = 0u64;
                let mut perf_send_duration = Duration::ZERO;
                loop {
                    if self.generation.load(Ordering::SeqCst) != revision || cancel.is_cancelled() {
                        break;
                    };
                    let elapsed = scroll_started.elapsed();
                    let offset = marquee_offset(elapsed, cfg.image.marquee_speed);
                    let live_index = (elapsed.as_millis() / u128::from(live::DELAY_MS)) as usize;
                    let stamp = composition.as_ref().map(|c| {
                        (
                            if c.scrolling() { offset } else { 0 },
                            if c.live.is_empty() { 0 } else { live_index },
                        )
                    });
                    if animated && last_sent_offset == stamp {
                        let mut wait = time_to_next_pixel(elapsed, cfg.image.marquee_speed);
                        if composition.as_ref().is_some_and(|c| !c.live.is_empty()) {
                            let next = Duration::from_millis(
                                u64::from(live::DELAY_MS)
                                    - elapsed.as_millis() as u64 % u64::from(live::DELAY_MS),
                            );
                            wait = if composition.as_ref().is_some_and(Composition::scrolling) {
                                wait.min(next)
                            } else {
                                next
                            };
                        }
                        tokio::time::sleep(wait).await;
                        continue;
                    }
                    let frame = if let Some(c) = &composition {
                        c.frame_at(offset, live_index)
                    } else {
                        still.as_ref().context("No frame")?.clone()
                    };
                    let send_started = Instant::now();
                    self.pixoo.frame(&frame, revision, &self.generation).await?;
                    last_sent_offset = stamp;
                    if perf_enabled && animated {
                        perf_frames += 1;
                        perf_send_duration += send_started.elapsed();
                        if perf_started.elapsed() >= Duration::from_secs(10) {
                            tracing::info!(
                                fps = perf_frames as f64 / perf_started.elapsed().as_secs_f64(),
                                avg_send_ms =
                                    perf_send_duration.as_secs_f64() * 1000.0 / perf_frames as f64,
                                requested_px_s = cfg.image.marquee_speed,
                                "Pixoo live-frame performance"
                            );
                            perf_started = Instant::now();
                            perf_frames = 0;
                            perf_send_duration = Duration::ZERO;
                        }
                    }
                    if !animated {
                        break;
                    };
                    tokio::time::sleep(Duration::from_secs_f64(cfg.image.sleep_seconds)).await;
                }
                Ok(())
            };
            let mut wait = Duration::from_secs(30);
            tokio::select! {
                biased;
                _ = cancel.cancelled() => break,
                changed = rx.changed() => {
                    if changed.is_err() { break; }
                    retry_delay = Duration::from_secs(2);
                    continue;
                }
                result = result => {
                    if let Err(e) = result {
                        db.log("WARNING", &format!("Display update failed; retrying: {e}"));
                        wait = retry_delay;
                        retry_delay = (retry_delay * 2).min(Duration::from_secs(30));
                    } else {
                        retry_delay = Duration::from_secs(2);
                        // Both device-side animation modes loop autonomously.
                        // Avoid restarting their playback every 30 seconds.
                        if matches!(cfg.divoom.animation_mode.as_str(), "gif_url" | "rgb_animation") {
                            wait = Duration::from_secs(5 * 60);
                        }
                    }
                }
            }
            tokio::select! {
                _ = cancel.cancelled() => break,
                changed = rx.changed() => {
                    if changed.is_err() { break; }
                    retry_delay = Duration::from_secs(2);
                }
                _ = tokio::time::sleep(wait) => {
                    if !matches!(rx.borrow().1, Content::Hold) { continue; }
                }
            }
        }
    }
}
