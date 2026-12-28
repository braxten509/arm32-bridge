//! Repacking CPU texture uploads for substituted OpenGL ES 3.1 image storage formats.
//!
//! When a writable Metal texture uses a pixel format that GLES 3.1 `glBindImageTexture` does not
//! support natively (such as `R8Unorm`, `RG16Float`, or `RGB10A2Unorm`), `gles_images` selects a
//! compatible GLES storage format and this module converts incoming CPU pixel buffers to match.
//!
//! Used by `super::gles_textures` during texture region uploads. Uses `super::constants`,
//! `super::gles_values`, and `crate::apple::graphics::opengl`.
//!
//! Main parts, in order: GL upload format constants and `repack_for_substitute`.

use super::constants::PixelFormatInfo;
use super::gles_values::{float_from_half, half_from_float};
use crate::apple::graphics::opengl::Enum;

const GL_SRGB8_ALPHA8: Enum = 0x8C43;
const GL_RED_INTEGER: Enum = 0x8D94;
const GL_RG_INTEGER: Enum = 0x8228;
const GL_RGBA_INTEGER: Enum = 0x8D99;
const GL_UNSIGNED_BYTE: Enum = 0x1401;
const GL_BYTE: Enum = 0x1400;
const GL_UNSIGNED_SHORT: Enum = 0x1403;
const GL_SHORT: Enum = 0x1402;
const GL_INT: Enum = 0x1404;
const GL_UNSIGNED_INT: Enum = 0x1405;
const GL_FLOAT: Enum = 0x1406;
const GL_HALF_FLOAT: Enum = 0x140B;
const GL_RED: Enum = 0x1903;
const GL_RG: Enum = 0x8227;
const GL_RGB: Enum = 0x1907;
const GL_RGBA: Enum = 0x1908;
const GL_FULL_FLOAT_RED: Enum = 0x822E;
const GL_FULL_FLOAT_RGBA: Enum = 0x8814;
const GL_RGBA8: Enum = 0x8058;
const GL_RGBA8_SNORM: Enum = 0x8F97;
const GL_RGBA16_FLOAT: Enum = 0x881A;
const GL_RGBA8_UNSIGNED: Enum = 0x8D7C;
const GL_RGBA8_SIGNED: Enum = 0x8D8E;
const GL_RGBA16_UNSIGNED: Enum = 0x8D76;
const GL_RGBA16_SIGNED: Enum = 0x8D88;
const GL_RGBA32_UNSIGNED: Enum = 0x8D70;
const GL_RGBA32_SIGNED: Enum = 0x8D82;

/// Converts packed CPU pixels into the `(format, type)` pair accepted by a substituted GLES
/// image storage format; returns `None` when the existing upload layout already matches.
pub(super) fn repack_for_substitute(
    bytes: &[u8],
    format: &PixelFormatInfo,
    stored: Enum,
) -> Option<(Vec<u8>, Enum, Enum)> {
    if format.gl_internal == GL_SRGB8_ALPHA8 && stored == GL_RGBA8 {
        return None;
    }
    let pixel_size = format.bytes_per_block.max(1);
    let count = bytes.len() / pixel_size;
    match stored {
        GL_FULL_FLOAT_RED => {
            let mut out = Vec::with_capacity(count * 4);
            for pixel in bytes.chunks_exact(pixel_size) {
                let value = match format.gl_type {
                    GL_UNSIGNED_BYTE => f32::from(pixel[0]) / 255.0,
                    GL_BYTE => (f32::from(pixel[0] as i8) / 127.0).max(-1.0),
                    GL_UNSIGNED_SHORT => f32::from(u16::from_le_bytes([pixel[0], pixel[1]])) / 65535.0,
                    GL_SHORT => (f32::from(i16::from_le_bytes([pixel[0], pixel[1]])) / 32767.0).max(-1.0),
                    GL_HALF_FLOAT => float_from_half(u16::from_le_bytes([pixel[0], pixel[1]])),
                    _ => 0.0,
                };
                out.extend_from_slice(&value.to_le_bytes());
            }
            Some((out, GL_RED, GL_FLOAT))
        }
        0x8236 => {
            let mut out = Vec::with_capacity(count * 4);
            for pixel in bytes.chunks_exact(pixel_size) {
                let value: u32 = match format.gl_type {
                    GL_UNSIGNED_BYTE => u32::from(pixel[0]),
                    GL_UNSIGNED_SHORT => u32::from(u16::from_le_bytes([pixel[0], pixel[1]])),
                    _ => 0,
                };
                out.extend_from_slice(&value.to_le_bytes());
            }
            Some((out, GL_RED_INTEGER, GL_UNSIGNED_INT))
        }
        0x8235 => {
            let mut out = Vec::with_capacity(count * 4);
            for pixel in bytes.chunks_exact(pixel_size) {
                let value: i32 = match format.gl_type {
                    GL_BYTE => i32::from(pixel[0] as i8),
                    GL_SHORT => i32::from(i16::from_le_bytes([pixel[0], pixel[1]])),
                    _ => 0,
                };
                out.extend_from_slice(&value.to_le_bytes());
            }
            Some((out, GL_RED_INTEGER, GL_INT))
        }
        GL_RGBA8 | GL_SRGB8_ALPHA8 => {
            if matches!(format.gl_internal, 0x8D62 | 0x8057 | 0x8056) {
                let mut out = Vec::with_capacity(count * 4);
                for pixel in bytes.chunks_exact(2) {
                    let bits = u16::from_le_bytes([pixel[0], pixel[1]]);
                    out.extend_from_slice(&unpack_16bit_color(bits, format.gl_internal));
                }
                return Some((out, GL_RGBA, GL_UNSIGNED_BYTE));
            }
            let channels = if format.gl_format == GL_RED {
                1
            } else if format.gl_format == GL_RG {
                2
            } else {
                return None;
            };
            let mut out = Vec::with_capacity(count * 4);
            for pixel in bytes.chunks_exact(pixel_size) {
                let red = pixel[0];
                let green = if channels >= 2 { pixel[1] } else { 0 };
                out.extend_from_slice(&[red, green, 0, 255]);
            }
            Some((out, GL_RGBA, GL_UNSIGNED_BYTE))
        }
        GL_RGBA8_SNORM => {
            let channels = if format.gl_format == GL_RED {
                1
            } else if format.gl_format == GL_RG {
                2
            } else {
                return None;
            };
            let mut out = Vec::with_capacity(count * 4);
            for pixel in bytes.chunks_exact(pixel_size) {
                let red = pixel[0];
                let green = if channels >= 2 { pixel[1] } else { 0 };
                out.extend_from_slice(&[red, green, 0, 127]);
            }
            Some((out, GL_RGBA, GL_BYTE))
        }
        GL_RGBA16_FLOAT if format.gl_format != GL_RGBA || format.gl_internal == 0x8059 => {
            let one_half = half_from_float(1.0).to_le_bytes();
            let mut out = Vec::with_capacity(count * 8);
            for pixel in bytes.chunks_exact(pixel_size) {
                let values = decode_to_rgba_float(pixel, pixel_size, format);
                for &component in &values[..3] {
                    out.extend_from_slice(&half_from_float(component).to_le_bytes());
                }
                out.extend_from_slice(&if values[3] == 1.0 {
                    one_half
                } else {
                    half_from_float(values[3]).to_le_bytes()
                });
            }
            Some((out, GL_RGBA, GL_HALF_FLOAT))
        }
        GL_FULL_FLOAT_RGBA if matches!(format.gl_format, GL_RED | GL_RG | GL_RGB) => {
            let mut out = Vec::with_capacity(count * 16);
            for pixel in bytes.chunks_exact(pixel_size) {
                let values = if format.gl_internal == 0x8230 {
                    [
                        f32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]),
                        f32::from_le_bytes([pixel[4], pixel[5], pixel[6], pixel[7]]),
                        0.0,
                        1.0,
                    ]
                } else {
                    decode_to_rgba_float(pixel, pixel_size, format)
                };
                for component in values {
                    out.extend_from_slice(&component.to_le_bytes());
                }
            }
            Some((out, GL_RGBA, GL_FLOAT))
        }
        GL_RGBA8_UNSIGNED | GL_RGBA8_SIGNED | GL_RGBA16_UNSIGNED | GL_RGBA16_SIGNED | GL_RGBA32_UNSIGNED
        | GL_RGBA32_SIGNED
            if matches!(format.gl_format, GL_RED_INTEGER | GL_RG_INTEGER) || format.gl_internal == 0x906F =>
        {
            if format.gl_internal == 0x906F {
                let mut out = Vec::with_capacity(count * 8);
                for pixel in bytes.chunks_exact(4) {
                    let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
                    let channels = [
                        (word & 0x3FF) as u16,
                        ((word >> 10) & 0x3FF) as u16,
                        ((word >> 20) & 0x3FF) as u16,
                        ((word >> 30) & 0x3) as u16,
                    ];
                    for channel in channels {
                        out.extend_from_slice(&channel.to_le_bytes());
                    }
                }
                return Some((out, GL_RGBA_INTEGER, GL_UNSIGNED_SHORT));
            }
            let input_channels = if format.gl_format == GL_RED_INTEGER { 1 } else { 2 };
            let lane_bytes = pixel_size / input_channels;
            let mut out = Vec::with_capacity(count * lane_bytes * 4);
            for pixel in bytes.chunks_exact(pixel_size) {
                out.extend_from_slice(pixel);
                out.resize(out.len() + lane_bytes * (4 - input_channels), 0);
            }
            Some((out, GL_RGBA_INTEGER, format.gl_type))
        }
        _ => None,
    }
}

fn unpack_16bit_color(bits: u16, internal: Enum) -> [u8; 4] {
    match internal {
        // RGB565
        0x8D62 => [
            (((bits >> 11) & 0x1F) * 255 / 31) as u8,
            (((bits >> 5) & 0x3F) * 255 / 63) as u8,
            ((bits & 0x1F) * 255 / 31) as u8,
            255,
        ],
        // RGB5_A1
        0x8057 => [
            (((bits >> 11) & 0x1F) * 255 / 31) as u8,
            (((bits >> 6) & 0x1F) * 255 / 31) as u8,
            (((bits >> 1) & 0x1F) * 255 / 31) as u8,
            if bits & 1 != 0 { 255 } else { 0 },
        ],
        // RGBA4
        _ => [
            (((bits >> 12) & 0xF) * 17) as u8,
            (((bits >> 8) & 0xF) * 17) as u8,
            (((bits >> 4) & 0xF) * 17) as u8,
            ((bits & 0xF) * 17) as u8,
        ],
    }
}

fn decode_to_rgba_float(pixel: &[u8], pixel_size: usize, format: &PixelFormatInfo) -> [f32; 4] {
    match format.gl_internal {
        0x822D => [float_from_half(u16::from_le_bytes([pixel[0], pixel[1]])), 0.0, 0.0, 1.0],
        0x822F => [
            float_from_half(u16::from_le_bytes([pixel[0], pixel[1]])),
            float_from_half(u16::from_le_bytes([pixel[2], pixel[3]])),
            0.0,
            1.0,
        ],
        0x8059 => {
            let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            [
                (word & 0x3FF) as f32 / 1023.0,
                ((word >> 10) & 0x3FF) as f32 / 1023.0,
                ((word >> 20) & 0x3FF) as f32 / 1023.0,
                ((word >> 30) & 0x3) as f32 / 3.0,
            ]
        }
        // GL_R11F_G11F_B10F (RG11B10Float)
        0x8C3A => {
            let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            [
                decode_unsigned_float(word & 0x7FF, 6),
                decode_unsigned_float((word >> 11) & 0x7FF, 6),
                decode_unsigned_float((word >> 22) & 0x3FF, 5),
                1.0,
            ]
        }
        // GL_RGB9_E5 (RGB9E5Float)
        0x8C3D => {
            let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
            let shared_exponent = ((word >> 27) & 0x1F) as i32;
            let scale = 2.0f32.powi(shared_exponent - 24);
            [
                (word & 0x1FF) as f32 * scale,
                ((word >> 9) & 0x1FF) as f32 * scale,
                ((word >> 18) & 0x1FF) as f32 * scale,
                1.0,
            ]
        }
        _ => {
            let red = if format.gl_type == GL_SHORT {
                (f32::from(i16::from_le_bytes([pixel[0], pixel[1]])) / 32767.0).max(-1.0)
            } else {
                f32::from(u16::from_le_bytes([pixel[0], pixel[1]])) / 65535.0
            };
            let green = if pixel_size >= 4 {
                if format.gl_type == GL_SHORT {
                    (f32::from(i16::from_le_bytes([pixel[2], pixel[3]])) / 32767.0).max(-1.0)
                } else {
                    f32::from(u16::from_le_bytes([pixel[2], pixel[3]])) / 65535.0
                }
            } else {
                0.0
            };
            [red, green, 0.0, 1.0]
        }
    }
}

/// Decodes an unsigned mini-float (11-bit with 6 mantissa bits or 10-bit with 5 mantissa bits).
fn decode_unsigned_float(bits: u32, mantissa_bits: u32) -> f32 {
    let mantissa_mask = (1u32 << mantissa_bits) - 1;
    let exponent = (bits >> mantissa_bits) & 0x1F;
    let mantissa = bits & mantissa_mask;
    if exponent == 0 {
        if mantissa == 0 {
            0.0
        } else {
            (mantissa as f32) * 2.0f32.powi(-14 - mantissa_bits as i32)
        }
    } else if exponent == 31 {
        if mantissa == 0 {
            f32::INFINITY
        } else {
            f32::NAN
        }
    } else {
        let float_exponent = exponent + (127 - 15);
        let float_mantissa = mantissa << (23 - mantissa_bits);
        f32::from_bits((float_exponent << 23) | float_mantissa)
    }
}

/// Returns `(helper_name, glsl_helper_definition)` that clamps, quantizes, and masks unused
/// channels on `imageStore` writes when `original` is stored in a wider GLES image format.
pub(super) fn image_store_converter(original: Enum, stored: Enum) -> Option<(&'static str, &'static str)> {
    if original == stored {
        return None;
    }
    Some(match original {
        0x8229 | 0x8F94 | 0x822D => (
            "metal_mask_r_f",
            "vec4 metal_mask_r_f(vec4 v) { return vec4(v.x, 0.0, 0.0, 1.0); }\n",
        ),
        0x822B | 0x8F95 | 0x822F | 0x8230 => (
            "metal_mask_rg_f",
            "vec4 metal_mask_rg_f(vec4 v) { return vec4(v.xy, 0.0, 1.0); }\n",
        ),
        0x8232 | 0x8234 => (
            "metal_mask_r_u",
            "uvec4 metal_mask_r_u(uvec4 v) { return uvec4(v.x, 0u, 0u, 1u); }\n",
        ),
        0x8231 | 0x8233 => (
            "metal_mask_r_i",
            "ivec4 metal_mask_r_i(ivec4 v) { return ivec4(v.x, 0, 0, 1); }\n",
        ),
        0x8238 | 0x823A | 0x823C => (
            "metal_mask_rg_u",
            "uvec4 metal_mask_rg_u(uvec4 v) { return uvec4(v.xy, 0u, 1u); }\n",
        ),
        0x8237 | 0x8239 | 0x823B => (
            "metal_mask_rg_i",
            "ivec4 metal_mask_rg_i(ivec4 v) { return ivec4(v.xy, 0, 1); }\n",
        ),
        0x822A => (
            "metal_quant_r16u",
            "vec4 metal_quant_r16u(vec4 v) { return vec4(round(clamp(v.x, 0.0, 1.0) * 65535.0) / 65535.0, 0.0, 0.0, 1.0); }\n",
        ),
        0x8F98 => (
            "metal_quant_r16s",
            "vec4 metal_quant_r16s(vec4 v) { return vec4(round(clamp(v.x, -1.0, 1.0) * 32767.0) / 32767.0, 0.0, 0.0, 1.0); }\n",
        ),
        0x822C => (
            "metal_quant_rg16u",
            "vec4 metal_quant_rg16u(vec4 v) { return vec4(round(clamp(v.xy, 0.0, 1.0) * 65535.0) / 65535.0, 0.0, 1.0); }\n",
        ),
        0x8F99 => (
            "metal_quant_rg16s",
            "vec4 metal_quant_rg16s(vec4 v) { return vec4(round(clamp(v.xy, -1.0, 1.0) * 32767.0) / 32767.0, 0.0, 1.0); }\n",
        ),
        0x8059 => (
            "metal_quant_rgb10a2u",
            "vec4 metal_quant_rgb10a2u(vec4 v) { return vec4(round(clamp(v.rgb, 0.0, 1.0) * 1023.0) / 1023.0, round(clamp(v.a, 0.0, 1.0) * 3.0) / 3.0); }\n",
        ),
        0x906F => (
            "metal_quant_rgb10a2ui",
            "uvec4 metal_quant_rgb10a2ui(uvec4 v) { return uvec4(min(v.rgb, uvec3(1023u)), min(v.a, 3u)); }\n",
        ),
        0x8C3A => (
            "metal_quant_rg11b10f",
            "vec4 metal_quant_rg11b10f(vec4 v) { return vec4(clamp(v.rg, vec2(0.0), vec2(65024.0)), clamp(v.b, 0.0, 64512.0), 1.0); }\n",
        ),
        0x8C3D => (
            "metal_quant_rgb9e5",
            "vec4 metal_quant_rgb9e5(vec4 v) { return vec4(clamp(v.rgb, vec3(0.0), vec3(65408.0)), 1.0); }\n",
        ),
        0x8D62 => (
            "metal_quant_rgb565",
            "vec4 metal_quant_rgb565(vec4 v) { return vec4(round(clamp(v.r, 0.0, 1.0) * 31.0) / 31.0, round(clamp(v.g, 0.0, 1.0) * 63.0) / 63.0, round(clamp(v.b, 0.0, 1.0) * 31.0) / 31.0, 1.0); }\n",
        ),
        0x8057 => (
            "metal_quant_rgb5a1",
            "vec4 metal_quant_rgb5a1(vec4 v) { return vec4(round(clamp(v.rgb, 0.0, 1.0) * 31.0) / 31.0, step(0.5, v.a)); }\n",
        ),
        0x8056 => (
            "metal_quant_rgba4",
            "vec4 metal_quant_rgba4(vec4 v) { return round(clamp(v, 0.0, 1.0) * 15.0) / 15.0; }\n",
        ),
        _ => return None,
    })
}

/// Wraps the value argument of every `imageStore(image_name, coord, value)` call in `source`
/// with `converter(value)` so stores obey the original Metal pixel format's conversion rules.
pub(super) fn wrap_image_stores(source: &str, image_name: &str, converter: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = String::with_capacity(source.len() + 64);
    let mut cursor = 0usize;
    while let Some(offset) = source[cursor..].find("imageStore(") {
        let call_start = cursor + offset;
        let is_word_before =
            call_start > 0 && (bytes[call_start - 1].is_ascii_alphanumeric() || bytes[call_start - 1] == b'_');
        let args_start = call_start + "imageStore(".len();
        if is_word_before {
            output.push_str(&source[cursor..args_start]);
            cursor = args_start;
            continue;
        }
        let mut depth = 1usize;
        let mut index = args_start;
        let mut commas = Vec::new();
        while index < bytes.len() && depth > 0 {
            match bytes[index] {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                b',' if depth == 1 => commas.push(index),
                _ => {}
            }
            index += 1;
        }
        if depth == 0 && commas.len() == 2 && source[args_start..commas[0]].trim() == image_name {
            let value_start = commas[1] + 1;
            let value = source[value_start..index].trim();
            output.push_str(&source[cursor..value_start]);
            output.push(' ');
            output.push_str(converter);
            output.push('(');
            output.push_str(value);
            output.push(')');
            cursor = index;
        } else {
            output.push_str(&source[cursor..args_start]);
            cursor = args_start;
        }
    }
    output.push_str(&source[cursor..]);
    output
}

/// Quantizes a float clear color to the original Metal format when stored in a wider substitute.
pub(super) fn quantize_clear_float(original: Enum, stored: Enum, color: [f32; 4]) -> [f32; 4] {
    if original == stored {
        return color;
    }
    let unorm = |value: f32, max: f32| (value.clamp(0.0, 1.0) * max).round() / max;
    let snorm = |value: f32, max: f32| (value.clamp(-1.0, 1.0) * max).round() / max;
    match original {
        0x8229 => [unorm(color[0], 255.0), 0.0, 0.0, 1.0],
        0x8F94 => [snorm(color[0], 127.0), 0.0, 0.0, 1.0],
        0x822D => [color[0], 0.0, 0.0, 1.0],
        0x822B => [unorm(color[0], 255.0), unorm(color[1], 255.0), 0.0, 1.0],
        0x8F95 => [snorm(color[0], 127.0), snorm(color[1], 127.0), 0.0, 1.0],
        0x822F | 0x8230 => [color[0], color[1], 0.0, 1.0],
        0x822A => [unorm(color[0], 65535.0), 0.0, 0.0, 1.0],
        0x8F98 => [snorm(color[0], 32767.0), 0.0, 0.0, 1.0],
        0x822C => [unorm(color[0], 65535.0), unorm(color[1], 65535.0), 0.0, 1.0],
        0x8F99 => [snorm(color[0], 32767.0), snorm(color[1], 32767.0), 0.0, 1.0],
        0x8059 => [
            unorm(color[0], 1023.0),
            unorm(color[1], 1023.0),
            unorm(color[2], 1023.0),
            unorm(color[3], 3.0),
        ],
        0x8C3A => [
            color[0].clamp(0.0, 65024.0),
            color[1].clamp(0.0, 65024.0),
            color[2].clamp(0.0, 64512.0),
            1.0,
        ],
        0x8C3D => [
            color[0].clamp(0.0, 65408.0),
            color[1].clamp(0.0, 65408.0),
            color[2].clamp(0.0, 65408.0),
            1.0,
        ],
        0x8D62 => [unorm(color[0], 31.0), unorm(color[1], 63.0), unorm(color[2], 31.0), 1.0],
        0x8057 => [
            unorm(color[0], 31.0),
            unorm(color[1], 31.0),
            unorm(color[2], 31.0),
            if color[3] >= 0.5 { 1.0 } else { 0.0 },
        ],
        0x8056 => [
            unorm(color[0], 15.0),
            unorm(color[1], 15.0),
            unorm(color[2], 15.0),
            unorm(color[3], 15.0),
        ],
        _ => color,
    }
}
