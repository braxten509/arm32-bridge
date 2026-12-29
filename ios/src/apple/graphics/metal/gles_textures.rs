//! OpenGL ES 3 texture allocation and region upload (with BGRA/PVRTC/ETC2/ASTC).
//!
//! Used by `super::{gles_backend, gles_blit, gles_readback, gles_state}` while Metal's private EGL context is
//! current. Keeps Metal's top-left row order directly in GL texture row 0 and handles BGRA
//! channel swizzling and software PVRTC decoding transparently.
//!
//! Uses `super::{backend, constants, gles_backend, gles_symbols, MetalRegion}` and
//! `crate::apple::graphics::{opengl, pvrtc}`.
//!
//! Main parts, in order: `allocate_gl_texture`, `describe_texture`, `set_first_look`, `is_filterable`,
//! `upload_texture_with_current_context`, and `attach_texture_raw`.

use std::sync::OnceLock;

use super::backend::{channels_within, Channels, TextureSpec, OWN_CHANNELS};
use super::constants::{
    pixel_format_info, PixelFormatInfo, PIXEL_FORMAT_ALPHA8_UNORM, PIXEL_FORMAT_BGR10_ALPHA2_UNORM,
    PIXEL_FORMAT_BGR5551_UNORM, PIXEL_FORMAT_RED8_UNORM_SRGB, PIXEL_FORMAT_RG8_UNORM_SRGB,
    TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE, TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY,
    TEXTURE_USAGE_RENDER_TARGET,
};
use super::gles_backend::GlesTexture;
use super::gles_images::image_substitute;
use super::gles_repack::repack_for_substitute;
use super::gles_symbols::{
    glCompressedTexSubImage2D, glCompressedTexSubImage3D, glDeleteTextures, glFramebufferTextureLayer, glTexStorage2D,
    glTexStorage3D, glTexSubImage3D, texture_target_for, GL_CHANNEL_SOURCES, GL_CLAMP_TO_EDGE, GL_LINEAR, GL_NEAREST,
    GL_TEXTURE_BASE_LEVEL, GL_TEXTURE_CUBE_MAP, GL_TEXTURE_CUBE_MAP_ARRAY, GL_TEXTURE_CUBE_MAP_POSITIVE_X,
    GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MAX_LEVEL, GL_TEXTURE_MIN_FILTER, GL_TEXTURE_MULTISAMPLE,
    GL_TEXTURE_MULTISAMPLE_ARRAY, GL_TEXTURE_SWIZZLE_RED, GL_TEXTURE_THREE_DIMENSIONAL,
    GL_TEXTURE_TWO_DIMENSIONAL_ARRAY, GL_TEXTURE_WRAP_DEPTH, GL_TEXTURE_WRAP_HORIZONTAL, GL_TEXTURE_WRAP_VERTICAL,
};
use super::gles_values::half_from_float;
use super::gles_views;
use super::MetalRegion;
use crate::apple::graphics::opengl::{self, Enum};
use crate::apple::graphics::pvrtc;

const GL_SRGB8_ALPHA8: Enum = 0x8C43;
const GL_RGB: Enum = 0x1907;
const GL_SHARED_EXPONENT_COLOR: Enum = 0x8C3D;
const GL_RGBA16_FLOAT: Enum = 0x881A;
const GL_RED_INTEGER: Enum = 0x8D94;
const GL_RG_INTEGER: Enum = 0x8228;
const GL_RGBA_INTEGER: Enum = 0x8D99;
const GL_MAX_COLOR_TEXTURE_SAMPLES: Enum = 0x910E;
const GL_MAX_DEPTH_TEXTURE_SAMPLES: Enum = 0x910F;
const GL_MAX_INTEGER_SAMPLES: Enum = 0x9110;
const GL_HALF_FLOAT: Enum = 0x140B;
const GL_SHORT: Enum = 0x1402;
const GL_FULL_FLOAT_RED: Enum = 0x822E;
const GL_FULL_FLOAT_RG: Enum = 0x8230;
const GL_FULL_FLOAT_RGBA: Enum = 0x8814;
/// The 16-bit fraction formats some chips lack, and the half-float format that stands in for each.
const STAND_INS: [(Enum, Enum); 6] = [
    (0x822A, 0x822D),
    (0x8F98, 0x822D),
    (0x822C, 0x822F),
    (0x8F99, 0x822F),
    (0x805B, 0x881A),
    (0x8F9B, 0x881A),
];

/// Allocates a GLES 3 texture object matching `spec`, returning `(gl_name, target)`.
///
/// The storage is immutable, which compute shaders need before they can write to an image.
pub(super) fn allocate_gl_texture(spec: &TextureSpec, version: (i32, i32)) -> (u32, Enum) {
    let target = texture_target_for(spec.texture_type);
    let format = pixel_format_info(spec.pixel_format);
    let stored = stored_format_for(spec, &format);
    let levels = spec.mipmap_level_count.max(1) as i32;
    let width = spec.width.max(1) as i32;
    let height = spec.height.max(1) as i32;
    let wants_samples = matches!(
        spec.texture_type,
        TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE | TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY
    ) && spec.sample_count > 1;
    if wants_samples && version >= (3, 1) {
        let whole = holds_whole_numbers(&format);
        if spec.texture_type == TEXTURE_TYPE_TWO_DIMENSIONAL_MULTISAMPLE_ARRAY {
            if let Some(gl_name) = allocate_multisampled_array(spec, stored, whole, width, height) {
                return (gl_name, GL_TEXTURE_MULTISAMPLE_ARRAY);
            }
        } else if let Some(gl_name) = allocate_multisampled(spec, stored, whole, width, height) {
            return (gl_name, GL_TEXTURE_MULTISAMPLE);
        }
    }
    let target = if target == GL_TEXTURE_MULTISAMPLE_ARRAY {
        GL_TEXTURE_TWO_DIMENSIONAL_ARRAY
    } else {
        target
    };
    let mut gl_name = 0;
    unsafe {
        opengl::glGenTextures(1, &mut gl_name);
        opengl::glBindTexture(target, gl_name);
        match target {
            GL_TEXTURE_TWO_DIMENSIONAL_ARRAY | GL_TEXTURE_CUBE_MAP_ARRAY => {
                let layers = gles_views::layers(spec, target) as i32;
                glTexStorage3D(target, levels, stored, width, height, layers);
            }
            GL_TEXTURE_THREE_DIMENSIONAL => {
                let depth = spec.depth.max(1) as i32;
                glTexStorage3D(target, levels, stored, width, height, depth);
            }
            _ => glTexStorage2D(target, levels, stored, width, height),
        }
        opengl::glBindTexture(target, 0);
    }
    set_first_look(gl_name, target, spec);
    (gl_name, target)
}

/// A transparency kept in the red channel: zero, zero, zero, red.
const ALPHA_IN_RED: Channels = [0, 0, 0, OWN_CHANNELS[0]];
/// A single red channel widened into an RGBA image substitute: (r, 0, 0, 1).
const RED_IN_RGBA: Channels = [OWN_CHANNELS[0], 0, 0, 1];
/// Two red-green channels widened into an RGBA image substitute: (r, g, 0, 1).
const RG_IN_RGBA: Channels = [OWN_CHANNELS[0], OWN_CHANNELS[1], 0, 1];
const GL_RED: Enum = 0x1903;
const GL_RG: Enum = 0x8227;

/// Three channels widened into an RGBA substitute: (r, g, b, 1).
const RGB_IN_RGBA: Channels = [OWN_CHANNELS[0], OWN_CHANNELS[1], OWN_CHANNELS[2], 1];

/// What the backend remembers of a new texture.
pub(super) fn describe_texture(gl_name: u32, target: Enum, spec: &TextureSpec) -> GlesTexture {
    let format = pixel_format_info(spec.pixel_format);
    let stored_internal = stored_format_for(spec, &format);
    GlesTexture {
        gl_name,
        target,
        original_internal: format.gl_internal,
        bgra: format.is_bgra,
        stored_internal,
        srgb: stored_internal == GL_SRGB8_ALPHA8,
        smoothable: is_filterable_stored(stored_internal, &format),
        levels: spec.mipmap_level_count.max(1) as i32,
        spec: spec.clone(),
    }
}

/// The OpenGL format a texture's pixels are stored in, including writable-image substitutes.
pub(super) fn stored_format_for(spec: &TextureSpec, format: &PixelFormatInfo) -> Enum {
    // OpenGL ES has no sRGB of one or two channels without an extension, so those take four.
    if matches!(
        spec.pixel_format,
        PIXEL_FORMAT_RED8_UNORM_SRGB | PIXEL_FORMAT_RG8_UNORM_SRGB
    ) {
        return GL_SRGB8_ALPHA8;
    }
    // It draws into no shared-exponent format; levels below the first may be drawn too.
    let drawn = spec.usage & TEXTURE_USAGE_RENDER_TARGET != 0 || spec.mipmap_level_count > 1;
    if format.gl_internal == GL_SHARED_EXPONENT_COLOR && drawn {
        return GL_RGBA16_FLOAT;
    }
    image_substitute(format, spec.usage)
        .or_else(|| stand_in(format))
        .unwrap_or(format.gl_internal)
}

/// Sets how a new texture is looked at when no sampler says otherwise, and its levels.
pub(super) fn set_first_look(gl_name: u32, target: Enum, spec: &TextureSpec) {
    if matches!(target, GL_TEXTURE_MULTISAMPLE | GL_TEXTURE_MULTISAMPLE_ARRAY) {
        return;
    }
    let info = pixel_format_info(spec.pixel_format);
    let stored_internal = stored_format_for(spec, &info);
    let smooth = is_filterable_stored(stored_internal, &info);
    let filter = if smooth { GL_LINEAR } else { GL_NEAREST };
    let levels = spec.mipmap_level_count.max(1) as i32;
    unsafe {
        opengl::glBindTexture(target, gl_name);
        opengl::glTexParameteri(target, GL_TEXTURE_MIN_FILTER, filter);
        opengl::glTexParameteri(target, GL_TEXTURE_MAG_FILTER, filter);
        opengl::glTexParameteri(target, GL_TEXTURE_WRAP_HORIZONTAL, GL_CLAMP_TO_EDGE);
        opengl::glTexParameteri(target, GL_TEXTURE_WRAP_VERTICAL, GL_CLAMP_TO_EDGE);
        if matches!(
            target,
            GL_TEXTURE_THREE_DIMENSIONAL | GL_TEXTURE_CUBE_MAP | GL_TEXTURE_CUBE_MAP_ARRAY
        ) {
            opengl::glTexParameteri(target, GL_TEXTURE_WRAP_DEPTH, GL_CLAMP_TO_EDGE);
        }
        opengl::glTexParameteri(target, GL_TEXTURE_BASE_LEVEL, 0);
        opengl::glTexParameteri(target, GL_TEXTURE_MAX_LEVEL, levels - 1);
        let widened_rgba = stored_internal != info.gl_internal && stored_internal != GL_FULL_FLOAT_RED;
        let stored = if spec.pixel_format == PIXEL_FORMAT_ALPHA8_UNORM {
            // Stored as one red channel; Metal samples it as (0, 0, 0, a).
            ALPHA_IN_RED
        } else if widened_rgba && matches!(info.gl_format, GL_RED | GL_RED_INTEGER) {
            RED_IN_RGBA
        } else if widened_rgba && matches!(info.gl_format, GL_RG | GL_RG_INTEGER) {
            RG_IN_RGBA
        } else if widened_rgba && info.gl_format == GL_RGB {
            RGB_IN_RGBA
        } else {
            OWN_CHANNELS
        };
        let channels = channels_within(spec.channels, stored);
        if channels != OWN_CHANNELS {
            for (place, channel) in (GL_TEXTURE_SWIZZLE_RED..).zip(channels) {
                opengl::glTexParameteri(target, place, GL_CHANNEL_SOURCES[usize::from(channel.min(5))]);
            }
        }
        opengl::glBindTexture(target, 0);
    }
}

/// Turns a `BGR10A2` pixel into `RGB10A2`, which OpenGL ES has, or back.
pub(super) fn swap_red_and_blue_of_ten(pixel: &mut [u8]) {
    let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
    let swapped = word & 0xC00F_FC00 | (word & 0x3FF) << 20 | (word >> 20) & 0x3FF;
    pixel.copy_from_slice(&swapped.to_le_bytes());
}

/// Makes a texture with several samples per pixel, which smooths edges; needs OpenGL ES 3.1.
fn allocate_multisampled(spec: &TextureSpec, format: Enum, whole: bool, width: i32, height: i32) -> Option<u32> {
    let address = opengl::core_function("glTexStorage2DMultisample")?;
    // Color and depth must have equally many samples, so both kinds have to allow them.
    let allows = |name: Enum| {
        let mut most = 0;
        unsafe { opengl::glGetIntegerv(name, &mut most) };
        most >= spec.sample_count as i32
    };
    let both = allows(GL_MAX_COLOR_TEXTURE_SAMPLES) && allows(GL_MAX_DEPTH_TEXTURE_SAMPLES);
    if !both || whole && !allows(GL_MAX_INTEGER_SAMPLES) {
        return None;
    }
    let mut gl_name = 0;
    unsafe {
        let storage: unsafe extern "C" fn(Enum, i32, Enum, i32, i32, u8) = std::mem::transmute(address);
        while opengl::glGetError() != 0 {}
        opengl::glGenTextures(1, &mut gl_name);
        opengl::glBindTexture(GL_TEXTURE_MULTISAMPLE, gl_name);
        storage(
            GL_TEXTURE_MULTISAMPLE,
            spec.sample_count as i32,
            format,
            width,
            height,
            1,
        );
        opengl::glBindTexture(GL_TEXTURE_MULTISAMPLE, 0);
        if opengl::glGetError() != 0 {
            glDeleteTextures(1, &gl_name);
            return None;
        }
    }
    Some(gl_name)
}

/// Makes a layered multisampled 2D texture array when GLES 3.2 or `GL_OES_texture_storage_multisample_2d_array` offers it.
fn allocate_multisampled_array(spec: &TextureSpec, format: Enum, whole: bool, width: i32, height: i32) -> Option<u32> {
    let address = opengl::core_function("glTexStorage3DMultisample")
        .or_else(|| opengl::core_function("glTexStorage3DMultisampleOES"))?;
    let allows = |name: Enum| {
        let mut most = 0;
        unsafe { opengl::glGetIntegerv(name, &mut most) };
        most >= spec.sample_count as i32
    };
    let both = allows(GL_MAX_COLOR_TEXTURE_SAMPLES) && allows(GL_MAX_DEPTH_TEXTURE_SAMPLES);
    if !both || whole && !allows(GL_MAX_INTEGER_SAMPLES) {
        return None;
    }
    let layers = spec.array_length.max(1) as i32;
    let mut gl_name = 0;
    unsafe {
        let storage: unsafe extern "C" fn(Enum, i32, Enum, i32, i32, i32, u8) = std::mem::transmute(address);
        while opengl::glGetError() != 0 {}
        opengl::glGenTextures(1, &mut gl_name);
        opengl::glBindTexture(GL_TEXTURE_MULTISAMPLE_ARRAY, gl_name);
        storage(
            GL_TEXTURE_MULTISAMPLE_ARRAY,
            spec.sample_count as i32,
            format,
            width,
            height,
            layers,
            1,
        );
        opengl::glBindTexture(GL_TEXTURE_MULTISAMPLE_ARRAY, 0);
        if opengl::glGetError() != 0 {
            glDeleteTextures(1, &gl_name);
            return None;
        }
    }
    Some(gl_name)
}

fn holds_whole_numbers(format: &PixelFormatInfo) -> bool {
    matches!(format.gl_format, GL_RED_INTEGER | GL_RG_INTEGER | GL_RGBA_INTEGER)
}

/// The half-float format to store 16-bit fractions in when the chip has no format for them.
fn stand_in(format: &PixelFormatInfo) -> Option<Enum> {
    static OFFERED: OnceLock<bool> = OnceLock::new();
    let (_, half) = STAND_INS.iter().find(|(exact, _)| *exact == format.gl_internal)?;
    let offered = *OFFERED.get_or_init(|| opengl::system_has_extension("GL_EXT_texture_norm16"));
    (!offered).then_some(*half)
}

/// Turns 16-bit fractions, signed or not, into half floats in place.
fn fractions_to_halves(bytes: &mut [u8], signed: bool) {
    for number in bytes.chunks_exact_mut(2) {
        let bits = [number[0], number[1]];
        let value = if signed {
            (f32::from(i16::from_le_bytes(bits)) / f32::from(i16::MAX)).max(-1.0)
        } else {
            f32::from(u16::from_le_bytes(bits)) / f32::from(u16::MAX)
        };
        number.copy_from_slice(&half_from_float(value).to_le_bytes());
    }
}

/// Reports whether GLES 3 can filter the stored format; the rest are incomplete with linear filtering.
fn is_filterable_stored(stored: Enum, format: &PixelFormatInfo) -> bool {
    static FLOAT_LINEAR: OnceLock<bool> = OnceLock::new();
    let integer = holds_whole_numbers(format);
    let full_float = matches!(stored, GL_FULL_FLOAT_RED | GL_FULL_FLOAT_RG | GL_FULL_FLOAT_RGBA);
    let float_blocked =
        full_float && !*FLOAT_LINEAR.get_or_init(|| opengl::system_has_extension("GL_OES_texture_float_linear"));
    !(integer || float_blocked || format.is_depth || format.is_stencil)
}

/// Uploads CPU pixel data into `gl_name` while Metal's EGL context is already current.
#[allow(clippy::too_many_arguments)]
pub(super) fn upload_texture_with_current_context(
    gl_name: u32,
    target: Enum,
    spec: &TextureSpec,
    region: MetalRegion,
    level: usize,
    slice: usize,
    bytes: &[u8],
    bytes_per_row: usize,
    bytes_per_image: usize,
) {
    let mut format = pixel_format_info(spec.pixel_format);
    let width = region.size.width.max(1);
    let height = region.size.height.max(1);
    let depth = region.size.depth.max(1);
    let face_target = if target == GL_TEXTURE_CUBE_MAP {
        GL_TEXTURE_CUBE_MAP_POSITIVE_X + (slice.min(5) as u32)
    } else {
        target
    };
    unsafe {
        opengl::glBindTexture(target, gl_name);
        opengl::glBindBuffer(opengl::PIXEL_UNPACK_BUFFER, 0);
        opengl::glPixelStorei(opengl::UNPACK_ALIGNMENT, 1);
        opengl::glPixelStorei(opengl::UNPACK_ROW_LENGTH, 0);
        opengl::glPixelStorei(opengl::UNPACK_SKIP_ROWS, 0);
        opengl::glPixelStorei(opengl::UNPACK_SKIP_PIXELS, 0);
    }

    if let Some(two_bits) = format.pvrtc_two_bits {
        // Metal has no 3D textures of this kind.
        let decoded = pvrtc::decode(bytes, width as u32, height as u32, two_bits);
        if let Some(decoded) = decoded.filter(|_| target != GL_TEXTURE_THREE_DIMENSIONAL) {
            unsafe {
                if matches!(target, GL_TEXTURE_TWO_DIMENSIONAL_ARRAY | GL_TEXTURE_CUBE_MAP_ARRAY) {
                    glTexSubImage3D(
                        target,
                        level as i32,
                        region.origin.x as i32,
                        region.origin.y as i32,
                        slice as i32,
                        width as i32,
                        height as i32,
                        1,
                        format.gl_format,
                        format.gl_type,
                        decoded.as_ptr(),
                    );
                } else {
                    opengl::glTexSubImage2D(
                        face_target,
                        level as i32,
                        region.origin.x as i32,
                        region.origin.y as i32,
                        width as i32,
                        height as i32,
                        format.gl_format,
                        format.gl_type,
                        decoded.as_ptr(),
                    );
                }
            }
        }
        unsafe { opengl::glBindTexture(target, 0) };
        return;
    }

    if format.is_compressed {
        let blocks_x = width.div_ceil(format.block_width);
        let blocks_y = height.div_ceil(format.block_height);
        let row_bytes = blocks_x * format.bytes_per_block;
        let stride = bytes_per_row.max(row_bytes);
        let image_stride = bytes_per_image.max(stride * blocks_y);
        // OpenGL takes all the blocks or none, so ones the game left out are zero.
        let mut packed = vec![0u8; row_bytes * blocks_y * depth];
        for (index, blocks) in packed.chunks_exact_mut(row_bytes).enumerate() {
            let (plane, row) = (index / blocks_y, index % blocks_y);
            let start = plane.saturating_mul(image_stride).saturating_add(row * stride);
            let given = bytes.get(start..).unwrap_or_default();
            let length = given.len().min(row_bytes);
            blocks[..length].copy_from_slice(&given[..length]);
        }
        let layer = match target {
            GL_TEXTURE_TWO_DIMENSIONAL_ARRAY | GL_TEXTURE_CUBE_MAP_ARRAY => Some(slice),
            GL_TEXTURE_THREE_DIMENSIONAL => Some(region.origin.z),
            _ => None,
        };
        unsafe {
            match layer {
                Some(layer) => glCompressedTexSubImage3D(
                    target,
                    level as i32,
                    region.origin.x as i32,
                    region.origin.y as i32,
                    layer as i32,
                    width as i32,
                    height as i32,
                    depth as i32,
                    format.gl_internal,
                    packed.len() as i32,
                    packed.as_ptr(),
                ),
                None => glCompressedTexSubImage2D(
                    face_target,
                    level as i32,
                    region.origin.x as i32,
                    region.origin.y as i32,
                    width as i32,
                    height as i32,
                    format.gl_internal,
                    packed.len() as i32,
                    packed.as_ptr(),
                ),
            }
            opengl::glBindTexture(target, 0);
        }
        return;
    }

    let pixel_size = format.bytes_per_block;
    let packed_row = width * pixel_size;
    let source_stride = bytes_per_row.max(packed_row);
    let image_stride = bytes_per_image.max(source_stride * height);
    let mut packed = vec![0u8; packed_row * height * depth];
    for plane in 0..depth {
        for row in 0..height {
            let source_offset = plane * image_stride + row * source_stride;
            let destination_offset = (plane * height + row) * packed_row;
            if source_offset < bytes.len() {
                let available = (bytes.len() - source_offset).min(packed_row);
                packed[destination_offset..destination_offset + available]
                    .copy_from_slice(&bytes[source_offset..source_offset + available]);
                // Alpha is the top bit in Metal and the bottom one in OpenGL.
                if spec.pixel_format == PIXEL_FORMAT_BGR5551_UNORM {
                    for pixel in packed[destination_offset..destination_offset + available].chunks_exact_mut(2) {
                        let moved = u16::from_le_bytes([pixel[0], pixel[1]]).rotate_left(1);
                        pixel.copy_from_slice(&moved.to_le_bytes());
                    }
                }
                if spec.pixel_format == PIXEL_FORMAT_BGR10_ALPHA2_UNORM {
                    for pixel in packed[destination_offset..destination_offset + available].chunks_exact_mut(4) {
                        swap_red_and_blue_of_ten(pixel);
                    }
                }
                if format.is_bgra && pixel_size == 4 {
                    for pixel in packed[destination_offset..destination_offset + available].chunks_exact_mut(4) {
                        pixel.swap(0, 2);
                    }
                }
            }
        }
    }

    let stored = stored_format_for(spec, &format);
    if stored != format.gl_internal {
        if let Some((converted, upload_format, upload_type)) = repack_for_substitute(&packed, &format, stored) {
            packed = converted;
            format.gl_format = upload_format;
            format.gl_type = upload_type;
        } else if stand_in(&format).is_some() {
            fractions_to_halves(&mut packed, format.gl_type == GL_SHORT);
            format.gl_type = GL_HALF_FLOAT;
        }
    }

    unsafe {
        match target {
            GL_TEXTURE_TWO_DIMENSIONAL_ARRAY | GL_TEXTURE_CUBE_MAP_ARRAY => {
                glTexSubImage3D(
                    target,
                    level as i32,
                    region.origin.x as i32,
                    region.origin.y as i32,
                    slice as i32,
                    width as i32,
                    height as i32,
                    1,
                    format.gl_format,
                    format.gl_type,
                    packed.as_ptr(),
                );
            }
            GL_TEXTURE_THREE_DIMENSIONAL => {
                glTexSubImage3D(
                    target,
                    level as i32,
                    region.origin.x as i32,
                    region.origin.y as i32,
                    region.origin.z as i32,
                    width as i32,
                    height as i32,
                    depth as i32,
                    format.gl_format,
                    format.gl_type,
                    packed.as_ptr(),
                );
            }
            _ => {
                opengl::glTexSubImage2D(
                    face_target,
                    level as i32,
                    region.origin.x as i32,
                    region.origin.y as i32,
                    width as i32,
                    height as i32,
                    format.gl_format,
                    format.gl_type,
                    packed.as_ptr(),
                );
            }
        }
        opengl::glBindTexture(target, 0);
    }
}

/// Attaches a 2D, cube, 2D-array, or 3D texture slice/level to a GLES 3 framebuffer attachment point.
pub(super) fn attach_texture_raw(
    fbo_target: Enum,
    attachment_point: Enum,
    gl_name: u32,
    texture_target: Enum,
    level: usize,
    slice: usize,
) {
    unsafe {
        match texture_target {
            GL_TEXTURE_TWO_DIMENSIONAL_ARRAY
            | GL_TEXTURE_CUBE_MAP_ARRAY
            | GL_TEXTURE_THREE_DIMENSIONAL
            | GL_TEXTURE_MULTISAMPLE_ARRAY => {
                glFramebufferTextureLayer(fbo_target, attachment_point, gl_name, level as i32, slice as i32);
            }
            GL_TEXTURE_CUBE_MAP => {
                opengl::glFramebufferTexture2D(
                    fbo_target,
                    attachment_point,
                    GL_TEXTURE_CUBE_MAP_POSITIVE_X + (slice.min(5) as u32),
                    gl_name,
                    level as i32,
                );
            }
            _ => {
                opengl::glFramebufferTexture2D(fbo_target, attachment_point, texture_target, gl_name, level as i32);
            }
        }
    }
}
