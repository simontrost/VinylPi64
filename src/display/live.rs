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

fn decode(bytes: &[u8], master: bool, upload: Option<bool>) -> Result<Vec<RgbImage>> {
    let mut decoder = GifDecoder::new(Cursor::new(bytes)).context("Invalid GIF file.")?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && w <= 2048 && h <= 2048 && (!master || (w, h) == (64, 64)),
        "Unsupported GIF dimensions"
    );
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(48 * 1024 * 1024);
    decoder.set_limits(limits)?;
    if upload == Some(true) {
        ensure!(
            (w, h) == (64, 64),
            "The Pixoo text crop requires a 64 × 64 GIF."
        );
    }
    let mut frames = Vec::new();
    // Bound both the number of frames and total pixels decoded on the Pi.
    for frame in decoder.into_frames() {
        let count = frames.len() + 1;
        if upload.is_some() {
            ensure!(
                count <= 160 && count as u64 * u64::from(w) * u64::from(h) <= 64 * 1024 * 1024,
                "GIF too large. Use up to 160 frames and 64 million pixels total."
            );
        } else {
            ensure!(count <= MAX_FRAMES, "More than 16 frames");
        }
        let img = image::DynamicImage::ImageRgba8(frame?.into_buffer());
        frames.push(if master || (w == 64 && h == 64 && upload != Some(true)) {
            img.to_rgb8()
        } else if upload == Some(true) {
            img.crop_imm(9, 0, 46, 46)
                .resize_exact(64, 64, FilterType::Nearest)
                .into_rgb8()
        } else {
            img.resize_to_fill(64, 64, FilterType::Triangle).into_rgb8()
        });
    }
    if frames.len() > MAX_FRAMES {
        frames = (0..MAX_FRAMES)
            .map(|i| frames[i * frames.len() / MAX_FRAMES].clone())
            .collect();
    }
    ensure!(
        frames.len() >= 2 && frames.iter().skip(1).any(|f| f != &frames[0]),
        "No visible animation at 64 pixels"
    );
    Ok(frames)
}

pub(crate) fn prepare(bytes: &[u8], crop: Option<bool>) -> Result<Vec<u8>> {
    let frames = decode(bytes, false, crop)?;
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
    decode(&output, true, None)?;
    Ok(output)
}

#[cfg(test)]
pub(crate) fn save(dir: &Path, bytes: &[u8]) -> Result<()> {
    publish(dir, bytes, &prepare(bytes, None)?, false)
}

pub(crate) fn publish(dir: &Path, bytes: &[u8], output: &[u8], replace: bool) -> Result<()> {
    let parent = dir.parent().context("Missing cover directory")?;
    std::fs::create_dir_all(parent)?;
    let staging = tempfile::tempdir_in(parent)?;
    std::fs::write(staging.path().join("original.gif"), bytes)?;
    std::fs::write(staging.path().join("pixoo.gif"), output)?;
    ensure!(replace == dir.exists(), "Cover changed. Reopen this album.");
    if replace {
        // Keep the previous pair until both new files are ready.
        let backup = tempfile::tempdir_in(parent)?;
        let previous = backup.path().join("previous");
        std::fs::rename(dir, &previous)?;
        if let Err(e) = std::fs::rename(staging.path(), dir) {
            if std::fs::rename(&previous, dir).is_err() {
                let path = backup.keep();
                anyhow::bail!(
                    "Could not restore the previous GIF. Backup saved in {}",
                    path.display()
                );
            }
            return Err(e.into());
        }
    } else {
        std::fs::rename(staging.path(), dir)?;
    }
    Ok(())
}

pub(super) fn load(dir: &Path) -> Result<Vec<RgbImage>> {
    let path = dir.join("pixoo.gif");
    ensure!(
        path.metadata()?.len() <= 512 * 1024,
        "Oversized cached cover"
    );
    decode(&std::fs::read(path)?, true, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn animation(n: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = gif::Encoder::new(&mut bytes, 64, 64, &[]).unwrap();
            for index in 0..n {
                let pixels = RgbImage::from_fn(64, 64, |_, y| {
                    if y >= 46 {
                        image::Rgb([255; 3])
                    } else {
                        image::Rgb([index as u8, 0, 0])
                    }
                });
                encoder
                    .write_frame(&gif::Frame::from_rgb(64, 64, pixels.as_raw()))
                    .unwrap();
            }
        }
        bytes
    }
    #[test]
    fn upload_samples_long_gifs_and_can_exclude_pixoo_text() {
        let bytes = animation(32);
        let full = prepare(&bytes, Some(false)).unwrap();
        let cropped = prepare(&bytes, Some(true)).unwrap();
        let frames = decode(&cropped, true, None).unwrap();
        assert_eq!(frames.len(), 16);
        assert_eq!(frames[0].get_pixel(32, 60).0, [0, 0, 0]);
        assert_eq!(
            decode(&full, true, None).unwrap()[0].get_pixel(32, 60).0,
            [255; 3]
        );
        assert!(prepare(&bytes, None).is_err());
        assert!(prepare(&animation(161), Some(false)).is_err());
    }
    #[test]
    fn replacement_requires_a_saved_cover_and_keeps_both_files_together() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("album");
        let bytes = animation(4);
        let out = prepare(&bytes, Some(false)).unwrap();
        assert!(publish(&dir, &bytes, &out, true).is_err());
        publish(&dir, &bytes, &out, false).unwrap();
        let next = animation(8);
        let cropped = prepare(&next, Some(true)).unwrap();
        publish(&dir, &next, &cropped, true).unwrap();
        assert_eq!(std::fs::read(dir.join("original.gif")).unwrap(), next);
        assert_eq!(load(&dir).unwrap().len(), 8);
    }
}
