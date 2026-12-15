use crate::{config::Config, model::Track};
use anyhow::{Result, ensure};
use base64::Engine;
use image::{DynamicImage, Rgb, RgbImage};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    time::Duration,
};

pub fn decode(data: &[u8]) -> Result<DynamicImage> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    r.limits(limits);
    Ok(r.decode()?)
}
pub fn png(img: RgbImage) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    DynamicImage::ImageRgb8(img).write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}
pub fn font(root: &Path, path: &str) -> Result<fontdue::Font> {
    let p = root.join(path);
    let canonical = p.canonicalize()?;
    ensure!(
        canonical.starts_with(root.join("assets").canonicalize()?),
        "Font outside asset directory"
    );
    let bytes = std::fs::read(canonical)?;
    fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default())
        .map_err(|e| anyhow::anyhow!("Invalid font: {e}"))
}

pub(crate) fn font_size_for_cap_height(font: &fontdue::Font, height: f32) -> Option<f32> {
    if !font.has_glyph('A') {
        return None;
    }

    // Bitmap height rounds up to whole rows. Use the outline so a pixel grid
    // that only fills part of its last row does not look like a size match.
    let cap_height = font.metrics('A', 1.0).bounds.height;
    if cap_height.is_finite() && cap_height > 0.0 {
        Some((height / cap_height).clamp(1.0, 128.0))
    } else {
        None
    }
}

pub fn text_sprite(
    font: &fontdue::Font,
    text: &str,
    height: f32,
    color: [u8; 3],
    bg: [u8; 3],
) -> RgbImage {
    let size = font_size_for_cap_height(font, height).unwrap_or_else(|| {
        (1..=48)
            .min_by_key(|s| (font.metrics('A', *s as f32).height as i32 - height as i32).abs())
            .unwrap_or(8) as f32
    });
    let width = text
        .chars()
        .take(300)
        .map(|c| font.metrics(c, size).advance_width)
        .sum::<f32>()
        .ceil()
        .clamp(1., 2048.) as u32;
    let mut img = RgbImage::from_pixel(width, height as u32 + 6, Rgb(bg));
    let mut x = 0f32;
    for c in text.chars().take(300) {
        let (m, bitmap) = font.rasterize(c, size);
        let top = height as i32 - m.height as i32 - m.ymin;
        for gy in 0..m.height {
            for gx in 0..m.width {
                let px = x as i32 + m.xmin + gx as i32;
                let py = top + gy as i32;
                if px >= 0 && py >= 0 && px < width as i32 && py < img.height() as i32 {
                    let alpha = bitmap[gy * m.width + gx] as f32 / 255.;
                    let mut rgb = [0; 3];
                    for i in 0..3 {
                        rgb[i] = (bg[i] as f32 * (1. - alpha) + color[i] as f32 * alpha) as u8;
                    }
                    img.put_pixel(px as u32, py as u32, Rgb(rgb));
                }
            }
        }
        x += m.advance_width;
    }
    img
}
pub fn dominant(cover: &RgbImage) -> [u8; 3] {
    let mut bins = std::collections::BTreeMap::<[u8; 3], usize>::new();
    for p in cover.pixels() {
        let k = [
            p[0] / 32 * 32 + 16,
            p[1] / 32 * 32 + 16,
            p[2] / 32 * 32 + 16,
        ];
        *bins.entry(k).or_default() += 1;
    }
    bins.into_iter()
        .max_by_key(|(c, n)| {
            let max = *c.iter().max().unwrap() as usize;
            let min = *c.iter().min().unwrap() as usize;
            n * (32 + max - min)
        })
        .map(|(c, _)| c)
        .unwrap_or([40, 40, 40])
}
/// A marquee position is measured in pixels from the start of playback,
/// rather than in frames sent to the Pixoo. HTTP latency can be substantial,
/// so a fixed one-pixel step per request makes scroll speed ineffective.
pub(super) fn marquee_offset(elapsed: Duration, pixels_per_second: f64) -> u32 {
    (elapsed.as_secs_f64() * pixels_per_second)
        .floor()
        .clamp(0.0, u32::MAX as f64) as u32
}

/// Wait only until the next distinct pixel. This avoids repeatedly sending
/// identical frames at slow speeds, while allowing fast speeds to use all
/// throughput available from the Pixoo's HTTP endpoint.
pub(super) fn time_to_next_pixel(elapsed: Duration, pixels_per_second: f64) -> Duration {
    let current = marquee_offset(elapsed, pixels_per_second);
    let seconds =
        ((current as f64 + 1.0) / pixels_per_second - elapsed.as_secs_f64()).clamp(0.001, 0.250);
    Duration::from_secs_f64(seconds)
}

#[derive(Clone)]
pub struct Composition {
    pub(super) live: Vec<RgbImage>,
    pub(super) cover_rect: (u32, u32),
    pub base: RgbImage,
    pub lines: Vec<(RgbImage, u32)>,
    pub background: [u8; 3],
}
impl Composition {
    pub fn new(root: &Path, cfg: &Config, t: &Track, cover: DynamicImage) -> Result<Self> {
        let c = &cfg.image;
        let cover = cover
            .resize_exact(64, 64, image::imageops::FilterType::Triangle)
            .to_rgb8();
        let mut bg = if c.use_dynamic_bg {
            dominant(&cover)
        } else {
            [
                c.manual_bg_color[0],
                c.manual_bg_color[1],
                c.manual_bg_color[2],
            ]
        };
        let mut fg = if c.use_dynamic_text_color {
            if 0.2126 * bg[0] as f64 + 0.7152 * bg[1] as f64 + 0.0722 * bg[2] as f64 > 128. {
                [0, 0, 0]
            } else {
                [255, 255, 255]
            }
        } else {
            [c.text_color[0], c.text_color[1], c.text_color[2]]
        };
        if c.invert_dynamic_colors {
            std::mem::swap(&mut fg, &mut bg)
        };
        let fields = [
            (c.show_artist, t.artist.as_str()),
            (c.show_title, t.title.as_str()),
            (c.show_album, t.album.as_deref().unwrap_or("")),
        ]
        .into_iter()
        .filter(|(show, _)| *show)
        .map(|(_, text)| {
            if c.uppercase {
                text.to_uppercase()
            } else {
                text.to_string()
            }
        })
        .collect::<Vec<_>>();
        let text_height = fields.len() as u32 * c.font_size as u32
            + fields.len().saturating_sub(1) as u32 * c.line_spacing_margin as u32;
        let mut y = c.top_margin as u32;
        let mut base = RgbImage::from_pixel(64, 64, Rgb(bg));
        let mut cover_rect = (0, 0);
        if c.show_cover {
            let available = 64u32.saturating_sub(
                y + text_height
                    + if fields.is_empty() {
                        0
                    } else {
                        c.margin_image_text as u32
                    },
            );
            let size = (c.cover_size as u32).min(available).max(1);
            cover_rect = (size, y);
            let resized =
                image::imageops::resize(&cover, size, size, image::imageops::FilterType::Triangle);
            image::imageops::overlay(&mut base, &resized, ((64 - size) / 2) as i64, y as i64);
            y += size + c.margin_image_text as u32;
        }
        let font = font(root, &c.font_path)?;
        let mut lines = vec![];
        for text in fields {
            lines.push((text_sprite(&font, &text, c.font_size as f32, fg, bg), y));
            y += c.font_size as u32 + c.line_spacing_margin as u32;
        }
        Ok(Self {
            live: Vec::new(),
            cover_rect,
            base,
            lines,
            background: bg,
        })
    }
    pub(super) fn scroll_cycle(&self) -> u32 {
        self.lines
            .iter()
            .filter(|(s, _)| s.width() > 64)
            .map(|(s, _)| s.width() + 20)
            .max()
            .unwrap_or(64)
    }
    pub(super) fn set_live_frames(&mut self, frames: Vec<RgbImage>) {
        let size = self.cover_rect.0;
        if size != 0 {
            self.live = frames
                .into_iter()
                .map(|img| {
                    image::imageops::resize(&img, size, size, image::imageops::FilterType::Triangle)
                })
                .collect();
        }
    }
    pub fn frame(&self, offset: u32) -> RgbImage {
        self.frame_at(offset, 0)
    }
    pub(super) fn frame_at(&self, offset: u32, index: usize) -> RgbImage {
        let mut frame = self.base.clone();
        if !self.live.is_empty() {
            let (size, y) = self.cover_rect;
            image::imageops::overlay(
                &mut frame,
                &self.live[index % self.live.len()],
                ((64 - size) / 2) as i64,
                y as i64,
            );
        }
        let cycle = self.scroll_cycle();
        for (sprite, y) in &self.lines {
            if sprite.width() <= 64 {
                image::imageops::overlay(
                    &mut frame,
                    sprite,
                    ((64 - sprite.width()) / 2) as i64,
                    *y as i64,
                )
            } else {
                // Every overflowing line shares the same period. A shorter
                // artist waits for the longer title instead of drifting.
                let x = -((offset % cycle) as i64);
                image::imageops::overlay(&mut frame, sprite, x, *y as i64);
                image::imageops::overlay(&mut frame, sprite, x + cycle as i64, *y as i64);
            }
        }
        frame
    }
    pub fn animated(&self) -> bool {
        !self.live.is_empty() || self.scrolling()
    }
    pub(super) fn scrolling(&self) -> bool {
        self.lines.iter().any(|(s, _)| s.width() > 64)
    }
}
// Conservative compatibility limit used by pixoo-rest for Draw/SendHttpGif.
// This is not a verified upper bound for every Pixoo firmware version.
const RGB_ANIMATION_MAX_FRAMES: u32 = 59;

/// Sample the entire scroll cycle evenly, rather than cutting off long titles.
/// The uniform frame interval preserves the requested average scroll speed.
pub(super) fn rgb_animation_plan(
    composition: Option<&Composition>,
    marquee_speed: f64,
) -> (Vec<u32>, u32) {
    let Some(c) = composition.filter(|c| c.animated()) else {
        return (vec![0], 100);
    };
    let cycle = c.scroll_cycle();
    if !c.live.is_empty() {
        let n = c.live.len() as u32;
        if !c.scrolling() {
            return (vec![0; n as usize], super::live::DELAY_MS);
        }
        // Fit complete artwork loops and one full text pass in the device buffer.
        let duration = 1000. * f64::from(cycle) / marquee_speed;
        let loops = (duration / f64::from(super::live::DELAY_MS * n)).round() as u32;
        let count = n * loops.clamp(1, RGB_ANIMATION_MAX_FRAMES / n);
        let offsets = (0..count).map(|i| i * cycle / count).collect();
        return (
            offsets,
            (duration / f64::from(count)).round().max(20.) as u32,
        );
    }
    let count = cycle.min(RGB_ANIMATION_MAX_FRAMES);
    let offsets = (0..count).map(|i| i * cycle / count).collect();
    let delay_ms = (1000.0 * f64::from(cycle) / (f64::from(count) * marquee_speed))
        .round()
        .max(1.0) as u32;
    (offsets, delay_ms)
}

pub(super) fn rgb_animation_payload(
    frame: &RgbImage,
    count: usize,
    index: usize,
    delay_ms: u32,
) -> Value {
    json!({
        "Command": "Draw/SendHttpGif",
        "PicNum": count,
        "PicWidth": 64,
        "PicOffset": index,
        "PicID": 1,
        "PicSpeed": delay_ms,
        "PicSpped": delay_ms,
        "PicData": base64::engine::general_purpose::STANDARD.encode(frame.as_raw()),
    })
}

/// Build one adaptive palette for the *entire* Pixoo GIF. The generic GIF
/// encoder derives a new palette for each frame: even unchanged artwork then
/// acquires slightly different colors, causing visible flicker.
fn shared_gif_palette(composition: &Composition) -> Vec<u8> {
    let mut histogram = BTreeMap::<[u8; 3], (u64, [u64; 3])>::new();
    for (img, weight) in std::iter::once((&composition.base, 4_u64))
        .chain(composition.live.iter().map(|img| (img, 1_u64)))
        .chain(composition.lines.iter().map(|(sprite, _)| (sprite, 1_u64)))
    {
        for pixel in img.pixels() {
            let rgb = pixel.0;
            let bucket = [rgb[0] >> 3, rgb[1] >> 3, rgb[2] >> 3];
            let entry = histogram.entry(bucket).or_default();
            entry.0 += weight;
            for (sum, value) in entry.1.iter_mut().zip(rgb) {
                *sum += u64::from(value) * weight;
            }
        }
    }
    let mut groups = histogram.into_iter().collect::<Vec<_>>();
    groups.sort_by(|a, b| b.1.0.cmp(&a.1.0).then_with(|| a.0.cmp(&b.0)));
    let mut palette = vec![composition.background];
    for (_, (count, sums)) in groups {
        if palette.len() == 256 {
            break;
        }
        let color = sums.map(|sum| (sum / count) as u8);
        if !palette.contains(&color) {
            palette.push(color);
        }
    }
    // A 256-color global table eliminates palette changes between frames.
    let mut bytes = palette.into_iter().flatten().collect::<Vec<_>>();
    bytes.resize(256 * 3, 0);
    bytes
}

fn gif_indices(frame: &RgbImage, palette: &[u8], cache: &mut HashMap<[u8; 3], u8>) -> Vec<u8> {
    frame
        .pixels()
        .map(|p| {
            let rgb = p.0;
            *cache.entry(rgb).or_insert_with(|| {
                (0..256usize)
                    .min_by_key(|i| {
                        let idx = *i * 3;
                        (0..3)
                            .map(|channel| {
                                let distance =
                                    i32::from(rgb[channel]) - i32::from(palette[idx + channel]);
                                distance * distance
                            })
                            .sum::<i32>()
                    })
                    .unwrap_or(0) as u8
            })
        })
        .collect()
}

/// Pixoo's URL-GIF player runs on the device itself. Sending a single
/// Draw/SendHttpGif frame does not reliably replace a GIF that is still
/// looping on the device: the frame may flash and the old GIF resumes.
/// Use the SAME URL-GIF player for static content (fallback, side flip, and
/// non-scrolling tracks) so each new image replaces the previous playback.
pub(super) fn write_pixoo_gif(
    path: &Path,
    composition: Option<&Composition>,
    still: Option<&RgbImage>,
    marquee_speed: f64,
) -> Result<()> {
    let palette = composition.map(shared_gif_palette).unwrap_or_default();
    let file = std::fs::File::create(path)?;
    let mut encoder = gif::Encoder::new(file, 64, 64, &palette)?;
    encoder.set_repeat(gif::Repeat::Infinite)?;
    if let Some(c) = composition {
        // A stationary track needs just one frame, not 64 identical frames.
        let cycle = if c.animated() { c.scroll_cycle() } else { 1 };
        // Preserve the full shared scrolling cycle, but cap its frame count.
        let step = cycle.div_ceil(512).max(1) as usize;
        let mut colors = HashMap::new();
        let (offsets, delay) = if c.live.is_empty() {
            (
                (0..cycle).step_by(step).collect::<Vec<_>>(),
                ((step as f64 * 100. / marquee_speed).round() as u16).max(2),
            )
        } else {
            let (offsets, ms) = rgb_animation_plan(Some(c), marquee_speed);
            (offsets, ms.div_ceil(10).min(u16::MAX as u32) as u16)
        };
        for (index, offset) in offsets.into_iter().enumerate() {
            let rgb = c.frame_at(offset, index);
            let frame = gif::Frame {
                width: 64,
                height: 64,
                delay,
                buffer: std::borrow::Cow::Owned(gif_indices(&rgb, &palette, &mut colors)),
                ..Default::default()
            };
            encoder.write_frame(&frame)?;
        }
    } else if let Some(frame) = still {
        // A one-frame GIF will remain on the Pixoo, replacing any earlier
        // Device/PlayTFGif animation rather than briefly overlaying it.
        encoder.write_frame(&gif::Frame::from_rgb_speed(64, 64, frame.as_raw(), 10))?;
    } else {
        anyhow::bail!("No image to encode as Pixoo GIF");
    }
    Ok(())
}

/// Fill the single-letter badge of the configurable side-flip graphic.
/// The bundled image has the word SIDE and a blank badge for the target side.
pub(super) fn side_flip_frame(
    root: &Path,
    mut image: RgbImage,
    next_side: &str,
) -> Result<RgbImage> {
    let side = next_side
        .chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .unwrap_or('?')
        .to_ascii_uppercase();
    // Use pixels from the adjacent badge and label, matching the reusable
    // original asset without hard-coding its palette.
    let mut background = [0, 0, 8];
    let mut background_score = u16::MAX;
    for y in 53..=59 {
        for x in 37..=43 {
            let pixel = image.get_pixel(x, y).0;
            let score = pixel.iter().map(|v| u16::from(*v)).sum::<u16>();
            if score < background_score {
                background = pixel;
                background_score = score;
            }
        }
    }
    let mut accent = [224, 151, 44];
    let mut accent_score = 0u16;
    for y in 54..=58 {
        for x in 21..=36 {
            let pixel = image.get_pixel(x, y).0;
            let max = *pixel.iter().max().unwrap_or(&0) as u16;
            let min = *pixel.iter().min().unwrap_or(&0) as u16;
            let score = (max - min) * 3 + pixel.iter().map(|v| u16::from(*v)).sum::<u16>();
            if score > accent_score {
                accent = pixel;
                accent_score = score;
            }
        }
    }
    for y in 54..=58 {
        for x in 38..=42 {
            image.put_pixel(x, y, Rgb(background));
        }
    }
    let font = font(root, "assets/fonts/vinylpixel.ttf")?;
    let sprite = text_sprite(&font, &side.to_string(), 5., accent, background);
    let width = sprite.width().min(5);
    // Keep all drawing inside the blank badge.
    for y in 0..5u32.min(sprite.height()) {
        for x in 0..width {
            image.put_pixel(38 + (5 - width) / 2 + x, 54 + y, *sprite.get_pixel(x, y));
        }
    }
    Ok(image)
}
