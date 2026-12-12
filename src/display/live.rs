//! Local-only animation storage. No generation or API calls in the display loop.
use crate::{
    db::Db,
    model::{Track, album_identity},
};
use anyhow::{Context, Result, ensure};
use image::{
    AnimationDecoder, ImageDecoder, RgbImage, codecs::gif::GifDecoder, imageops::FilterType,
};
use sha2::{Digest, Sha256};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
};

pub(crate) const MAX_FRAMES: usize = 16;
pub(crate) const DELAY_MS: u32 = 150;

pub(crate) fn enabled() -> bool {
    std::env::var("OPENAI_API_KEY").is_ok_and(|s| !s.trim().is_empty())
}

pub(crate) fn folder(data: &Path, artist: &str, album: &str) -> PathBuf {
    let identity = album_identity(artist, album);
    data.join("living_covers")
        .join(format!("{:x}", Sha256::digest(identity.as_bytes())))
}

pub(crate) fn for_track(data: &Path, db: &Db, t: &Track) -> Option<PathBuf> {
    // Compilations can have a different artist on each track.
    if let Some(id) = t.extra.get("discogs_release_id").and_then(|v| v.as_i64())
        && let Ok(rows) = db.query(
            "SELECT artist,title FROM discogs_releases WHERE release_id=?",
            [id],
        )
        && let Some(row) = rows.first()
    {
        return Some(folder(
            data,
            row["artist"].as_str()?,
            row["title"].as_str()?,
        ));
    }
    let artist = t
        .extra
        .get("spotify_album_artist")
        .and_then(|v| v.as_str())
        .unwrap_or(&t.artist);
    Some(folder(data, artist, t.album.as_deref()?))
}

fn decode(bytes: &[u8], master: bool) -> Result<Vec<RgbImage>> {
    let mut decoder = GifDecoder::new(Cursor::new(bytes))?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && w <= 2048 && h <= 2048 && (!master || (w, h) == (64, 64)),
        "Unsupported GIF dimensions"
    );
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(48 * 1024 * 1024);
    decoder.set_limits(limits)?;
    let mut frames = Vec::new();
    // Decode disposal/delta frames sequentially, keeping only the small copies.
    for frame in decoder.into_frames() {
        ensure!(frames.len() < MAX_FRAMES, "More than 16 frames");
        let img = image::DynamicImage::ImageRgba8(frame?.into_buffer());
        frames.push(if master {
            img.to_rgb8()
        } else {
            img.resize_exact(64, 64, FilterType::Triangle).into_rgb8()
        });
    }
    ensure!(
        frames.len() >= 2 && frames.iter().skip(1).any(|f| f != &frames[0]),
        "No visible animation at 64 pixels"
    );
    Ok(frames)
}

pub(crate) fn save(dir: &Path, bytes: &[u8]) -> Result<()> {
    let frames = decode(bytes, false)?;
    let parent = dir.parent().context("Missing cover directory")?;
    std::fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    std::fs::write(staging.path().join("original.gif"), bytes)?;
    let mut output = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut output, 64, 64, &[])?;
        encoder.set_repeat(gif::Repeat::Infinite)?;
        for img in frames {
            let mut frame = gif::Frame::from_rgb_speed(64, 64, img.as_raw(), 10);
            frame.delay = (DELAY_MS / 10) as u16;
            encoder.write_frame(&frame)?;
        }
    }
    decode(&output, true)?;
    std::fs::write(staging.path().join("pixoo.gif"), output)?;
    std::fs::rename(staging.path(), dir)?;
    Ok(())
}

pub(super) fn load(dir: &Path) -> Result<Vec<RgbImage>> {
    let path = dir.join("pixoo.gif");
    ensure!(
        path.metadata()?.len() <= 512 * 1024,
        "Oversized cached cover"
    );
    decode(&std::fs::read(path)?, true)
}
