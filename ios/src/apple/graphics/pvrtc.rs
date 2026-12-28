//! PVRTC1 texture decoding (2 and 4 bits per pixel) for chips without PowerVR support.
//!
//! Used by `super::opengl` when uploading compressed PVRTC textures on devices lacking the hardware
//! extension. Uses `crate::apple::core_data::workers` to decode large textures across CPU cores.
//!
//! Main parts, in order: parallel-split threshold constant, internal block types (`Pixel`, `Word`,
//! `Grid`), public entry points (`size`, `decode`), private decoder helpers (`decode_on`, `twiddle`,
//! `decode_words`, modulation and interpolation helpers), and unit tests.
//!
//! Ported from Imagination Technologies' `PVRTDecompress.cpp` (PowerVR SDK), Copyright (c)
//! Imagination Technologies Ltd., released under the MIT License:
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated
//! documentation files (the "Software"), to deal in the Software without restriction, including without limitation
//! the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and
//! to permit persons to whom the Software is furnished to do so, subject to the following conditions:
//!
//! The above copyright notice and this permission notice shall be included in all copies or substantial portions of
//! the Software.
//!
//! THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO
//! THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT.
//!
//! IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
//! IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE
//! OR OTHER DEALINGS IN THE SOFTWARE.

use crate::apple::core_data::workers;

/// Pixel threshold below which splitting decoding across threads costs more than it saves.
const SPLIT_FROM: u32 = 128 * 128;

#[derive(Clone, Copy, Default)]
struct Pixel {
    red: i32,
    green: i32,
    blue: i32,
    alpha: i32,
}

#[derive(Clone, Copy)]
struct Word {
    modulation: u32,
    color: u32,
}

type Grid = [[i32; 8]; 16];

/// Returns the byte length of a PVRTC1 image of `width` by `height` pixels.
pub fn size(width: u32, height: u32, two_bits: bool) -> usize {
    let (width, height) = if two_bits {
        (width.max(16), height.max(8))
    } else {
        (width.max(8), height.max(8))
    };
    (width as usize * height as usize) / if two_bits { 4 } else { 2 }
}

/// Decodes a power-of-two PVRTC1 texture into top-to-bottom RGBA bytes, using multiple cores if large.
pub fn decode(data: &[u8], width: u32, height: u32, two_bits: bool) -> Option<Vec<u8>> {
    let cores = if width * height < SPLIT_FROM {
        1
    } else {
        workers::cores()
    };
    decode_on(data, width, height, two_bits, cores)
}

/// Decodes a PVRTC1 texture across `cores` worker threads.
fn decode_on(data: &[u8], width: u32, height: u32, two_bits: bool, cores: usize) -> Option<Vec<u8>> {
    if !width.is_power_of_two() || !height.is_power_of_two() || data.len() < size(width, height, two_bits) {
        return None;
    }
    let bits_per_pixel = if two_bits { 2 } else { 4 };
    let true_width = width.max(if two_bits { 16 } else { 8 });
    let true_height = height.max(8);
    let word_width: u32 = if two_bits { 8 } else { 4 };
    let word_height: u32 = 4;
    let words_x = true_width / word_width;
    let words_y = true_height / word_height;
    let word_at = |x: u32, y: u32| {
        let index = twiddle(words_x, words_y, x, y) as usize * 8;
        Word {
            modulation: u32::from_le_bytes(data[index..index + 4].try_into().unwrap()),
            color: u32::from_le_bytes(data[index + 4..index + 8].try_into().unwrap()),
        }
    };
    let wrap = |count: u32, value: i64| ((value + count as i64) % count as i64) as u32;
    let (word_width_usize, word_height_usize, true_width_usize) =
        (word_width as usize, word_height as usize, true_width as usize);
    // Each row of words `word_y` (from -1) decodes the lower half of word
    // row `word_y` (`top`) and the upper half of the next one (`bottom`),
    // wrapping around; no two rows write the same pixels.
    let band = |word_y: i64, top: &mut [[u8; 4]], bottom: &mut [[u8; 4]]| {
        let mut pixels = [[0u8; 4]; 32];
        for word_x in -1..(words_x as i64 - 1) {
            let top_left = (wrap(words_x, word_x), wrap(words_y, word_y));
            let top_right = (wrap(words_x, word_x + 1), wrap(words_y, word_y));
            let bottom_left = (wrap(words_x, word_x), wrap(words_y, word_y + 1));
            let bottom_right = (wrap(words_x, word_x + 1), wrap(words_y, word_y + 1));
            decode_words(
                word_at(top_left.0, top_left.1),
                word_at(top_right.0, top_right.1),
                word_at(bottom_left.0, bottom_left.1),
                word_at(bottom_right.0, bottom_right.1),
                &mut pixels,
                bits_per_pixel,
            );
            let (left, right) = (
                top_left.0 as usize * word_width_usize,
                top_right.0 as usize * word_width_usize,
            );
            for y in 0..word_height_usize / 2 {
                for x in 0..word_width_usize / 2 {
                    top[y * true_width_usize + left + x + word_width_usize / 2] = pixels[y * word_width_usize + x];
                    top[y * true_width_usize + right + x] = pixels[y * word_width_usize + x + word_width_usize / 2];
                    bottom[y * true_width_usize + left + x + word_width_usize / 2] =
                        pixels[(y + word_height_usize / 2) * word_width_usize + x];
                    bottom[y * true_width_usize + right + x] =
                        pixels[(y + word_height_usize / 2) * word_width_usize + x + word_width_usize / 2];
                }
            }
        }
    };
    let mut output = vec![[0u8; 4]; (true_width * true_height) as usize];
    let half = word_height_usize / 2 * true_width_usize;
    let (first, rest) = output.split_at_mut(half);
    let (middle, last) = rest.split_at_mut(rest.len() - half);
    let mut bands = vec![(-1i64, last, first)];
    for (word_y, rows) in middle.chunks_mut(2 * half).enumerate() {
        let (top, bottom) = rows.split_at_mut(half);
        bands.push((word_y as i64, top, bottom));
    }
    if cores <= 1 {
        for (word_y, top, bottom) in bands {
            band(word_y, top, bottom);
        }
    } else {
        workers::split(&mut bands, cores, &|group| {
            for (word_y, top, bottom) in group {
                band(*word_y, top, bottom);
            }
        });
    }
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height as usize {
        for x in 0..width as usize {
            rgba.extend_from_slice(&output[y * true_width_usize + x]);
        }
    }
    Some(rgba)
}

/// Computes the position of a block in PVRTC's interleaved ("twiddled") Morton block order.
fn twiddle(x_size: u32, y_size: u32, x: u32, y: u32) -> u32 {
    let (min_dimension, mut max_value) = if y_size < x_size { (y_size, x) } else { (x_size, y) };
    let mut twiddled = 0;
    let mut source_bit = 1;
    let mut target_bit = 1;
    let mut shift = 0;
    while source_bit < min_dimension {
        if y & source_bit != 0 {
            twiddled |= target_bit;
        }
        if x & source_bit != 0 {
            twiddled |= target_bit << 1;
        }
        source_bit <<= 1;
        target_bit <<= 2;
        shift += 1;
    }
    max_value >>= shift;
    twiddled | (max_value << (2 * shift))
}

fn decode_words(
    top_left: Word,
    top_right: Word,
    bottom_left: Word,
    bottom_right: Word,
    output: &mut [[u8; 4]; 32],
    bits_per_pixel: u32,
) {
    let mut values: Grid = [[0; 8]; 16];
    let mut modes: Grid = [[0; 8]; 16];
    let mut upscaled_first = [Pixel::default(); 32];
    let mut upscaled_second = [Pixel::default(); 32];
    let word_width: usize = if bits_per_pixel == 2 { 8 } else { 4 };
    let word_height: usize = 4;
    unpack_modulations(top_left, 0, 0, &mut values, &mut modes, bits_per_pixel);
    unpack_modulations(top_right, word_width, 0, &mut values, &mut modes, bits_per_pixel);
    unpack_modulations(bottom_left, 0, word_height, &mut values, &mut modes, bits_per_pixel);
    unpack_modulations(
        bottom_right,
        word_width,
        word_height,
        &mut values,
        &mut modes,
        bits_per_pixel,
    );
    interpolate(
        first_color(top_left.color),
        first_color(top_right.color),
        first_color(bottom_left.color),
        first_color(bottom_right.color),
        &mut upscaled_first,
        bits_per_pixel,
    );
    interpolate(
        second_color(top_left.color),
        second_color(top_right.color),
        second_color(bottom_left.color),
        second_color(bottom_right.color),
        &mut upscaled_second,
        bits_per_pixel,
    );
    for y in 0..word_height {
        for x in 0..word_width {
            let mut modulation =
                modulation_value(&values, &modes, x + word_width / 2, y + word_height / 2, bits_per_pixel);
            let punch_through = modulation > 10;
            if punch_through {
                modulation -= 10;
            }
            let first = upscaled_first[y * word_width + x];
            let second = upscaled_second[y * word_width + x];
            let mix = |first_channel: i32, second_channel: i32| {
                (first_channel * (8 - modulation) + second_channel * modulation) / 8
            };
            let pixel = [
                mix(first.red, second.red) as u8,
                mix(first.green, second.green) as u8,
                mix(first.blue, second.blue) as u8,
                if punch_through {
                    0
                } else {
                    mix(first.alpha, second.alpha) as u8
                },
            ];
            let index = if bits_per_pixel == 2 {
                y * word_width + x
            } else {
                y + x * word_height
            };
            output[index] = pixel;
        }
    }
}

fn unpack_modulations(
    word: Word,
    offset_x: usize,
    offset_y: usize,
    values: &mut Grid,
    modes: &mut Grid,
    bits_per_pixel: u32,
) {
    let mut mode = word.color & 1;
    let mut bits = word.modulation;
    if bits_per_pixel == 2 {
        if mode != 0 {
            if bits & 1 != 0 {
                mode = if bits & (1 << 20) != 0 { 3 } else { 2 };
                if bits & (1 << 21) != 0 {
                    bits |= 1 << 20;
                } else {
                    bits &= !(1 << 20);
                }
            }
            if bits & 2 != 0 {
                bits |= 1;
            } else {
                bits &= !1;
            }
            for y in 0..4 {
                for x in 0..8 {
                    modes[x + offset_x][y + offset_y] = mode as i32;
                    if (x ^ y) & 1 == 0 {
                        values[x + offset_x][y + offset_y] = (bits & 3) as i32;
                        bits >>= 2;
                    }
                }
            }
        } else {
            for y in 0..4 {
                for x in 0..8 {
                    modes[x + offset_x][y + offset_y] = mode as i32;
                    values[x + offset_x][y + offset_y] = if bits & 1 != 0 { 3 } else { 0 };
                    bits >>= 1;
                }
            }
        }
    } else if mode != 0 {
        for y in 0..4 {
            for x in 0..4 {
                values[y + offset_y][x + offset_x] = match bits & 3 {
                    1 => 4,
                    2 => 14, // +10: punch-through alpha
                    3 => 8,
                    code => code as i32,
                };
                bits >>= 2;
            }
        }
    } else {
        for y in 0..4 {
            for x in 0..4 {
                let mut value = (bits & 3) as i32 * 3;
                if value > 3 {
                    value -= 1;
                }
                values[y + offset_y][x + offset_x] = value;
                bits >>= 2;
            }
        }
    }
}

fn modulation_value(values: &Grid, modes: &Grid, x: usize, y: usize, bits_per_pixel: u32) -> i32 {
    const REPEAT: [i32; 4] = [0, 3, 5, 8];
    if bits_per_pixel != 2 {
        return values[x][y];
    }
    let at = |x: usize, y: usize| REPEAT[values[x][y] as usize];
    if modes[x][y] == 0 || (x ^ y) & 1 == 0 {
        at(x, y)
    } else if modes[x][y] == 1 {
        (at(x, y - 1) + at(x, y + 1) + at(x - 1, y) + at(x + 1, y) + 2) / 4
    } else if modes[x][y] == 2 {
        (at(x - 1, y) + at(x + 1, y) + 1) / 2
    } else {
        (at(x, y - 1) + at(x, y + 1) + 1) / 2
    }
}

fn interpolate(
    top_left: Pixel,
    top_right: Pixel,
    bottom_left: Pixel,
    bottom_right: Pixel,
    output: &mut [Pixel; 32],
    bits_per_pixel: u32,
) {
    let word_width: usize = if bits_per_pixel == 2 { 8 } else { 4 };
    let word_height: usize = 4;
    let top_delta = minus(top_right, top_left);
    let bottom_delta = minus(bottom_right, bottom_left);
    let mut horizontal_top = times(top_left, word_width as i32);
    let mut horizontal_bottom = times(bottom_left, word_width as i32);
    if bits_per_pixel == 2 {
        for x in 0..word_width {
            let mut result = times(horizontal_top, 4);
            let vertical_step = minus(horizontal_bottom, horizontal_top);
            for y in 0..word_height {
                output[y * word_width + x] = Pixel {
                    red: (result.red >> 7) + (result.red >> 2),
                    green: (result.green >> 7) + (result.green >> 2),
                    blue: (result.blue >> 7) + (result.blue >> 2),
                    alpha: (result.alpha >> 5) + (result.alpha >> 1),
                };
                add(&mut result, vertical_step);
            }
            add(&mut horizontal_top, top_delta);
            add(&mut horizontal_bottom, bottom_delta);
        }
    } else {
        for y in 0..word_height {
            let mut result = times(horizontal_top, 4);
            let vertical_step = minus(horizontal_bottom, horizontal_top);
            for x in 0..word_width {
                output[y * word_width + x] = Pixel {
                    red: (result.red >> 6) + (result.red >> 1),
                    green: (result.green >> 6) + (result.green >> 1),
                    blue: (result.blue >> 6) + (result.blue >> 1),
                    alpha: (result.alpha >> 4) + result.alpha,
                };
                add(&mut result, vertical_step);
            }
            add(&mut horizontal_top, top_delta);
            add(&mut horizontal_bottom, bottom_delta);
        }
    }
}

fn first_color(data: u32) -> Pixel {
    if data & 0x8000 != 0 {
        Pixel {
            red: ((data & 0x7c00) >> 10) as i32,
            green: ((data & 0x3e0) >> 5) as i32,
            blue: ((data & 0x1e) | ((data & 0x1e) >> 4)) as i32,
            alpha: 0xf,
        }
    } else {
        Pixel {
            red: (((data & 0xf00) >> 7) | ((data & 0xf00) >> 11)) as i32,
            green: (((data & 0xf0) >> 3) | ((data & 0xf0) >> 7)) as i32,
            blue: (((data & 0xe) << 1) | ((data & 0xe) >> 2)) as i32,
            alpha: ((data & 0x7000) >> 11) as i32,
        }
    }
}

fn second_color(data: u32) -> Pixel {
    if data & 0x8000_0000 != 0 {
        Pixel {
            red: ((data & 0x7c00_0000) >> 26) as i32,
            green: ((data & 0x3e0_0000) >> 21) as i32,
            blue: ((data & 0x1f_0000) >> 16) as i32,
            alpha: 0xf,
        }
    } else {
        Pixel {
            red: (((data & 0xf00_0000) >> 23) | ((data & 0xf00_0000) >> 27)) as i32,
            green: (((data & 0xf0_0000) >> 19) | ((data & 0xf0_0000) >> 23)) as i32,
            blue: (((data & 0xf_0000) >> 15) | ((data & 0xf_0000) >> 19)) as i32,
            alpha: ((data & 0x7000_0000) >> 27) as i32,
        }
    }
}

fn add(target: &mut Pixel, delta: Pixel) {
    target.red += delta.red;
    target.green += delta.green;
    target.blue += delta.blue;
    target.alpha += delta.alpha;
}

fn minus(left: Pixel, right: Pixel) -> Pixel {
    Pixel {
        red: left.red - right.red,
        green: left.green - right.green,
        blue: left.blue - right.blue,
        alpha: left.alpha - right.alpha,
    }
}

fn times(pixel: Pixel, factor: i32) -> Pixel {
    Pixel {
        red: pixel.red * factor,
        green: pixel.green * factor,
        blue: pixel.blue * factor,
        alpha: pixel.alpha * factor,
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// One opaque color in every block (both colors equal) produces that flat color everywhere.
    #[own_test]
    fn flat_color_four_bits_per_pixel() {
        // Color B opaque RGB555 (31, 0, 0); color A opaque RGB554 (31, 0, 0); mode 0.
        let color: u32 = 0x8000_0000 | (31 << 26) | 0x8000 | (31 << 10);
        let mut data = Vec::new();
        for _ in 0..4 {
            data.extend_from_slice(&0u32.to_le_bytes());
            data.extend_from_slice(&color.to_le_bytes());
        }
        let rgba = decode(&data, 8, 8, false).unwrap();
        assert_eq!(rgba.len(), 8 * 8 * 4);
        for pixel in rgba.chunks(4) {
            assert_eq!(pixel, [255, 0, 0, 255], "{pixel:?}");
        }
    }

    /// Generates deterministic synthetic texture bytes for regression testing.
    fn noise(length: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        (0..length)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (state >> 56) as u8
            })
            .collect()
    }

    fn fnv(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &byte| {
            (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3)
        })
    }

    /// Multi-core decoding yields the exact same pixels as single-core decoding across all sizes.
    #[own_test]
    fn every_core_count_unpacks_the_same_pixels() {
        let cases: [(u32, u32, bool, u64); 6] = [
            (8, 8, false, 2797267487922463627),
            (16, 8, true, 18441435060227567776),
            (4, 4, false, 8489950762733553910),
            (256, 128, false, 4873371005225445656),
            (64, 256, true, 3162502010997953893),
            (512, 512, false, 2507185222192835500),
        ];
        let found: Vec<u64> = cases
            .iter()
            .enumerate()
            .map(|(index, &(width, height, two_bits, _))| {
                let data = noise(size(width, height, two_bits), index as u64 + 1);
                let one = decode_on(&data, width, height, two_bits, 1).unwrap();
                for cores in [2, 3, 8] {
                    assert!(
                        decode_on(&data, width, height, two_bits, cores).unwrap() == one,
                        "{width}x{height} on {cores} cores"
                    );
                }
                assert!(decode(&data, width, height, two_bits).unwrap() == one);
                fnv(&one)
            })
            .collect();
        assert_eq!(found, cases.iter().map(|case| case.3).collect::<Vec<_>>());
    }

    #[own_test]
    fn sizes() {
        assert_eq!(size(256, 256, false), 32768);
        assert_eq!(size(4, 4, false), 32);
        assert_eq!(size(256, 256, true), 16384);
        assert_eq!(size(8, 8, true), 32);
    }
}
