use crate::config::Debug;
use anyhow::{Result, ensure};
use std::{fs::File, path::Path};
use tempfile::NamedTempFile;

pub(super) fn export(
    dir: &Path,
    debug: &Debug,
    current: impl Fn() -> bool,
    render: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    if !current() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)?;
    let source = NamedTempFile::new_in(dir)?;
    render(source.path())?;
    // The open handle stays valid even when a later export replaces the file.
    let mut input = File::open(source.path())?;
    if debug.save_pixoo_gif && current() {
        source.persist(dir.join("pixoo_frame.gif"))?;
    }
    if debug.save_preview_gif && current() {
        let mut preview = NamedTempFile::new_in(dir)?;
        let mut decoder = gif::DecodeOptions::new().read_info(&mut input)?;
        let palette = decoder.global_palette().unwrap_or_default();
        let mut encoder = gif::Encoder::new(&mut preview, 256, 256, palette)?;
        encoder.set_repeat(gif::Repeat::Infinite)?;
        // The Pixoo renderer emits full frames. Repeat indices, preserving the
        // original palette and timing without quantizing the artwork again.
        while let Some(frame) = decoder.read_next_frame()? {
            if !current() {
                return Ok(());
            }
            ensure!(
                (frame.width, frame.height) == (64, 64),
                "Expected a 64x64 Pixoo frame"
            );
            let mut scaled = Vec::with_capacity(256 * 256);
            for row in frame.buffer.as_chunks::<64>().0 {
                let start = scaled.len();
                for &pixel in row {
                    scaled.extend_from_slice(&[pixel; 4]);
                }
                for _ in 0..3 {
                    scaled.extend_from_within(start..start + 256);
                }
            }
            encoder.write_frame(&gif::Frame {
                width: 256,
                height: 256,
                buffer: scaled.into(),
                ..frame.clone()
            })?;
        }
        encoder.into_inner()?;
        if current() {
            preview.persist(dir.join("preview.gif"))?;
        }
    }
    Ok(())
}

#[test]
fn preview_repeats_pixels_and_preserves_frame_delays() {
    let dir = tempfile::tempdir().unwrap();
    let mut debug = crate::config::Config::default().debug;
    assert!(!debug.save_pixoo_gif && !debug.save_preview_gif);
    let render = |path: &Path| -> Result<()> {
        let mut encoder = gif::Encoder::new(File::create(path)?, 64, 64, &[0, 0, 0, 255, 0, 0])?;
        for delay in [5, 15] {
            let mut pixels = vec![0; 4096];
            pixels[delay as usize * 64 + 1] = 1;
            encoder.write_frame(&gif::Frame {
                width: 64,
                height: 64,
                delay,
                buffer: pixels.into(),
                ..Default::default()
            })?;
        }
        Ok(())
    };
    debug.save_preview_gif = true;
    export(dir.path(), &debug, || true, render).unwrap();
    let original = dir.path().join("pixoo_frame.gif");
    assert!(!original.exists());
    let preview = dir.path().join("preview.gif");
    let mut decoder = gif::DecodeOptions::new()
        .read_info(File::open(&preview).unwrap())
        .unwrap();
    assert_eq!(decoder.global_palette().unwrap(), &[0, 0, 0, 255, 0, 0]);
    for delay in [5, 15] {
        let frame = decoder.read_next_frame().unwrap().unwrap();
        assert_eq!((frame.width, frame.height, frame.delay), (256, 256, delay));
        for (i, &pixel) in frame.buffer.iter().enumerate() {
            assert_eq!(
                pixel,
                u8::from(i / 1024 == delay as usize && i % 256 / 4 == 1)
            );
        }
    }
    assert!(decoder.read_next_frame().unwrap().is_none());
    debug.save_preview_gif = false;
    debug.save_pixoo_gif = true;
    export(dir.path(), &debug, || true, render).unwrap();
    assert!(original.is_file());
}
