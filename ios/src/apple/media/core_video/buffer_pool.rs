//! `CVPixelBufferPool`, buffers over a game's own memory, and the sizes of image buffers.
//!
//! Used by `super::register`. Uses `super::pixel_buffer` for the buffers themselves,
//! `crate::apple::shared::{held, type_ids}`, and `crate::apple::core_data::collections`.
//!
//! Main parts, in order: `register`, the pool, buffers over given memory, and image sizes.

use super::block_memory::{BorrowedMemory, MemoryRelease};
use super::pixel_buffer::{
    layout, make_buffer, pixel_buffer_create, with_buffer, LentSpan, PixelBuffer, Plane, RETURN_INVALID_ARGUMENT,
    RETURN_SUCCESS,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::held::Kind;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

struct Pool {
    attributes: Id,
    buffer_attributes: Id,
}

impl Drop for Pool {
    fn drop(&mut self) {
        counted::release(self.attributes);
        counted::release(self.buffer_attributes);
    }
}

static POOLS: Kind<Pool> = Kind::new("CVPixelBufferPool");

/// Registers the functions.
pub(super) fn register(registry: &mut Registry) {
    POOLS.define();
    for (name, function) in [
        ("CVPixelBufferPoolGetTypeID", pool_type as usize),
        ("CVPixelBufferPoolCreate", pool_create as usize),
        ("CVPixelBufferPoolRetain", pool_retain as usize),
        ("CVPixelBufferPoolRelease", pool_release as usize),
        ("CVPixelBufferPoolFlush", pool_flush as usize),
        ("CVPixelBufferPoolGetAttributes", pool_attributes as usize),
        (
            "CVPixelBufferPoolGetPixelBufferAttributes",
            pool_buffer_attributes as usize,
        ),
        ("CVPixelBufferPoolCreatePixelBuffer", pool_buffer as usize),
        (
            "CVPixelBufferPoolCreatePixelBufferWithAuxAttributes",
            pool_buffer_limited as usize,
        ),
        ("CVPixelBufferCreateWithBytes", create_with_bytes as usize),
        ("CVPixelBufferCreateWithPlanarBytes", create_with_planes as usize),
        ("CVPixelBufferGetTypeID", pixel_buffer_type as usize),
        ("CVPixelBufferGetExtendedPixels", extended_pixels as usize),
        ("CVImageBufferGetEncodedSize", image_size as usize),
        ("CVImageBufferGetDisplaySize", image_size as usize),
        ("CVImageBufferGetCleanRect", image_rect as usize),
        ("CVImageBufferIsFlipped", image_is_flipped as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn pool_type() -> usize {
    type_ids::register(POOLS.class())
}

extern "C" fn pixel_buffer_type() -> usize {
    type_ids::register(runtime::class_named("CVPixelBuffer"))
}

unsafe extern "C" fn pool_create(_allocator: usize, attributes: Id, buffer_attributes: Id, out: *mut Id) -> i32 {
    if out.is_null() {
        return RETURN_INVALID_ARGUMENT;
    }
    for dictionary in [attributes, buffer_attributes] {
        counted::retain(dictionary);
    }
    *out = POOLS.make(Pool {
        attributes,
        buffer_attributes,
    });
    RETURN_SUCCESS
}

extern "C" fn pool_retain(pool: Id) -> Id {
    counted::retain(pool)
}

extern "C" fn pool_release(pool: Id) {
    counted::release(pool);
}

/// Nothing is kept for later, so there is nothing to free.
extern "C" fn pool_flush(_pool: Id, _options: u64) {}

extern "C" fn pool_attributes(pool: Id) -> Id {
    POOLS.value(pool).map_or(0, |pool| pool.attributes)
}

extern "C" fn pool_buffer_attributes(pool: Id) -> Id {
    POOLS.value(pool).map_or(0, |pool| pool.buffer_attributes)
}

/// A number of the attributes; of a list (as for pixel formats), its first.
fn number_of(attributes: Id, name: &str) -> i64 {
    if attributes == 0 {
        return 0;
    }
    let found = collections::dictionary_named(attributes, name);
    let single = if found != 0 && !collections::is_number(found) {
        collections::array_items(found).first().copied().unwrap_or(0)
    } else {
        found
    };
    if single != 0 && collections::is_number(single) {
        collections::number_as_i64(single)
    } else {
        0
    }
}

/// Every buffer is a new one: memory is found quickly enough without a stock.
extern "C" fn pool_buffer(allocator: usize, pool: Id, out: *mut Id) -> i32 {
    let Some(pool) = POOLS.value(pool) else {
        return RETURN_INVALID_ARGUMENT;
    };
    let attributes = pool.buffer_attributes;
    pixel_buffer_create(
        allocator,
        number_of(attributes, "Width").max(0) as usize,
        number_of(attributes, "Height").max(0) as usize,
        number_of(attributes, "PixelFormatType") as u32,
        attributes,
        out,
    )
}

extern "C" fn pool_buffer_limited(allocator: usize, pool: Id, _limits: Id, out: *mut Id) -> i32 {
    pool_buffer(allocator, pool, out)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn create_with_bytes(
    _allocator: usize,
    width: usize,
    height: usize,
    format: u32,
    base: usize,
    row_bytes: usize,
    release: usize,
    release_context: usize,
    _attributes: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() || base == 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    *out = 0;
    let Some(length) = row_bytes.checked_mul(height) else {
        return RETURN_INVALID_ARGUMENT;
    };
    if base.checked_add(length).is_none() {
        return RETURN_INVALID_ARGUMENT;
    }
    let memory = BorrowedMemory::new(
        base,
        length,
        0,
        length,
        MemoryRelease::Custom {
            free: release,
            context: release_context,
        },
    );
    match PixelBuffer::over(format, width, height, memory, &[(0, row_bytes)]) {
        Ok(buffer) => {
            *out = make_buffer(buffer);
            RETURN_SUCCESS
        }
        Err(status) => status,
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn create_with_planes(
    _allocator: usize,
    width: usize,
    height: usize,
    format: u32,
    data: usize,
    data_size: usize,
    count: usize,
    addresses: *const usize,
    _widths: *const usize,
    heights: *const usize,
    rows: *const usize,
    release: usize,
    release_context: usize,
    _attributes: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() || count == 0 || addresses.is_null() || rows.is_null() || heights.is_null() {
        return RETURN_INVALID_ARGUMENT;
    }
    *out = 0;
    let addresses = std::slice::from_raw_parts(addresses, count);
    let rows = std::slice::from_raw_parts(rows, count);
    let heights = std::slice::from_raw_parts(heights, count);
    let widths_slice = if _widths.is_null() {
        None
    } else {
        Some(std::slice::from_raw_parts(_widths, count))
    };
    let data_end = if data != 0 && data_size > 0 {
        let Some(end) = data.checked_add(data_size) else {
            return RETURN_INVALID_ARGUMENT;
        };
        Some(end)
    } else {
        None
    };
    let Some(known) = layout(format, width, height) else {
        return -6680;
    };
    if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
        return RETURN_INVALID_ARGUMENT;
    }
    let mut spans = Vec::with_capacity(count);
    let mut planes = Vec::with_capacity(count);
    for index in 0..count {
        let address = addresses[index];
        if address == 0 {
            return RETURN_INVALID_ARGUMENT;
        }
        let Some(plane_bytes) = rows[index].checked_mul(heights[index]) else {
            return RETURN_INVALID_ARGUMENT;
        };
        let Some(plane_end) = address.checked_add(plane_bytes) else {
            return RETURN_INVALID_ARGUMENT;
        };
        if let Some(limit) = data_end {
            if address < data || plane_end > limit {
                return RETURN_INVALID_ARGUMENT;
            }
        }
        spans.push(LentSpan {
            address,
            length: plane_bytes,
        });
        let reference = known.get(index).unwrap_or(&known[0]);
        let plane_width = widths_slice.map_or(width, |slice| slice[index]);
        planes.push(Plane {
            offset: 0,
            width: plane_width,
            height: heights[index],
            bytes_per_pixel: reference.bytes_per_pixel,
            stride: rows[index],
        });
    }
    let release = MemoryRelease::Planes {
        free: release,
        context: release_context,
        data,
        size: data_size,
        planes: addresses.to_vec(),
    };
    // Release handle only; actual reads and writes go through each plane's own bounded span.
    let memory = BorrowedMemory::new(0, 0, 0, 0, release);
    match PixelBuffer::over_planes(format, (width, height), (data, data_size), memory, spans, planes) {
        Ok(buffer) => {
            *out = make_buffer(buffer);
            RETURN_SUCCESS
        }
        Err(status) => status,
    }
}

/// Buffers have no pixels beyond their edges.
unsafe extern "C" fn extended_pixels(
    _buffer: Id,
    left: *mut usize,
    right: *mut usize,
    top: *mut usize,
    bottom: *mut usize,
) {
    for place in [left, right, top, bottom] {
        if !place.is_null() {
            *place = 0;
        }
    }
}

extern "C" fn image_size(buffer: Id) -> Size {
    with_buffer(buffer, |buffer| Size {
        width: buffer.width as f64,
        height: buffer.height as f64,
    })
    .unwrap_or_default()
}

extern "C" fn image_rect(buffer: Id) -> Rect {
    let Size { width, height } = image_size(buffer);
    Rect::new(0.0, 0.0, width, height)
}

/// Whether the first row is the top one, as it always is here.
extern "C" fn image_is_flipped(buffer: Id) -> bool {
    with_buffer(buffer, |_| ()).is_some()
}
