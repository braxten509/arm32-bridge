//! Pictures as plain red, green, blue and alpha, read from and written to any pixel buffer format.
//!
//! Used by the video converters, encoders and processors of this folder and by
//! `crate::apple::media::video_assets`. Uses `crate::apple::media::core_video`.
//!
//! Main parts, in order: `Picture`, reading and writing buffers, the YCbCr formulas, resizing,
//! turning, and blending.

use crate::apple::media::core_video::{
    buffer_of, with_locked_pixels, PixelBuffer, FORMAT_565, FORMAT_ARGB, FORMAT_BGRA, FORMAT_LUMA8, FORMAT_RGB24,
    FORMAT_RGBA, FORMAT_YUV420_FULL_RANGE, FORMAT_YUV420_VIDEO_RANGE,
};
use crate::apple_objects::runtime::Id;

/// Four bytes a pixel, rows from the top with no padding.
#[derive(Clone)]
pub(crate) struct Picture {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) rgba: Vec<u8>,
}

/// The planes of a 4:2:0 picture with the colour halved in both directions.
pub(crate) struct Planes {
    pub(crate) luma: Vec<u8>,
    pub(crate) blue: Vec<u8>,
    pub(crate) red: Vec<u8>,
}

impl Picture {
    pub(crate) fn new(width: usize, height: usize) -> Picture {
        Picture {
            width,
            height,
            rgba: vec![0; width * height * 4],
        }
    }

    pub(crate) fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let at = (y * self.width + x) * 4;
        [self.rgba[at], self.rgba[at + 1], self.rgba[at + 2], self.rgba[at + 3]]
    }

    pub(crate) fn set_pixel(&mut self, x: usize, y: usize, color: [u8; 4]) {
        let at = (y * self.width + x) * 4;
        self.rgba[at..at + 4].copy_from_slice(&color);
    }

    /// The brightness of every pixel, by the sharper (BT.709) weights.
    pub(crate) fn brightness(&self) -> Vec<u8> {
        self.rgba
            .chunks_exact(4)
            .map(|pixel| {
                let sum = 54 * u32::from(pixel[0]) + 183 * u32::from(pixel[1]) + 19 * u32::from(pixel[2]);
                (sum >> 8) as u8
            })
            .collect()
    }
}

/// How brightness and colour are told apart in a YCbCr buffer.
#[derive(Clone, Copy)]
struct Weights {
    red: f32,
    blue: f32,
    full: bool,
}

/// Large pictures use the BT.709 weights and small ones BT.601, as video does.
fn weights(height: usize, format: u32) -> Weights {
    let (red, blue) = if height >= 720 {
        (0.2126, 0.0722)
    } else {
        (0.299, 0.114)
    };
    Weights {
        red,
        blue,
        full: format == FORMAT_YUV420_FULL_RANGE,
    }
}

fn to_byte(value: f32) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn rgb_of(weights: Weights, luma: u8, blue: u8, red: u8) -> [u8; 4] {
    let green_weight = 1.0 - weights.red - weights.blue;
    let (luma, blue, red) = if weights.full {
        (f32::from(luma), f32::from(blue) - 128.0, f32::from(red) - 128.0)
    } else {
        (
            (f32::from(luma) - 16.0) * 255.0 / 219.0,
            (f32::from(blue) - 128.0) * 255.0 / 224.0,
            (f32::from(red) - 128.0) * 255.0 / 224.0,
        )
    };
    let out_red = luma + 2.0 * (1.0 - weights.red) * red;
    let out_blue = luma + 2.0 * (1.0 - weights.blue) * blue;
    let out_green = (luma - weights.red * out_red - weights.blue * out_blue) / green_weight;
    [to_byte(out_red), to_byte(out_green), to_byte(out_blue), 255]
}

fn luma_of(weights: Weights, color: [u8; 4]) -> f32 {
    let green = 1.0 - weights.red - weights.blue;
    weights.red * f32::from(color[0]) + green * f32::from(color[1]) + weights.blue * f32::from(color[2])
}

/// Splits a picture into 4:2:0 planes for `format` (one of the two 420 formats).
pub(crate) fn planes(picture: &Picture, format: u32) -> Planes {
    let (width, height) = (picture.width, picture.height);
    let weights = weights(height, format);
    let (half_width, half_height) = (width.div_ceil(2), height.div_ceil(2));
    let mut made = Planes {
        luma: vec![0; width * height],
        blue: vec![128; half_width * half_height],
        red: vec![128; half_width * half_height],
    };
    let (luma_scale, luma_base, color_scale) = if weights.full {
        (1.0, 0.0, 1.0)
    } else {
        (219.0 / 255.0, 16.0, 224.0 / 255.0)
    };
    for y in 0..height {
        for x in 0..width {
            made.luma[y * width + x] = to_byte(luma_of(weights, picture.pixel(x, y)) * luma_scale + luma_base);
        }
    }
    for y in 0..half_height {
        for x in 0..half_width {
            let mut sum = [0.0f32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let pixel = picture.pixel((x * 2 + dx).min(width - 1), (y * 2 + dy).min(height - 1));
                sum[0] += f32::from(pixel[0]);
                sum[1] += f32::from(pixel[1]);
                sum[2] += f32::from(pixel[2]);
            }
            let mean = [to_byte(sum[0] / 4.0), to_byte(sum[1] / 4.0), to_byte(sum[2] / 4.0), 255];
            let luma = luma_of(weights, mean);
            let blue = (f32::from(mean[2]) - luma) / (2.0 * (1.0 - weights.blue));
            let red = (f32::from(mean[0]) - luma) / (2.0 * (1.0 - weights.red));
            made.blue[y * half_width + x] = to_byte(blue * color_scale + 128.0);
            made.red[y * half_width + x] = to_byte(red * color_scale + 128.0);
        }
    }
    made
}

fn unpack(buffer: &PixelBuffer) -> Option<Picture> {
    let (width, height) = (buffer.width, buffer.height);
    let mut picture = Picture::new(width, height);
    let bytes = buffer.bytes();
    let first = *buffer.planes.first()?;
    if matches!(buffer.format, FORMAT_YUV420_VIDEO_RANGE | FORMAT_YUV420_FULL_RANGE) {
        let chroma = *buffer.planes.get(1)?;
        let weights = weights(height, buffer.format);
        for y in 0..height {
            for x in 0..width {
                let luma = *bytes.get(first.offset + y * first.stride + x)?;
                let at = chroma.offset + (y / 2) * chroma.stride + (x / 2) * 2;
                picture.set_pixel(x, y, rgb_of(weights, luma, *bytes.get(at)?, *bytes.get(at + 1)?));
            }
        }
        return Some(picture);
    }
    for y in 0..height {
        for x in 0..width {
            let at = first.offset + y * first.stride + x * first.bytes_per_pixel;
            let pixel = bytes.get(at..at + first.bytes_per_pixel)?;
            let color = match buffer.format {
                FORMAT_BGRA => [pixel[2], pixel[1], pixel[0], pixel[3]],
                FORMAT_RGBA => [pixel[0], pixel[1], pixel[2], pixel[3]],
                FORMAT_ARGB => [pixel[1], pixel[2], pixel[3], pixel[0]],
                FORMAT_RGB24 => [pixel[0], pixel[1], pixel[2], 255],
                FORMAT_LUMA8 => [pixel[0], pixel[0], pixel[0], 255],
                FORMAT_565 => {
                    let value = u16::from_le_bytes([pixel[0], pixel[1]]);
                    let widen = |part: u16, bits: u32| (u32::from(part) * 255 / ((1 << bits) - 1)) as u8;
                    [
                        widen(value >> 11, 5),
                        widen((value >> 5) & 0x3F, 6),
                        widen(value & 0x1F, 5),
                        255,
                    ]
                }
                _ => return None,
            };
            picture.set_pixel(x, y, color);
        }
    }
    Some(picture)
}

fn pack(picture: &Picture, buffer: &mut PixelBuffer) -> bool {
    let (width, height, format) = (buffer.width, buffer.height, buffer.format);
    if (picture.width, picture.height) != (width, height) {
        return pack(&resized(picture, width, height), buffer);
    }
    let layout = buffer.planes.clone();
    let Some(&first) = layout.first() else {
        return false;
    };
    let yuv = matches!(format, FORMAT_YUV420_VIDEO_RANGE | FORMAT_YUV420_FULL_RANGE);
    let split = yuv.then(|| planes(picture, format));
    let bytes = buffer.bytes_mut();
    if let (Some(split), Some(&chroma)) = (split, layout.get(1)) {
        for y in 0..height {
            let at = first.offset + y * first.stride;
            let Some(row) = bytes.get_mut(at..at + width) else {
                return false;
            };
            row.copy_from_slice(&split.luma[y * width..(y + 1) * width]);
        }
        let half = width.div_ceil(2);
        for y in 0..height.div_ceil(2) {
            for x in 0..half {
                let at = chroma.offset + y * chroma.stride + x * 2;
                let Some(pair) = bytes.get_mut(at..at + 2) else {
                    return false;
                };
                pair.copy_from_slice(&[split.blue[y * half + x], split.red[y * half + x]]);
            }
        }
        return true;
    }
    for y in 0..height {
        for x in 0..width {
            let [red, green, blue, alpha] = picture.pixel(x, y);
            let at = first.offset + y * first.stride + x * first.bytes_per_pixel;
            let Some(place) = bytes.get_mut(at..at + first.bytes_per_pixel) else {
                return false;
            };
            match format {
                FORMAT_BGRA => place.copy_from_slice(&[blue, green, red, alpha]),
                FORMAT_RGBA => place.copy_from_slice(&[red, green, blue, alpha]),
                FORMAT_ARGB => place.copy_from_slice(&[alpha, red, green, blue]),
                FORMAT_RGB24 => place.copy_from_slice(&[red, green, blue]),
                FORMAT_LUMA8 => place[0] = picture.brightness_at(x, y),
                FORMAT_565 => {
                    let value = (u16::from(red >> 3) << 11) | (u16::from(green >> 2) << 5) | u16::from(blue >> 3);
                    place.copy_from_slice(&value.to_le_bytes());
                }
                _ => return false,
            }
        }
    }
    true
}

impl Picture {
    fn brightness_at(&self, x: usize, y: usize) -> u8 {
        let [red, green, blue, _] = self.pixel(x, y);
        ((54 * u32::from(red) + 183 * u32::from(green) + 19 * u32::from(blue)) >> 8) as u8
    }
}

/// The picture a `CVPixelBuffer` holds.
pub(crate) fn read(object: Id) -> Option<Picture> {
    buffer_of(object)?;
    with_locked_pixels(object, true, |buffer| unpack(buffer)).flatten()
}

/// Writes `picture` into a `CVPixelBuffer`, resized to it.
pub(crate) fn write(picture: &Picture, object: Id) -> bool {
    buffer_of(object).is_some() && with_locked_pixels(object, false, |buffer| pack(picture, buffer)) == Some(true)
}

/// Resizes by blending the four nearest pixels.
pub(crate) fn resized(picture: &Picture, width: usize, height: usize) -> Picture {
    let mut made = Picture::new(width, height);
    if picture.width == 0 || picture.height == 0 {
        return made;
    }
    let step = |from: usize, to: usize| from as f32 / to.max(1) as f32;
    let (step_x, step_y) = (step(picture.width, width), step(picture.height, height));
    for y in 0..height {
        for x in 0..width {
            let at_x = ((x as f32 + 0.5) * step_x - 0.5).max(0.0);
            let at_y = ((y as f32 + 0.5) * step_y - 0.5).max(0.0);
            made.set_pixel(x, y, sample(picture, at_x, at_y));
        }
    }
    made
}

/// The colour at a place between pixels; places outside take the edge's colour.
pub(crate) fn sample(picture: &Picture, x: f32, y: f32) -> [u8; 4] {
    let x = x.clamp(0.0, (picture.width - 1) as f32);
    let y = y.clamp(0.0, (picture.height - 1) as f32);
    let (left, top) = (x as usize, y as usize);
    let (right, bottom) = ((left + 1).min(picture.width - 1), (top + 1).min(picture.height - 1));
    let (part_x, part_y) = (x - left as f32, y - top as f32);
    let corners = [
        (picture.pixel(left, top), (1.0 - part_x) * (1.0 - part_y)),
        (picture.pixel(right, top), part_x * (1.0 - part_y)),
        (picture.pixel(left, bottom), (1.0 - part_x) * part_y),
        (picture.pixel(right, bottom), part_x * part_y),
    ];
    let mut color = [0; 4];
    for (channel, place) in color.iter_mut().enumerate() {
        *place = to_byte(
            corners
                .iter()
                .map(|(pixel, weight)| f32::from(pixel[channel]) * weight)
                .sum(),
        );
    }
    color
}

/// Turns clockwise by `quarters` quarter turns, then mirrors as asked.
pub(crate) fn turned(picture: &Picture, quarters: u32, mirror_across: bool, mirror_down: bool) -> Picture {
    let (width, height) = (picture.width, picture.height);
    let sideways = quarters % 2 == 1;
    let mut made = if sideways {
        Picture::new(height, width)
    } else {
        Picture::new(width, height)
    };
    for y in 0..made.height {
        for x in 0..made.width {
            let across = if mirror_across { made.width - 1 - x } else { x };
            let down = if mirror_down { made.height - 1 - y } else { y };
            let (from_x, from_y) = match quarters % 4 {
                0 => (across, down),
                1 => (down, height - 1 - across),
                2 => (width - 1 - across, height - 1 - down),
                _ => (width - 1 - down, across),
            };
            made.set_pixel(x, y, picture.pixel(from_x, from_y));
        }
    }
    made
}
