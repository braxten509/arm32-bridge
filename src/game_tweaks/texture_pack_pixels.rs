//! Pack file reading, WebP decoding, pixel format conversion, and CPU 2x upscaling.
//!
//! Used by `texture_pack.rs` and `texture_pack_tests.rs` (re-exported through `texture_pack`).
//! Uses `image_webp` and `crate::engine::log`.
//!
//! Main parts, in order: OpenGL format constants, `Entry` and `Pack` APK/index readers
//! (`read_index`, `stored_entry`), WebP decoding and premultiplication (`decode`, `premultiply`),
//! pixel format unpacking (`to_bytes`), 2x CPU upscaling (`upscale`), and `fingerprint`.

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::path::Path;

#[cfg(test)]
#[path = "texture_pack_pixel_tests.rs"]
mod tests;

pub const GL_ALPHA: u32 = 0x1906;
pub const GL_RGB: u32 = 0x1907;
pub const GL_RGBA: u32 = 0x1908;
pub const GL_LUMINANCE: u32 = 0x1909;
pub const GL_LUMINANCE_ALPHA: u32 = 0x190A;
pub const GL_UNSIGNED_BYTE: u32 = 0x1401;
pub const GL_UNSIGNED_SHORT_4_4_4_4: u32 = 0x8033;
pub const GL_UNSIGNED_SHORT_5_5_5_1: u32 = 0x8034;
pub const GL_UNSIGNED_SHORT_5_6_5: u32 = 0x8363;

pub(super) const MAGIC: &[u8; 8] = b"GBTX1\0\0\0";
pub(super) const PACK_IN_APK: &str = "assets/gamebridge-textures.pack";
/// The biggest 2x picture taken, in pixels (bigger means a broken index).
const MAX_PICTURE_PIXELS: u64 = 64 << 20;

/// A picture in the pack: its 1x size as the game loads it, and where its 2x WebP is.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub width: u32,
    pub height: u32,
    /// 4: RGBA (the game's 32 bits), 3: RGB (24 bits).
    pub channels: u8,
    offset: u64,
    length: u32,
}

/// An open pack: its index, and the file its pictures are read from on demand.
pub struct Pack {
    file: File,
    /// Where the pack starts in `file` (inside the APK).
    start: u64,
    pub entries: HashMap<String, Entry>,
}

/// Reads a file from `at` on using positioned reads so threads can share the file.
struct Offset<'a> {
    file: &'a File,
    at: u64,
}

impl Read for Offset<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.file.read_at(buffer, self.at)?;
        self.at += read as u64;
        Ok(read)
    }
}

/// Reads the pack header and entry index while leaving pictures on disk.
///
/// Entries whose picture runs past `pack_length`, or would exceed `MAX_PICTURE_PIXELS`, are dropped.
pub fn read_index(reader: &mut impl Read, pack_length: u64) -> Result<HashMap<String, Entry>, String> {
    let mut read = |length: usize| -> Result<Vec<u8>, String> {
        let mut bytes = vec![0u8; length];
        reader
            .read_exact(&mut bytes)
            .map_err(|error| format!("index cut short: {error}"))?;
        Ok(bytes)
    };
    if read(8)? != MAGIC {
        return Err("not a GBTX1 pack".into());
    }
    let count = u32::from_le_bytes(read(4)?.try_into().unwrap());
    let mut entries = HashMap::new();
    let mut dropped = 0;
    for _ in 0..count {
        let path_length = u16::from_le_bytes(read(2)?.try_into().unwrap()) as usize;
        let path = String::from_utf8(read(path_length)?).map_err(|_| "a path is not UTF-8")?;
        let rest = read(4 + 4 + 1 + 8 + 4)?;
        let u32_at = |at: usize| u32::from_le_bytes(rest[at..at + 4].try_into().unwrap());
        let entry = Entry {
            width: u32_at(0),
            height: u32_at(4),
            channels: rest[8],
            offset: u64::from_le_bytes(rest[9..17].try_into().unwrap()),
            length: u32_at(17),
        };
        let inside = entry
            .offset
            .checked_add(entry.length as u64)
            .is_some_and(|end| end <= pack_length);
        let pixels = entry.width as u64 * 2 * entry.height as u64 * 2;
        if !inside || pixels > MAX_PICTURE_PIXELS {
            dropped += 1;
            continue;
        }
        entries.insert(path, entry);
    }
    if dropped > 0 {
        crate::engine::log::line(&format!(
            "[textures] {dropped} broken pack entries dropped (past the end or too big)"
        ));
    }
    Ok(entries)
}

/// Finds the byte offset and length of stored (uncompressed) entry `name` inside zip `file`.
pub fn stored_entry(file: &File, name: &str) -> Result<(u64, u64), String> {
    let at = |offset: u64, length: usize| -> Result<Vec<u8>, String> {
        let mut bytes = vec![0u8; length];
        file.read_exact_at(&mut bytes, offset)
            .map_err(|error| format!("zip read at {offset}: {error}"))?;
        Ok(bytes)
    };
    let u16_in = |data: &[u8], at: usize| u16::from_le_bytes([data[at], data[at + 1]]) as u64;
    let u32_in = |data: &[u8], at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as u64;
    let length = file.metadata().map_err(|error| error.to_string())?.len();
    // The end record (0x06054b50) sits in the last 64 KiB + 22 bytes.
    let tail_length = length.min(65_557);
    let tail = at(length - tail_length, tail_length as usize)?;
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| u32_in(&tail, i) == 0x0605_4b50)
        .ok_or("no zip end record")?;
    let (count, size, offset) = (
        u16_in(&tail, end + 10),
        u32_in(&tail, end + 12),
        u32_in(&tail, end + 16),
    );
    let directory = at(offset, size as usize)?;
    let mut entry = 0usize;
    for _ in 0..count {
        if entry + 46 > directory.len() || u32_in(&directory, entry) != 0x0201_4b50 {
            break;
        }
        let name_length = u16_in(&directory, entry + 28) as usize;
        let skip = (u16_in(&directory, entry + 30) + u16_in(&directory, entry + 32)) as usize;
        let found = directory.get(entry + 46..entry + 46 + name_length) == Some(name.as_bytes());
        if found {
            let method = u16_in(&directory, entry + 10);
            if method != 0 {
                return Err(format!("{name} is compressed (method {method}); it must be stored"));
            }
            let size = u32_in(&directory, entry + 20);
            // The data follows the local header, whose name and extra lengths
            // can differ from the central ones (zipalign pads the extra).
            let local_at = u32_in(&directory, entry + 42);
            let local = at(local_at, 30)?;
            if u32_in(&local, 0) != 0x0403_4b50 {
                return Err(format!("{name}'s local header is missing"));
            }
            return Ok((local_at + 30 + u16_in(&local, 26) + u16_in(&local, 28), size));
        }
        entry += 46 + name_length + skip;
    }
    Err(format!("no {name} in the APK"))
}

impl Pack {
    /// Opens the texture pack stored inside the APK at `apk`.
    pub fn in_apk(apk: &Path) -> Result<Pack, String> {
        let file = File::open(apk).map_err(|error| format!("{}: {error}", apk.display()))?;
        let (start, length) = stored_entry(&file, PACK_IN_APK)?;
        Pack::at(file, start, length)
    }

    /// Opens a standalone pack file (used in tests and via override setting).
    pub fn file(path: &Path) -> Result<Pack, String> {
        let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let length = file.metadata().map_err(|error| error.to_string())?.len();
        Pack::at(file, 0, length)
    }

    fn at(file: File, start: u64, length: u64) -> Result<Pack, String> {
        // Buffered: the index is many small reads.
        let mut reader = std::io::BufReader::new(Offset { file: &file, at: start });
        let entries = read_index(&mut reader, length)?;
        Ok(Pack { file, start, entries })
    }

    /// Decodes the 2x picture `path` as the game would hold it.
    pub fn picture(&self, path: &str) -> Result<Vec<u8>, String> {
        let entry = self
            .entries
            .get(path)
            .ok_or_else(|| format!("{path} is not in the pack"))?;
        let mut webp = vec![0u8; entry.length as usize];
        self.file
            .read_exact_at(&mut webp, self.start + entry.offset)
            .map_err(|error| format!("{path}: {error}"))?;
        decode(entry, &webp).map_err(|error| format!("{path}: {error}"))
    }
}

/// Decodes a 2x WebP picture into premultiplied RGBA (4 channels) or RGB (3 channels).
pub fn decode(entry: &Entry, webp: &[u8]) -> Result<Vec<u8>, String> {
    let mut decoder = image_webp::WebPDecoder::new(std::io::Cursor::new(webp)).map_err(|error| error.to_string())?;
    let (width, height) = decoder.dimensions();
    if (width, height) != (entry.width * 2, entry.height * 2) {
        return Err(format!("{width}x{height}, not 2x of {}x{}", entry.width, entry.height));
    }
    let size = decoder.output_buffer_size().ok_or("too big")?;
    let mut decoded = vec![0u8; size];
    decoder.read_image(&mut decoded).map_err(|error| error.to_string())?;
    let has_alpha = decoder.has_alpha();
    let mut pixels: Vec<u8> = match (entry.channels, has_alpha) {
        (4, true) | (3, false) => decoded,
        (4, false) => decoded
            .chunks_exact(3)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2], 255])
            .collect(),
        (3, true) => decoded
            .chunks_exact(4)
            .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
            .collect(),
        (other, _) => return Err(format!("{other} channels")),
    };
    if entry.channels == 4 {
        premultiply(&mut pixels);
    }
    Ok(pixels)
}

/// Premultiplies RGBA pixels the way `Render::GetImageData` does (truncating, not rounding).
pub fn premultiply(rgba: &mut [u8]) {
    for pixel in rgba.chunks_exact_mut(4) {
        let alpha = pixel[3] as u32;
        if alpha == 255 {
            continue;
        }
        for colour in &mut pixel[..3] {
            *colour = ((*colour as u32 * alpha) as f32 / 255.0f32) as u8;
        }
    }
}

/// How many channels a picture of GL `format` has (`None`: one this layer leaves alone).
pub fn channels(format: u32) -> Option<u32> {
    match format {
        GL_ALPHA | GL_LUMINANCE => Some(1),
        GL_LUMINANCE_ALPHA => Some(2),
        GL_RGB => Some(3),
        GL_RGBA => Some(4),
        _ => None,
    }
}

/// Bytes per pixel of game pixels in `format` and `kind` (`None`: left alone).
pub fn pixel_size(format: u32, kind: u32) -> Option<u32> {
    match (format, kind) {
        (_, GL_UNSIGNED_BYTE) => channels(format),
        (GL_RGBA, GL_UNSIGNED_SHORT_4_4_4_4 | GL_UNSIGNED_SHORT_5_5_5_1) | (GL_RGB, GL_UNSIGNED_SHORT_5_6_5) => Some(2),
        _ => None,
    }
}

/// Bytes from one row's start to the next's, as GL reads them (`GL_UNPACK_ALIGNMENT`).
pub fn row_stride(width: u32, pixel_size: u32, alignment: u32) -> u32 {
    let alignment = alignment.max(1);
    (width * pixel_size).div_ceil(alignment) * alignment
}

/// Unpacks game pixels (rows `stride` bytes apart) into packed 8-bit channels.
pub fn to_bytes(data: &[u8], width: u32, height: u32, stride: u32, format: u32, kind: u32) -> Option<Vec<u8>> {
    let size = pixel_size(format, kind)?;
    let row_bytes = (width * size) as usize;
    if height == 0 || data.len() < stride as usize * (height as usize - 1) + row_bytes {
        return None;
    }
    let mut out = Vec::with_capacity((width * height * channels(format)?) as usize);
    // A 4- or 5-bit number spread over 0-255.
    let four = |bits: u16| (bits & 0xF) as u8 * 17;
    let five = |bits: u16| ((bits & 0x1F) << 3 | (bits & 0x1F) >> 2) as u8;
    let six = |bits: u16| ((bits & 0x3F) << 2 | (bits & 0x3F) >> 4) as u8;
    for row in data.chunks(stride as usize).take(height as usize) {
        let row = &row[..row_bytes];
        if kind == GL_UNSIGNED_BYTE {
            out.extend_from_slice(row);
            continue;
        }
        for pair in row.chunks_exact(2) {
            let value = u16::from_le_bytes([pair[0], pair[1]]);
            match kind {
                GL_UNSIGNED_SHORT_4_4_4_4 => {
                    out.extend([four(value >> 12), four(value >> 8), four(value >> 4), four(value)])
                }
                GL_UNSIGNED_SHORT_5_5_5_1 => out.extend([
                    five(value >> 11),
                    five(value >> 6),
                    five(value >> 1),
                    (value & 1) as u8 * 255,
                ]),
                _ => out.extend([five(value >> 11), six(value >> 5), five(value)]),
            }
        }
    }
    Some(out)
}

/// Doubles pixel width and height with a 9:3:3:1 filter and clamped edges so atlas neighbors do not bleed.
pub fn upscale(pixels: &[u8], width: u32, height: u32, channels: u32) -> Vec<u8> {
    let (w, h, channel_count) = (width as usize, height as usize, channels as usize);
    let mut out = vec![0u8; w * h * channel_count * 4];
    if w == 0 || h == 0 || pixels.len() < w * h * channel_count {
        return out;
    }
    // A new pixel's nearer old pixel, and the one it leans 1/4 toward.
    let near = |new: usize, size: usize| {
        let old = new / 2;
        let other = if new.is_multiple_of(2) {
            old.saturating_sub(1)
        } else {
            (old + 1).min(size - 1)
        };
        (old, other)
    };
    for y in 0..h * 2 {
        let (y0, y1) = near(y, h);
        for x in 0..w * 2 {
            let (x0, x1) = near(x, w);
            for channel in 0..channel_count {
                let at = |sample_x: usize, sample_y: usize| {
                    pixels[(sample_y * w + sample_x) * channel_count + channel] as u32
                };
                let mixed = 9 * at(x0, y0) + 3 * at(x1, y0) + 3 * at(x0, y1) + at(x1, y1);
                out[(y * w * 2 + x) * channel_count + channel] = ((mixed + 8) / 16) as u8;
            }
        }
    }
    out
}

/// Quick hash of a picture's bytes to detect in-place modifications (like glow filters) before upload.
pub fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hash = bytes.len() as u64;
    let mut words = bytes.chunks_exact(8);
    for word in &mut words {
        hash = (hash.rotate_left(5) ^ u64::from_le_bytes(word.try_into().unwrap())).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
    for &byte in words.remainder() {
        hash = (hash.rotate_left(5) ^ byte as u64).wrapping_mul(0x517C_C1B7_2722_0A95);
    }
    hash
}
