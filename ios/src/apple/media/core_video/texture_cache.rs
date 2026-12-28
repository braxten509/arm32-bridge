//! OpenGL ES texture cache (`CVOpenGLESTextureCache`) and pixel-buffer synchronization.
//!
//! Used by `super::{lifetime, mod, pixel_buffer, core_video_tests}`. Uploads CPU pixel-buffer
//! writes to GL textures, reads GPU-rendered textures back on lock, and defers `glDeleteTextures`
//! until the owning EGL context is current.
//!
//! Uses `super::{lifetime, pixel_buffer}`, `crate::apple::shared::sound_format`,
//! `crate::apple_objects::runtime`, `crate::apple::graphics::opengl`, and `crate::loader::symbols`.
//!
//! Main parts, in order: GL constants and texture-cache statics, `Texture` state, public pixel
//! packing helpers, `register`, module-internal sync and cleanup helpers, and C entry points.

use super::lifetime::new_object;
use super::pixel_buffer::{
    buffer_of, PixelBuffer, Plane, RETURN_INVALID_ARGUMENT, RETURN_NOT_OPENGL_COMPATIBLE, RETURN_SUCCESS,
};
use crate::apple::graphics::opengl::{self, Enum};
use crate::apple::shared::sound_format;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;
use std::collections::HashMap;
use std::sync::Mutex;

pub(super) const BGRA: Enum = 0x80E1;

const TEXTURE_TWO_DIMENSIONAL: Enum = 0x0DE1;
const TEXTURE_BINDING_TWO_DIMENSIONAL: Enum = 0x8069;
const FRAMEBUFFER: Enum = 0x8D40;
const FRAMEBUFFER_BINDING: Enum = 0x8CA6;
const FRAMEBUFFER_COMPLETE: Enum = 0x8CD5;
const COLOR_ATTACHMENT0: Enum = 0x8CE0;
const PIXEL_PACK_BUFFER: Enum = 0x88EB;
const PIXEL_PACK_BUFFER_BINDING: Enum = 0x88ED;
const PIXEL_UNPACK_BUFFER: Enum = 0x88EC;
const PIXEL_UNPACK_BUFFER_BINDING: Enum = 0x88EF;
const PACK_ALIGNMENT: Enum = 0x0D05;
const UNPACK_ALIGNMENT: Enum = 0x0CF5;
const UNPACK_ROW_LENGTH: Enum = 0x0CF2;
const UNPACK_SKIP_ROWS: Enum = 0x0CF3;
const UNPACK_SKIP_PIXELS: Enum = 0x0CF4;
const PACK_ROW_LENGTH: Enum = 0x0D02;
const TEXTURE_MIN_FILTER: Enum = 0x2801;
const TEXTURE_MAG_FILTER: Enum = 0x2800;
const TEXTURE_WRAP_HORIZONTAL: Enum = 0x2802;
const TEXTURE_WRAP_VERTICAL: Enum = 0x2803;
const LINEAR: i32 = 0x2601;
const CLAMP_TO_EDGE: i32 = 0x812F;
const UNSIGNED_BYTE: Enum = 0x1401;
const UNSIGNED_SHORT_565: Enum = 0x8363;
const RGBA: Enum = 0x1908;
const RGB: Enum = 0x1907;
const RED: Enum = 0x1903;
const RG: Enum = 0x8227;
const LUMINANCE: Enum = 0x1909;
const LUMINANCE_ALPHA: Enum = 0x190A;
const ALPHA: Enum = 0x1906;

/// Texture caches and the EAGL context each was made for.
static CACHES: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);
static TEXTURES: Mutex<Option<HashMap<Id, Texture>>> = Mutex::new(None);
/// Released GL texture names paired with the EGL context that owns each name.
static WAITING_NAMES: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());

struct Texture {
    name: u32,
    target: Enum,
    /// EGL context current when the texture name was generated.
    context: usize,
    /// Backing pixel buffer ID, or `0` after the pixel buffer has been freed.
    buffer: Id,
    plane: usize,
    internal: Enum,
    format: Enum,
    kind: Enum,
    width: i32,
    height: i32,
}

opengl::system! {
    glGenTextures(count: i32, out: *mut u32);
    glDeleteTextures(count: i32, names: *const u32);
}

/// Tightly packs `width` x `height` pixels from `plane`, swizzling BGRA to RGBA for GL ES upload.
pub fn packed_pixels(source: &[u8], plane: &Plane, width: usize, height: usize, format: Enum) -> Vec<u8> {
    let size = plane.bytes_per_pixel;
    let Some(row_bytes) = width.checked_mul(size) else {
        return Vec::new();
    };
    let Some(total_bytes) = row_bytes.checked_mul(height) else {
        return Vec::new();
    };
    if row_bytes > plane.stride {
        return Vec::new();
    }
    let mut output = Vec::with_capacity(total_bytes);
    for row in 0..height {
        let Some(start) = row
            .checked_mul(plane.stride)
            .and_then(|bytes| plane.offset.checked_add(bytes))
        else {
            return Vec::new();
        };
        let Some(end) = start.checked_add(row_bytes) else {
            return Vec::new();
        };
        let Some(line) = source.get(start..end) else {
            return Vec::new();
        };
        if format == BGRA && size == 4 {
            for pixel in line.chunks_exact(4) {
                output.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        } else {
            output.extend_from_slice(line);
        }
    }
    output
}

/// Writes tightly packed RGBA rows read from GL back into `plane` (swizzling to BGRA if needed).
pub fn store_pixels(rgba: &[u8], plane: &Plane, width: usize, height: usize, format: Enum, target: &mut [u8]) {
    let Some(row_bytes) = width.checked_mul(4) else {
        return;
    };
    if row_bytes > plane.stride {
        return;
    }
    for row in 0..height {
        let Some(start) = row
            .checked_mul(plane.stride)
            .and_then(|bytes| plane.offset.checked_add(bytes))
        else {
            return;
        };
        let Some(end) = start.checked_add(row_bytes) else {
            return;
        };
        let Some(from_start) = row.checked_mul(row_bytes) else {
            return;
        };
        let Some(from_end) = from_start.checked_add(row_bytes) else {
            return;
        };
        let (Some(line), Some(from)) = (target.get_mut(start..end), rgba.get(from_start..from_end)) else {
            return;
        };
        if format == BGRA {
            for (destination, pixel) in line.chunks_exact_mut(4).zip(from.chunks_exact(4)) {
                destination.copy_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
            }
        } else {
            line.copy_from_slice(from);
        }
    }
}

/// Registers `CVOpenGLESTextureCache*` and `CVOpenGLESTexture*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("CVOpenGLESTextureCacheCreate", cache_create as usize);
    registry.function(
        "CVOpenGLESTextureCacheCreateTextureFromImage",
        cache_create_texture as usize,
    );
    registry.function("CVOpenGLESTextureCacheFlush", cache_flush as usize);
    registry.function("CVOpenGLESTextureGetName", texture_name as usize);
    registry.function("CVOpenGLESTextureGetTarget", texture_target as usize);
    registry.function("CVOpenGLESTextureIsFlipped", texture_is_flipped as usize);
    registry.function("CVOpenGLESTextureGetCleanTexCoords", texture_clean_coords as usize);
}

/// Extracts deferred GL texture names owned by `current` EGL context (none without a context).
pub(super) fn take_owned(names: &mut Vec<(u32, usize)>, current: usize) -> Vec<u32> {
    let mut owned = Vec::new();
    if current != 0 {
        names.retain(|&(name, context)| {
            context != current || {
                owned.push(name);
                false
            }
        });
    }
    owned
}

/// Detaches freed pixel buffer references from any still-live textures.
pub(super) fn detach_textures(texture_ids: &[Id]) {
    let mut guard = TEXTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(textures) = guard.as_mut() else { return };
    for &texture_id in texture_ids {
        // The texture keeps its own copy until it is released itself.
        if let Some(texture) = textures.get_mut(&texture_id) {
            texture.buffer = 0;
        }
    }
}

/// Removes a released texture object and queues its GL name for deletion in its owning context.
pub(super) fn remove_texture(object: Id) {
    let texture = TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|textures| textures.remove(&object));
    if let Some(texture) = texture {
        if let Some(buffer) = buffer_of(texture.buffer) {
            buffer
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .textures
                .retain(|&attached| attached != object);
        }
        // Deleted at the next cache flush (or texture made) running in the context that made it.
        WAITING_NAMES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push((texture.name, texture.context));
    }
}

pub(super) fn remove_cache(object: Id) {
    CACHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .map(|caches| caches.remove(&object));
}

/// Uploads the backing pixel buffer's current bytes to GL texture `object`; `false` if no GL context.
pub(super) fn upload_texture(object: Id) -> bool {
    let Some((name, target, buffer, plane, internal, format, kind, width, height)) = TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|textures| textures.get(&object))
        .map(|texture| {
            (
                texture.name,
                texture.target,
                texture.buffer,
                texture.plane,
                texture.internal,
                texture.format,
                texture.kind,
                texture.width,
                texture.height,
            )
        })
    else {
        return true;
    };
    let Some(buffer) = buffer_of(buffer) else { return true };
    if !has_context() {
        crate::log!("CoreVideo: no GL context on this thread; texture {name} keeps its old pixels");
        return false;
    }
    let guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(plane_info) = guard.planes.get(plane).copied() else {
        return true;
    };
    let Some(plane_slice) = guard.plane_bytes(plane) else {
        return true;
    };
    let local_plane = Plane {
        offset: 0,
        ..plane_info
    };
    let pixels = packed_pixels(plane_slice, &local_plane, width as usize, height as usize, format);
    if pixels.len() != width as usize * height as usize * plane_info.bytes_per_pixel {
        return true;
    }
    drop(guard);
    let (upload_internal, upload_format) = if format == BGRA {
        (RGBA, RGBA)
    } else {
        (internal, format)
    };
    unsafe {
        let mut bound = 0;
        opengl::glGetIntegerv(TEXTURE_BINDING_TWO_DIMENSIONAL, &mut bound);
        opengl::glBindTexture(target, name);
        with_plain_unpack(|| {
            opengl::glTexImage2D(
                target,
                0,
                upload_internal as i32,
                width,
                height,
                0,
                upload_format,
                kind,
                pixels.as_ptr(),
            )
        });
        opengl::glBindTexture(target, bound as u32);
    }
    true
}

/// Copies GPU-drawn pixels from a 4-byte texture back into `buffer` before CPU access.
pub(super) fn read_back(buffer: &mut PixelBuffer) {
    if buffer.textures.is_empty() || buffer.textures_behind || !has_context() {
        return;
    }
    let found = {
        let textures = TEXTURES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        textures
            .as_ref()
            .and_then(|map| map.get(&buffer.textures[0]))
            .map(|texture| {
                (
                    texture.name,
                    texture.target,
                    texture.plane,
                    texture.format,
                    texture.kind,
                    texture.width,
                    texture.height,
                )
            })
    };
    let Some((name, target, plane, format, kind, width, height)) = found else {
        return;
    };
    if !matches!(format, RGBA | BGRA) || kind != UNSIGNED_BYTE || target != TEXTURE_TWO_DIMENSIONAL {
        return;
    }
    let Some(plane_info) = buffer.planes.get(plane).copied() else {
        return;
    };
    if plane_info.bytes_per_pixel != 4 {
        return;
    }
    let mut rgba = vec![0u8; width as usize * height as usize * 4];
    unsafe {
        let mut saved = [0i32; 4];
        for (slot, parameter) in saved.iter_mut().zip([
            FRAMEBUFFER_BINDING,
            PIXEL_PACK_BUFFER_BINDING,
            PACK_ALIGNMENT,
            PACK_ROW_LENGTH,
        ]) {
            opengl::glGetIntegerv(parameter, slot);
        }
        let mut framebuffer = 0;
        opengl::glGenFramebuffers(1, &mut framebuffer);
        opengl::glBindFramebuffer(FRAMEBUFFER, framebuffer);
        opengl::glFramebufferTexture2D(FRAMEBUFFER, COLOR_ATTACHMENT0, target, name, 0);
        let complete = opengl::glCheckFramebufferStatus(FRAMEBUFFER) == FRAMEBUFFER_COMPLETE;
        if complete {
            opengl::glBindBuffer(PIXEL_PACK_BUFFER, 0);
            opengl::glPixelStorei(PACK_ALIGNMENT, 1);
            opengl::glPixelStorei(PACK_ROW_LENGTH, 0);
            opengl::glReadPixels(0, 0, width, height, RGBA, UNSIGNED_BYTE, rgba.as_mut_ptr());
        }
        opengl::glBindFramebuffer(FRAMEBUFFER, saved[0] as u32);
        opengl::glDeleteFramebuffers(1, &framebuffer);
        opengl::glBindBuffer(PIXEL_PACK_BUFFER, saved[1] as u32);
        opengl::glPixelStorei(PACK_ALIGNMENT, saved[2]);
        opengl::glPixelStorei(PACK_ROW_LENGTH, saved[3]);
        if !complete {
            return;
        }
    }
    let local_plane = Plane {
        offset: 0,
        ..plane_info
    };
    if let Some(target) = buffer.plane_bytes_mut(plane) {
        store_pixels(&rgba, &local_plane, width as usize, height as usize, format, target);
    }
}

fn gl_pixel_size(format: Enum, kind: Enum) -> Option<usize> {
    match (format, kind) {
        (RGBA | BGRA, UNSIGNED_BYTE) => Some(4),
        (RGB, UNSIGNED_BYTE) => Some(3),
        (RGB, UNSIGNED_SHORT_565) => Some(2),
        (RG | LUMINANCE_ALPHA, UNSIGNED_BYTE) => Some(2),
        (RED | LUMINANCE | ALPHA, UNSIGNED_BYTE) => Some(1),
        _ => None,
    }
}

/// Runs `callback` with GL unpack state reset for tight bytes, then restores the game's state.
unsafe fn with_plain_unpack(callback: impl FnOnce()) {
    let mut saved = [0i32; 5];
    for (slot, parameter) in saved.iter_mut().zip([
        UNPACK_ALIGNMENT,
        UNPACK_ROW_LENGTH,
        UNPACK_SKIP_ROWS,
        UNPACK_SKIP_PIXELS,
        PIXEL_UNPACK_BUFFER_BINDING,
    ]) {
        opengl::glGetIntegerv(parameter, slot);
    }
    opengl::glBindBuffer(PIXEL_UNPACK_BUFFER, 0);
    opengl::glPixelStorei(UNPACK_ALIGNMENT, 1);
    opengl::glPixelStorei(UNPACK_ROW_LENGTH, 0);
    opengl::glPixelStorei(UNPACK_SKIP_ROWS, 0);
    opengl::glPixelStorei(UNPACK_SKIP_PIXELS, 0);
    callback();
    opengl::glPixelStorei(UNPACK_ALIGNMENT, saved[0]);
    opengl::glPixelStorei(UNPACK_ROW_LENGTH, saved[1]);
    opengl::glPixelStorei(UNPACK_SKIP_ROWS, saved[2]);
    opengl::glPixelStorei(UNPACK_SKIP_PIXELS, saved[3]);
    opengl::glBindBuffer(PIXEL_UNPACK_BUFFER, saved[4] as u32);
}

fn has_context() -> bool {
    unsafe { opengl::eglGetCurrentContext() != 0 }
}

/// Deletes deferred GL texture names owned by this thread's current EGL context.
fn delete_waiting_names() {
    let current = unsafe { opengl::eglGetCurrentContext() } as usize;
    let names = take_owned(
        &mut WAITING_NAMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()),
        current,
    );
    if !names.is_empty() {
        unsafe { glDeleteTextures(names.len() as i32, names.as_ptr()) };
    }
}

/// Implements `CVOpenGLESTextureCacheCreate(allocator, attributes, context, textureAttributes, *out)`.
extern "C" fn cache_create(
    _allocator: usize,
    _attributes: Id,
    context: Id,
    _texture_attributes: Id,
    out: *mut Id,
) -> i32 {
    if out.is_null() || context == 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    let cache = new_object("CVOpenGLESTextureCache");
    CACHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(cache, context);
    unsafe { *out = cache };
    RETURN_SUCCESS
}

/// Implements `CVOpenGLESTextureCacheCreateTextureFromImage`, unpacking `format` and `type` from one slot.
extern "C" fn cache_create_texture(
    _allocator: usize,
    cache: Id,
    image: Id,
    _attributes: Id,
    target: Enum,
    internal: i32,
    width: i32,
    height: i32,
    format_and_type: u64,
    plane: usize,
    out: *mut Id,
) -> i32 {
    let (format, kind) = (format_and_type as u32, (format_and_type >> 32) as u32);
    if out.is_null() || width <= 0 || height <= 0 {
        return RETURN_INVALID_ARGUMENT;
    }
    unsafe { *out = 0 };
    let known_cache = CACHES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|caches| caches.contains_key(&cache));
    let Some(buffer) = buffer_of(image) else {
        return RETURN_INVALID_ARGUMENT;
    };
    if !known_cache {
        return RETURN_INVALID_ARGUMENT;
    }
    {
        let guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let fits = guard.planes.get(plane).is_some_and(|plane_info| {
            let Some(pixel_size) = gl_pixel_size(format, kind) else {
                return false;
            };
            let Some(row_bytes) = (width as usize).checked_mul(pixel_size) else {
                return false;
            };
            let Some(needed_bytes) = plane_info.stride.checked_mul(height as usize) else {
                return false;
            };
            pixel_size == plane_info.bytes_per_pixel
                && width as usize <= plane_info.width
                && height as usize <= plane_info.height
                && row_bytes <= plane_info.stride
                && guard
                    .plane_bytes(plane)
                    .is_some_and(|bytes| needed_bytes <= bytes.len())
        });
        if !fits {
            crate::log!(
                "CoreVideo: a {width}x{height} texture (format {format:#x}/{kind:#x}) can't be made from plane {plane} of a {} {}x{} buffer",
                sound_format::four_cc(guard.format),
                guard.width,
                guard.height
            );
            return RETURN_NOT_OPENGL_COMPATIBLE;
        }
    }
    if !has_context() {
        crate::log!("CoreVideo: a texture was asked for with no GL context on this thread");
        return RETURN_INVALID_ARGUMENT;
    }
    delete_waiting_names();
    let context = unsafe { opengl::eglGetCurrentContext() } as usize;
    let mut name = 0;
    unsafe {
        glGenTextures(1, &mut name);
        let mut bound = 0;
        opengl::glGetIntegerv(TEXTURE_BINDING_TWO_DIMENSIONAL, &mut bound);
        opengl::glBindTexture(target, name);
        opengl::glTexParameteri(target, TEXTURE_MIN_FILTER, LINEAR);
        opengl::glTexParameteri(target, TEXTURE_MAG_FILTER, LINEAR);
        opengl::glTexParameteri(target, TEXTURE_WRAP_HORIZONTAL, CLAMP_TO_EDGE);
        opengl::glTexParameteri(target, TEXTURE_WRAP_VERTICAL, CLAMP_TO_EDGE);
        opengl::glBindTexture(target, bound as u32);
    }
    let texture = new_object("CVOpenGLESTexture");
    TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            texture,
            Texture {
                name,
                target,
                context,
                buffer: image,
                plane,
                internal: internal as Enum,
                format,
                kind,
                width,
                height,
            },
        );
    buffer
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .textures
        .push(texture);
    if upload_texture(texture) {
        let mut guard = buffer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.textures.len() == 1 {
            guard.textures_behind = false;
        }
    }
    unsafe { *out = texture };
    RETURN_SUCCESS
}

/// Flushes deferred texture deletions belonging to the current GL context.
extern "C" fn cache_flush(_cache: Id, _options: u64) {
    delete_waiting_names();
}

extern "C" fn texture_name(texture: Id) -> u32 {
    TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|textures| textures.get(&texture))
        .map(|entry| entry.name)
        .unwrap_or(0)
}

extern "C" fn texture_target(texture: Id) -> Enum {
    TEXTURES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|textures| textures.get(&texture))
        .map(|entry| entry.target)
        .unwrap_or(0)
}

/// Returns 0 because row 0 of the buffer maps directly to texture coordinate `t = 0`.
extern "C" fn texture_is_flipped(_texture: Id) -> u8 {
    0
}

/// Writes full-texture `[0, 1]` clean texture coordinates for `CVOpenGLESTextureGetCleanTexCoords`.
extern "C" fn texture_clean_coords(
    _texture: Id,
    lower_left: *mut f32,
    lower_right: *mut f32,
    upper_right: *mut f32,
    upper_left: *mut f32,
) {
    for (pointer, value) in [
        (lower_left, [0.0, 0.0]),
        (lower_right, [1.0, 0.0]),
        (upper_right, [1.0, 1.0]),
        (upper_left, [0.0, 1.0]),
    ] {
        if !pointer.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), pointer, 2) };
        }
    }
}
