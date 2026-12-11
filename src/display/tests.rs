use super::render::rgb_animation_payload;
use super::*;
use base64::Engine;
use image::Rgb;

#[test]
fn vinylpixel_uses_whole_pixels_at_five_pixel_height() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let font = font(root, "assets/fonts/vinylpixel.ttf").unwrap();
    let sprite = text_sprite(&font, "II", 5., [255; 3], [0; 3]);

    assert_eq!(sprite.width(), 4);
    for (x, y, pixel) in sprite.enumerate_pixels() {
        let expected = if y < 5 && x % 2 == 0 { 255 } else { 0 };
        assert_eq!(*pixel, Rgb([expected; 3]), "pixel at ({x}, {y})");
    }
}

#[test]
fn frame_dimensions() {
    let c = Composition {
        base: RgbImage::from_pixel(64, 64, Rgb([12, 34, 56])),
        lines: vec![],
        background: [12, 34, 56],
    };
    assert_eq!(c.frame(0).as_raw().len(), 12288);
    assert_eq!(c.frame(20).get_pixel(0, 0).0, [12, 34, 56]);
}

#[test]
fn bounded_animation_cycle() {
    let c = Composition {
        base: RgbImage::new(64, 64),
        lines: vec![(RgbImage::new(140, 5), 55)],
        background: [0, 0, 0],
    };
    let (offsets, delay_ms) = rgb_animation_plan(Some(&c), 30.0);
    assert_eq!(offsets.len(), 59);
    assert_eq!(offsets[0], 0);
    assert_eq!(offsets[58], 157);
    assert!(offsets.windows(2).all(|w| (2..=3).contains(&(w[1] - w[0]))));
    assert_eq!(delay_ms, 90);
    assert!((f64::from(delay_ms) * offsets.len() as f64 - 160_000.0 / 30.0).abs() < 30.0);
}

#[test]
fn static_animation() {
    let c = Composition {
        base: RgbImage::new(64, 64),
        lines: vec![(RgbImage::new(64, 5), 55)],
        background: [0, 0, 0],
    };
    assert_eq!(rgb_animation_plan(Some(&c), 30.0), (vec![0], 100));
    assert_eq!(rgb_animation_plan(None, 30.0), (vec![0], 100));
}

#[test]
fn animation_protocol() {
    let frame = RgbImage::from_fn(64, 64, |x, y| Rgb([x as u8, y as u8, 123]));
    let payload = rgb_animation_payload(&frame, 59, 58, 90);
    assert_eq!(payload["Command"], "Draw/SendHttpGif");
    assert_eq!(payload["PicNum"], 59);
    assert_eq!(payload["PicOffset"], 58);
    assert_eq!(payload["PicID"], 1);
    assert_eq!(payload["PicSpeed"], 90);
    assert_eq!(payload["PicWidth"], 64);
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(payload["PicData"].as_str().unwrap())
        .unwrap();
    assert_eq!(decoded.as_slice(), frame.as_raw().as_slice());
}

#[test]
fn rejects_invalid_image() {
    assert!(decode(b"not an image").is_err());
}

#[test]
fn fallback_gif() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("turn-record.gif");
    let mut image = RgbImage::from_pixel(64, 64, Rgb([0, 0, 0]));
    image.put_pixel(20, 30, Rgb([255, 0, 0]));
    write_pixoo_gif(&path, None, Some(&image), 20.).unwrap();
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut reader = options
        .read_info(std::fs::File::open(&path).unwrap())
        .unwrap();
    assert_eq!((reader.width(), reader.height()), (64, 64));
    let first = reader.read_next_frame().unwrap().unwrap();
    assert_eq!((first.width, first.height), (64, 64));
    assert_eq!(first.buffer.len(), 64 * 64 * 4);
    assert!(reader.read_next_frame().unwrap().is_none());
}

#[test]
fn static_track_gif() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("stationary-track.gif");
    let composition = Composition {
        base: RgbImage::from_pixel(64, 64, Rgb([12, 34, 56])),
        lines: vec![],
        background: [12, 34, 56],
    };
    write_pixoo_gif(&path, Some(&composition), None, 20.).unwrap();
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut reader = options
        .read_info(std::fs::File::open(&path).unwrap())
        .unwrap();
    assert_eq!((reader.width(), reader.height()), (64, 64));
    assert!(reader.read_next_frame().unwrap().is_some());
    assert!(reader.read_next_frame().unwrap().is_none());
}
