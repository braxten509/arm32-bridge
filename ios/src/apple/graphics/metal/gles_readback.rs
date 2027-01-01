//! Reading textures back from the graphics chip, in the exact bytes Metal stores.
//!
//! OpenGL ES only promises a few wide types when reading pixels, and cannot read depth at all. So
//! pixels are read as wide numbers and packed again here. Depth, and fractions not every chip lets
//! one read, are first drawn into a texture of whole numbers.
//!
//! Used by `gles_backend.rs` (`getBytes`) and `gles_blit.rs` (copies to buffers). Uses
//! `constants::pixel_format_info`, `gles_textures`, `gles_shaders` and `gles_values`.
//!
//! Main parts, in order: `read_texture`, how each format is read and packed, and `NumberReader`.

use super::backend::TextureSpec;
use super::constants::{
    pixel_format_info, PixelFormatInfo, PIXEL_FORMAT_BGR10_ALPHA2_UNORM, PIXEL_FORMAT_BGR5551_UNORM,
};
use super::gles_backend::GlesState;
use super::gles_shaders::compile_and_link_render_program;
use super::gles_symbols::{
    glDeleteTextures, glTexStorage2D, GL_TEXTURE_THREE_DIMENSIONAL, GL_TEXTURE_TWO_DIMENSIONAL,
    GL_TEXTURE_TWO_DIMENSIONAL_ARRAY,
};
use super::gles_textures::{attach_texture_raw, swap_red_and_blue_of_ten};
use super::gles_values::{half_from_float, small_float};
use super::transfer_layout::TransferLayout;
use super::vulkan_widening::shared_exponent;
use super::MetalRegion;
use crate::apple::graphics::opengl::{self, Enum};

const GL_BYTE: Enum = 0x1400;
const GL_UNSIGNED_BYTE: Enum = 0x1401;
const GL_SHORT: Enum = 0x1402;
const GL_UNSIGNED_SHORT: Enum = 0x1403;
const GL_INT: Enum = 0x1404;
const GL_UNSIGNED_INT: Enum = 0x1405;
const GL_FLOAT: Enum = 0x1406;
const GL_HALF_FLOAT: Enum = 0x140B;
const GL_PACKED_4444: Enum = 0x8033;
const GL_PACKED_5551: Enum = 0x8034;
const GL_PACKED_565: Enum = 0x8363;
const GL_PACKED_1010102: Enum = 0x8368;
const GL_PACKED_111110_FLOAT: Enum = 0x8C3B;
const GL_PACKED_5999_FLOAT: Enum = 0x8C3E;
const GL_RGBA16_FLOAT: Enum = 0x881A;
const GL_RED: Enum = 0x1903;
const GL_RG: Enum = 0x8227;
const GL_RED_INTEGER: Enum = 0x8D94;
const GL_RG_INTEGER: Enum = 0x8228;
const GL_RGBA_INTEGER: Enum = 0x8D99;
const GL_FOUR_WORDS: Enum = 0x8D70;
const GL_RASTERIZER_DISCARD: Enum = 0x8C89;
const GL_TRIANGLES: Enum = 0x0004;
const LANES_READ: usize = 4;
const WORD_BYTES: usize = 4;
const DEPTH16_BYTES: usize = 2;

const NUMBERS_VERTEX: &str = "#version 300 es\nvoid main() {\n\
    vec2 corner = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);\n\
    gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);\n}\n";
const NUMBERS_FRAGMENT_TWO_DIMENSIONAL: &str = "#version 300 es\nprecision highp float;\nprecision highp int;\n\
    uniform highp sampler2D numbers;\nuniform int level;\nuniform int layer;\nout highp uvec4 bits;\nvoid main() {\n\
    bits = floatBitsToUint(texelFetch(numbers, ivec2(gl_FragCoord.xy), level));\n}\n";
const NUMBERS_FRAGMENT_ARRAY: &str = "#version 300 es\nprecision highp float;\nprecision highp int;\n\
    uniform highp sampler2DArray numbers;\nuniform int level;\nuniform int layer;\nout highp uvec4 bits;\nvoid main() {\n\
    bits = floatBitsToUint(texelFetch(numbers, ivec3(gl_FragCoord.xy, layer), level));\n}\n";
const NUMBERS_FRAGMENT_THREE_DIMENSIONAL: &str = "#version 300 es\nprecision highp float;\nprecision highp int;\n\
    uniform highp sampler3D numbers;\nuniform int level;\nuniform int layer;\nout highp uvec4 bits;\nvoid main() {\n\
    bits = floatBitsToUint(texelFetch(numbers, ivec3(gl_FragCoord.xy, layer), level));\n}\n";

#[derive(Default, Clone, Copy)]
struct NumberProgram {
    program: u32,
    level: i32,
    layer: i32,
}

/// The programs that turn a texture slice into its numbers' bits, made when first needed.
#[derive(Default)]
pub(super) struct NumberReader {
    two_dimensional: NumberProgram,
    two_dimensional_array: NumberProgram,
    three_dimensional: NumberProgram,
    vertex_array: u32,
}

/// Reads pixels or compressed blocks of one region into `output`; Metal's context must be current.
#[allow(clippy::too_many_arguments)]
pub(super) fn read_texture(
    state: &mut GlesState,
    handle: u64,
    spec: &TextureSpec,
    region: MetalRegion,
    level: usize,
    slice: usize,
    output: &mut [u8],
    bytes_per_row: usize,
    bytes_per_image: usize,
) -> bool {
    let Some((name, target)) = state
        .textures
        .get(&handle)
        .map(|texture| (texture.gl_name, texture.target))
    else {
        return false;
    };
    let Some(layout) = TransferLayout::checked(spec.pixel_format, region.size, bytes_per_row, bytes_per_image) else {
        return false;
    };
    let format = pixel_format_info(spec.pixel_format);
    if format.is_compressed || format.pvrtc_two_bits.is_some() {
        let (owner, owner_level, owner_slice) = state.views.owner_place(handle, level, slice);
        let owner_spec = state
            .textures
            .get(&owner)
            .map(|texture| texture.spec.clone())
            .unwrap_or_else(|| spec.clone());
        return state
            .compressed_blocks
            .read(owner, &owner_spec, region, owner_level, owner_slice, &layout, output);
    }
    let fraction_type = matches!(format.gl_type, GL_BYTE | GL_SHORT | GL_UNSIGNED_SHORT) && !holds_whole(&format);
    let drawn = matches!(
        target,
        GL_TEXTURE_TWO_DIMENSIONAL | GL_TEXTURE_TWO_DIMENSIONAL_ARRAY | GL_TEXTURE_THREE_DIMENSIONAL
    ) && (format.is_depth || fraction_type && !format.is_stencil);
    let widened = state
        .textures
        .get(&handle)
        .is_some_and(|texture| texture.stored_internal == GL_RGBA16_FLOAT);
    let width = region.size.width.max(1);
    let height = region.size.height.max(1);
    let stored = match format.bytes_per_block {
        DEPTH16_BYTES => DEPTH16_BYTES,
        _ if format.is_depth => WORD_BYTES,
        whole => whole,
    };

    for plane in 0..layout.images {
        let plane_slice = if target == GL_TEXTURE_THREE_DIMENSIONAL {
            region.origin.z + plane
        } else {
            slice
        };
        let copied = drawn.then(|| as_numbers(state, name, target, spec, level, plane_slice));
        let (source, source_target, read_level, read_slice) = match copied {
            Some(copy) => (copy, GL_TEXTURE_TWO_DIMENSIONAL, 0, 0),
            None => (name, target, level, plane_slice),
        };
        let (read_format, read_type) = if copied.is_some() {
            (GL_RGBA_INTEGER, GL_UNSIGNED_INT)
        } else {
            match format.gl_type {
                // Packed fractions kept as half floats are read as floats.
                GL_PACKED_1010102 if widened => (opengl::RGBA, GL_FLOAT),
                _ => read_layout(&format),
            }
        };
        let lane = type_bytes(read_type);
        let pixel = if read_type == GL_PACKED_1010102 {
            lane
        } else {
            lane * LANES_READ
        };
        let mut wide = vec![0u8; width * height * pixel];
        let mut complete = false;
        unsafe {
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, state.read_fbo);
            attach_texture_raw(
                opengl::READ_FRAMEBUFFER,
                opengl::COLOR_ATTACHMENT0,
                source,
                source_target,
                read_level,
                read_slice,
            );
            if opengl::glCheckFramebufferStatus(opengl::READ_FRAMEBUFFER) == opengl::FRAMEBUFFER_COMPLETE {
                complete = true;
                opengl::glBindBuffer(opengl::PIXEL_PACK_BUFFER, 0);
                opengl::glPixelStorei(opengl::PACK_ALIGNMENT, 1);
                opengl::glPixelStorei(opengl::PACK_ROW_LENGTH, 0);
                opengl::glReadPixels(
                    region.origin.x as i32,
                    region.origin.y as i32,
                    width as i32,
                    height as i32,
                    read_format,
                    read_type,
                    wide.as_mut_ptr(),
                );
            }
            opengl::glBindFramebuffer(opengl::READ_FRAMEBUFFER, 0);
            if let Some(copy) = copied {
                glDeleteTextures(1, &copy);
            }
        }
        if !complete {
            return false;
        }
        let plane_base = plane.saturating_mul(layout.image_stride);
        for (row, pixels) in wide.chunks_exact(width * pixel).enumerate() {
            let row_base = plane_base.saturating_add(row.saturating_mul(layout.row_stride));
            for (column, lanes) in pixels.chunks_exact(pixel).enumerate() {
                let start = row_base + column * format.bytes_per_block;
                let Some(place) = output.get_mut(start..start + stored) else {
                    return false;
                };
                if format.is_depth && copied.is_some() {
                    pack_depth(lanes, place);
                } else if copied.is_some() {
                    pack_fractions(lanes, format.gl_type, place);
                } else {
                    pack(lanes, &format, spec.pixel_format, place);
                }
            }
        }
    }
    true
}

/// The widest type OpenGL ES lets this format be read as without losing anything.
fn read_layout(format: &PixelFormatInfo) -> (Enum, Enum) {
    if holds_whole(format) {
        let signed = matches!(format.gl_type, GL_BYTE | GL_SHORT | GL_INT);
        return (GL_RGBA_INTEGER, if signed { GL_INT } else { GL_UNSIGNED_INT });
    }
    let kind = match format.gl_type {
        GL_HALF_FLOAT | GL_FLOAT | GL_PACKED_111110_FLOAT | GL_PACKED_5999_FLOAT => GL_FLOAT,
        GL_BYTE | GL_SHORT | GL_UNSIGNED_SHORT | GL_PACKED_1010102 => format.gl_type,
        _ => GL_UNSIGNED_BYTE,
    };
    (opengl::RGBA, kind)
}

fn holds_whole(format: &PixelFormatInfo) -> bool {
    matches!(format.gl_format, GL_RED_INTEGER | GL_RG_INTEGER | GL_RGBA_INTEGER)
}

fn type_bytes(kind: Enum) -> usize {
    match kind {
        GL_BYTE | GL_UNSIGNED_BYTE => 1,
        GL_SHORT | GL_UNSIGNED_SHORT => 2,
        _ => WORD_BYTES,
    }
}

/// How many numbers a pixel of the format holds.
fn lane_count(format: &PixelFormatInfo) -> usize {
    match format.gl_format {
        GL_RED | GL_RED_INTEGER => 1,
        GL_RG | GL_RG_INTEGER => 2,
        _ => LANES_READ,
    }
}

/// Packs the four numbers read for a pixel into the bytes Metal stores.
fn pack(read: &[u8], format: &PixelFormatInfo, pixel_format: usize, place: &mut [u8]) {
    let word = |lane: usize| {
        let bytes: [u8; WORD_BYTES] = read[lane * WORD_BYTES..][..WORD_BYTES].try_into().unwrap_or_default();
        u32::from_le_bytes(bytes)
    };
    let short_lanes = |bits: [u32; LANES_READ]| {
        let mut packed = 0u32;
        for (lane, count) in bits.into_iter().enumerate() {
            let value = u32::from(read[lane]);
            packed = (packed << count) | if count == 0 { 0 } else { value >> (u8::BITS - count) };
        }
        packed as u16
    };
    let whole = holds_whole(format);
    match format.gl_type {
        GL_PACKED_565 => place.copy_from_slice(&short_lanes([5, 6, 5, 0]).to_le_bytes()),
        GL_PACKED_4444 => place.copy_from_slice(&short_lanes([4; LANES_READ]).to_le_bytes()),
        GL_PACKED_5551 => {
            let packed = short_lanes([5, 5, 5, 1]);
            let moved = if pixel_format == PIXEL_FORMAT_BGR5551_UNORM {
                packed.rotate_right(1)
            } else {
                packed
            };
            place.copy_from_slice(&moved.to_le_bytes());
        }
        GL_PACKED_1010102 if whole => {
            let packed = (0..LANES_READ).fold(0, |packed, lane| packed | word(lane) << (lane * 10));
            place.copy_from_slice(&packed.to_le_bytes());
        }
        GL_PACKED_1010102 if read.len() == LANES_READ * WORD_BYTES => {
            let part = |lane, most: f32| (f32::from_bits(word(lane)).clamp(0.0, 1.0) * most).round() as u32;
            let packed = part(0, 1023.0) | part(1, 1023.0) << 10 | part(2, 1023.0) << 20 | part(3, 3.0) << 30;
            place.copy_from_slice(&packed.to_le_bytes());
            if pixel_format == PIXEL_FORMAT_BGR10_ALPHA2_UNORM {
                swap_red_and_blue_of_ten(place);
            }
        }
        GL_PACKED_5999_FLOAT => {
            let values = [0, 1, 2, 3].map(|lane| f32::from_bits(word(lane)));
            place.copy_from_slice(&shared_exponent(values).to_le_bytes());
        }
        GL_PACKED_111110_FLOAT => {
            let color = |lane, bits| small_float(f32::from_bits(word(lane)).max(0.0), bits);
            let packed = color(0, 6) | color(1, 6) << 11 | color(2, 5) << 22;
            place.copy_from_slice(&packed.to_le_bytes());
        }
        GL_HALF_FLOAT => {
            for (lane, half) in place.chunks_exact_mut(2).enumerate() {
                half.copy_from_slice(&half_from_float(f32::from_bits(word(lane))).to_le_bytes());
            }
        }
        _ if whole => {
            let lane_bytes = place.len() / lane_count(format);
            for (lane, number) in place.chunks_exact_mut(lane_bytes).enumerate() {
                number.copy_from_slice(&word(lane).to_le_bytes()[..lane_bytes]);
            }
        }
        // Read in the format's own type, so only the unused lanes go.
        _ => {
            let length = place.len();
            place.copy_from_slice(&read[..length]);
            if format.is_bgra {
                place.swap(0, 2);
            }
            if pixel_format == PIXEL_FORMAT_BGR10_ALPHA2_UNORM {
                swap_red_and_blue_of_ten(place);
            }
        }
    }
}

/// Packs the bits of floats from -1 to 1 as the 8- or 16-bit fractions Metal stores.
fn pack_fractions(read: &[u8], kind: Enum, place: &mut [u8]) {
    for (bits, stored) in read
        .chunks_exact(WORD_BYTES)
        .zip(place.chunks_exact_mut(type_bytes(kind)))
    {
        let value = f32::from_le_bytes(bits.try_into().unwrap_or_default());
        let steps = |most: f32| (value * most).round() as i32;
        let number = match kind {
            GL_BYTE => steps(f32::from(i8::MAX)),
            GL_SHORT => steps(f32::from(i16::MAX)),
            _ => steps(f32::from(u16::MAX)),
        };
        stored.copy_from_slice(&number.to_le_bytes()[..stored.len()]);
    }
}

fn pack_depth(read: &[u8], place: &mut [u8]) {
    let bytes: [u8; WORD_BYTES] = read[..WORD_BYTES].try_into().unwrap_or_default();
    if place.len() == DEPTH16_BYTES {
        let depth = f32::from_bits(u32::from_le_bytes(bytes)).clamp(0.0, 1.0);
        let stored = (depth * f32::from(u16::MAX)).round() as u16;
        place.copy_from_slice(&stored.to_le_bytes());
    } else {
        place.copy_from_slice(&bytes);
    }
}

/// Draws one level and slice of a texture into a new texture of its floats' bits.
fn as_numbers(state: &mut GlesState, name: u32, target: Enum, spec: &TextureSpec, level: usize, layer: usize) -> u32 {
    let (slot, fragment) = match target {
        GL_TEXTURE_TWO_DIMENSIONAL_ARRAY => (&mut state.number_reader.two_dimensional_array, NUMBERS_FRAGMENT_ARRAY),
        GL_TEXTURE_THREE_DIMENSIONAL => (
            &mut state.number_reader.three_dimensional,
            NUMBERS_FRAGMENT_THREE_DIMENSIONAL,
        ),
        _ => (
            &mut state.number_reader.two_dimensional,
            NUMBERS_FRAGMENT_TWO_DIMENSIONAL,
        ),
    };
    if slot.program == 0 {
        match compile_and_link_render_program(NUMBERS_VERTEX, fragment) {
            Ok(program) => unsafe {
                slot.program = program;
                slot.level = opengl::glGetUniformLocation(program, c"level".as_ptr());
                slot.layer = opengl::glGetUniformLocation(program, c"layer".as_ptr());
            },
            Err(reason) => crate::log!("Metal: some textures cannot be read back: {reason}"),
        }
    }
    let chosen = *slot;
    let mut copy = 0;
    let width = (spec.width >> level).max(1) as i32;
    let height = (spec.height >> level).max(1) as i32;
    unsafe {
        if state.number_reader.vertex_array == 0 {
            opengl::glGenVertexArrays(1, &mut state.number_reader.vertex_array);
        }
        opengl::glGenTextures(1, &mut copy);
        opengl::glActiveTexture(opengl::TEXTURE0);
        opengl::glBindTexture(GL_TEXTURE_TWO_DIMENSIONAL, copy);
        glTexStorage2D(GL_TEXTURE_TWO_DIMENSIONAL, 1, GL_FOUR_WORDS, width, height);
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, state.draw_fbo);
        attach_texture_raw(
            opengl::FRAMEBUFFER,
            opengl::COLOR_ATTACHMENT0,
            copy,
            GL_TEXTURE_TWO_DIMENSIONAL,
            0,
            0,
        );
        for capability in [
            opengl::BLEND,
            opengl::CULL_FACE,
            opengl::DEPTH_TEST,
            opengl::SCISSOR_TEST,
            opengl::STENCIL_TEST,
            opengl::SAMPLE_ALPHA_TO_COVERAGE,
            GL_RASTERIZER_DISCARD,
        ] {
            opengl::glDisable(capability);
        }
        opengl::glColorMask(1, 1, 1, 1);
        opengl::glViewport(0, 0, width, height);
        opengl::glUseProgram(chosen.program);
        opengl::glUniform1i(chosen.level, level as i32);
        if chosen.layer >= 0 {
            opengl::glUniform1i(chosen.layer, layer as i32);
        }
        opengl::glBindTexture(target, name);
        opengl::glBindSampler(0, 0);
        opengl::glBindVertexArray(state.number_reader.vertex_array);
        opengl::glDrawArrays(GL_TRIANGLES, 0, 3);
        opengl::glBindVertexArray(0);
        opengl::glUseProgram(0);
        opengl::glBindTexture(target, 0);
        opengl::glBindFramebuffer(opengl::FRAMEBUFFER, 0);
    }
    copy
}
