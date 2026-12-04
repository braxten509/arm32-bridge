//! Replaces game textures with AI-upscaled 2x pictures from an APK texture pack.
//!
//! Used by `rule_the_kingdom_textures.rs` (on image load) and `crate::android::system_calls::gles`
//! (on `glTexImage2D`/`glTexSubImage2D`). Uses `texture_pack_pixels.rs`, `crate::engine::{log, runtime}`,
//! and `crate::translator::property`.
//!
//! The pack (`assets/gamebridge-textures.pack`, stored uncompressed in the APK) holds a 2x WebP for
//! each game picture path. When the game uploads those unchanged pixels, the 2x picture goes up
//! instead; sub-uploads into doubled atlases are matched by row or upscaled 2x on the CPU.
//!
//! Main parts, in order: upload decision types (`Call`, `Image`, `SubImage`, `Memory`), `Uploads`
//! matching logic, and global live-pack state (`active`, `loaded`, `image`, `sub_image`, `picture`).

#[path = "texture_pack_pixels.rs"]
mod pixels;
#[cfg(test)]
#[path = "texture_pack_tests.rs"]
mod tests;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub use pixels::{
    channels, decode, fingerprint, pixel_size, premultiply, read_index, row_stride, stored_entry, to_bytes, upscale,
    Entry, Pack, GL_ALPHA, GL_LUMINANCE, GL_LUMINANCE_ALPHA, GL_RGB, GL_RGBA, GL_UNSIGNED_BYTE,
    GL_UNSIGNED_SHORT_4_4_4_4, GL_UNSIGNED_SHORT_5_5_5_1, GL_UNSIGNED_SHORT_5_6_5,
};

/// A pack file override for tests via environment variable (`"0"` turns packs off).
pub const PACK_VARIABLE: &str = "GAMEBRIDGE_TEXTURE_PACK";
/// A pack file override via Android system property (`"0"` turns packs off).
pub const PACK_SETTING: &str = "debug.arm32bridge.texturepack";

/// At most this many loaded pictures wait for their upload (the oldest go first).
const MAX_PENDING: usize = 32;
/// How many of a loaded picture's pixels are kept to compare with a 16-bit upload.
const SAMPLE_PIXELS: u32 = 64;

/// A `glTexImage2D` or `glTexSubImage2D` call's numbers.
#[derive(Clone, Copy, Debug, Default)]
pub struct Call {
    pub level: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub format: u32,
    pub kind: u32,
    /// The guest address of the pixels (0: none).
    pub data: u32,
}

/// What to do with a `glTexImage2D`.
#[derive(Debug, PartialEq)]
pub enum Image {
    /// Pass it on unchanged; the texture is 1x.
    AsAsked,
    /// Upload the pack's 2x picture `path` (`width` x `height` at 1x) instead.
    Replace {
        path: String,
        width: u32,
        height: u32,
        channels: u8,
    },
    /// Make the empty texture this size and format (8 bits per channel).
    Allocate { width: u32, height: u32, format: u32 },
}

/// What to do with a `glTexSubImage2D`.
#[derive(Debug, PartialEq)]
pub enum SubImage {
    /// Pass it on unchanged (a 1x texture).
    AsAsked,
    /// Upload rows `[first_row, first_row + rows)` of the pack's 2x picture `path` at `(x, y)`.
    Rows {
        path: String,
        width: u32,
        channels: u8,
        first_row: u32,
        rows: u32,
        x: i32,
        y: i32,
        last: bool,
    },
    /// Make the game's piece 2x on the CPU and upload it at `(x, y)`.
    Upscale { x: i32, y: i32 },
}

/// Guest memory as the upload decisions read it.
pub trait Memory {
    /// `fingerprint` of `length` bytes at `address`.
    fn fingerprint(&self, address: u32, length: usize) -> u64;
    /// A copy of `length` bytes at `address` (small reads).
    fn read(&self, address: u32, length: usize) -> Vec<u8>;
    /// Whether all `length` bytes at `address` are zero.
    fn zero(&self, address: u32, length: usize) -> bool;
}

/// Which textures are 2x, and the loaded pictures waiting for upload.
#[derive(Default)]
pub struct Uploads {
    pending: VecDeque<Pending>,
    /// 2x textures (by GL name) and the format they are stored in.
    doubled: HashMap<u32, u32>,
}

/// A picture the game loaded that the pack has, waiting to be uploaded.
#[derive(Clone, Debug)]
struct Pending {
    address: u32,
    width: u32,
    height: u32,
    channels: u8,
    path: String,
    fingerprint: u64,
    /// Evenly spread pixels saved on load to compare against in-place 16-bit uploads.
    sample: Vec<u8>,
    /// Rows already uploaded (the game may upload a tall picture in two pieces).
    rows_uploaded: u32,
    /// Whether the bytes were found unchanged at the first piece.
    checked: bool,
}

/// The running game's memory.
struct Guest;

impl Memory for Guest {
    fn fingerprint(&self, address: u32, length: usize) -> u64 {
        fingerprint(crate::engine::runtime::mem().bytes(address, length))
    }

    fn read(&self, address: u32, length: usize) -> Vec<u8> {
        crate::engine::runtime::mem().bytes(address, length).to_vec()
    }

    fn zero(&self, address: u32, length: usize) -> bool {
        let memory = crate::engine::runtime::mem();
        let bytes = memory.bytes(address, length);
        // Eight bytes at a time: atlases are megabytes.
        let (start, words, end) = unsafe { bytes.align_to::<u64>() };
        start.iter().chain(end).all(|&byte| byte == 0) && words.iter().all(|&word| word == 0)
    }
}

static PACK: OnceLock<Option<Pack>> = OnceLock::new();
static UPLOADS: Mutex<Option<Uploads>> = Mutex::new(None);
/// The last 2x picture decoded, kept while more pieces of it are to come.
static DECODED: Mutex<Option<(String, Arc<Vec<u8>>)>> = Mutex::new(None);

impl Uploads {
    /// Records that the game loaded pack picture `path` into `address`.
    pub fn add_pending(
        &mut self,
        address: u32,
        width: u32,
        height: u32,
        channels: u8,
        path: &str,
        memory: impl Memory,
    ) {
        // A new buffer at an old one's address: the old one was freed.
        self.pending.retain(|pending| pending.address != address);
        if self.pending.len() >= MAX_PENDING {
            self.pending.pop_front();
        }
        let path = path.to_string();
        let size = channels as u32;
        let fingerprint = memory.fingerprint(address, (width * height * size) as usize);
        let sample = sampled(width * height)
            .flat_map(|pixel| memory.read(address + pixel * size, size as usize))
            .collect();
        let pending = Pending {
            address,
            width,
            height,
            channels,
            path,
            fingerprint,
            sample,
            rows_uploaded: 0,
            checked: false,
        };
        self.pending.push_back(pending);
    }

    /// Whether texture `texture` is 2x.
    pub fn doubled(&self, texture: u32) -> bool {
        self.doubled.contains_key(&texture)
    }

    /// Marks the texture as deleted or redone at 1x.
    pub fn forget(&mut self, texture: u32) {
        self.doubled.remove(&texture);
    }

    /// Decides how to handle `glTexImage2D` into `texture`.
    pub fn image(&mut self, texture: u32, call: Call, max_size: u32, memory: impl Memory) -> Image {
        // Only the full-size level is made 2x (the game makes no smaller ones).
        if call.level != 0 || call.width <= 0 || call.height <= 0 {
            return Image::AsAsked;
        }
        self.forget(texture);
        let (width, height) = (call.width as u32, call.height as u32);
        let fits = width * 2 <= max_size && height * 2 <= max_size;
        let allocate = |uploads: &mut Uploads| {
            uploads.doubled.insert(texture, call.format);
            Image::Allocate {
                width: width * 2,
                height: height * 2,
                format: call.format,
            }
        };
        let size = pixel_size(call.format, call.kind);
        if call.data == 0 {
            return if fits && size.is_some() {
                allocate(self)
            } else {
                Image::AsAsked
            };
        }
        let found = self.pending.iter().position(|pending| {
            pending.address == call.data
                && pending.width == width
                && pending.height == height
                && call.format == format_of(pending.channels)
        });
        let Some(index) = found else {
            // A buffer of zeros is an empty texture too: Render::CreateAtlas
            // (Ghidra 0x1fa980) makes its atlases so, then puts pictures in.
            let empty = size.is_some_and(|size| fits && memory.zero(call.data, (width * height * size) as usize));
            return if empty { allocate(self) } else { Image::AsAsked };
        };
        let pending = self.pending.remove(index).unwrap();
        if !fits || !unchanged(&pending, call, &memory) {
            return Image::AsAsked;
        }
        self.doubled.insert(texture, call.format);
        Image::Replace {
            path: pending.path,
            width,
            height,
            channels: pending.channels,
        }
    }

    /// Decides how to handle `glTexSubImage2D` into `texture` with row `stride`.
    pub fn sub_image(&mut self, texture: u32, call: Call, stride: u32, memory: impl Memory) -> SubImage {
        if call.level != 0
            || !self.doubled(texture)
            || call.data == 0
            || call.width <= 0
            || call.height <= 0
            || stride == 0
        {
            return SubImage::AsAsked;
        }
        let upscale = SubImage::Upscale {
            x: call.x * 2,
            y: call.y * 2,
        };
        let (width, rows) = (call.width as u32, call.height as u32);
        // The loaded picture this piece is whole rows of.
        let found = self.pending.iter().position(|pending| {
            let past = call.data.wrapping_sub(pending.address);
            call.data >= pending.address
                && pending.width == width
                && call.format == format_of(pending.channels)
                && past % stride == 0
                && past / stride + rows <= pending.height
        });
        let Some(index) = found else { return upscale };
        let pending = &mut self.pending[index];
        // The fingerprint is of the whole picture: checked at its first piece.
        if !pending.checked {
            if !unchanged(pending, call, &memory) {
                self.pending.remove(index);
                return upscale;
            }
            pending.checked = true;
        }
        let first_row = (call.data - pending.address) / stride;
        pending.rows_uploaded += rows;
        let last = pending.rows_uploaded >= pending.height;
        let rows = SubImage::Rows {
            path: pending.path.clone(),
            width,
            channels: pending.channels,
            first_row: first_row * 2,
            rows: rows * 2,
            x: call.x * 2,
            y: call.y * 2,
            last,
        };
        if last {
            self.pending.remove(index);
        }
        rows
    }
}

/// Whether this game has an active texture pack.
pub fn active() -> bool {
    pack().is_some()
}

/// Records that the game loaded picture `path` into `address` (`bits` per pixel).
pub fn loaded(path: &str, address: u32, width: u32, height: u32, bits: u32) {
    static MISSING: AtomicU32 = AtomicU32::new(0);
    static DIFFERENT: AtomicU32 = AtomicU32::new(0);
    let Some(pack) = pack() else { return };
    let channels = match bits {
        32 => 4,
        24 => 3,
        _ => return,
    };
    let Some(entry) = pack.entries.get(path) else {
        note(&MISSING, 20, || format!("{path} ({width}x{height}) is not in the pack"));
        return;
    };
    if (entry.width, entry.height, entry.channels) != (width, height, channels) {
        note(&DIFFERENT, 20, || {
            format!(
                "{path} is {width}x{height} {bits}-bit, the pack's is {}x{} with {} channels",
                entry.width, entry.height, entry.channels
            )
        });
        return;
    }
    with_uploads(|uploads| uploads.add_pending(address, width, height, channels, path, Guest));
}

/// `glTexImage2D`'s decision (`gles.rs`).
pub fn image(texture: u32, call: Call, max_size: u32) -> Image {
    with_uploads(|uploads| uploads.image(texture, call, max_size, Guest))
}

/// `glTexSubImage2D`'s decision (`gles.rs`).
pub fn sub_image(texture: u32, call: Call, stride: u32) -> SubImage {
    with_uploads(|uploads| uploads.sub_image(texture, call, stride, Guest))
}

/// Marks a texture as deleted or back to 1x.
pub fn forget(texture: u32) {
    with_uploads(|uploads| uploads.forget(texture));
}

/// Decodes (or reuses cached) 2x pixels for `path`; `keep` retains it for multi-piece uploads.
pub fn picture(path: &str, keep: bool) -> Option<Arc<Vec<u8>>> {
    static FAILED: AtomicU32 = AtomicU32::new(0);
    static SIZES: Mutex<Vec<(u32, u32)>> = Mutex::new(Vec::new());
    let mut decoded = DECODED.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some((kept, pixels)) = decoded.as_ref() {
        if kept == path {
            let pixels = Arc::clone(pixels);
            if !keep {
                *decoded = None;
            }
            return Some(pixels);
        }
    }
    // One picture held at a time: they can be 64 MB.
    *decoded = None;
    drop(decoded);
    let pack = pack()?;
    match pack.picture(path) {
        Ok(pixels) => {
            let pixels = Arc::new(pixels);
            if keep {
                *DECODED.lock().unwrap_or_else(|poison| poison.into_inner()) =
                    Some((path.to_string(), Arc::clone(&pixels)));
            }
            // The first picture of each size, so the log shows what got sharper.
            let entry = &pack.entries[path];
            let mut sizes = SIZES.lock().unwrap_or_else(|poison| poison.into_inner());
            if sizes.len() < 40 && !sizes.contains(&(entry.width, entry.height)) {
                sizes.push((entry.width, entry.height));
                crate::engine::log::line(&format!(
                    "[textures] 2x {path} ({}x{} -> {}x{})",
                    entry.width,
                    entry.height,
                    entry.width * 2,
                    entry.height * 2
                ));
            }
            Some(pixels)
        }
        Err(why) => {
            note(&FAILED, 20, || format!("can't use the 2x picture: {why}"));
            None
        }
    }
}

/// Which pixels (by number, row after row) are sampled from a picture of `count` pixels.
fn sampled(count: u32) -> impl Iterator<Item = u32> {
    let taken = count.min(SAMPLE_PIXELS);
    (0..taken).map(move |i| (i as u64 * count as u64 / taken as u64) as u32)
}

/// Checks whether a loaded picture's guest bytes still match on upload.
fn unchanged(pending: &Pending, call: Call, memory: &impl Memory) -> bool {
    match call.kind {
        GL_UNSIGNED_BYTE => {
            let length = pending.width as usize * pending.height as usize * pending.channels as usize;
            memory.fingerprint(pending.address, length) == pending.fingerprint
        }
        GL_UNSIGNED_SHORT_4_4_4_4 | GL_UNSIGNED_SHORT_5_5_5_1 => {
            pending.channels == 4 && sample_matches(pending, call.kind, memory)
        }
        GL_UNSIGNED_SHORT_5_6_5 => pending.channels == 3 && sample_matches(pending, call.kind, memory),
        _ => false,
    }
}

/// Compares sampled pixels against an in-place 16-bit conversion (within one rounding step).
fn sample_matches(pending: &Pending, kind: u32, memory: &impl Memory) -> bool {
    // Each channel's place in the 16-bit value: (shift, bits).
    let fields: &[(u32, u32)] = match kind {
        GL_UNSIGNED_SHORT_4_4_4_4 => &[(12, 4), (8, 4), (4, 4), (0, 4)],
        GL_UNSIGNED_SHORT_5_5_5_1 => &[(11, 5), (6, 5), (1, 5), (0, 1)],
        _ => &[(11, 5), (5, 6), (0, 5)],
    };
    let size = pending.channels as usize;
    // Render::Convert32To16Bits (Ghidra 0x1fb8f0) starts each 16-bit row on
    // an even pixel, so odd widths pad rows to 4 bytes.
    let stride = row_stride(pending.width, 2, 4);
    sampled(pending.width * pending.height)
        .zip(pending.sample.chunks_exact(size))
        .all(|(pixel, loaded)| {
            let (x, y) = (pixel % pending.width, pixel / pending.width);
            let bytes = memory.read(pending.address + y * stride + x * 2, 2);
            let value = u16::from_le_bytes([bytes[0], bytes[1]]) as u32;
            fields.iter().zip(loaded).all(|(&(shift, bits), &channel)| {
                let now = (value >> shift) & ((1 << bits) - 1);
                // A single alpha bit can't be told from the game's rounding: not compared.
                bits == 1 || now.abs_diff(channel as u32 >> (8 - bits)) <= 1
            })
        })
}

/// The GL format of a pack picture with `channels`.
fn format_of(channels: u8) -> u32 {
    if channels == 4 {
        GL_RGBA
    } else {
        GL_RGB
    }
}

fn pack() -> Option<&'static Pack> {
    PACK.get_or_init(open).as_ref()
}

fn open() -> Option<Pack> {
    let chosen = std::env::var(PACK_VARIABLE)
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| crate::translator::property(PACK_SETTING));
    let (opened, from) = match chosen {
        Some(off) if off == "0" => {
            crate::engine::log::line("[textures] picture pack turned off");
            return None;
        }
        Some(path) => (Pack::file(Path::new(&path)), path),
        None => {
            let apk = installed_apk()?;
            (Pack::in_apk(&apk), apk.display().to_string())
        }
    };
    match opened {
        Ok(pack) => {
            crate::engine::log::line(&format!(
                "[textures] {} 2x pictures in the pack ({from})",
                pack.entries.len()
            ));
            Some(pack)
        }
        // Most games have no pack: nothing to say.
        Err(why) if why == format!("no {} in the APK", pixels::PACK_IN_APK) => None,
        Err(why) => {
            crate::engine::log::line(&format!("[textures] can't read the picture pack: {why}"));
            None
        }
    }
}

/// The game's installed APK, from where Android loaded this library.
#[cfg(target_os = "android")]
fn installed_apk() -> Option<PathBuf> {
    let mut info: libc::Dl_info = unsafe { std::mem::zeroed() };
    if unsafe { libc::dladdr(active as *const libc::c_void, &mut info) } == 0 || info.dli_fname.is_null() {
        return None;
    }
    let library = unsafe { std::ffi::CStr::from_ptr(info.dli_fname) }
        .to_string_lossy()
        .into_owned();
    apk_of_library(&library)
}

#[cfg(not(target_os = "android"))]
fn installed_apk() -> Option<PathBuf> {
    None
}

/// Maps `…/<package>-<id>/lib/arm64/libarm32_bridge.so` (or `base.apk!/lib/…`) to `base.apk`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn apk_of_library(library: &str) -> Option<PathBuf> {
    if let Some((apk, _)) = library.split_once(".apk!/") {
        return Some(PathBuf::from(format!("{apk}.apk")));
    }
    Some(Path::new(library).parent()?.parent()?.parent()?.join("base.apk"))
}

fn with_uploads<ResultValue>(work: impl FnOnce(&mut Uploads) -> ResultValue) -> ResultValue {
    work(
        UPLOADS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get_or_insert_with(Uploads::default),
    )
}

/// Logs `text` while `count` of its kind stays under `limit` (not per frame).
fn note(count: &AtomicU32, limit: u32, text: impl FnOnce() -> String) {
    if count.fetch_add(1, Ordering::Relaxed) < limit {
        crate::engine::log::line(&format!("[textures] {}", text()));
    }
}
