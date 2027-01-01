//! CoreVideo `CVPixelBuffer` plane layouts, storage, locking, and C entry points.
//!
//! Used by `super::{lifetime, mod, samples, texture_cache, core_video_tests}` and
//! `super::super::video_assets`. Uses `super::{lifetime, texture_cache}`,
//! `crate::apple::shared::sound_format`, `crate::apple_objects::runtime`, `crate::apple::core_data::string`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: return-code and pixel-format constants, `Plane` and `PixelBuffer` types,
//! public layout and buffer functions, `register`, module-internal helpers, and C handlers.

use super::block_memory::BorrowedMemory;
use super::lifetime::{new_object, released, retained};
use super::{metal_texture_cache, texture_cache};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::io_surface;
use crate::apple::shared::counted;
use crate::apple::shared::sound_format;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub(super) const RETURN_SUCCESS: i32 = 0;
pub(super) const RETURN_INVALID_ARGUMENT: i32 = -6661;
pub(super) const RETURN_NOT_OPENGL_COMPATIBLE: i32 = -6683;

const RETURN_INVALID_PIXEL_FORMAT: i32 = -6680;
const RETURN_INVALID_SIZE: i32 = -6681;
const LOCK_READ_ONLY: u64 = 1;
const MAX_DIMENSION: usize = 16_384;
const ROW_ALIGNMENT: usize = 64;
const MEMORY_ALIGNMENT: usize = 16;
/// Space before planar pixel data for `CVPlanarPixelBufferInfo_YCbCrBiPlanar`.
const PLANAR_HEADER: usize = 64;

pub const FORMAT_BGRA: u32 = u32::from_be_bytes(*b"BGRA");
pub const FORMAT_RGBA: u32 = u32::from_be_bytes(*b"RGBA");
pub const FORMAT_ARGB: u32 = 0x20;
pub const FORMAT_RGB24: u32 = 0x18;
pub const FORMAT_565: u32 = u32::from_be_bytes(*b"L565");
pub const FORMAT_LUMA8: u32 = u32::from_be_bytes(*b"L008");
/// Two 16-bit floats a pixel, as motion vectors are given.
pub const FORMAT_TWO_HALVES: u32 = u32::from_be_bytes(*b"2C0h");
pub const FORMAT_YUV420_VIDEO_RANGE: u32 = u32::from_be_bytes(*b"420v");
pub const FORMAT_YUV420_FULL_RANGE: u32 = u32::from_be_bytes(*b"420f");

static BUFFERS: Mutex<Option<HashMap<Id, Arc<Mutex<PixelBuffer>>>>> = Mutex::new(None);

/// Byte offset, dimensions, pixel width, and aligned row stride for one buffer plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub offset: usize,
    pub width: usize,
    pub height: usize,
    pub bytes_per_pixel: usize,
    pub stride: usize,
}

/// One caller-owned plane span `(address, length)` so separately allocated planes never form a slice over the gap.
#[derive(Clone, Copy, Debug)]
pub(super) struct LentSpan {
    pub(super) address: usize,
    pub(super) length: usize,
}

/// CPU-backed CoreVideo pixel buffer synchronized with any OpenGL ES textures made from it.
pub struct PixelBuffer {
    pub width: usize,
    pub height: usize,
    pub format: u32,
    pub planes: Vec<Plane>,
    /// 16-byte aligned pixel storage; address remains stable while the buffer lives.
    memory: Vec<u128>,
    /// The game's own memory (or planar release handle) that holds the pixels instead of `memory`.
    lent: Option<BorrowedMemory>,
    /// Separate bounded spans for planar caller-owned buffers; empty for contiguous buffers.
    lent_planes: Vec<LentSpan>,
    /// Optional caller `(data, data_size)` for planar buffers.
    lent_data: (usize, usize),
    /// Retained backing `IOSurface` when created from or sharing an `IOSurface`.
    pub(super) surface: Id,
    locks: usize,
    /// Texture objects made from this buffer.
    pub(super) textures: Vec<Id>,
    /// Set when CPU writes could not be uploaded because no GL context was current.
    pub(super) textures_behind: bool,
}

impl Drop for PixelBuffer {
    fn drop(&mut self) {
        if self.surface != 0 {
            counted::release(self.surface);
        }
    }
}

impl PixelBuffer {
    pub fn new(format: u32, width: usize, height: usize) -> Option<PixelBuffer> {
        let planes = layout(format, width, height)?;
        let total_bytes = planes
            .iter()
            .map(|plane| plane.offset + plane.stride * plane.height)
            .max()
            .unwrap_or(0);
        let mut buffer = PixelBuffer {
            width,
            height,
            format,
            planes,
            memory: vec![0u128; total_bytes.div_ceil(MEMORY_ALIGNMENT)],
            lent: None,
            lent_planes: Vec::new(),
            lent_data: (0, 0),
            surface: 0,
            locks: 0,
            textures: Vec::new(),
            textures_behind: false,
        };
        if buffer.planes.len() > 1 {
            // Planar: each plane's offset from base and row stride in big-endian bytes.
            let header: Vec<u8> = buffer
                .planes
                .iter()
                .flat_map(|plane| [(plane.offset as u32).to_be_bytes(), (plane.stride as u32).to_be_bytes()])
                .flatten()
                .collect();
            buffer.bytes_mut()[..header.len()].copy_from_slice(&header);
        }
        Some(buffer)
    }

    /// A buffer over a game's `memory`, whose planes start at and have rows of the given bytes. When there can be
    /// none, the memory stays the game's, as measured: its release function isn't called.
    pub(super) fn over(
        format: u32,
        width: usize,
        height: usize,
        memory: BorrowedMemory,
        places: &[(usize, usize)],
    ) -> Result<PixelBuffer, i32> {
        let planes = match lent_planes(format, (width, height), memory.bytes().len(), places) {
            Ok(planes) => planes,
            Err(status) => {
                memory.leave();
                return Err(status);
            }
        };
        Ok(PixelBuffer {
            width,
            height,
            format,
            planes,
            memory: Vec::new(),
            lent: Some(memory),
            lent_planes: Vec::new(),
            lent_data: (0, 0),
            surface: 0,
            locks: 0,
            textures: Vec::new(),
            textures_behind: false,
        })
    }

    /// A planar buffer over separately bounded caller plane spans, never spanning gaps between planes.
    pub(super) fn over_planes(
        format: u32,
        (width, height): (usize, usize),
        lent_data: (usize, usize),
        memory: BorrowedMemory,
        spans: Vec<LentSpan>,
        planes: Vec<Plane>,
    ) -> Result<PixelBuffer, i32> {
        Ok(PixelBuffer {
            width,
            height,
            format,
            planes,
            memory: Vec::new(),
            lent: Some(memory),
            lent_planes: spans,
            lent_data,
            surface: 0,
            locks: 0,
            textures: Vec::new(),
            textures_behind: false,
        })
    }

    pub fn base(&self) -> *mut u8 {
        if !self.lent_planes.is_empty() {
            let address = if self.lent_data.0 != 0 {
                self.lent_data.0
            } else {
                self.lent_planes[0].address
            };
            return address as *mut u8;
        }
        match &self.lent {
            Some(lent) => lent.bytes().as_ptr() as *mut u8,
            None => self.memory.as_ptr() as *mut u8,
        }
    }

    pub fn plane_base(&self, index: usize) -> Option<usize> {
        if !self.lent_planes.is_empty() {
            return self.lent_planes.get(index).map(|span| span.address);
        }
        self.planes
            .get(index)
            .map(|plane| (self.base() as usize).saturating_add(plane.offset))
    }

    pub fn plane_bytes(&self, index: usize) -> Option<&[u8]> {
        if !self.lent_planes.is_empty() {
            let span = self.lent_planes.get(index)?;
            return Some(unsafe { std::slice::from_raw_parts(span.address as *const u8, span.length) });
        }
        let plane = self.planes.get(index)?;
        let end = plane
            .stride
            .checked_mul(plane.height)
            .and_then(|bytes| plane.offset.checked_add(bytes))?;
        self.bytes().get(plane.offset..end)
    }

    pub fn plane_bytes_mut(&mut self, index: usize) -> Option<&mut [u8]> {
        if !self.lent_planes.is_empty() {
            let span = self.lent_planes.get(index)?;
            return Some(unsafe { std::slice::from_raw_parts_mut(span.address as *mut u8, span.length) });
        }
        let plane = *self.planes.get(index)?;
        let end = plane
            .stride
            .checked_mul(plane.height)
            .and_then(|bytes| plane.offset.checked_add(bytes))?;
        self.bytes_mut().get_mut(plane.offset..end)
    }

    pub fn data_size(&self) -> usize {
        if !self.lent_planes.is_empty() {
            return if self.lent_data.1 > 0 {
                self.lent_data.1
            } else {
                self.lent_planes
                    .iter()
                    .fold(0usize, |sum, span| sum.saturating_add(span.length))
            };
        }
        self.planes
            .iter()
            .filter_map(|plane| {
                plane
                    .stride
                    .checked_mul(plane.height)
                    .and_then(|bytes| plane.offset.checked_add(bytes))
            })
            .max()
            .unwrap_or(0)
    }

    pub fn bytes_mut(&mut self) -> &mut [u8] {
        if let Some(lent) = &mut self.lent {
            return lent.bytes_mut();
        }
        let length = self.memory.len() * MEMORY_ALIGNMENT;
        unsafe { std::slice::from_raw_parts_mut(self.memory.as_mut_ptr() as *mut u8, length) }
    }

    pub fn bytes(&self) -> &[u8] {
        if let Some(lent) = &self.lent {
            return lent.bytes();
        }
        unsafe { std::slice::from_raw_parts(self.memory.as_ptr() as *const u8, self.memory.len() * MEMORY_ALIGNMENT) }
    }
}

/// The planes of a game's own contiguous memory of `length` bytes, or why there can be none.
fn lent_planes(
    format: u32,
    (width, height): (usize, usize),
    length: usize,
    places: &[(usize, usize)],
) -> Result<Vec<Plane>, i32> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION || places.is_empty() {
        return Err(RETURN_INVALID_ARGUMENT);
    }
    let known = layout(format, width, height).ok_or(RETURN_INVALID_PIXEL_FORMAT)?;
    let mut planes = Vec::with_capacity(places.len());
    for (index, &(offset, stride)) in places.iter().enumerate() {
        let reference = known.get(index).unwrap_or(&known[0]);
        let end = stride
            .checked_mul(reference.height)
            .and_then(|bytes| offset.checked_add(bytes))
            .ok_or(RETURN_INVALID_ARGUMENT)?;
        if end > length {
            return Err(RETURN_INVALID_ARGUMENT);
        }
        planes.push(Plane {
            offset,
            width: reference.width,
            height: reference.height,
            bytes_per_pixel: reference.bytes_per_pixel,
            stride,
        });
    }
    Ok(planes)
}

/// Computes the 64-byte row-aligned plane layout for `width` x `height` in `format`.
pub fn layout(format: u32, width: usize, height: usize) -> Option<Vec<Plane>> {
    let align = |bytes: usize| bytes.div_ceil(ROW_ALIGNMENT) * ROW_ALIGNMENT;
    let single = |bytes_per_pixel: usize| {
        vec![Plane {
            offset: 0,
            width,
            height,
            bytes_per_pixel,
            stride: align(width * bytes_per_pixel),
        }]
    };
    Some(match format {
        FORMAT_BGRA | FORMAT_RGBA | FORMAT_ARGB | FORMAT_TWO_HALVES => single(4),
        FORMAT_RGB24 => single(3),
        FORMAT_565 => single(2),
        FORMAT_LUMA8 => single(1),
        FORMAT_YUV420_VIDEO_RANGE | FORMAT_YUV420_FULL_RANGE => {
            let luma = Plane {
                offset: PLANAR_HEADER,
                width,
                height,
                bytes_per_pixel: 1,
                stride: align(width),
            };
            let (chroma_width, chroma_height) = (width.div_ceil(2), height.div_ceil(2));
            let chroma = Plane {
                offset: luma.offset + luma.stride * height,
                width: chroma_width,
                height: chroma_height,
                bytes_per_pixel: 2,
                stride: align(chroma_width * 2),
            };
            vec![luma, chroma]
        }
        _ => return None,
    })
}

/// Looks up the shared `PixelBuffer` backing a `CVPixelBuffer` object.
pub fn buffer_of(object: Id) -> Option<Arc<Mutex<PixelBuffer>>> {
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

/// Wraps `buffer` in a new reference-counted `CVPixelBuffer` object owned once by the caller.
pub fn make_buffer(buffer: PixelBuffer) -> Id {
    let object = new_object("CVPixelBuffer");
    BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, Arc::new(Mutex::new(buffer)));
    object
}

/// Registers `CVPixelBuffer*`, `CVBuffer*`, and `kCVPixelBuffer*Key` symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CVPixelBufferCreate", pixel_buffer_create as usize);
    registry.function(
        "CVPixelBufferCreateWithIOSurface",
        pixel_buffer_create_with_surface as usize,
    );
    registry.function("CVPixelBufferLockBaseAddress", pixel_buffer_lock as usize);
    registry.function("CVPixelBufferUnlockBaseAddress", pixel_buffer_unlock as usize);
    registry.function("CVPixelBufferGetIOSurface", pixel_buffer_surface as usize);
    registry.function("CVPixelBufferGetBaseAddress", pixel_buffer_base_address as usize);
    registry.function("CVPixelBufferGetBytesPerRow", pixel_buffer_bytes_per_row as usize);
    registry.function("CVPixelBufferGetWidth", pixel_buffer_width as usize);
    registry.function("CVPixelBufferGetHeight", pixel_buffer_height as usize);
    registry.function("CVPixelBufferGetPixelFormatType", pixel_buffer_format as usize);
    registry.function("CVPixelBufferGetDataSize", pixel_buffer_data_size as usize);
    registry.function("CVPixelBufferIsPlanar", pixel_buffer_is_planar as usize);
    registry.function("CVPixelBufferGetPlaneCount", pixel_buffer_plane_count as usize);
    registry.function(
        "CVPixelBufferGetBaseAddressOfPlane",
        pixel_buffer_plane_base_address as usize,
    );
    registry.function(
        "CVPixelBufferGetBytesPerRowOfPlane",
        pixel_buffer_plane_bytes_per_row as usize,
    );
    registry.function("CVPixelBufferGetWidthOfPlane", pixel_buffer_plane_width as usize);
    registry.function("CVPixelBufferGetHeightOfPlane", pixel_buffer_plane_height as usize);
    registry.function("CVPixelBufferRetain", buffer_retain as usize);
    registry.function("CVPixelBufferRelease", buffer_release as usize);
    registry.function("CVBufferRetain", buffer_retain as usize);
    registry.function("CVBufferRelease", buffer_release as usize);

    // Apple's own key texts.
    for (name, value) in [
        ("kCVPixelBufferPixelFormatTypeKey", "PixelFormatType"),
        ("kCVPixelBufferWidthKey", "Width"),
        ("kCVPixelBufferHeightKey", "Height"),
        ("kCVPixelBufferBytesPerRowAlignmentKey", "BytesPerRowAlignment"),
        ("kCVPixelBufferIOSurfacePropertiesKey", "IOSurfaceProperties"),
        ("kCVPixelBufferOpenGLESCompatibilityKey", "OpenGLESCompatibility"),
        ("kCVPixelBufferMetalCompatibilityKey", "MetalCompatibility"),
        ("kCVPixelBufferCGImageCompatibilityKey", "CGImageCompatibility"),
        (
            "kCVPixelBufferCGBitmapContextCompatibilityKey",
            "CGBitmapContextCompatibility",
        ),
    ] {
        registry.data(name, leak(string::make(value)));
    }
}

pub(super) fn with_buffer<Output>(object: Id, callback: impl FnOnce(&mut PixelBuffer) -> Output) -> Option<Output> {
    let buffer = buffer_of(object)?;
    let mut guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(callback(&mut guard))
}

/// Runs `work` on a buffer's pixels between a lock and an unlock, so textures made from it
/// are read first and, unless `read_only`, updated after.
pub fn with_locked_pixels<Output>(
    object: Id,
    read_only: bool,
    work: impl FnOnce(&mut PixelBuffer) -> Output,
) -> Option<Output> {
    let flags = if read_only { LOCK_READ_ONLY } else { 0 };
    if pixel_buffer_lock(object, flags) != RETURN_SUCCESS {
        return None;
    }
    let output = with_buffer(object, work);
    pixel_buffer_unlock(object, flags);
    output
}

/// Removes `object` from the pixel-buffer table and returns its previously attached texture IDs.
pub(super) fn remove_buffer(object: Id) -> Option<Vec<Id>> {
    let buffer = BUFFERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|buffers| buffers.remove(&object))?;
    let textures = std::mem::take(&mut buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).textures);
    Some(textures)
}

/// Returns row bytes for a single-plane buffer, or an overall bytes-per-row covering every plane.
pub(super) fn bytes_per_row(buffer: &PixelBuffer) -> usize {
    if buffer.planes.len() == 1 {
        return buffer.planes[0].stride;
    }
    let end = buffer
        .planes
        .iter()
        .map(|plane| plane.offset + plane.stride * plane.height)
        .max()
        .unwrap_or(0);
    end.div_ceil(buffer.height.max(1))
}

/// Implements `CVPixelBufferCreate(allocator, width, height, format, attributes, *out)`.
pub(super) extern "C" fn pixel_buffer_create(
    _allocator: usize,
    width: usize,
    height: usize,
    format: u32,
    attributes: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() {
        return RETURN_INVALID_ARGUMENT;
    }
    unsafe { *out = 0 };
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return RETURN_INVALID_SIZE;
    }
    if attributes != 0 && collections::dictionary_named(attributes, "IOSurfaceProperties") != 0 {
        let surface = io_surface::create_for_pixels(width, height, format);
        if surface != 0 {
            let status = pixel_buffer_create_with_surface(0, surface, attributes, out);
            counted::release(surface);
            if status == RETURN_SUCCESS {
                return RETURN_SUCCESS;
            }
        }
    }
    let Some(buffer) = PixelBuffer::new(format, width, height) else {
        crate::log!(
            "CoreVideo: pixel format {} isn't supported",
            sound_format::four_cc(format)
        );
        return RETURN_INVALID_PIXEL_FORMAT;
    };
    unsafe { *out = make_buffer(buffer) };
    RETURN_SUCCESS
}

extern "C" fn pixel_buffer_create_with_surface(_allocator: usize, surface: Id, _attributes: Id, out: *mut Id) -> i32 {
    if out.is_null() || surface == 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    unsafe { *out = 0 };
    let Some((width, height, format, base, alloc_size, surface_planes)) = io_surface::inspect(surface) else {
        return RETURN_INVALID_ARGUMENT;
    };
    let places: Vec<(usize, usize)> = surface_planes
        .iter()
        .map(|plane| (plane.offset, plane.bytes_per_row))
        .collect();
    let memory = unsafe {
        BorrowedMemory::new(
            base,
            alloc_size,
            0,
            alloc_size,
            super::block_memory::MemoryRelease::Custom { free: 0, context: 0 },
        )
    };
    let mut buffer = match PixelBuffer::over(format, width, height, memory, &places) {
        Ok(buffer) => buffer,
        Err(status) => return status,
    };
    buffer.surface = counted::retain(surface);
    unsafe { *out = make_buffer(buffer) };
    RETURN_SUCCESS
}

extern "C" fn pixel_buffer_lock(object: Id, flags: u64) -> i32 {
    let Some(buffer) = buffer_of(object) else {
        return RETURN_INVALID_ARGUMENT;
    };
    let mut guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.locks == 0 {
        texture_cache::read_back(&mut guard);
        metal_texture_cache::read_back(&mut guard);
    }
    guard.locks += 1;
    let _ = flags;
    RETURN_SUCCESS
}

extern "C" fn pixel_buffer_unlock(object: Id, flags: u64) -> i32 {
    let Some(buffer) = buffer_of(object) else {
        return RETURN_INVALID_ARGUMENT;
    };
    let mut guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.locks = guard.locks.saturating_sub(1);
    if flags & LOCK_READ_ONLY == 0 {
        // The game may have written: textures made from it (and any IOSurface Metal textures) see the change.
        let surface = guard.surface;
        let textures = guard.textures.clone();
        drop(guard);
        if surface != 0 {
            let _ = io_surface::bump_seed(surface);
        }
        let all_uploaded = textures.into_iter().fold(true, |all, texture| {
            let uploaded = metal_texture_cache::upload_texture(texture) || texture_cache::upload_texture(texture);
            uploaded && all
        });
        buffer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .textures_behind = !all_uploaded;
    }
    RETURN_SUCCESS
}

/// Returns the backing `IOSurface` when this pixel buffer was created with one.
extern "C" fn pixel_buffer_surface(object: Id) -> Id {
    with_buffer(object, |buffer| buffer.surface).unwrap_or(0)
}

/// Returns where the pixels start (a surface may put them after its own start), or a planar buffer's memory.
extern "C" fn pixel_buffer_base_address(object: Id) -> usize {
    with_buffer(object, |buffer| {
        let start = match buffer.planes.as_slice() {
            [plane] => plane.offset,
            _ => 0,
        };
        buffer.base() as usize + start
    })
    .unwrap_or(0)
}

extern "C" fn pixel_buffer_bytes_per_row(object: Id) -> usize {
    with_buffer(object, |buffer| bytes_per_row(buffer)).unwrap_or(0)
}

extern "C" fn pixel_buffer_width(object: Id) -> usize {
    with_buffer(object, |buffer| buffer.width).unwrap_or(0)
}

extern "C" fn pixel_buffer_height(object: Id) -> usize {
    with_buffer(object, |buffer| buffer.height).unwrap_or(0)
}

extern "C" fn pixel_buffer_format(object: Id) -> u32 {
    with_buffer(object, |buffer| buffer.format).unwrap_or(0)
}

extern "C" fn pixel_buffer_data_size(object: Id) -> usize {
    with_buffer(object, |buffer| buffer.data_size()).unwrap_or(0)
}

extern "C" fn pixel_buffer_is_planar(object: Id) -> u8 {
    with_buffer(object, |buffer| (buffer.planes.len() > 1) as u8).unwrap_or(0)
}

extern "C" fn pixel_buffer_plane_count(object: Id) -> usize {
    with_buffer(object, |buffer| {
        if buffer.planes.len() > 1 {
            buffer.planes.len()
        } else {
            0
        }
    })
    .unwrap_or(0)
}

fn plane_of(object: Id, index: usize) -> Option<(usize, Plane)> {
    with_buffer(object, |buffer| {
        let plane = *buffer.planes.get(index)?;
        Some((buffer.plane_base(index)?, plane))
    })
    .flatten()
}

extern "C" fn pixel_buffer_plane_base_address(object: Id, index: usize) -> usize {
    plane_of(object, index).map(|(address, _)| address).unwrap_or(0)
}

extern "C" fn pixel_buffer_plane_bytes_per_row(object: Id, index: usize) -> usize {
    plane_of(object, index).map(|(_, plane)| plane.stride).unwrap_or(0)
}

extern "C" fn pixel_buffer_plane_width(object: Id, index: usize) -> usize {
    plane_of(object, index).map(|(_, plane)| plane.width).unwrap_or(0)
}

extern "C" fn pixel_buffer_plane_height(object: Id, index: usize) -> usize {
    plane_of(object, index).map(|(_, plane)| plane.height).unwrap_or(0)
}

extern "C" fn buffer_retain(object: Id) -> Id {
    if object != 0 {
        retained(object);
    }
    object
}

extern "C" fn buffer_release(object: Id) {
    if object != 0 {
        released(object);
    }
}
