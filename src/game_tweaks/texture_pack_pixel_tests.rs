//! Unit tests for GBTX1 texture-pack reading, WebP decoding, premultiplication, and pixel upscaling.
//!
//! Included as `mod tests` by `texture_pack_pixels.rs`. Uses `super::*` and `image_webp`.
//!
//! Main parts, in order: zip/pack/WebP fixture builders and pack/pixel decoding unit tests.

use std::path::PathBuf;

use super::*;

fn scratch_file(name: &str, bytes: &[u8]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("arm32-bridge-{}-{name}", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    path
}

/// Builds a zip with a local extra field longer than the central header, like zipalign writes.
fn zip(files: &[(&str, &[u8], u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, bytes, method) in files {
        let offset = out.len() as u32;
        let extra = [0u8; 7];
        out.extend(0x0403_4b50u32.to_le_bytes());
        out.extend([20, 0, 0, 0]);
        out.extend(method.to_le_bytes());
        out.extend([0; 8]);
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend((bytes.len() as u32).to_le_bytes());
        out.extend((name.len() as u16).to_le_bytes());
        out.extend((extra.len() as u16).to_le_bytes());
        out.extend(name.as_bytes());
        out.extend(extra);
        out.extend(*bytes);
        central.extend(0x0201_4b50u32.to_le_bytes());
        central.extend([20, 0, 20, 0, 0, 0]);
        central.extend(method.to_le_bytes());
        central.extend([0; 8]);
        central.extend((bytes.len() as u32).to_le_bytes());
        central.extend((bytes.len() as u32).to_le_bytes());
        central.extend((name.len() as u16).to_le_bytes());
        central.extend([0; 12]);
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let central_at = out.len() as u32;
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0; 4]);
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((files.len() as u16).to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(central_at.to_le_bytes());
    out.extend([0, 0]);
    out
}

/// Builds a GBTX1 pack from `(path, width, height, channels, blob)` tuples.
fn pack(pictures: &[(&str, u32, u32, u8, &[u8])]) -> Vec<u8> {
    let index_length: usize = 12
        + pictures
            .iter()
            .map(|(path, ..)| 2 + path.len() + 4 + 4 + 1 + 8 + 4)
            .sum::<usize>();
    let mut out = Vec::from(&MAGIC[..]);
    out.extend((pictures.len() as u32).to_le_bytes());
    let mut offset = index_length as u64;
    for (path, width, height, channels, blob) in pictures {
        out.extend((path.len() as u16).to_le_bytes());
        out.extend(path.as_bytes());
        out.extend(width.to_le_bytes());
        out.extend(height.to_le_bytes());
        out.push(*channels);
        out.extend(offset.to_le_bytes());
        out.extend((blob.len() as u32).to_le_bytes());
        offset += blob.len() as u64;
    }
    for (.., blob) in pictures {
        out.extend(*blob);
    }
    out
}

fn webp(pixels: &[u8], width: u32, height: u32, color: image_webp::ColorType) -> Vec<u8> {
    let mut out = Vec::new();
    image_webp::WebPEncoder::new(&mut out)
        .encode(pixels, width, height, color)
        .unwrap();
    out
}

#[test]
fn pack_pictures_are_read_from_the_apk_as_the_game_holds_them() {
    let straight = [200, 100, 50, 128, 255, 255, 255, 255, 10, 20, 30, 0, 90, 60, 30, 64];
    let rgba = webp(&straight, 2, 2, image_webp::ColorType::Rgba8);
    let rgb = webp(
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18],
        3,
        2,
        image_webp::ColorType::Rgb8,
    );
    let pack_bytes = pack(&[("data/castle.png", 1, 1, 4, &rgba), ("gui/sky.jpg", 1, 1, 3, &rgb)]);
    let apk = zip(&[
        ("classes.dex", b"dex!", 0),
        ("assets/gamebridge-textures.pack", &pack_bytes, 0),
    ]);
    let path = scratch_file("pack.apk", &apk);
    let pack = Pack::in_apk(&path).unwrap();
    assert_eq!(pack.entries.len(), 2);
    let castle = &pack.entries["data/castle.png"];
    assert_eq!((castle.width, castle.height, castle.channels), (1, 1, 4));
    assert_eq!(
        pack.picture("data/castle.png").unwrap(),
        [100, 50, 25, 128, 255, 255, 255, 255, 0, 0, 0, 0, 22, 15, 7, 64]
    );
    assert!(pack.picture("gui/sky.jpg").is_err());
    assert!(pack.picture("missing.png").is_err());

    let compressed = zip(&[("assets/gamebridge-textures.pack", &pack_bytes, 8)]);
    let path_compressed = scratch_file("compressed.apk", &compressed);
    assert!(Pack::in_apk(&path_compressed).is_err());
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_file(path_compressed);
}

#[test]
fn premultiply_cuts_off_like_the_game() {
    let mut pixels = [200, 100, 1, 128, 255, 254, 3, 255, 77, 77, 77, 0, 255, 128, 64, 1];
    premultiply(&mut pixels);
    assert_eq!(pixels, [100, 50, 0, 128, 255, 254, 3, 255, 0, 0, 0, 0, 1, 0, 0, 1]);
}

#[test]
fn index_entries_past_the_end_or_absurdly_big_are_dropped() {
    let mut bytes = pack(&[
        ("good.png", 4, 4, 4, b"good"),
        ("huge.png", 5000, 5000, 4, b"huge"),
        ("cut.png", 4, 4, 3, b"cut!"),
    ]);
    bytes.pop();
    let entries = read_index(&mut &bytes[..], bytes.len() as u64).unwrap();
    assert_eq!(entries.keys().collect::<Vec<_>>(), ["good.png"]);
}

#[test]
fn game_pixels_are_widened_and_doubled() {
    let data = [0x0F, 0xF0, 0x80, 0x08, 0xAA, 0xAA];
    assert_eq!(pixel_size(GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4), Some(2));
    assert_eq!(
        to_bytes(&data, 2, 1, 6, GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4).unwrap(),
        [255, 0, 0, 255, 0, 136, 136, 0]
    );
    let rows = [0xFF, 0xFF, 0, 0, 0, 0, 0, 0];
    assert_eq!(
        to_bytes(&rows, 1, 2, 4, GL_RGB, GL_UNSIGNED_SHORT_5_6_5).unwrap(),
        [255, 255, 255, 0, 0, 0]
    );
    assert_eq!(upscale(&[0, 160], 2, 1, 1), [0, 40, 120, 160, 0, 40, 120, 160]);
    assert_eq!(
        upscale(&[0, 255, 160, 255], 1, 2, 2),
        [0, 255, 0, 255, 40, 255, 40, 255, 120, 255, 120, 255, 160, 255, 160, 255]
    );
    assert_eq!(channels(GL_LUMINANCE_ALPHA), Some(2));
    assert_eq!(pixel_size(0x80E1, GL_UNSIGNED_BYTE), None, "BGRA is left alone");
}
