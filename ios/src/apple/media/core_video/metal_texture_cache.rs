//! CoreVideo Metal texture cache (`CVMetalTextureCache`) and `CVMetalTexture` pixel-buffer bridge.
//!
//! Used by `super::{lifetime, mod, pixel_buffer}` so Metal games can wrap `CVPixelBuffer` planes
//! as live `MTLTexture` objects, keep CPU writes synchronized on pixel-buffer unlock, and read
//! GPU renders back on lock.
//!
//! Uses `super::{lifetime, pixel_buffer}`, `crate::apple::graphics::metal`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: cache/texture state tables, `register`, sibling sync/cleanup hooks, and
//! `CVMetalTextureCache*` / `CVMetalTexture*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::lifetime::new_object;
use super::pixel_buffer::{buffer_of, PixelBuffer, RETURN_INVALID_ARGUMENT, RETURN_SUCCESS};
use crate::apple::graphics::metal::{
    self, create_texture_for_surface, create_texture_with_spec, flush_surface, pixel_format_info, read_texture_region,
    upload_texture_region, MetalOrigin, MetalRegion, MetalSize,
};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

struct MetalTextureRecord {
    metal_texture: Id,
    buffer: Id,
    plane: usize,
    width: usize,
    height: usize,
}

static CACHE_TYPE_ID: OnceLock<usize> = OnceLock::new();
static TEXTURE_TYPE_ID: OnceLock<usize> = OnceLock::new();
static CACHES: OnceLock<Mutex<HashMap<Id, Id>>> = OnceLock::new();
static TEXTURES: OnceLock<Mutex<HashMap<Id, MetalTextureRecord>>> = OnceLock::new();

fn caches() -> &'static Mutex<HashMap<Id, Id>> {
    CACHES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn textures() -> &'static Mutex<HashMap<Id, MetalTextureRecord>> {
    TEXTURES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CVMetalTextureCache` and `CVMetalTexture` classes, type IDs, and C functions.
pub(super) fn register(registry: &mut Registry) {
    let cache_class = object::define_class("CVMetalTextureCache", "NSObject", INSTANCE_SIZE);
    let texture_class = object::define_class("CVMetalTexture", "NSObject", INSTANCE_SIZE);
    let _ = CACHE_TYPE_ID.set(type_ids::register(cache_class));
    let _ = TEXTURE_TYPE_ID.set(type_ids::register(texture_class));

    registry.function("CVMetalTextureCacheCreate", cache_create as usize);
    registry.function(
        "CVMetalTextureCacheCreateTextureFromImage",
        cache_create_texture as usize,
    );
    registry.function("CVMetalTextureCacheFlush", cache_flush as usize);
    registry.function("CVMetalTextureGetTexture", texture_get_texture as usize);
    registry.function("CVMetalTextureIsFlipped", texture_is_flipped as usize);
    registry.function("CVMetalTextureGetCleanTexCoords", texture_clean_coords as usize);
    registry.function("CVMetalTextureCacheGetTypeID", cache_type_id as usize);
    registry.function("CVMetalTextureGetTypeID", texture_type_id as usize);
}

/// Detaches freed pixel-buffer references from any still-live Metal textures.
pub(super) fn detach_textures(texture_ids: &[Id]) {
    let mut guard = textures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for &texture_id in texture_ids {
        if let Some(record) = guard.get_mut(&texture_id) {
            record.buffer = 0;
        }
    }
}

/// Releases the backing `MTLTexture` when a `CVMetalTexture` is freed.
pub(super) fn remove_texture(object: Id) {
    let removed = textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(record) = removed {
        if let Some(buffer) = buffer_of(record.buffer) {
            buffer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .textures
                .retain(|&attached| attached != object);
        }
        if record.metal_texture != 0 {
            counted::release(record.metal_texture);
        }
    }
}

/// Removes a `CVMetalTextureCache` entry on final release.
pub(super) fn remove_cache(object: Id) {
    let removed = caches()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(device) = removed {
        if device != 0 {
            counted::release(device);
        }
    }
}

/// Uploads current pixel-buffer plane bytes into a `CVMetalTexture`, returning `true` if handled.
pub(super) fn upload_texture(object: Id) -> bool {
    let info = textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&object)
        .map(|record| {
            (
                record.metal_texture,
                record.buffer,
                record.plane,
                record.width,
                record.height,
            )
        });
    let Some((metal_texture, buffer_id, plane, width, height)) = info else {
        return false;
    };
    let Some(buffer) = buffer_of(buffer_id) else {
        return true;
    };
    let (bytes, stride, is_surface) = {
        let guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.surface != 0 {
            return true;
        }
        let Some(plane_info) = guard.planes.get(plane).copied() else {
            return true;
        };
        let Some(plane_slice) = guard.plane_bytes(plane) else {
            return true;
        };
        let Some(end) = plane_info.stride.checked_mul(height) else {
            return true;
        };
        if end > plane_slice.len() {
            return true;
        }
        (plane_slice[..end].to_vec(), plane_info.stride, false)
    };
    let _ = is_surface;
    let region = MetalRegion {
        origin: MetalOrigin { x: 0, y: 0, z: 0 },
        size: MetalSize {
            width,
            height,
            depth: 1,
        },
    };
    upload_texture_region(metal_texture, region, 0, 0, &bytes, stride, 0);
    true
}

/// Reads GPU-rendered pixels from every `CVMetalTexture` plane back into `buffer` before CPU access.
pub(super) fn read_back(buffer: &mut PixelBuffer) {
    if buffer.surface != 0 {
        flush_surface(buffer.surface);
        return;
    }
    if buffer.textures.is_empty() {
        return;
    }
    let found: Vec<_> = {
        let guard = textures().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        buffer
            .textures
            .iter()
            .filter_map(|texture_id| guard.get(texture_id))
            .map(|record| (record.metal_texture, record.plane, record.width, record.height))
            .collect()
    };
    for (metal_texture, plane, width, height) in found {
        let Some(plane_info) = buffer.planes.get(plane).copied() else {
            continue;
        };
        let Some(end) = plane_info.stride.checked_mul(height) else {
            continue;
        };
        let Some(target) = buffer.plane_bytes_mut(plane) else {
            continue;
        };
        if end == 0 || end > target.len() {
            continue;
        }
        let region = MetalRegion {
            origin: MetalOrigin { x: 0, y: 0, z: 0 },
            size: MetalSize {
                width,
                height,
                depth: 1,
            },
        };
        read_texture_region(metal_texture, region, 0, 0, &mut target[..end], plane_info.stride, 0);
    }
}

extern "C" fn cache_create(
    _allocator: usize,
    _cache_attributes: Id,
    metal_device: Id,
    _texture_attributes: Id,
    out_cache: *mut Id,
) -> i32 {
    if out_cache.is_null() || metal_device == 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    let cache = new_object("CVMetalTextureCache");
    caches()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(cache, counted::retain(metal_device));
    unsafe { *out_cache = cache };
    RETURN_SUCCESS
}

#[allow(clippy::too_many_arguments)]
extern "C" fn cache_create_texture(
    _allocator: usize,
    cache: Id,
    source_image: Id,
    _texture_attributes: Id,
    pixel_format: usize,
    width: usize,
    height: usize,
    plane_index: usize,
    out_texture: *mut Id,
) -> i32 {
    if out_texture.is_null() || width == 0 || height == 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    unsafe { *out_texture = 0 };
    let device = caches()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&cache)
        .copied()
        .unwrap_or(0);
    if device == 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    let Some(buffer) = buffer_of(source_image) else {
        return RETURN_INVALID_ARGUMENT;
    };
    let format_info = pixel_format_info(pixel_format);
    let (plane_fits, surface) = {
        let guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let fits = guard.planes.get(plane_index).is_some_and(|plane| {
            let Some(row_bytes) = width.checked_mul(format_info.bytes_per_block) else {
                return false;
            };
            let Some(needed_bytes) = plane.stride.checked_mul(height) else {
                return false;
            };
            plane.bytes_per_pixel == format_info.bytes_per_block
                && width <= plane.width
                && height <= plane.height
                && row_bytes <= plane.stride
                && guard
                    .plane_bytes(plane_index)
                    .is_some_and(|bytes| needed_bytes <= bytes.len())
        });
        (fits, guard.surface)
    };
    if !plane_fits {
        return RETURN_INVALID_ARGUMENT;
    }

    let spec = metal::texture_spec_2d(pixel_format, width, height);
    let metal_texture = if surface != 0 {
        create_texture_for_surface(device, spec, surface, plane_index)
    } else {
        create_texture_with_spec(device, spec, false)
    };
    if metal_texture == 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    let wrapper = new_object("CVMetalTexture");
    textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            wrapper,
            MetalTextureRecord {
                metal_texture,
                buffer: source_image,
                plane: plane_index,
                width,
                height,
            },
        );
    buffer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .textures
        .push(wrapper);
    if surface == 0 {
        upload_texture(wrapper);
    }
    unsafe { *out_texture = wrapper };
    RETURN_SUCCESS
}

extern "C" fn cache_flush(_cache: Id, _options: u64) {}

extern "C" fn texture_get_texture(image: Id) -> Id {
    textures()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&image)
        .map(|record| record.metal_texture)
        .unwrap_or(0)
}

extern "C" fn texture_is_flipped(_image: Id) -> u8 {
    0
}

extern "C" fn texture_clean_coords(
    _image: Id,
    lower_left: *mut f32,
    lower_right: *mut f32,
    upper_right: *mut f32,
    upper_left: *mut f32,
) {
    for (pointer, value) in [
        (lower_left, [0.0f32, 1.0]),
        (lower_right, [1.0, 1.0]),
        (upper_right, [1.0, 0.0]),
        (upper_left, [0.0, 0.0]),
    ] {
        if !pointer.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), pointer, 2) };
        }
    }
}

extern "C" fn cache_type_id() -> usize {
    *CACHE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn texture_type_id() -> usize {
    *TEXTURE_TYPE_ID.get().unwrap_or(&0)
}
