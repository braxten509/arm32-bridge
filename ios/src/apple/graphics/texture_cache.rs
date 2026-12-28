//! Disk and memory cache for software-decoded PVRTC textures.
//!
//! Used by `super::opengl` when uploading PVRTC textures on chips without PowerVR support and by
//! `crate::apple::services::app` to begin trimming and preloading at launch. Uses
//! `crate::apple::core_data::foundation` for the game's home folder.
//!
//! Decoded RGBA copies are stored under the game's `Library/Caches` folder keyed by compressed
//! bytes, dimensions, and format. When the cache exceeds its size cap, the least recently used
//! copies are removed first; `IOS_TEXTURE_CACHE=0` disables caching.
//!
//! Main parts, in order: cache constants and read-ahead state, public startup/lookup/trimming
//! functions (`start`, `unpacked`, `unpacked_in`, `read_ahead`, `trim`), private hashing and
//! atomic disk helpers (`cache_folder`, `key`, `read_copy`, `save_copy`), and unit tests.

use crate::apple::core_data::foundation;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, OnceLock};

/// Maximum disk space used by cached textures for one game.
const LIMIT: u64 = 1 << 30;
/// Pixel threshold below which decoding is faster than reading back from disk.
const KEEP_FROM: u32 = 128 * 128;
const MAGIC: &[u8; 4] = b"GBTX";
const HEADER: usize = 12;
/// Maximum memory used by textures read ahead at startup.
const AHEAD_LIMIT: u64 = 256 << 20;
const HASH_SEED: u64 = 0x243F_6A88_85A3_08D3;
const HASH_MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// Saved copies read into memory ahead of time, indexed by file path.
static AHEAD: Mutex<Option<HashMap<String, Arc<Vec<u8>>>>> = Mutex::new(None);

/// Starts background cache trimming and read-ahead preloading at game launch.
pub fn start() {
    let _ = cache_folder();
}

/// Returns decoded RGBA pixels for a PVRTC texture, reusing a cached copy when enabled.
pub fn unpacked(
    packed: &[u8],
    width: u32,
    height: u32,
    format: u32,
    unpack: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Arc<Vec<u8>>> {
    match cache_folder() {
        Some(folder) if width.saturating_mul(height) >= KEEP_FROM => {
            unpacked_in(folder, packed, width, height, format, false, unpack)
        }
        _ => unpack().map(Arc::new),
    }
}

/// Returns a texture's pixels from `folder` if cached, otherwise runs `unpack` and saves them.
///
/// Saves synchronously when `save_now` is true, or on a background thread otherwise.
pub fn unpacked_in(
    folder: &str,
    packed: &[u8],
    width: u32,
    height: u32,
    format: u32,
    save_now: bool,
    unpack: impl FnOnce() -> Option<Vec<u8>>,
) -> Option<Arc<Vec<u8>>> {
    let path = format!(
        "{folder}/{:016x}-{width}x{height}.rgba",
        key(packed, width, height, format)
    );
    if let Some(pixels) = AHEAD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|ahead| ahead.get(&path).cloned())
    {
        return Some(pixels);
    }
    if let Some(pixels) = read_copy(&path, width, height) {
        // Just used: the last to go when trimming.
        if let Ok(file) = std::fs::File::options().append(true).open(&path) {
            let _ = file.set_modified(std::time::SystemTime::now());
        }
        return Some(Arc::new(pixels));
    }
    let pixels = Arc::new(unpack()?);
    if pixels.len() == width as usize * height as usize * 4 {
        if save_now {
            save_copy(folder, &path, width, height, &pixels);
        } else {
            let (folder, pixels) = (folder.to_owned(), pixels.clone());
            std::thread::spawn(move || save_copy(&folder, &path, width, height, &pixels));
        }
    }
    Some(pixels)
}

/// Preloads the most recently used cached textures from `folder` into memory up to `limit` bytes.
///
/// Runs on a background thread at startup so later mid-frame uploads need no disk I/O; returns how
/// many textures from `folder` are held in memory.
pub fn read_ahead(folder: &str, limit: u64) -> usize {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let mut copies: Vec<(std::time::SystemTime, u64, String)> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|extension| extension == "rgba"))
        .filter_map(|entry| {
            Some((
                entry.metadata().ok()?.modified().ok()?,
                entry.metadata().ok()?.len(),
                entry.path().to_string_lossy().into_owned(),
            ))
        })
        .collect();
    copies.sort_by(|left, right| right.0.cmp(&left.0));
    let mut total = 0;
    for (_, length, path) in copies {
        if total + length > limit {
            continue;
        }
        let Some(bytes) = std::fs::read(&path)
            .ok()
            .filter(|bytes| bytes.len() > HEADER && &bytes[..4] == MAGIC)
        else {
            continue;
        };
        let (width, height) = (
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
        );
        if bytes.len() != HEADER + width as usize * height as usize * 4 {
            continue;
        }
        total += length;
        AHEAD
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(Default::default)
            .insert(path, Arc::new(bytes[HEADER..].to_vec()));
    }
    AHEAD
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map_or(0, |ahead| ahead.keys().filter(|key| key.starts_with(folder)).count())
}

/// Drops the least recently used copies in `folder` (and half-written `.part` files) down to `limit`.
pub fn trim(folder: &str, limit: u64) -> u64 {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return 0;
    };
    let mut copies = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        match path.extension().and_then(|extension| extension.to_str()) {
            Some("rgba") => copies.push((
                metadata.modified().unwrap_or(std::time::UNIX_EPOCH),
                metadata.len(),
                path,
            )),
            Some("part") => {
                let _ = std::fs::remove_file(&path);
            }
            _ => {}
        }
    }
    let mut total: u64 = copies.iter().map(|copy| copy.1).sum();
    copies.sort();
    for (_, length, path) in copies {
        if total <= limit {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= length;
        }
    }
    total
}

/// Returns the game's texture cache folder, or `None` when disabled via `IOS_TEXTURE_CACHE=0`.
fn cache_folder() -> Option<&'static str> {
    static FOLDER: OnceLock<Option<String>> = OnceLock::new();
    FOLDER
        .get_or_init(|| {
            if std::env::var("IOS_TEXTURE_CACHE").is_ok_and(|value| value == "0") {
                crate::log!("graphics: unpacked textures are not kept (IOS_TEXTURE_CACHE=0)");
                return None;
            }
            let folder = format!("{}/Library/Caches/GameBridge textures", foundation::home());
            let shown = folder.clone();
            std::thread::spawn(move || {
                let kept = trim(&shown, LIMIT);
                crate::log!(
                    "graphics: unpacked textures are kept in {shown} ({} MB so far)",
                    kept >> 20
                );
                let held = read_ahead(&shown, AHEAD_LIMIT);
                crate::log!("graphics: {held} unpacked textures read ahead");
            });
            Some(folder)
        })
        .as_deref()
}

/// Computes a 64-bit key mixing the compressed bytes, dimensions, and GL format.
fn key(packed: &[u8], width: u32, height: u32, format: u32) -> u64 {
    let mix = |hash: u64, word: u64| (hash ^ word).wrapping_mul(HASH_MIX).rotate_left(31);
    let mut words = packed.chunks_exact(8);
    let mut hash = mix(HASH_SEED, packed.len() as u64);
    hash = mix(hash, (width as u64) << 32 | height as u64);
    hash = mix(hash, format as u64);
    for word in &mut words {
        hash = mix(hash, u64::from_le_bytes(word.try_into().unwrap()));
    }
    let mut tail = [0u8; 8];
    tail[..words.remainder().len()].copy_from_slice(words.remainder());
    let hash = mix(hash, u64::from_le_bytes(tail));
    hash ^ hash >> 29
}

fn read_copy(path: &str, width: u32, height: u32) -> Option<Vec<u8>> {
    let length = width as usize * height as usize * 4;
    let mut file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() != (HEADER + length) as u64 {
        return None;
    }
    let mut header = [0u8; HEADER];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != MAGIC || header[4..8] != width.to_le_bytes() || header[8..] != height.to_le_bytes() {
        return None;
    }
    let mut pixels = Vec::with_capacity(length);
    file.take(length as u64).read_to_end(&mut pixels).ok()?;
    (pixels.len() == length).then_some(pixels)
}

/// Writes to a sibling `.part` file and renames it into place so interrupted runs never leave partials.
fn save_copy(folder: &str, path: &str, width: u32, height: u32, pixels: &[u8]) {
    static NUMBER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let number = NUMBER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = format!("{path}.{}-{number}.part", std::process::id());
    let written = std::fs::create_dir_all(folder).and_then(|_| {
        let mut file = std::fs::File::create(&part)?;
        file.write_all(MAGIC)?;
        file.write_all(&width.to_le_bytes())?;
        file.write_all(&height.to_le_bytes())?;
        file.write_all(pixels)
    });
    if written.and_then(|_| std::fs::rename(&part, path)).is_err() {
        let _ = std::fs::remove_file(&part);
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    fn test_folder(name: &str) -> String {
        let folder = std::env::temp_dir().join(format!("gamebridge-texture-cache-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        folder.to_string_lossy().into_owned()
    }

    /// The first lookup unpacks and saves the texture; later lookups read back the saved copy.
    #[own_test]
    fn texture_is_unpacked_once_then_read_back() {
        let folder = test_folder("once");
        let packed = vec![7u8; 512];
        let pixels: Vec<u8> = (0..16 * 8 * 4).map(|index| index as u8).collect();
        let mut unpacks = 0;
        let first = unpacked_in(&folder, &packed, 16, 8, 0x8C02, true, || {
            unpacks += 1;
            Some(pixels.clone())
        })
        .unwrap();
        let again = unpacked_in(&folder, &packed, 16, 8, 0x8C02, true, || {
            unpacks += 1;
            Some(pixels.clone())
        })
        .unwrap();
        assert_eq!((&first[..], &again[..], unpacks), (&pixels[..], &pixels[..], 1));
        // Other bytes, size or format: a different texture.
        let other = [
            unpacked_in(&folder, &[8u8; 512], 16, 8, 0x8C02, true, || Some(vec![1; 16 * 8 * 4])),
            unpacked_in(&folder, &packed, 8, 16, 0x8C02, true, || Some(vec![2; 16 * 8 * 4])),
            unpacked_in(&folder, &packed, 16, 8, 0x8C00, true, || Some(vec![3; 16 * 8 * 4])),
        ];
        assert_eq!(other.map(|entry| entry.unwrap()[0]), [1, 2, 3]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Preloaded copies are served from memory without touching disk or unpacking again.
    #[own_test]
    fn saved_copies_are_read_ahead() {
        let folder = test_folder("ahead");
        let pixels: Vec<u8> = (0..16 * 8 * 4).map(|index| (index * 3) as u8).collect();
        unpacked_in(&folder, &[4u8; 512], 16, 8, 0x8C02, true, || Some(pixels.clone())).unwrap();
        unpacked_in(&folder, &[5u8; 512], 16, 8, 0x8C02, true, || Some(pixels.clone())).unwrap();
        // Room for one: only one is read ahead.
        assert_eq!(read_ahead(&folder, (HEADER + pixels.len()) as u64), 1);
        assert_eq!(read_ahead(&folder, 1 << 20), 2);
        for entry in std::fs::read_dir(&folder).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
        let kept = unpacked_in(&folder, &[4u8; 512], 16, 8, 0x8C02, true, || panic!("unpacked again")).unwrap();
        assert_eq!(&kept[..], &pixels[..]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Truncated cache files are ignored and decoded cleanly from the compressed source.
    #[own_test]
    fn damaged_copy_is_not_used() {
        let folder = test_folder("damaged");
        let packed = vec![9u8; 512];
        let pixels = vec![5u8; 16 * 8 * 4];
        unpacked_in(&folder, &packed, 16, 8, 0x8C02, true, || Some(pixels.clone())).unwrap();
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let bytes = std::fs::read(&path).unwrap();
            std::fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        }
        let mut unpacks = 0;
        let again = unpacked_in(&folder, &packed, 16, 8, 0x8C02, true, || {
            unpacks += 1;
            Some(pixels.clone())
        })
        .unwrap();
        assert_eq!((&again[..], unpacks), (&pixels[..], 1));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Trimming evicts the oldest unused entries first until total size fits within the limit.
    #[own_test]
    fn trimming_drops_the_oldest_copies() {
        let folder = test_folder("trim");
        let pixels = vec![1u8; 16 * 8 * 4];
        let mut dated = Vec::new();
        for seed in 0..4u8 {
            unpacked_in(&folder, &[seed; 512], 16, 8, 0x8C02, true, || Some(pixels.clone())).unwrap();
            // Date the new copy by hand, each a minute younger than the one before.
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if dated.contains(&path) {
                    continue;
                }
                let age = std::time::UNIX_EPOCH + std::time::Duration::from_secs(60 * u64::from(seed) + 60);
                let file = std::fs::File::options().write(true).open(&path).unwrap();
                file.set_modified(age).unwrap();
                dated.push(path);
            }
        }
        // Using the first one again makes it the newest.
        unpacked_in(&folder, &[0; 512], 16, 8, 0x8C02, true, || None).unwrap();
        let one = std::fs::read_dir(&folder)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .metadata()
            .unwrap()
            .len();
        trim(&folder, one * 2);
        let mut unpacks = Vec::new();
        for seed in 0..4u8 {
            unpacked_in(&folder, &[seed; 512], 16, 8, 0x8C02, true, || {
                unpacks.push(seed);
                Some(pixels.clone())
            });
        }
        assert_eq!(unpacks, [1, 2]);
        let _ = std::fs::remove_dir_all(&folder);
    }
}
