//! OpenGL ES texture uploads, BGRA swizzling, PVRTC software decoding, and anisotropic sharpening.
//!
//! Used by `super::{merged_textures, mod}` for `glTexImage2D`, `glTexSubImage2D`,
//! `glTexStorage2D`, `glCompressedTex(Sub)Image2D`, and `glTexParameter*`. Uses `super::{constants, extensions, library,
//! merged_textures}` and `crate::apple::graphics::{eagl, pvrtc, texture_cache}`.
//!
//! Main parts, in order: pixel-layout and sharpening constants, `Unpack` state, sibling unpack and
//! GL entry points, and private pixel conversion, tracing, and anisotropic filtering helpers.

use super::constants::{
    BGRA, BGRA_EIGHT_BITS, BUFFER_SIZE, HALF_FLOAT, HALF_FLOAT_OES, MAP_READ_BIT, MAX_TEXTURE_MAX_ANISOTROPY,
    PIXEL_UNPACK_BUFFER, PIXEL_UNPACK_BUFFER_BINDING, PVRTC_FORMATS, RGBA, RGBA_EIGHT_BITS,
    TEXTURE_BINDING_TWO_DIMENSIONAL, TEXTURE_MAX_ANISOTROPY, TEXTURE_MIN_FILTER, UNPACK_ALIGNMENT, UNPACK_ROW_LENGTH,
    UNPACK_SKIP_PIXELS, UNPACK_SKIP_ROWS, UNSIGNED_BYTE,
};
use super::extensions::{pvrtc_on_chip, system_has_extension};
use super::library::{
    glBindBuffer, glCompressedTexImage2D, glCompressedTexSubImage2D, glGetBufferParameteriv, glGetFloatv,
    glGetIntegerv, glMapBufferRange, glPixelStorei, glTexImage2D, glTexParameterf, glTexParameterfv, glTexParameteri,
    glTexParameteriv, glTexStorage2D, glTexSubImage2D, glUnmapBuffer, Enum,
};
use super::merged_textures::{merge_decision, picture_key, texture_redefined, Merge, KEY_SAMPLE_BYTES};
use crate::apple::graphics::{eagl, pvrtc, texture_cache};
use std::sync::{Arc, Once, OnceLock};

const RGBA_BYTES_PER_PIXEL: usize = 4;
const UNPACK_ALIGNMENT_RGBA: i32 = 4;
const MIN_FILTER_MIPMAP_FIRST: i32 = 0x2700;
const MIN_FILTER_MIPMAP_LAST: i32 = 0x2703;
const MAX_ANISOTROPY_CAP: f32 = 16.0;

/// Active `glPixelStorei` unpack layout and bound pixel-unpack buffer for texture uploads.
pub(super) struct Unpack {
    buffer: i32,
    row_length: i32,
    skip_rows: i32,
    skip_pixels: i32,
    alignment: i32,
}

/// Reads the current context's pixel-unpack state (only alignment exists on OpenGL ES 1).
pub(super) fn unpack_state() -> Unpack {
    let get = |name| {
        let mut value = 0;
        unsafe { glGetIntegerv(name, &mut value) };
        value
    };
    if eagl::current_is_es1() {
        // OpenGL ES 1 has only the row alignment: no pixel buffers, row lengths or skips.
        return Unpack {
            buffer: 0,
            row_length: 0,
            skip_rows: 0,
            skip_pixels: 0,
            alignment: get(UNPACK_ALIGNMENT).max(1),
        };
    }
    Unpack {
        buffer: get(PIXEL_UNPACK_BUFFER_BINDING),
        row_length: get(UNPACK_ROW_LENGTH),
        skip_rows: get(UNPACK_SKIP_ROWS),
        skip_pixels: get(UNPACK_SKIP_PIXELS),
        alignment: get(UNPACK_ALIGNMENT).max(1),
    }
}

/// Copies `length` bytes from `data`, treating it as a byte offset when a pixel buffer is bound.
pub(super) fn read_source(unpack: &Unpack, data: *const u8, length: usize) -> Option<Vec<u8>> {
    if unpack.buffer == 0 {
        if data.is_null() {
            return None;
        }
        return Some(unsafe { std::slice::from_raw_parts(data, length) }.to_vec());
    }
    unsafe {
        let mut size = 0;
        glGetBufferParameteriv(PIXEL_UNPACK_BUFFER, BUFFER_SIZE, &mut size);
        let offset = data as usize;
        if offset.checked_add(length).is_none_or(|end| end > size.max(0) as usize) {
            return None;
        }
        let mapped = glMapBufferRange(PIXEL_UNPACK_BUFFER, offset as isize, length as isize, MAP_READ_BIT);
        if mapped == 0 {
            return None;
        }
        let copy = std::slice::from_raw_parts(mapped as *const u8, length).to_vec();
        glUnmapBuffer(PIXEL_UNPACK_BUFFER);
        Some(copy)
    }
}

pub(super) extern "C" fn tex_image_two_dimensional(
    target: Enum,
    level: i32,
    internal: i32,
    width: i32,
    height: i32,
    border: i32,
    format: Enum,
    kind: Enum,
    data: *const u8,
) {
    let kind = standard_type(kind);
    trace_texture("plain", level, format, width, height, 0, std::ptr::null());
    texture_redefined(target, level);
    unsafe {
        if format == BGRA && kind == UNSIGNED_BYTE {
            let unpack = unpack_state();
            let pixels = if data.is_null() && unpack.buffer == 0 {
                None
            } else {
                bgra_to_rgba(&unpack, width, height, data)
            };
            let pointer = pixels.as_ref().map(|bytes| bytes.as_ptr()).unwrap_or(std::ptr::null());
            upload_plain(&unpack, || {
                glTexImage2D(target, level, RGBA as i32, width, height, border, RGBA, kind, pointer)
            });
        } else {
            glTexImage2D(target, level, internal, width, height, border, format, kind, data);
        }
    }
}

pub(super) extern "C" fn tex_sub_image_two_dimensional(
    target: Enum,
    level: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    format: Enum,
    kind: Enum,
    data: *const u8,
) {
    let kind = standard_type(kind);
    unsafe {
        if format == BGRA && kind == UNSIGNED_BYTE {
            let unpack = unpack_state();
            match bgra_to_rgba(&unpack, width, height, data) {
                Some(pixels) => upload_plain(&unpack, || {
                    glTexSubImage2D(target, level, x, y, width, height, RGBA, kind, pixels.as_ptr())
                }),
                None => crate::log!("graphics: a BGRA texture update ({width}x{height}) could not be read; skipped"),
            }
        } else {
            glTexSubImage2D(target, level, x, y, width, height, format, kind, data);
        }
    }
}

pub(super) extern "C" fn compressed_tex_image_two_dimensional(
    target: Enum,
    level: i32,
    internal: Enum,
    width: i32,
    height: i32,
    border: i32,
    size: i32,
    data: *const u8,
) {
    trace_texture("compressed", level, internal, width, height, size, data);
    if !PVRTC_FORMATS.contains(&internal) {
        texture_redefined(target, level);
    } else {
        match merge_decision(target, level, width, height, size, data) {
            Merge::Plain => {}
            Merge::Skip => return,
            Merge::Astc(bytes, format, needed) => {
                let unpack = unpack_state();
                upload_plain(&unpack, || unsafe {
                    glCompressedTexImage2D(
                        target,
                        level,
                        format,
                        width,
                        height,
                        border,
                        needed as i32,
                        bytes.as_ptr(),
                    )
                });
                static FIRST: Once = Once::new();
                FIRST.call_once(|| crate::log!("graphics: first merged picture sent as ASTC ({width}x{height})"));
                return;
            }
        }
    }
    if unpacked_here(internal) {
        let unpack = unpack_state();
        // Without bytes the game only asks for room, which it fills in later.
        let only_room = data.is_null() && unpack.buffer == 0;
        let pixels = if only_room {
            None
        } else {
            pvrtc_to_rgba(&unpack, internal, width, height, size, data)
        };
        if pixels.is_some() || only_room {
            let pointer = pixels.as_ref().map_or(std::ptr::null(), |rgba| rgba.as_ptr());
            upload_plain(&unpack, || unsafe {
                glTexImage2D(
                    target,
                    level,
                    RGBA as i32,
                    width,
                    height,
                    border,
                    RGBA,
                    UNSIGNED_BYTE,
                    pointer,
                )
            });
        }
        return;
    }
    unsafe { glCompressedTexImage2D(target, level, internal, width, height, border, size, data) };
}

/// `glCompressedTexSubImage2D`: fills a texture made earlier, unpacking PVRTC where the chip can't.
pub(super) extern "C" fn compressed_tex_sub_image_two_dimensional(
    target: Enum,
    level: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    format: Enum,
    size: i32,
    data: *const u8,
) {
    trace_texture("compressed part", level, format, width, height, size, data);
    if !unpacked_here(format) {
        unsafe { glCompressedTexSubImage2D(target, level, x, y, width, height, format, size, data) };
        return;
    }
    let unpack = unpack_state();
    if let Some(rgba) = pvrtc_to_rgba(&unpack, format, width, height, size, data) {
        upload_plain(&unpack, || unsafe {
            glTexSubImage2D(target, level, x, y, width, height, RGBA, UNSIGNED_BYTE, rgba.as_ptr())
        });
    }
}

/// `glTexStorage2D`: makes room in the format this layer's uploads really send.
///
/// PVRTC unpacked here and Apple's BGRA both arrive as RGBA; the chip refuses their own names.
pub(super) extern "C" fn tex_storage_two_dimensional(
    target: Enum,
    levels: i32,
    internal: Enum,
    width: i32,
    height: i32,
) {
    trace_texture("room", levels, internal, width, height, 0, std::ptr::null());
    texture_redefined(target, 0);
    let stored = if internal == BGRA_EIGHT_BITS || unpacked_here(internal) {
        RGBA_EIGHT_BITS
    } else {
        internal
    };
    unsafe { glTexStorage2D(target, levels, stored, width, height) };
}

/// Reports whether `format` is PVRTC that this layer has to unpack itself.
fn unpacked_here(format: Enum) -> bool {
    PVRTC_FORMATS.contains(&format) && !pvrtc_on_chip()
}

/// Reads the game's PVRTC bytes and returns them as RGBA, or `None` (logged once) if unreadable.
fn pvrtc_to_rgba(
    unpack: &Unpack,
    format: Enum,
    width: i32,
    height: i32,
    size: i32,
    data: *const u8,
) -> Option<Arc<Vec<u8>>> {
    // 0x8C00/0x8C02 are 4 bits per pixel, 0x8C01/0x8C03 are 2.
    let two_bits = format & 1 == 1;
    let needed = pvrtc::size(width.max(0) as u32, height.max(0) as u32, two_bits);
    // Small mipmap levels: Apple's tools write fewer bytes than the
    // 8x8-block minimum the decoder reads; the rest is taken as zero.
    let given = (size.max(0) as usize).min(needed);
    let pixels = read_source(unpack, data, given).and_then(|mut bytes| {
        bytes.resize(needed, 0);
        texture_cache::unpacked(&bytes, width as u32, height as u32, format, || {
            pvrtc::decode(&bytes, width as u32, height as u32, two_bits)
        })
    });
    if pixels.is_none() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            crate::log!(
                "graphics: a PVRTC texture ({width}x{height}, {size} bytes) could not be decoded; it stays empty"
            )
        });
    }
    pixels
}

pub(super) extern "C" fn tex_parameter_int(target: Enum, name: Enum, value: i32) {
    if !sharpen(target, name, value as f32) {
        unsafe { glTexParameteri(target, name, value) };
    }
}

pub(super) extern "C" fn tex_parameter_float(target: Enum, name: Enum, value: f32) {
    if !sharpen(target, name, value) {
        unsafe { glTexParameterf(target, name, value) };
    }
}

pub(super) extern "C" fn tex_parameter_int_vector(target: Enum, name: Enum, values: *const i32) {
    if values.is_null() || !sharpen(target, name, unsafe { *values } as f32) {
        unsafe { glTexParameteriv(target, name, values) };
    }
}

pub(super) extern "C" fn tex_parameter_float_vector(target: Enum, name: Enum, values: *const f32) {
    if values.is_null() || !sharpen(target, name, unsafe { *values }) {
        unsafe { glTexParameterfv(target, name, values) };
    }
}

/// Uploads a compressed level the same way for the layer's own loaders.
pub(crate) fn upload_compressed(
    target: Enum,
    level: i32,
    format: Enum,
    width: i32,
    height: i32,
    count: i32,
    data: *const u8,
) {
    compressed_tex_image_two_dimensional(target, level, format, width, height, 0, count, data);
}

/// Runs `upload` from tightly packed host memory, restoring the game's unpack state afterward.
fn upload_plain(unpack: &Unpack, upload: impl FnOnce()) {
    if eagl::current_is_es1() {
        unsafe {
            glPixelStorei(UNPACK_ALIGNMENT, UNPACK_ALIGNMENT_RGBA);
            upload();
            glPixelStorei(UNPACK_ALIGNMENT, unpack.alignment);
        }
        return;
    }
    unsafe {
        glBindBuffer(PIXEL_UNPACK_BUFFER, 0);
        glPixelStorei(UNPACK_ROW_LENGTH, 0);
        glPixelStorei(UNPACK_SKIP_ROWS, 0);
        glPixelStorei(UNPACK_SKIP_PIXELS, 0);
        glPixelStorei(UNPACK_ALIGNMENT, UNPACK_ALIGNMENT_RGBA);
        upload();
        glPixelStorei(UNPACK_ROW_LENGTH, unpack.row_length);
        glPixelStorei(UNPACK_SKIP_ROWS, unpack.skip_rows);
        glPixelStorei(UNPACK_SKIP_PIXELS, unpack.skip_pixels);
        glPixelStorei(UNPACK_ALIGNMENT, unpack.alignment);
        glBindBuffer(PIXEL_UNPACK_BUFFER, unpack.buffer as u32);
    }
}

/// Reorders Apple BGRA texture pixels into tightly packed RGBA using the game's unpack layout.
fn bgra_to_rgba(unpack: &Unpack, width: i32, height: i32, data: *const u8) -> Option<Vec<u8>> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let row_pixels = if unpack.row_length > 0 {
        unpack.row_length as usize
    } else {
        width
    };
    let alignment = unpack.alignment as usize;
    let stride = (row_pixels * RGBA_BYTES_PER_PIXEL).div_ceil(alignment) * alignment;
    let start = unpack.skip_rows.max(0) as usize * stride + unpack.skip_pixels.max(0) as usize * RGBA_BYTES_PER_PIXEL;
    let source = read_source(
        unpack,
        data,
        start + (height - 1) * stride + width * RGBA_BYTES_PER_PIXEL,
    )?;
    let mut pixels = Vec::with_capacity(width * height * RGBA_BYTES_PER_PIXEL);
    for row in 0..height {
        let line = &source[start + row * stride..start + row * stride + width * RGBA_BYTES_PER_PIXEL];
        for pixel in line.chunks_exact(RGBA_BYTES_PER_PIXEL) {
            pixels.extend_from_slice(&[pixel[2], pixel[1], pixel[0], pixel[3]]);
        }
    }
    Some(pixels)
}

fn standard_type(kind: Enum) -> Enum {
    if kind == HALF_FLOAT_OES {
        HALF_FLOAT
    } else {
        kind
    }
}

/// Logs every uploaded texture level with an FNV-1a key when `IOS_TRACE_TEXTURES=1` is set.
fn trace_texture(kind: &str, level: i32, internal: Enum, width: i32, height: i32, size: i32, data: *const u8) {
    static ON: OnceLock<bool> = OnceLock::new();
    if !*ON.get_or_init(|| std::env::var("IOS_TRACE_TEXTURES").is_ok_and(|value| value == "1")) {
        return;
    }
    let mut bound = 0;
    unsafe { glGetIntegerv(TEXTURE_BINDING_TWO_DIMENSIONAL, &mut bound) };
    let bytes = read_source(&unpack_state(), data, (size.max(0) as usize).min(KEY_SAMPLE_BYTES)).unwrap_or_default();
    let hash = picture_key(&bytes);
    crate::log!(
        "texture: {kind} #{bound} level {level} {width}x{height} format {internal:#x} {size} bytes key {hash:016x}"
    );
}

/// Returns the anisotropic sharpening level applied to mipmapped textures, or `None` if unavailable.
///
/// Games built for older iPhones often pick 2x or none; this overrides every mipmapped texture to
/// the GPU's maximum (up to 16x) unless `IOS_SHARPENING=0` leaves the game's own setting.
fn sharpening() -> Option<f32> {
    static MOST: OnceLock<Option<f32>> = OnceLock::new();
    *MOST.get_or_init(|| {
        if std::env::var("IOS_SHARPENING").is_ok_and(|value| value == "0") {
            crate::log!("graphics: sharpening at an angle left to the game (IOS_SHARPENING=0)");
            return None;
        }
        if !system_has_extension("GL_EXT_texture_filter_anisotropic") {
            crate::log!("graphics: the chip has no sharpening at an angle (anisotropic filtering)");
            return None;
        }
        let mut most = 0f32;
        unsafe { glGetFloatv(MAX_TEXTURE_MAX_ANISOTROPY, &mut most) };
        let level = most.min(MAX_ANISOTROPY_CAP);
        crate::log!("graphics: textures get {level}x sharpening at an angle (the chip's most is {most}x)");
        (level > 1.0).then_some(level)
    })
}

/// Reports whether `filter` is one of the four mipmapping minification filters.
fn uses_mipmaps(filter: i32) -> bool {
    (MIN_FILTER_MIPMAP_FIRST..=MIN_FILTER_MIPMAP_LAST).contains(&filter)
}

/// Applies the anisotropic override when setting a mipmap min filter or anisotropy value.
fn sharpen(target: Enum, name: Enum, value: f32) -> bool {
    let wanted = match name {
        TEXTURE_MIN_FILTER => uses_mipmaps(value as i32),
        TEXTURE_MAX_ANISOTROPY => true,
        _ => return false,
    };
    match sharpening() {
        Some(level) if wanted => {
            if name == TEXTURE_MIN_FILTER {
                unsafe { glTexParameteri(target, name, value as i32) };
            }
            unsafe { glTexParameterf(target, TEXTURE_MAX_ANISOTROPY, level) };
            true
        }
        _ => false,
    }
}
