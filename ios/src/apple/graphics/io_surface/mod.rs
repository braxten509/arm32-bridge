//! Apple `IOSurface` core storage, pixel layout builder, and crate-internal pixel accessors.
//!
//! Used by `super::symbols`, `super::methods`, `crate::apple::media::core_video::pixel_buffer`, and
//! `crate::apple::graphics::metal::device_answers`.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::shared::{counted, held, type_ids}`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations and layout constants, `SurfacePlane` and
//! `SurfaceData`, `register`, crate-internal pixel helpers, and property-dictionary builders.

mod methods;
mod symbols;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::collections;
use crate::apple::shared::held::Kind;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

pub(super) const LOCK_READ_ONLY: u32 = 1;
pub(super) const MEMORY_ALIGNMENT: usize = 16;
pub(super) const ROW_ALIGNMENT: usize = 64;
pub(super) const MAX_DIMENSION: usize = 16_384;
pub(super) const MAX_ALLOC_BYTES: usize = 512 * 1024 * 1024;
pub(super) const RETURN_SUCCESS: i32 = 0;
pub(super) const RETURN_BAD_ARGUMENT: i32 = -536_870_206;
pub(super) const PURGEABLE_NON_VOLATILE: u32 = 0;
pub(super) const PURGEABLE_KEEP_CURRENT: u32 = 3;

pub(super) const FORMAT_BGRA: u32 = u32::from_be_bytes(*b"BGRA");
pub(super) const FORMAT_RGBA: u32 = u32::from_be_bytes(*b"RGBA");
pub(super) const FORMAT_YUV420_VIDEO: u32 = u32::from_be_bytes(*b"420v");
pub(super) const FORMAT_YUV420_FULL: u32 = u32::from_be_bytes(*b"420f");

/// Geometry of one plane inside an `IOSurface`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfacePlane {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) bytes_per_element: usize,
    pub(crate) bytes_per_row: usize,
    pub(crate) offset: usize,
    pub(crate) size: usize,
    pub(crate) element_width: usize,
    pub(crate) element_height: usize,
}

pub(super) struct SurfaceData {
    pub(super) id: u32,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) pixel_format: u32,
    pub(super) bytes_per_element: usize,
    pub(super) bytes_per_row: usize,
    pub(super) element_width: usize,
    pub(super) element_height: usize,
    pub(super) offset: usize,
    pub(super) alloc_size: usize,
    pub(super) allows_casting: bool,
    pub(super) memory: Vec<u128>,
    pub(super) planes: Vec<SurfacePlane>,
    pub(super) seed: u32,
    pub(super) use_count: i32,
    pub(super) purgeable_state: u32,
    pub(super) values: HashMap<String, Id>,
    pub(super) locks: usize,
}

impl SurfaceData {
    pub(super) fn base_address(&self) -> *mut u8 {
        self.memory.as_ptr() as *mut u8
    }

    pub(super) fn bytes(&self) -> &[u8] {
        let length = self.memory.len() * MEMORY_ALIGNMENT;
        unsafe { std::slice::from_raw_parts(self.memory.as_ptr() as *const u8, length) }
    }
}

impl Drop for SurfaceData {
    fn drop(&mut self) {
        if let Some(table) = BY_ID.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            table.remove(&self.id);
        }
        for (_, value) in self.values.drain() {
            counted::release(value);
        }
    }
}

static NEXT_SURFACE_ID: AtomicU32 = AtomicU32::new(1);
static WRITE_EPOCH: AtomicU64 = AtomicU64::new(1);
pub(super) static SURFACE_TYPE_ID: OnceLock<usize> = OnceLock::new();
pub(super) static BY_ID: Mutex<Option<HashMap<u32, Id>>> = Mutex::new(None);
pub(super) static SURFACES: Kind<Mutex<SurfaceData>> = Kind::new("IOSurface");

/// Monotonic counter bumped whenever the processor writes to any `IOSurface`.
pub(crate) fn write_epoch() -> u64 {
    WRITE_EPOCH.load(Ordering::Acquire)
}

pub(super) fn note_cpu_write() {
    WRITE_EPOCH.fetch_add(1, Ordering::AcqRel);
}

/// Registers the `IOSurface` Objective-C class and all `IOSurface*` C functions.
pub fn register(registry: &mut Registry) {
    SURFACES.define();
    let type_id = type_ids::register(SURFACES.class());
    let _ = SURFACE_TYPE_ID.set(type_id);
    symbols::register(registry);
    methods::register(SURFACES.class());
}

/// Allocates a `+1` retained `IOSurface` sized for `width` x `height` pixels in `format`.
pub(crate) fn create_for_pixels(width: usize, height: usize, format: u32) -> Id {
    let Some(data) = build_surface_for_pixels(width, height, format) else {
        return 0;
    };
    let id = data.id;
    let object = SURFACES.make(Mutex::new(data));
    register_surface_id(id, object);
    object
}

/// Returns `(width, height, pixel_format, base_address, alloc_size, planes)` for `surface`.
pub(crate) fn inspect(surface: Id) -> Option<(usize, usize, u32, usize, usize, Vec<SurfacePlane>)> {
    let lock = SURFACES.value(surface)?;
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let planes = if state.planes.is_empty() {
        vec![SurfacePlane {
            width: state.width,
            height: state.height,
            bytes_per_element: state.bytes_per_element,
            bytes_per_row: state.bytes_per_row,
            offset: state.offset,
            size: state.bytes_per_row * state.height,
            element_width: state.element_width,
            element_height: state.element_height,
        }]
    } else {
        state.planes.clone()
    };
    Some((
        state.width,
        state.height,
        state.pixel_format,
        state.base_address() as usize,
        state.alloc_size,
        planes,
    ))
}

/// Returns the current modification seed of `surface`, if valid.
pub(crate) fn seed(surface: Id) -> Option<u32> {
    let lock = SURFACES.value(surface)?;
    Some(lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).seed)
}

/// Increments the modification seed of `surface` and returns the updated value.
pub(crate) fn bump_seed(surface: Id) -> Option<u32> {
    let lock = SURFACES.value(surface)?;
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.seed = state.seed.wrapping_add(1);
    note_cpu_write();
    Some(state.seed)
}

/// Copies a rectangle of raw pixel rows into `plane_index` of `surface` and bumps its seed.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_plane_region(
    surface: Id,
    plane_index: usize,
    origin_x: usize,
    origin_y: usize,
    copy_width: usize,
    copy_height: usize,
    bytes_per_pixel: usize,
    source: &[u8],
    source_bytes_per_row: usize,
) -> Option<u32> {
    write_plane_region_inner(
        surface,
        plane_index,
        origin_x,
        origin_y,
        copy_width,
        copy_height,
        bytes_per_pixel,
        source,
        source_bytes_per_row,
        true,
    )
}

/// Writes GPU-rendered rows back into `plane_index` of `surface` without bumping the CPU write epoch.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_plane_from_gpu(
    surface: Id,
    plane_index: usize,
    copy_width: usize,
    copy_height: usize,
    bytes_per_pixel: usize,
    source: &[u8],
    source_bytes_per_row: usize,
) -> Option<u32> {
    write_plane_region_inner(
        surface,
        plane_index,
        0,
        0,
        copy_width,
        copy_height,
        bytes_per_pixel,
        source,
        source_bytes_per_row,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn write_plane_region_inner(
    surface: Id,
    plane_index: usize,
    origin_x: usize,
    origin_y: usize,
    copy_width: usize,
    copy_height: usize,
    bytes_per_pixel: usize,
    source: &[u8],
    source_bytes_per_row: usize,
    from_cpu: bool,
) -> Option<u32> {
    let lock = SURFACES.value(surface)?;
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (base_offset, width, height, row_bytes) = if state.planes.is_empty() {
        (plane_index == 0).then_some((state.offset, state.width, state.height, state.bytes_per_row))?
    } else {
        let plane = state.planes.get(plane_index)?;
        (plane.offset, plane.width, plane.height, plane.bytes_per_row)
    };
    let clipped_width = copy_width.min(width.saturating_sub(origin_x));
    let clipped_height = copy_height.min(height.saturating_sub(origin_y));
    if clipped_width == 0 || clipped_height == 0 {
        return Some(state.seed);
    }
    let copy_row_bytes = clipped_width.checked_mul(bytes_per_pixel)?;
    let x_offset = origin_x.checked_mul(bytes_per_pixel)?;
    if x_offset.checked_add(copy_row_bytes)? > row_bytes {
        return None;
    }
    let total_bytes = state.memory.len().saturating_mul(MEMORY_ALIGNMENT);
    let source_stride = source_bytes_per_row.max(copy_row_bytes);
    let target_bytes = unsafe { std::slice::from_raw_parts_mut(state.memory.as_mut_ptr() as *mut u8, total_bytes) };
    for row in 0..clipped_height {
        let source_start = row.checked_mul(source_stride)?;
        let source_end = source_start.checked_add(copy_row_bytes)?;
        let source_line = source.get(source_start..source_end)?;
        let target_start = base_offset
            .checked_add((origin_y + row).checked_mul(row_bytes)?)?
            .checked_add(x_offset)?;
        let target_end = target_start.checked_add(copy_row_bytes)?;
        let target_line = target_bytes.get_mut(target_start..target_end)?;
        target_line.copy_from_slice(source_line);
    }
    state.seed = state.seed.wrapping_add(1);
    if from_cpu {
        note_cpu_write();
    }
    Some(state.seed)
}

/// Copies the bytes of `plane_index` from `surface` after flushing any pending GPU writes.
pub(crate) fn read_plane(surface: Id, plane_index: usize) -> Option<(Vec<u8>, usize, usize, usize)> {
    crate::apple::graphics::metal::flush_surface_plane(surface, plane_index);
    read_plane_raw(surface, plane_index)
}

/// Copies the current CPU bytes of `plane_index` from `surface` without triggering a GPU flush.
pub(crate) fn read_plane_raw(surface: Id, plane_index: usize) -> Option<(Vec<u8>, usize, usize, usize)> {
    let lock = SURFACES.value(surface)?;
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let (offset, width, height, row_bytes) = if state.planes.is_empty() {
        (plane_index == 0).then_some((state.offset, state.width, state.height, state.bytes_per_row))?
    } else {
        let plane = state.planes.get(plane_index)?;
        (plane.offset, plane.width, plane.height, plane.bytes_per_row)
    };
    let total = row_bytes.checked_mul(height)?;
    let slice = state.bytes().get(offset..offset.checked_add(total)?)?;
    Some((slice.to_vec(), width, height, row_bytes))
}

/// Writes top-down premultiplied RGBA8 rows into `surface` at `(target_x, target_y)`, clipping to bounds.
///
/// Returns `false` for invalid surfaces or unsupported pixel formats.
pub(crate) fn write_rgba(
    surface: Id,
    rgba: &[u8],
    source_width: usize,
    source_height: usize,
    target_x: isize,
    target_y: isize,
) -> bool {
    let Some(lock) = SURFACES.value(surface) else {
        return false;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let order: [usize; 4] = match state.pixel_format {
        FORMAT_BGRA => [2, 1, 0, 3],
        FORMAT_RGBA => [0, 1, 2, 3],
        _ => return false,
    };
    let (base_offset, width, height, row_bytes) = if state.planes.is_empty() {
        (state.offset, state.width, state.height, state.bytes_per_row)
    } else {
        let Some(plane) = state.planes.first() else {
            return false;
        };
        (plane.offset, plane.width, plane.height, plane.bytes_per_row)
    };
    let Some(min_row) = width.checked_mul(4) else {
        return false;
    };
    if row_bytes < min_row {
        return false;
    }
    let Some(plane_bytes) = row_bytes.checked_mul(height) else {
        return false;
    };
    let Some(plane_end) = base_offset.checked_add(plane_bytes) else {
        return false;
    };
    let total_bytes = state.memory.len().saturating_mul(MEMORY_ALIGNMENT);
    if plane_end > total_bytes {
        return false;
    }
    let source_start_x = (-target_x).max(0) as usize;
    let source_start_y = (-target_y).max(0) as usize;
    let output_start_x = target_x.max(0) as usize;
    let output_start_y = target_y.max(0) as usize;
    let copy_width = source_width
        .saturating_sub(source_start_x)
        .min(width.saturating_sub(output_start_x));
    let copy_height = source_height
        .saturating_sub(source_start_y)
        .min(height.saturating_sub(output_start_y));
    if copy_width == 0 || copy_height == 0 {
        return true;
    }
    let Some(source_row_bytes) = source_width.checked_mul(4) else {
        return false;
    };
    if rgba.len() < source_row_bytes.saturating_mul(source_height) {
        return false;
    }
    let target_bytes = unsafe { std::slice::from_raw_parts_mut(state.memory.as_mut_ptr() as *mut u8, total_bytes) };
    for row in 0..copy_height {
        let target_start = base_offset + (output_start_y + row) * row_bytes + output_start_x * 4;
        let source_start = (source_start_y + row) * source_row_bytes + source_start_x * 4;
        let Some(target_line) = target_bytes.get_mut(target_start..target_start + copy_width * 4) else {
            return false;
        };
        let Some(source_line) = rgba.get(source_start..source_start + copy_width * 4) else {
            return false;
        };
        for (stored, pixel) in target_line.chunks_exact_mut(4).zip(source_line.chunks_exact(4)) {
            for (byte, &lane) in stored.iter_mut().zip(&order) {
                *byte = pixel[lane];
            }
        }
    }
    state.seed = state.seed.wrapping_add(1);
    note_cpu_write();
    true
}

/// Zeroes the backing pixels of an `IOSurface`, returning `true` when cleared.
pub(crate) fn clear_pixels(surface: Id) -> bool {
    let Some(lock) = SURFACES.value(surface) else {
        return false;
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.memory.fill(0);
    state.seed = state.seed.wrapping_add(1);
    note_cpu_write();
    true
}

pub(super) fn register_surface_id(id: u32, object: Id) {
    BY_ID
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(id, object);
}

fn align_row(bytes: usize) -> usize {
    bytes.div_ceil(ROW_ALIGNMENT).max(1) * ROW_ALIGNMENT
}

fn dictionary_usize(dictionary: Id, key: &str) -> Option<usize> {
    let value = collections::dictionary_named(dictionary, key);
    (value != 0 && collections::is_number(value)).then(|| collections::number_as_i64(value).max(0) as usize)
}

fn dictionary_bool(dictionary: Id, key: &str) -> Option<bool> {
    let value = collections::dictionary_named(dictionary, key);
    (value != 0 && collections::is_number(value)).then(|| collections::number_as_i64(value) != 0)
}

fn default_bytes_per_element(format: u32) -> usize {
    const FORMAT_LUMA8: u32 = u32::from_be_bytes(*b"L008");
    const FORMAT_565: u32 = u32::from_be_bytes(*b"L565");
    const FORMAT_RGBA_HALF: u32 = u32::from_be_bytes(*b"RGhA");
    match format {
        FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL | FORMAT_LUMA8 => 1,
        FORMAT_565 => 2,
        0x18 => 3,
        FORMAT_RGBA_HALF => 8,
        _ => 4,
    }
}

fn build_surface_for_pixels(width: usize, height: usize, format: u32) -> Option<SurfaceData> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return None;
    }
    let (planes, bytes_per_element, bytes_per_row, alloc_size) =
        if matches!(format, FORMAT_YUV420_VIDEO | FORMAT_YUV420_FULL) {
            let luma_row = align_row(width);
            let luma_size = luma_row * height;
            let chroma_width = width.div_ceil(2);
            let chroma_height = height.div_ceil(2);
            let chroma_row = align_row(chroma_width * 2);
            let chroma_size = chroma_row * chroma_height;
            let total = luma_size + chroma_size;
            let planes = vec![
                SurfacePlane {
                    width,
                    height,
                    bytes_per_element: 1,
                    bytes_per_row: luma_row,
                    offset: 0,
                    size: luma_size,
                    element_width: 1,
                    element_height: 1,
                },
                SurfacePlane {
                    width: chroma_width,
                    height: chroma_height,
                    bytes_per_element: 2,
                    bytes_per_row: chroma_row,
                    offset: luma_size,
                    size: chroma_size,
                    element_width: 1,
                    element_height: 1,
                },
            ];
            (planes, 1, luma_row, total)
        } else {
            let element_bytes = default_bytes_per_element(format);
            let row_bytes = align_row(width * element_bytes);
            let total = row_bytes.checked_mul(height)?;
            (Vec::new(), element_bytes, row_bytes, total)
        };
    if alloc_size == 0 || alloc_size > MAX_ALLOC_BYTES {
        return None;
    }
    Some(SurfaceData {
        id: NEXT_SURFACE_ID.fetch_add(1, Ordering::Relaxed),
        width,
        height,
        pixel_format: format,
        bytes_per_element,
        bytes_per_row,
        element_width: 1,
        element_height: 1,
        offset: 0,
        alloc_size,
        allows_casting: true,
        memory: vec![0u128; alloc_size.div_ceil(MEMORY_ALIGNMENT)],
        planes,
        seed: 0,
        use_count: 0,
        purgeable_state: PURGEABLE_NON_VOLATILE,
        values: HashMap::new(),
        locks: 0,
    })
}

pub(super) fn build_from_properties(properties: Id) -> Option<SurfaceData> {
    if properties == 0 {
        return None;
    }
    let width = dictionary_usize(properties, "IOSurfaceWidth").unwrap_or(0);
    let height = dictionary_usize(properties, "IOSurfaceHeight").unwrap_or(0);
    let pixel_format = dictionary_usize(properties, "IOSurfacePixelFormat").unwrap_or(FORMAT_BGRA as usize) as u32;
    let element_width = dictionary_usize(properties, "IOSurfaceElementWidth")
        .unwrap_or(1)
        .max(1);
    let element_height = dictionary_usize(properties, "IOSurfaceElementHeight")
        .unwrap_or(1)
        .max(1);
    let bytes_per_element = dictionary_usize(properties, "IOSurfaceBytesPerElement")
        .filter(|&value| value > 0)
        .unwrap_or_else(|| default_bytes_per_element(pixel_format));
    let offset = dictionary_usize(properties, "IOSurfaceOffset").unwrap_or(0);
    let allows_casting = dictionary_bool(properties, "IOSurfacePixelSizeCastingAllowed").unwrap_or(true);
    let plane_info = collections::dictionary_named(properties, "IOSurfacePlaneInfo");
    let mut planes = Vec::new();
    let mut next_offset = offset;
    for entry in collections::array_items(plane_info) {
        let plane_width = dictionary_usize(entry, "IOSurfacePlaneWidth").unwrap_or(width).max(1);
        let plane_height = dictionary_usize(entry, "IOSurfacePlaneHeight").unwrap_or(height).max(1);
        let plane_element = dictionary_usize(entry, "IOSurfacePlaneBytesPerElement")
            .unwrap_or(1)
            .max(1);
        let plane_row = dictionary_usize(entry, "IOSurfacePlaneBytesPerRow")
            .filter(|&value| value > 0)
            .unwrap_or_else(|| align_row(plane_width * plane_element));
        let plane_offset = dictionary_usize(entry, "IOSurfacePlaneOffset").unwrap_or(next_offset);
        let plane_size = dictionary_usize(entry, "IOSurfacePlaneSize")
            .filter(|&value| value > 0)
            .unwrap_or(plane_row * plane_height);
        let plane_element_width = dictionary_usize(entry, "IOSurfacePlaneElementWidth")
            .unwrap_or(1)
            .max(1);
        let plane_element_height = dictionary_usize(entry, "IOSurfacePlaneElementHeight")
            .unwrap_or(1)
            .max(1);
        next_offset = plane_offset.saturating_add(plane_size);
        planes.push(SurfacePlane {
            width: plane_width,
            height: plane_height,
            bytes_per_element: plane_element,
            bytes_per_row: plane_row,
            offset: plane_offset,
            size: plane_size,
            element_width: plane_element_width,
            element_height: plane_element_height,
        });
    }
    let bytes_per_row = dictionary_usize(properties, "IOSurfaceBytesPerRow")
        .filter(|&value| value > 0)
        .unwrap_or_else(|| {
            if let Some(first) = planes.first() {
                first.bytes_per_row
            } else {
                align_row(width.div_ceil(element_width) * bytes_per_element)
            }
        });
    let computed_size = if planes.is_empty() {
        offset.saturating_add(bytes_per_row.saturating_mul(height.div_ceil(element_height)))
    } else {
        planes
            .iter()
            .map(|plane| plane.offset.saturating_add(plane.size))
            .max()
            .unwrap_or(0)
    };
    let alloc_size = dictionary_usize(properties, "IOSurfaceAllocSize")
        .unwrap_or(computed_size)
        .max(computed_size);
    if alloc_size == 0 || alloc_size > MAX_ALLOC_BYTES {
        return None;
    }
    Some(SurfaceData {
        id: NEXT_SURFACE_ID.fetch_add(1, Ordering::Relaxed),
        width,
        height,
        pixel_format,
        bytes_per_element,
        bytes_per_row,
        element_width,
        element_height,
        offset,
        alloc_size,
        allows_casting,
        memory: vec![0u128; alloc_size.div_ceil(MEMORY_ALIGNMENT)],
        planes,
        seed: 0,
        use_count: 0,
        purgeable_state: PURGEABLE_NON_VOLATILE,
        values: HashMap::new(),
        locks: 0,
    })
}
