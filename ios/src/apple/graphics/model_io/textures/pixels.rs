//! A texture's numbers in each channel encoding.
//!
//! Used by `super` (`textures`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

/// Returns a cloned snapshot of an `MDLTexture`'s pixels and metadata (used by `MTKTextureLoader`).
pub(crate) fn texture_snapshot(texture: Id) -> Option<TextureState> {
    TEXTURES.read(texture, Clone::clone)
}

/// Bytes per single channel for an `MDLTextureChannelEncoding`.
pub(crate) fn encoding_channel_bytes(encoding: isize) -> usize {
    match encoding {
        ENCODING_UINT8 => 1,
        ENCODING_UINT16 | ENCODING_FLOAT16 => 2,
        ENCODING_UINT24 => 3,
        ENCODING_UINT32 | ENCODING_FLOAT32 => 4,
        _ => 1,
    }
}

/// Converts a `TextureState` to tightly packed RGBA8 bytes (top-left origin).
pub(crate) fn texture_as_rgba8(state: &TextureState) -> Vec<u8> {
    let pixel_count = state.width * state.height;
    let mut output = vec![255u8; pixel_count * 4];
    let stride = state
        .row_stride
        .unsigned_abs()
        .max(state.width * state.channel_count * encoding_channel_bytes(state.channel_encoding));
    let channel_bytes = encoding_channel_bytes(state.channel_encoding);
    let pixel_bytes = state.channel_count * channel_bytes;
    for row in 0..state.height {
        for column in 0..state.width {
            let source_offset = row * stride + column * pixel_bytes;
            let target_offset = (row * state.width + column) * 4;
            let mut channels = [0.0f32, 0.0, 0.0, 1.0];
            for (channel, slot) in channels.iter_mut().enumerate().take(state.channel_count.min(4)) {
                *slot = read_encoded_channel(
                    &state.pixels,
                    source_offset + channel * channel_bytes,
                    state.channel_encoding,
                );
            }
            if state.channel_count == 1 {
                channels[1] = channels[0];
                channels[2] = channels[0];
            } else if state.channel_count == 2 {
                channels[3] = channels[1];
                channels[1] = channels[0];
                channels[2] = channels[0];
            }
            for lane in 0..4 {
                output[target_offset + lane] = (channels[lane].clamp(0.0, 1.0) * 255.0).round() as u8;
            }
        }
    }
    output
}

pub(super) fn read_encoded_channel(bytes: &[u8], offset: usize, encoding: isize) -> f32 {
    match encoding {
        ENCODING_UINT8 => f32::from(bytes.get(offset).copied().unwrap_or(0)) / 255.0,
        ENCODING_UINT16 => {
            if offset + 2 <= bytes.len() {
                f32::from(u16::from_le_bytes([bytes[offset], bytes[offset + 1]])) / 65535.0
            } else {
                0.0
            }
        }
        ENCODING_FLOAT16 => {
            if offset + 2 <= bytes.len() {
                half_to_f32(u16::from_le_bytes([bytes[offset], bytes[offset + 1]]))
            } else {
                0.0
            }
        }
        ENCODING_FLOAT32 => {
            if offset + 4 <= bytes.len() {
                f32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]])
            } else {
                0.0
            }
        }
        _ => f32::from(bytes.get(offset).copied().unwrap_or(0)) / 255.0,
    }
}

pub(super) fn write_encoded_channel(output: &mut Vec<u8>, value: f32, encoding: isize) {
    match encoding {
        ENCODING_UINT16 => {
            let scaled = (value.clamp(0.0, 1.0) * 65535.0).round() as u16;
            output.extend_from_slice(&scaled.to_le_bytes());
        }
        ENCODING_FLOAT16 => output.extend_from_slice(&f32_to_half(value).to_le_bytes()),
        ENCODING_FLOAT32 => output.extend_from_slice(&value.to_le_bytes()),
        _ => output.push((value.clamp(0.0, 1.0) * 255.0).round() as u8),
    }
}

pub(super) fn encode_rgba_pixels(rgba_floats: &[[f32; 4]], channel_count: usize, encoding: isize) -> Vec<u8> {
    let channel_bytes = encoding_channel_bytes(encoding);
    let mut bytes = Vec::with_capacity(rgba_floats.len() * channel_count * channel_bytes);
    for pixel in rgba_floats {
        for &lane in pixel.iter().take(channel_count) {
            write_encoded_channel(&mut bytes, lane, encoding);
        }
    }
    bytes
}

#[allow(clippy::too_many_arguments)]
pub(super) fn store_generated_texture(
    this: Id,
    name: Id,
    width: usize,
    height: usize,
    channel_count: usize,
    encoding: isize,
    is_cube: bool,
    rgba_floats: &[[f32; 4]],
) {
    texture_set_name(this, 0, name);
    let channels = channel_count.clamp(1, 4);
    let encoded = encode_rgba_pixels(rgba_floats, channels, encoding);
    let row_stride = (width * channels * encoding_channel_bytes(encoding)) as isize;
    TEXTURES.set(
        this,
        TextureState {
            width,
            height,
            channel_count: channels,
            channel_encoding: encoding,
            row_stride,
            is_cube,
            has_alpha: channels == 4 || channels == 2,
            pixels: encoded,
        },
    );
}

pub(super) fn flip_rows(bytes: &[u8], height: usize, row_stride: usize) -> Vec<u8> {
    if height == 0 || row_stride == 0 {
        return bytes.to_vec();
    }
    let mut flipped = vec![0u8; height * row_stride];
    for row in 0..height {
        let source_start = row * row_stride;
        let target_start = (height - 1 - row) * row_stride;
        if source_start + row_stride <= bytes.len() {
            flipped[target_start..target_start + row_stride]
                .copy_from_slice(&bytes[source_start..source_start + row_stride]);
        }
    }
    flipped
}

/// Converts a `CGColorRef` (or falls back to a default RGBA) into four `[0, 1]` floats.
pub(crate) fn cg_color_to_rgba(color: Id, fallback: [f32; 4]) -> [f32; 4] {
    if color == 0 {
        return fallback;
    }
    if let Some(rgba) = drawing::color_rgba(color) {
        return [rgba[0] as f32, rgba[1] as f32, rgba[2] as f32, rgba[3] as f32];
    }
    fallback
}

/// Converts Kelvin color temperature (1000K..40000K) to RGB.
pub(crate) fn kelvin_to_rgb(kelvin: f32) -> [f32; 3] {
    let temperature = kelvin.clamp(1000.0, 40000.0) / 100.0;
    let red = if temperature <= 66.0 {
        1.0
    } else {
        (329.698_73 * (temperature - 60.0).powf(-0.133_204_76) / 255.0).clamp(0.0, 1.0)
    };
    let green = if temperature <= 66.0 {
        ((99.470_8 * temperature.ln() - 161.119_57) / 255.0).clamp(0.0, 1.0)
    } else {
        (288.122_16 * (temperature - 60.0).powf(-0.075_514_85) / 255.0).clamp(0.0, 1.0)
    };
    let blue = if temperature >= 66.0 {
        1.0
    } else if temperature <= 19.0 {
        0.0
    } else {
        ((138.517_73 * (temperature - 10.0).ln() - 305.044_8) / 255.0).clamp(0.0, 1.0)
    };
    [red, green, blue]
}

// ----- MDLTexture handlers -----
