//! Native 1080x1920 share artwork, equivalent to the legacy PIL Spin Report.
//! The only external asset requests are public album-cover CDNs.
use crate::api::App;
use anyhow::{Context, Result};
use fontdue::{Font, FontSettings};
use image::{Rgb, RgbImage, imageops::FilterType};
use serde_json::Value;
use std::path::{Path, PathBuf};

const W: u32 = 1080;
const H: u32 = 1920;
const INK: [u8; 3] = [13, 15, 22];
const SURFACE: [u8; 3] = [16, 18, 26];
const BORDER: [u8; 3] = [62, 66, 83];
const WHITE: [u8; 3] = [239, 240, 245];
const MUTED: [u8; 3] = [159, 164, 180];

struct Fonts {
    normal: Font,
    bold: Font,
    pixel: Font,
}
fn load_font(root: &Path, candidates: &[&str]) -> Result<Font> {
    for path in candidates {
        let p = root.join(path);
        if let Ok(bytes) = std::fs::read(p)
            && let Ok(font) = Font::from_bytes(bytes, FontSettings::default())
        {
            return Ok(font);
        }
    }
    anyhow::bail!("No usable image font found")
}
impl Fonts {
    fn new(root: &Path) -> Result<Self> {
        // Keep the original sans-serif typography on Linux and use real
        // sans-serif system fonts on Windows, never a pixel-font substitute.
        let windows_fonts = std::env::var_os("WINDIR")
            .or_else(|| std::env::var_os("SystemRoot"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
            .join("Fonts");
        Ok(Self {
            normal: load_font(
                root,
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                    "/usr/share/fonts/truetype/liberation2/LiberationSans-Regular.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
                    "/System/Library/Fonts/Supplemental/Arial.ttf",
                ],
            )
            .or_else(|_| {
                load_font(
                    &windows_fonts,
                    &["DejaVuSans.ttf", "arial.ttf", "segoeui.ttf"],
                )
            })
            .context("No regular sans-serif font found for Spin Report")?,
            bold: load_font(
                root,
                &[
                    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                    "/usr/share/fonts/truetype/liberation2/LiberationSans-Bold.ttf",
                    "/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf",
                    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
                ],
            )
            .or_else(|_| {
                load_font(
                    &windows_fonts,
                    &["DejaVuSans-Bold.ttf", "arialbd.ttf", "segoeuib.ttf"],
                )
            })
            .context("No bold sans-serif font found for Spin Report")?,
            pixel: load_font(
                root,
                &[
                    "assets/fonts/VCR_OSD_MONO_1.001.ttf",
                    "assets/fonts/vinylpixel.ttf",
                ],
            )?,
        })
    }
}
struct Poster {
    img: RgbImage,
    fonts: Fonts,
    accent: [u8; 3],
}
impl Poster {
    fn new(root: &Path, accent: [u8; 3]) -> Result<Self> {
        Ok(Self {
            img: RgbImage::from_pixel(W, H, Rgb(INK)),
            fonts: Fonts::new(root)?,
            accent,
        })
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
        for yy in y.max(0)..(y + h).min(H as i32) {
            for xx in x.max(0)..(x + w).min(W as i32) {
                self.img.put_pixel(xx as u32, yy as u32, Rgb(c));
            }
        }
    }
    fn circle(&mut self, cx: i32, cy: i32, r: i32, c: [u8; 3], stroke: bool) {
        for yy in (cy - r).max(0)..=(cy + r).min(H as i32 - 1) {
            let dy = yy - cy;
            let dx = ((r * r - dy * dy) as f64).sqrt() as i32;
            if stroke {
                for x in [cx - dx, cx + dx] {
                    if (0..W as i32).contains(&x) {
                        self.img.put_pixel(x as u32, yy as u32, Rgb(c));
                    }
                }
            } else {
                self.rect(cx - dx, yy, 2 * dx + 1, 1, c);
            }
        }
    }
    fn font(&self, variant: u8) -> &Font {
        match variant {
            1 => &self.fonts.bold,
            2 => &self.fonts.pixel,
            _ => &self.fonts.normal,
        }
    }
    fn width(&self, text: &str, size: f32, variant: u8) -> i32 {
        text.chars()
            .map(|c| self.font(variant).metrics(c, size).advance_width)
            .sum::<f32>()
            .ceil() as i32
    }
    fn fit(&self, text: &str, size: f32, variant: u8, max: i32) -> String {
        if self.width(text, size, variant) <= max {
            return text.to_owned();
        }
        let mut s = String::new();
        for ch in text.chars() {
            let next = format!("{s}{ch}…");
            if self.width(&next, size, variant) > max {
                break;
            }
            s.push(ch);
        }
        format!("{s}…")
    }
    fn text(&mut self, x: i32, y: i32, text: &str, size: f32, variant: u8, color: [u8; 3]) {
        let mut at = x as f32;
        for ch in text.chars() {
            let (metrics, bitmap) = self.font(variant).rasterize(ch, size);
            // Fontdue ymin is the glyph's bottom bearing relative to the
            // baseline. Height-only centering made descenders, capitals and
            // lowercase letters jump independently (the 'wobbly' text).
            let baseline = y + size.round() as i32;
            let top = baseline - metrics.height as i32 - metrics.ymin;
            for by in 0..metrics.height {
                let dy = top + by as i32;
                if !(0..H as i32).contains(&dy) {
                    continue;
                }
                for bx in 0..metrics.width {
                    let dx = at as i32 + metrics.xmin + bx as i32;
                    if !(0..W as i32).contains(&dx) {
                        continue;
                    }
                    let a = bitmap[by * metrics.width + bx] as u16;
                    if a == 0 {
                        continue;
                    }
                    let p = self.img.get_pixel_mut(dx as u32, dy as u32);
                    for (n, v) in color.iter().enumerate() {
                        p.0[n] = ((p.0[n] as u16 * (255 - a) + *v as u16 * a) / 255) as u8;
                    }
                }
            }
            at += metrics.advance_width;
        }
    }
    fn right(&mut self, right: i32, y: i32, text: &str, size: f32, variant: u8, color: [u8; 3]) {
        self.text(
            right - self.width(text, size, variant),
            y,
            text,
            size,
            variant,
            color,
        )
    }
    fn centered(&mut self, y: i32, text: &str, size: f32, variant: u8, color: [u8; 3]) {
        self.text(
            (W as i32 - self.width(text, size, variant)) / 2,
            y,
            text,
            size,
            variant,
            color,
        );
    }
    fn record_grooves(&mut self) {
        // Anti-aliased concentric grooves, strongest near the upper right.
        for y in 0..800 {
            for x in 340..W {
                let dx = x as f32 - 912.;
                let dy = y as f32 - 235.;
                let r = dx.hypot(dy);
                if !(130.0..550.0).contains(&r) {
                    continue;
                }
                let ring = (r / 10.).round() * 10.;
                let line = (1.25 - (r - ring).abs()).clamp(0., 1.);
                let fade =
                    ((550. - r) / 100.).clamp(0., 1.) * ((650. - y as f32) / 240.).clamp(0., 1.);
                let light = 0.65 + 0.35 * (dx / r).abs();
                let strength = if ring as i32 % 40 == 0 { 44. } else { 31. };
                let pixel = self.img.get_pixel_mut(x, y);
                for channel in &mut pixel.0 {
                    *channel = channel.saturating_add((strength * line * fade * light) as u8);
                }
            }
        }
        self.circle(912, 235, 57, BORDER, false);
        self.circle(912, 235, 53, [27, 29, 38], false);
        self.circle(912, 235, 8, self.accent, false);
    }
    fn ranked(&mut self, title: &str, items: &[Value], x: i32, y: i32, unit: &str) {
        let right = x + 444;
        self.text(x, y, title, 30., 1, WHITE);
        self.right(right, y + 9, unit, 17., 2, MUTED);
        self.rect(x, y + 57, 444, 2, BORDER);
        for (i, item) in items.iter().take(5).enumerate() {
            let yy = y + 73 + i as i32 * 76;
            let count = item["count"].as_i64().unwrap_or(0).to_string();
            let name = item["name"].as_str().unwrap_or("—");
            let available = 444 - 48 - self.width(&count, 25., 1) - 16;
            let label = self.fit(name, 23., 1, available);
            self.text(x, yy + 13, &format!("{:02}", i + 1), 19., 2, self.accent);
            self.text(x + 48, yy + 10, &label, 23., 1, WHITE);
            self.right(right, yy + 9, &count, 25., 1, self.accent);
            if i + 1 < items.len().min(5) {
                self.rect(x, yy + 63, 444, 1, BORDER);
            }
        }
        if items.is_empty() {
            self.text(x, y + 90, "No data yet", 23., 0, MUTED);
        }
    }
    fn album_cover(&mut self, image: Option<&RgbImage>, cx: i32, cy: i32, size: i32, shade: f32) {
        let x = cx - size / 2;
        let y = cy - size / 2;
        let resized = image.map(|img| {
            image::imageops::resize(img, size as u32, size as u32, FilterType::Lanczos3)
        });
        let radius = 16_i32.min(size / 2);
        // Round only the artwork itself, not its surrounding layout. Draw the
        // outer covers first so the leading album is never obscured.
        for yy in 0..size {
            for xx in 0..size {
                let dx = (radius - xx).max(0).max(xx - (size - radius - 1));
                let dy = (radius - yy).max(0).max(yy - (size - radius - 1));
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
                let color = if let Some(img) = &resized {
                    img.get_pixel(xx as u32, yy as u32).0
                } else {
                    let r = (xx as f32 - size as f32 / 2.).hypot(yy as f32 - size as f32 / 2.);
                    if r < size as f32 * 0.10 {
                        self.accent
                    } else if r < size as f32 * 0.39 && (r % 9.) < 1.6 {
                        BORDER
                    } else if r < size as f32 * 0.40 {
                        SURFACE
                    } else {
                        [37, 39, 49]
                    }
                };
                let color = color.map(|v| (v as f32 * shade) as u8);
                self.img
                    .put_pixel((x + xx) as u32, (y + yy) as u32, Rgb(color));
            }
        }
    }
    fn album_stack(&mut self, albums: &[Value], artwork: &[Option<RgbImage>], unit: &str) {
        if albums.is_empty() {
            self.centered(830, "No album data available yet", 25., 0, MUTED);
            return;
        }
        // Spatial order: 4, 2, 1, 3, 5; painter order is back to front.
        for (rank, cx, cy, size, shade) in [
            (3, 173, 850, 210, 0.50),
            (4, 907, 850, 210, 0.50),
            (1, 328, 830, 268, 0.72),
            (2, 752, 830, 268, 0.72),
            (0, 540, 811, 342, 1.0),
        ] {
            if rank < albums.len() {
                self.album_cover(
                    artwork.get(rank).and_then(Option::as_ref),
                    cx,
                    cy,
                    size,
                    shade,
                );
            }
        }
        let title = self.fit(albums[0]["name"].as_str().unwrap_or("—"), 30., 1, 880);
        self.centered(1000, &title, 30., 1, WHITE);
        let count = albums[0]["count"].as_i64().unwrap_or(0);
        let label = match (unit, count) {
            ("session", 1) => "session",
            ("session", _) => "sessions",
            (_, 1) => "listen",
            _ => "listens",
        };
        self.centered(1042, &format!("#1 / {count} {label}"), 20., 2, self.accent);
    }
}
fn accent(scope: &str) -> [u8; 3] {
    match scope {
        "spotify" => [63, 206, 131],
        "combined" => [157, 131, 241],
        _ => [245, 197, 66],
    }
}
fn duration(seconds: f64) -> String {
    let mins = (seconds.max(0.) / 60.).round() as u64;
    if mins >= 60 {
        format!("{} h {:02} min", mins / 60, mins % 60)
    } else {
        format!("{mins} min")
    }
}
fn allowed_cover_url(url: &url::Url) -> bool {
    if url.scheme() != "https" || url.port_or_known_default() != Some(443) {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.to_ascii_lowercase();
    // Validated again after every redirect; no HTTP or LAN URLs.
    [
        "mzstatic.com",
        "scdn.co",
        "discogs.com",
        "discogsusercontent.com",
        "coverartarchive.org",
        "musicbrainz.org",
        "archive.org",
        "lastfm.freetls.fastly.net",
        "images.genius.com",
        "last.fm",
    ]
    .iter()
    .any(|domain| host == *domain || host.ends_with(&format!(".{domain}")))
}
async fn cover(client: &reqwest::Client, url: &str) -> Option<RgbImage> {
    let parsed = url::Url::parse(url).ok()?;
    if !allowed_cover_url(&parsed) {
        return None;
    }
    let response = client
        .get(parsed)
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() || response.content_length().is_some_and(|l| l > 3_000_000) {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    if bytes.len() > 3_000_000 {
        return None;
    }
    let img = image::load_from_memory(&bytes).ok()?;
    Some(img.resize_to_fill(342, 342, FilterType::Lanczos3).to_rgb8())
}

pub async fn render(
    app: &App,
    scope: &str,
    year: Option<i32>,
    account: Option<&str>,
) -> Result<Vec<u8>> {
    let account = account.filter(|_| scope != "vinyl");
    let stats = app.db.stats_for_account(scope, year, account)?;
    let accent = accent(scope);
    let mut p = Poster::new(&app.root, accent)?;
    let cover_client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 4 && allowed_cover_url(attempt.url()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .timeout(std::time::Duration::from_secs(5))
        .build()?;
    p.record_grooves();
    p.rect(72, 41, 936, 5, accent);
    p.text(72, 68, "VINYLPI64", 22., 2, accent);
    p.right(1008, 70, "LISTENING STATS", 17., 2, MUTED);
    p.rect(72, 119, 936, 2, BORDER);
    p.text(72, 145, "Spin Report", 84., 1, WHITE);
    p.text(
        76,
        268,
        &year.map_or("ALL TIME".to_owned(), |y| y.to_string()),
        26.,
        2,
        MUTED,
    );
    let source_label = if let Some(id) = account {
        let name = app.db.query("SELECT COALESCE(NULLIF(display_name,''),account_id) name FROM spotify_accounts WHERE account_id=?", [id])?;
        format!(
            "{} / {}",
            scope.to_ascii_uppercase(),
            name.first()
                .and_then(|v| v["name"].as_str())
                .unwrap_or("ACCOUNT")
        )
    } else {
        scope.to_ascii_uppercase()
    };
    let mut label_size = 24.;
    while p.width(&source_label, label_size, 2) > 900 && label_size > 12. {
        label_size -= 1.;
    }
    let source_label = p.fit(&source_label, label_size, 2, 900);
    p.text(76, 313, &source_label, label_size, 2, accent);

    p.text(76, 392, "TOTAL LISTENING TIME", 23., 2, accent);
    let minutes = stats["total_minutes_listened"]
        .as_i64()
        .unwrap_or(0)
        .to_string();
    // Shrink exceptionally long counters, but never truncate the number.
    let mut size = 136.;
    while p.width(&minutes, size, 1) > 550 && size > 24. {
        size -= 2.;
    }
    p.text(68, 420 + (136. - size) as i32, &minutes, size, 1, WHITE);
    p.text(76, 565, "minutes listened", 29., 0, MUTED);
    p.rect(670, 452, 1, 140, BORDER);
    if scope == "vinyl" {
        p.text(700, 455, "PICKUP USAGE", 20., 2, accent);
        let usage = duration(stats["pickup_usage_seconds"].as_f64().unwrap_or(0.));
        let mut usage_size = 32.;
        while p.width(&usage, usage_size, 1) > 308 && usage_size > 14. {
            usage_size -= 1.;
        }
        p.text(700, 492, &usage, usage_size, 1, WHITE);
        p.text(700, 548, "USB audio activity", 19., 0, MUTED);
    } else {
        p.text(700, 455, "SOURCE", 20., 2, accent);
        p.text(
            700,
            492,
            if scope == "spotify" {
                "Spotify"
            } else {
                "Vinyl + Spotify"
            },
            29.,
            1,
            WHITE,
        );
        p.text(700, 548, "Listening history", 19., 0, MUTED);
    }

    let albums = stats["top_albums"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    // Keep the actual top five ranks even when one artwork URL is missing or
    // stale. Parallel requests bound the wait to one cover timeout, not five.
    let artwork = futures_util::future::join_all(albums.iter().take(5).map(|entry| {
        let client = &cover_client;
        async move {
            match entry["cover_url"].as_str() {
                Some(url) => cover(client, url).await,
                None => None,
            }
        }
    }))
    .await;
    p.album_stack(
        albums,
        &artwork,
        if scope == "vinyl" {
            "session"
        } else {
            "listen"
        },
    );
    let artists = stats["top_artists"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    p.ranked("Top 5 artists", artists, 72, 1128, "PLAYS");
    p.ranked(
        "Top 5 albums",
        albums,
        564,
        1128,
        if scope == "vinyl" {
            "SESSIONS"
        } else {
            "LISTENS"
        },
    );

    p.rect(72, 1612, 936, 2, BORDER);
    p.text(72, 1637, "Top genres", 30., 1, WHITE);
    p.right(1008, 1646, "PLAYS", 17., 2, MUTED);
    let genres = stats["top_genres"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    if genres.is_empty() {
        p.text(72, 1705, "No genre data available yet.", 23., 0, MUTED);
    }
    for (i, g) in genres.iter().take(5).enumerate() {
        let col = if i < 3 { 0 } else { 1 };
        let row = if col == 0 { i } else { i - 3 };
        let x = if col == 0 { 72 } else { 564 };
        let y = 1698 + row as i32 * 50;
        let count = g["count"].as_i64().unwrap_or(0).to_string();
        let available = 444 - 48 - p.width(&count, 23., 1) - 16;
        p.text(x, y + 3, &format!("{:02}", i + 1), 19., 2, accent);
        let label = p.fit(g["name"].as_str().unwrap_or("Unknown"), 23., 1, available);
        p.text(x + 48, y, &label, 23., 1, WHITE);
        p.right(x + 444, y, &count, 23., 1, accent);
    }
    p.rect(72, 1880, 936, 2, BORDER);
    p.text(74, 1889, "VINYLPI64", 17., 2, accent);
    p.right(
        1006,
        1889,
        &format!("SOURCE / {}", scope.to_uppercase()),
        16.,
        2,
        MUTED,
    );
    crate::display::png(p.img).context("PNG encoding failed")
}
