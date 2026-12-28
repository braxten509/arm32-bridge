//! Textures made over a buffer's bytes (`newTextureWithDescriptor:offset:bytesPerRow:`).
//!
//! Used by `super::commands` around each run and by `super::textures` (`getBytes`, `replaceRegion`).
//! Uses `super::{backend, buffers, constants, textures}`.
//!
//! Over Vulkan the chip way copies between the two itself. OpenGL ES textures have storage of their
//! own, so here the buffer's bytes go into the texture when they have changed, and what the chip
//! drew or wrote goes back into the buffer.
//!
//! Main parts, in order: `follow` and `follow_texture`, `write_back`, and `replaced`.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::backend::{backend, vulkan, TextureSpec};
use super::buffers::{buffer_memory, sync_buffer_to_gpu};
use super::constants::{pixel_format_info, TEXTURE_USAGE_RENDER_TARGET, TEXTURE_USAGE_SHADER_WRITE};
use super::textures::{over_buffer, over_buffers};
use super::{MetalOrigin, MetalRegion, MetalSize};
use crate::apple_objects::runtime::Id;

/// A texture made over a buffer's bytes, and where in the buffer they are.
pub(super) struct OverBuffer {
    pub(super) handle: u64,
    pub(super) spec: TextureSpec,
    pub(super) buffer: Id,
    pub(super) offset: usize,
    pub(super) bytes_per_row: usize,
}

/// By texture, what its buffer's bytes summed to when the two were last alike.
static SEEN: Mutex<Option<HashMap<u64, u64>>> = Mutex::new(None);

fn seen() -> MutexGuard<'static, Option<HashMap<u64, u64>>> {
    SEEN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The rows a texture shows of its buffer.
struct Rows {
    start: *mut u8,
    length: usize,
    stride: usize,
}

impl Rows {
    /// `None` when the buffer is gone or too short.
    fn of(over: &OverBuffer) -> Option<Self> {
        let (memory, length) = buffer_memory(over.buffer)?;
        let format = pixel_format_info(over.spec.pixel_format);
        let row = over.spec.width.checked_mul(format.bytes_per_block)?;
        let stride = over.bytes_per_row.max(row);
        let shown = stride
            .checked_mul(over.spec.height.saturating_sub(1))?
            .checked_add(row)?;
        if format.is_compressed || over.offset.checked_add(shown)? > length {
            return None;
        }
        Some(Self {
            start: (memory + over.offset) as *mut u8,
            length: shown,
            stride,
        })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `of` found the range inside the buffer, which the texture keeps alive.
        unsafe { std::slice::from_raw_parts(self.start, self.length) }
    }
}

fn sum(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

/// The whole of a texture's first level.
fn whole(over: &OverBuffer) -> MetalRegion {
    MetalRegion {
        origin: MetalOrigin::default(),
        size: MetalSize {
            width: over.spec.width,
            height: over.spec.height,
            depth: 1,
        },
    }
}

fn take_in(over: &OverBuffer) {
    let Some(rows) = Rows::of(over) else { return };
    let now = sum(rows.bytes());
    if seen().get_or_insert_with(HashMap::new).insert(over.handle, now) == Some(now) {
        return;
    }
    backend().upload_texture(over.handle, &over.spec, whole(over), 0, 0, rows.bytes(), rows.stride, 0);
}

/// Brings every such texture up to its buffer, before commands that may read it.
pub(super) fn follow() {
    if vulkan().is_none() {
        over_buffers().iter().for_each(take_in);
    }
}

/// The same for one texture, before the game reads it.
pub(super) fn follow_texture(texture: Id) {
    if vulkan().is_none() {
        over_buffer(texture).iter().for_each(take_in);
    }
}

/// Puts what the chip wrote or drew back into the buffers, after commands that may have.
pub(super) fn write_back() {
    if vulkan().is_some() {
        return;
    }
    let writes = TEXTURE_USAGE_SHADER_WRITE | TEXTURE_USAGE_RENDER_TARGET;
    for over in over_buffers() {
        if over.spec.usage != 0 && over.spec.usage & writes == 0 {
            continue;
        }
        let Some(rows) = Rows::of(&over) else { continue };
        // The bytes between rows stay as they are.
        let mut read = rows.bytes().to_vec();
        backend().read_texture(over.handle, &over.spec, whole(&over), 0, 0, &mut read, rows.stride, 0);
        if read == rows.bytes() {
            continue;
        }
        // SAFETY: as in `Rows::bytes`.
        unsafe { std::ptr::copy_nonoverlapping(read.as_ptr(), rows.start, rows.length) };
        seen().get_or_insert_with(HashMap::new).insert(over.handle, sum(&read));
        sync_buffer_to_gpu(over.buffer);
    }
}

/// `replaceRegion` on such a texture writes its buffer, so the buffer takes the bytes too.
pub(super) fn replaced(texture: Id, region: MetalRegion, bytes: &[u8], bytes_per_row: usize) {
    let Some(over) = over_buffer(texture) else { return };
    let Some(rows) = Rows::of(&over) else { return };
    let pixel = pixel_format_info(over.spec.pixel_format).bytes_per_block;
    let inside = |start: usize, length: usize, limit: usize| length.min(limit.saturating_sub(start));
    let width = inside(region.origin.x, region.size.width, over.spec.width) * pixel;
    let height = inside(region.origin.y, region.size.height, over.spec.height);
    for row in 0..height {
        let from = bytes.get(row * bytes_per_row.max(width)..).unwrap_or_default();
        let at = (region.origin.y + row) * rows.stride + region.origin.x * pixel;
        let length = width.min(from.len());
        // SAFETY: the region was cut to the texture, which `of` found inside the buffer.
        unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), rows.start.add(at), length) };
    }
    sync_buffer_to_gpu(over.buffer);
}
