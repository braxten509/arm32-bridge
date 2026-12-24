//! OpenGL ES 3 texture allocation, region upload (with BGRA/PVRTC/ETC2/ASTC), and readback.
//!
//! Used by `super::{gles_backend, gles_blit_compute}` while Metal's private EGL context is
//! current. Keeps Metal's top-left row order directly in GL texture row 0 and handles BGRA
//! channel swizzling and software PVRTC decoding transparently.
//!
//! Uses `super::{backend, constants, gles_symbols, MetalRegion}` and
//! `crate::apple::graphics::{opengl, pvrtc}`.
//!
//! Main parts, in order: `allocate_gl_texture`, `upload_texture_with_current_context`,
//! `read_texture_with_current_context`, and `attach_texture_raw`.

use super::backend::TextureSpec;
use super::constants::{pixel_format_info, PixelFormatInfo, PIXEL_FORMAT_ALPHA8_UNORM};
use super::gles_symbols::{
    glCompressedTexSubImage2D, glFramebufferTextureLayer, glTexStorage2D, glTexStorage3D, glTexSubImage3D,
    texture_target_for, GL_CLAMP_TO_EDGE, GL_LINEAR, GL_NEAREST, GL_SOURCE_RED, GL_SOURCE_ZERO, GL_TEXTURE_BASE_LEVEL,
    GL_TEXTURE_CUBE_MAP, GL_TEXTURE_CUBE_MAP_POSITIVE_X, GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MAX_LEVEL,
    GL_TEXTURE_MIN_FILTER, GL_TEXTURE_SWIZZLE_ALPHA, GL_TEXTURE_SWIZZLE_BLUE, GL_TEXTURE_SWIZZLE_GREEN,
    GL_TEXTURE_SWIZZLE_RED, GL_TEXTURE_THREE_DIMENSIONAL, GL_TEXTURE_TWO_DIMENSIONAL, GL_TEXTURE_TWO_DIMENSIONAL_ARRAY,
    GL_TEXTURE_WRAP_DEPTH, GL_TEXTURE_WRAP_HORIZONTAL, GL_TEXTURE_WRAP_VERTICAL,
};
use super::MetalRegion;
use crate::apple::graphics::opengl::{self, Enum};
use crate::apple::graphics::pvrtc;

const GL_RED_INTEGER: Enum = 0x8D94;
const GL_RG_INTEGER: Enum = 0x8228;
const GL_RGBA_INTEGER: Enum = 0x8D99;
const GL_FLOAT: Enum = 0x1406;
const GL_FULL_FLOAT_RED: Enum = 0x822E;
const GL_FULL_FLOAT_RG: Enum = 0x8230;
const GL_FULL_FLOAT_RGBA: Enum = 0x8814;

/// Allocates a GLES 3 texture object matching `spec`, returning `(gl_name, target)`.
///
/// The storage is immutable, which compute shaders need before they can write to an image.
pub(super) fn allocate_gl_texture(spec: &TextureSpec) -> (u32, Enum) {
    let target = texture_target_for(spec.texture_type);
    let format = pixel_format_info(spec.pixel_format);
    let filter = if is_filterable(&format) { GL_LINEAR } else { GL_NEAREST };
    let levels = spec.mipmap_level_count.max(1) as i32;
    let width = spec.width.max(1) as i32;
    let height = spec.height.max(1) as i32;
    let mut gl_name = 0;
    unsafe {
        opengl::glGenTextures(1, &mut gl_name);
        opengl::glBindTexture(target, gl_name);
        opengl::glTexParameteri(target, GL_TEXTURE_MIN_FILTER, filter);
        opengl::glTexParameteri(target, GL_TEXTURE_MAG_FILTER, filter);
        opengl::glTexParameteri(target, GL_TEXTURE_WRAP_HORIZONTAL, GL_CLAMP_TO_EDGE);
        opengl::glTexParameteri(target, GL_TEXTURE_WRAP_VERTICAL, GL_CLAMP_TO_EDGE);
        if matches!(target, GL_TEXTURE_THREE_DIMENSIONAL | GL_TEXTURE_CUBE_MAP) {
            opengl::glTexParameteri(target, GL_TEXTURE_WRAP_DEPTH, GL_CLAMP_TO_EDGE);
        }
        opengl::glTexParameteri(target, GL_TEXTURE_BASE_LEVEL, 0);
        opengl::glTexParameteri(target, GL_TEXTURE_MAX_LEVEL, levels - 1);
        if spec.pixel_format == PIXEL_FORMAT_ALPHA8_UNORM {
            // Stored as one red channel; Metal samples it as (0, 0, 0, a).
            opengl::glTexParameteri(target, GL_TEXTURE_SWIZZLE_RED, GL_SOURCE_ZERO);
            opengl::glTexParameteri(target, GL_TEXTURE_SWIZZLE_GREEN, GL_SOURCE_ZERO);
            opengl::glTexParameteri(target, GL_TEXTURE_SWIZZLE_BLUE, GL_SOURCE_ZERO);
            opengl::glTexParameteri(target, GL_TEXTURE_SWIZZLE_ALPHA, GL_SOURCE_RED);
        }
        match target {
            GL_TEXTURE_TWO_DIMENSIONAL_ARRAY => {
                let layers = spec.array_length.max(1) as i32;
                glTexStorage3D(target, levels, format.gl_internal, width, height, layers);
            }
            GL_TEXTURE_THREE_DIMENSIONAL => {
                let depth = spec.depth.max(1) as i32;
                glTexStorage3D(target, levels, format.gl_internal, width, height, depth);
            }
            _ => glTexStorage2D(target, levels, format.gl_internal, width, height),
        }
        opengl::glBindTexture(target, 0);
    }
    (gl_name, target)
}

/// Reports whether GLES 3 can filter the format; the rest are incomplete with linear filtering.
fn is_filterable(format: &PixelFormatInfo) -> bool {
    let integer = matches!(format.gl_format, GL_RED_INTEGER | GL_RG_INTEGER | GL_RGBA_INTEGER);
    let full_float = format.gl_type == GL_FLOAT
        && matches!(
            format.gl_internal,
            GL_FULL_FLOAT_RED | GL_FULL_FLOAT_RG | GL_FULL_FLOAT_RGBA
        );
    !(integer || full_float || format.is_depth || format.is_stencil)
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
    let format = pixel_format_info(spec.pixel_format);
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
        if let Some(decoded) = pvrtc::decode(bytes, width as u32, height as u32, two_bits) {
            unsafe {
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
                opengl::glBindTexture(target, 0);
            }
        }
        return;
    }

    if format.is_compressed {
        let blocks_x = width.div_ceil(format.block_width);
        let blocks_y = height.div_ceil(format.block_height);
        let row_bytes = blocks_x * format.bytes_per_block;
        let stride = bytes_per_row.max(row_bytes);
        let mut packed = Vec::with_capacity(row_bytes * blocks_y);
        for row in 0..blocks_y {
            let start = row * stride;
            let end = (start + row_bytes).min(bytes.len());
            if start < bytes.len() {
                packed.extend_from_slice(&bytes[start..end]);
            }
        }
        unsafe {
            glCompressedTexSubImage2D(
                face_target,
                level as i32,
                region.origin.x as i32,
                region.origin.y as i32,
                width as i32,
                height as i32,
                format.gl_internal,
                packed.len() as i32,
                packed.as_ptr(),
            );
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
                if format.is_bgra && pixel_size == 4 {
                    for pixel in packed[destination_offset..destination_offset + available].chunks_exact_mut(4) {
                        pixel.swap(0, 2);
                    }
                }
            }
        }
    }

    unsafe {
        match target {
            GL_TEXTURE_TWO_DIMENSIONAL_ARRAY => {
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

/// Reads pixel data from `gl_name` into `output` while Metal's EGL context is current.
#[allow(clippy::too_many_arguments)]
pub(super) fn read_texture_with_current_context(
    read_fbo: u32,
    gl_name: u32,
    target: Enum,
    spec: &TextureSpec,
    region: MetalRegion,
    level: usize,
    slice: usize,
    output: &mut [u8],
    bytes_per_row: usize,
) {
    let format = pixel_format_info(spec.pixel_format);
    let width = region.size.width.max(1);
    let height = region.size.height.max(1);
    let read_width = width * 4;
    let mut rgba = vec![0u8; read_width * height];
    unsafe {
        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, read_fbo);
        attach_texture_raw(
            opengl::READ_FRAMEBUFFER,
            opengl::COLOR_ATTACHMENT0,
            gl_name,
            target,
            level,
            slice,
        );
        if opengl::glCheckFramebufferStatus(opengl::READ_FRAMEBUFFER) == opengl::FRAMEBUFFER_COMPLETE {
            opengl::glBindBuffer(opengl::PIXEL_PACK_BUFFER, 0);
            opengl::glPixelStorei(opengl::PACK_ALIGNMENT, 1);
            opengl::glPixelStorei(opengl::PACK_ROW_LENGTH, 0);
            opengl::glReadPixels(
                region.origin.x as i32,
                region.origin.y as i32,
                width as i32,
                height as i32,
                opengl::RGBA,
                opengl::UNSIGNED_BYTE,
                rgba.as_mut_ptr(),
            );
        }
        opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, 0);
    }

    let pixel_size = format.bytes_per_block;
    let packed_row = width * pixel_size;
    let destination_stride = bytes_per_row.max(packed_row);
    for row in 0..height {
        let destination_offset = row * destination_stride;
        if destination_offset >= output.len() {
            break;
        }
        let available = (output.len() - destination_offset).min(packed_row);
        let source_row = &rgba[row * read_width..(row + 1) * read_width];
        if pixel_size == 4 {
            output[destination_offset..destination_offset + available].copy_from_slice(&source_row[..available]);
            if format.is_bgra {
                for pixel in output[destination_offset..destination_offset + available].chunks_exact_mut(4) {
                    pixel.swap(0, 2);
                }
            }
        } else if pixel_size == 1 {
            for column in 0..available.min(width) {
                output[destination_offset + column] = source_row[column * 4];
            }
        } else if pixel_size == 2 {
            for column in 0..(available / 2).min(width) {
                output[destination_offset + column * 2] = source_row[column * 4];
                output[destination_offset + column * 2 + 1] = source_row[column * 4 + 1];
            }
        }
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
            GL_TEXTURE_TWO_DIMENSIONAL_ARRAY | GL_TEXTURE_THREE_DIMENSIONAL => {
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
                opengl::glFramebufferTexture2D(
                    fbo_target,
                    attachment_point,
                    GL_TEXTURE_TWO_DIMENSIONAL,
                    gl_name,
                    level as i32,
                );
            }
        }
    }
}
