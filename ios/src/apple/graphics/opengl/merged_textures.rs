//! ASTC texture replacement tracking for iOS bundles merged with Android ASTC assets.
//!
//! Used by `super::{opengl_tests, textures}` when uploading `glTexImage2D` or PVRTC
//! `glCompressedTexImage2D` levels. Uses `super::{constants, extensions, library, textures}` and
//! `crate::apple::services::paths`.
//!
//! `tools/merge-unreal-textures.py` overwrites PVRTC texture payloads with Android ASTC data and
//! writes `GameBridgeTextures.txt` listing each merged level's dimensions, byte count, FNV-1a key,
//! and ASTC block size so this layer forwards those levels to the GPU as ASTC.
//!
//! Main parts, in order: ASTC block table and FNV-1a constants, merged-texture state static,
//! `Merged` and `Merge` types, sibling upload-decision helpers, and private manifest/binding logic.

use super::constants::{TEXTURE_BINDING_TWO_DIMENSIONAL, TEXTURE_MAX_LEVEL, TEXTURE_TWO_DIMENSIONAL};
use super::extensions::system_has_extension;
use super::library::{eglGetCurrentContext, glGetIntegerv, glTexParameteri, Enum};
use super::textures::{read_source, unpack_state};
use crate::apple::services::paths;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

const MERGED_LIST: &str = "GameBridgeTextures.txt";
const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x100_0000_01b3;
pub(super) const KEY_SAMPLE_BYTES: usize = 4096;
const ASTC_FORMAT_BASE: Enum = 0x93B0;
const ASTC_BLOCK_BYTES: usize = 16;
const DEFAULT_MAX_LEVEL: i32 = 1000;
const MAX_MIXED_LEVEL_LOGS: u32 = 10;

const ASTC_BLOCKS: [(u8, u8); 14] = [
    (4, 4),
    (5, 4),
    (5, 5),
    (6, 5),
    (6, 6),
    (8, 5),
    (8, 6),
    (8, 8),
    (10, 5),
    (10, 6),
    (10, 8),
    (10, 10),
    (12, 10),
    (12, 12),
];

/// Tracks per-texture `(context, bound 2D texture)` merge status and mipmap stop level.
///
/// A texture must not mix ASTC and non-ASTC mipmap levels (the GPU draws mixed textures black), so
/// once a later level disagrees with level 0, `TEXTURE_MAX_LEVEL` caps the texture before it.
static MERGED_TEXTURES: Mutex<Option<HashMap<(usize, u32), (bool, Option<i32>)>>> = Mutex::new(None);

/// Maps `(width, height, bytes, key)` to the ASTC block dimensions of each merged level.
pub(super) type Merged = HashMap<(u32, u32, u32, u64), (u8, u8)>;

/// Upload action for a PVRTC mipmap level in a game carrying merged ASTC textures.
pub(super) enum Merge {
    /// Not a merged level: follow the normal PVRTC upload or decode path.
    Plain,
    /// A merged level: upload these ASTC bytes with the given format and byte length.
    Astc(Vec<u8>, Enum, usize),
    /// Past the texture's mipmap cap: drop this mismatched level.
    Skip,
}

/// Computes the FNV-1a 64-bit hash of the first 4096 bytes, matching the merge tool.
pub(super) fn picture_key(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .take(KEY_SAMPLE_BYTES)
        .fold(FNV_OFFSET_BASIS, |hash, &byte| {
            (hash ^ byte as u64).wrapping_mul(FNV_PRIME)
        })
}

/// Parses `GameBridgeTextures.txt`, dropping malformed lines and conflicting block entries.
pub(super) fn read_merged_list(text: &str) -> Merged {
    let mut list = Merged::new();
    let mut conflicting = Vec::new();
    for (key, block) in text.lines().filter(|line| !line.starts_with('#')).filter_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [w, h, size, key, block_width, block_height] = fields[..] else {
            return None;
        };
        let block = (block_width.parse().ok()?, block_height.parse().ok()?);
        ASTC_BLOCKS.contains(&block).then_some(())?;
        Some((
            (
                w.parse().ok()?,
                h.parse().ok()?,
                size.parse().ok()?,
                u64::from_str_radix(key, 16).ok()?,
            ),
            block,
        ))
    }) {
        // The same level listed with two different blocks can't be trusted.
        if list.insert(key, block).is_some_and(|old| old != block) {
            conflicting.push(key);
        }
    }
    for key in conflicting {
        list.remove(&key);
    }
    list
}

/// Returns the ASTC byte size and GL compressed internal format for a level and block size.
pub(super) fn astc(width: i32, height: i32, block: (u8, u8)) -> (usize, Enum) {
    let index = ASTC_BLOCKS
        .iter()
        .position(|&candidate| candidate == block)
        .unwrap_or(0);
    let blocks = |side: i32, block_side: u8| (side.max(1) as usize).div_ceil(block_side as usize);
    (
        blocks(width, block.0) * blocks(height, block.1) * ASTC_BLOCK_BYTES,
        ASTC_FORMAT_BASE + index as Enum,
    )
}

/// Resets merge tracking when a 2D texture's base level is redefined outside merged PVRTC.
pub(super) fn texture_redefined(target: Enum, level: i32) {
    if level != 0 || merged().is_empty() {
        return;
    }
    let Some(texture) = bound_texture(target) else { return };
    if let Some(textures) = MERGED_TEXTURES.lock().unwrap().as_mut() {
        if let Some((_, Some(_))) = textures.remove(&texture) {
            unsafe { glTexParameteri(target, TEXTURE_MAX_LEVEL, DEFAULT_MAX_LEVEL) };
        }
    }
}

/// Decides whether a PVRTC upload should proceed normally, switch to ASTC, or be skipped.
pub(super) fn merge_decision(target: Enum, level: i32, width: i32, height: i32, size: i32, data: *const u8) -> Merge {
    let list = merged();
    if list.is_empty() || size <= 0 || width <= 0 || height <= 0 {
        return Merge::Plain;
    }
    // Only plain 2D textures: a cube map needs all its faces alike.
    let Some(texture) = bound_texture(target) else {
        return Merge::Plain;
    };
    let unpack = unpack_state();
    let hit = read_source(&unpack, data, (size as usize).min(KEY_SAMPLE_BYTES))
        .and_then(|start| {
            list.get(&(width as u32, height as u32, size as u32, picture_key(&start)))
                .copied()
        })
        .map(|block| astc(width, height, block))
        .filter(|&(needed, _)| needed <= size as usize);
    {
        let mut textures = MERGED_TEXTURES.lock().unwrap();
        let textures = textures.get_or_insert_with(Default::default);
        if level == 0 {
            if let Some((_, Some(_))) = textures.insert(texture, (hit.is_some(), None)) {
                unsafe { glTexParameteri(target, TEXTURE_MAX_LEVEL, DEFAULT_MAX_LEVEL) };
            }
        } else if let Some((first_merged, stop)) = textures.get_mut(&texture) {
            if stop.is_some_and(|stop| level >= stop) {
                return Merge::Skip;
            }
            if *first_merged != hit.is_some() {
                *stop = Some(level);
                unsafe { glTexParameteri(target, TEXTURE_MAX_LEVEL, level - 1) };
                static REPORTED: AtomicU32 = AtomicU32::new(0);
                if REPORTED.fetch_add(1, Ordering::Relaxed) < MAX_MIXED_LEVEL_LOGS {
                    crate::log!(
                        "graphics: texture {} ({width}x{height} at level {level}) mixes merged and other levels; it keeps levels 0-{}",
                        texture.1,
                        level - 1
                    );
                }
                return Merge::Skip;
            }
        }
    }
    match hit.and_then(|(needed, format)| Some((read_source(&unpack, data, needed)?, format, needed))) {
        Some((bytes, format, needed)) => Merge::Astc(bytes, format, needed),
        None => Merge::Plain,
    }
}

fn merged() -> &'static Merged {
    static LIST: OnceLock<Merged> = OnceLock::new();
    LIST.get_or_init(|| {
        let program = paths::apple_executable_path();
        let Some((app, _)) = program.rsplit_once('/') else {
            return Merged::new();
        };
        let Ok(text) = std::fs::read_to_string(format!("{app}/{MERGED_LIST}")) else {
            return Merged::new();
        };
        let list = read_merged_list(&text);
        if !system_has_extension("GL_KHR_texture_compression_astc_ldr") {
            crate::log!(
                "graphics: this game has {} picture levels in ASTC, but the chip has no ASTC; they will look wrong",
                list.len()
            );
            return Merged::new();
        }
        crate::log!(
            "graphics: {} picture levels merged from an Android build go to the chip as ASTC",
            list.len()
        );
        list
    })
}

/// Returns `(context, texture_name)` for the currently bound 2D texture when `target` is 2D.
fn bound_texture(target: Enum) -> Option<(usize, u32)> {
    if target != TEXTURE_TWO_DIMENSIONAL {
        return None;
    }
    let mut name = 0;
    unsafe { glGetIntegerv(TEXTURE_BINDING_TWO_DIMENSIONAL, &mut name) };
    (name > 0).then(|| (unsafe { eglGetCurrentContext() }, name as u32))
}
