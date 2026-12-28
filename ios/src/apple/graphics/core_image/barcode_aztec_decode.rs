//! ISO/IEC 24778 Aztec barcode bullseye finder, rotation-aware mode reader, RS corrector, and decoder.
//!
//! Used by `super::barcode_formats` when scanning binarized images for Aztec symbols. Uses
//! `super::barcode_aztec`, `super::barcode_rs::rs_correct`,
//! `super::barcodes::{BarcodeSymbology, DecodedBarcode}`, and `graphics::geometry::{Point, Rect}`.
//!
//! Main parts, in order: `decode_aztec_matrix`, whole-image bullseye search and 4-way orientation
//! detection, Reed-Solomon mode-message and payload decoding, and multi-mode bitstream decoding.

use super::barcode_aztec::{
    gf_poly, total_bits_in_layers, word_size_for, DIGIT_CHARS, LOWER_CHARS, MIXED_CHARS, MODE_DIGIT, MODE_LOWER,
    MODE_MIXED, MODE_PUNCT, MODE_UPPER, PUNCT_CHARS, UPPER_CHARS,
};
use super::barcode_rs::rs_correct;
use super::barcodes::{BarcodeSymbology, DecodedBarcode};
use crate::apple::graphics::geometry::{Point, Rect};

/// Detects and decodes an Aztec symbol at any position and 90-degree rotation.
pub(super) fn decode_aztec_matrix(binary: &[bool], width: usize, height: usize) -> Option<DecodedBarcode> {
    let (center_x, center_y, compact, module, rotation) = find_bullseye(binary, width, height)?;
    let (layers, data_words) = read_mode_message(binary, width, height, center_x, center_y, compact, module, rotation)?;
    let max_layers = if compact { 4 } else { 32 };
    let max_data = if compact { 64 } else { 2048 };
    if layers == 0 || layers > max_layers || data_words == 0 || data_words > max_data {
        return None;
    }
    let word_size = word_size_for(layers);
    let total_bits = total_bits_in_layers(layers, compact);
    let total_words = total_bits / word_size;
    if data_words >= total_words {
        return None;
    }

    let base_size = if compact { 11 + layers * 4 } else { 14 + layers * 4 };
    let symbol_size = if compact {
        base_size
    } else {
        base_size + 1 + 2 * ((base_size / 2 - 1) / 15)
    };
    let mut alignment_map = vec![0usize; base_size];
    if compact {
        for (index, slot) in alignment_map.iter_mut().enumerate() {
            *slot = index;
        }
    } else {
        let half = base_size / 2;
        let center_grid = symbol_size / 2;
        for index in 0..half {
            let shifted = index + index / 15;
            alignment_map[half - index - 1] = center_grid - shifted - 1;
            alignment_map[half + index] = center_grid + shifted + 1;
        }
    }
    let grid_center = symbol_size / 2;
    let sample = |row: usize, column: usize| -> Option<bool> {
        let delta_row = row as f64 - grid_center as f64;
        let delta_col = column as f64 - grid_center as f64;
        sample_rotated(
            binary, width, height, center_x, center_y, delta_row, delta_col, module, rotation,
        )
    };

    let mut stream = vec![false; total_bits];
    let mut row_offset = 0usize;
    for layer in 0..layers {
        let row_size = (layers - layer) * 4 + if compact { 9 } else { 12 };
        let low = layer * 2;
        let high = base_size - 1 - low;
        for step in 0..row_size {
            let column_offset = step * 2;
            for band in 0..2 {
                stream[row_offset + column_offset + band] =
                    sample(alignment_map[low + step], alignment_map[low + band])?;
                stream[row_offset + 2 * row_size + column_offset + band] =
                    sample(alignment_map[high - band], alignment_map[low + step])?;
                stream[row_offset + 4 * row_size + column_offset + band] =
                    sample(alignment_map[high - step], alignment_map[high - band])?;
                stream[row_offset + 6 * row_size + column_offset + band] =
                    sample(alignment_map[low + band], alignment_map[high - step])?;
            }
        }
        row_offset += row_size * 8;
    }

    let leading_zeros = total_bits - total_words * word_size;
    let mut words = Vec::with_capacity(total_words);
    for word_index in 0..total_words {
        let start = leading_zeros + word_index * word_size;
        let mut word = 0u16;
        for step in 0..word_size {
            word = (word << 1) | u16::from(stream[start + step]);
        }
        words.push(word);
    }

    let ecc_words = total_words - data_words;
    if !rs_correct(&mut words, ecc_words, word_size, gf_poly(word_size), 1) {
        return None;
    }

    let all_ones = (1u16 << word_size) - 1;
    let mut unstuffed = Vec::new();
    let mut payload_bits = Vec::new();
    for &word in &words[..data_words] {
        if word == 0 || word == all_ones {
            return None;
        }
        for shift in (0..word_size).rev() {
            payload_bits.push(((word >> shift) & 1) != 0);
        }
        let usable = if word == 1 || word == all_ones - 1 {
            word_size - 1
        } else {
            word_size
        };
        for shift in (word_size - usable..word_size).rev() {
            unstuffed.push(((word >> shift) & 1) != 0);
        }
    }
    let raw_bytes = decode_aztec_bitstream(&unstuffed)?;
    let message = String::from_utf8(raw_bytes).ok()?;
    let payload: Vec<u8> = payload_bits
        .chunks(8)
        .map(|chunk| {
            let mut byte = 0u8;
            for (index, &bit) in chunk.iter().enumerate() {
                if bit {
                    byte |= 1 << (7 - index);
                }
            }
            byte
        })
        .collect();
    let half = (symbol_size as f64 * 0.5) * module;
    let bounds = Rect::new(
        (center_x - half).max(0.0),
        (height as f64 - (center_y + half)).max(0.0),
        half * 2.0,
        half * 2.0,
    );
    let left = bounds.origin.x;
    let bottom = bounds.origin.y;
    let right = left + bounds.size.width;
    let top = bottom + bounds.size.height;
    Some(DecodedBarcode {
        symbology: BarcodeSymbology::Aztec,
        message,
        payload,
        bounds,
        top_left: Point { x: left, y: top },
        top_right: Point { x: right, y: top },
        bottom_right: Point { x: right, y: bottom },
        bottom_left: Point { x: left, y: bottom },
        version: layers as isize,
        mask_pattern: 0,
        correction_level: 0,
        is_compact: compact,
        is_inverted: false,
        rows: symbol_size as isize,
        columns: data_words as isize,
    })
}

fn rotate_delta(delta_row: f64, delta_col: f64, rotation: u8) -> (f64, f64) {
    match rotation & 3 {
        0 => (delta_row, delta_col),
        1 => (delta_col, -delta_row),
        2 => (-delta_row, -delta_col),
        _ => (-delta_col, delta_row),
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_rotated(
    binary: &[bool],
    width: usize,
    height: usize,
    center_x: f64,
    center_y: f64,
    delta_row: f64,
    delta_col: f64,
    module: f64,
    rotation: u8,
) -> Option<bool> {
    let (rot_row, rot_col) = rotate_delta(delta_row, delta_col, rotation);
    let sample_x = (center_x + rot_col * module).round() as isize;
    let sample_y = (center_y + rot_row * module).round() as isize;
    if sample_x >= 0 && sample_y >= 0 && (sample_x as usize) < width && (sample_y as usize) < height {
        Some(binary[sample_y as usize * width + sample_x as usize])
    } else {
        None
    }
}

/// Locates an Aztec bullseye anywhere in the image and returns `(cx, cy, compact, module, rotation)`.
fn find_bullseye(binary: &[bool], width: usize, height: usize) -> Option<(f64, f64, bool, f64, u8)> {
    // Fast path: check image center first.
    if let Some(found) = check_bullseye_at(binary, width, height, width / 2, height / 2) {
        return Some(found);
    }
    // Scan horizontal lines across the image for the 7 inner bullseye runs (W-D-W-D-W-D-W)
    // bounded by dark rings on both sides; outer rings may touch dark mode bits, so only the
    // 7 interior runs are required to have equal module width.
    let step = (height / 120).max(1);
    for y in (4..height.saturating_sub(4)).step_by(step) {
        let mut runs: Vec<(bool, usize, usize)> = Vec::new();
        let mut current = binary[y * width];
        let mut start_x = 0usize;
        for x in 1..width {
            let dark = binary[y * width + x];
            if dark != current {
                runs.push((current, start_x, x - start_x));
                current = dark;
                start_x = x;
            }
        }
        runs.push((current, start_x, width - start_x));
        for index in 1..runs.len().saturating_sub(7) {
            if runs[index].0 || !runs[index - 1].0 || !runs[index + 7].0 {
                continue;
            }
            let total: usize = runs[index..index + 7].iter().map(|entry| entry.2).sum();
            let unit = total as f64 / 7.0;
            if unit < 0.8 {
                continue;
            }
            let equal = runs[index..index + 7]
                .iter()
                .all(|entry| (entry.2 as f64 - unit).abs() <= unit * 0.65);
            if equal && runs[index - 1].2 as f64 >= unit * 0.5 && runs[index + 7].2 as f64 >= unit * 0.5 {
                let center_run = runs[index + 3];
                let candidate_x = center_run.1 + center_run.2 / 2;
                if let Some(found) = check_bullseye_at(binary, width, height, candidate_x, y) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn check_bullseye_at(
    binary: &[bool],
    width: usize,
    height: usize,
    seed_x: usize,
    seed_y: usize,
) -> Option<(f64, f64, bool, f64, u8)> {
    if !binary[seed_y * width + seed_x] {
        return None;
    }
    // Refine horizontal and vertical center of the dark core dot.
    let mut left = seed_x;
    while left > 0 && binary[seed_y * width + left - 1] {
        left -= 1;
    }
    let mut right = seed_x;
    while right + 1 < width && binary[seed_y * width + right + 1] {
        right += 1;
    }
    let center_x_int = (left + right) / 2;
    let mut top = seed_y;
    while top > 0 && binary[(top - 1) * width + center_x_int] {
        top -= 1;
    }
    let mut bottom = seed_y;
    while bottom + 1 < height && binary[(bottom + 1) * width + center_x_int] {
        bottom += 1;
    }
    let center_y_int = (top + bottom) / 2;
    let center_x = (left + right) as f64 * 0.5;
    let center_y = (top + bottom) as f64 * 0.5;

    let limit = center_x_int
        .min(width - 1 - center_x_int)
        .min(center_y_int)
        .min(height - 1 - center_y_int);
    let mut transitions = Vec::new();
    let mut previous = true;
    for offset in 1..=limit {
        let dark = binary[center_y_int * width + center_x_int + offset];
        if dark != previous {
            transitions.push(offset);
            previous = dark;
            if transitions.len() == 6 {
                break;
            }
        }
    }
    if transitions.len() < 4 {
        return None;
    }
    if transitions.len() >= 6 {
        let step = (transitions[5] - transitions[0]) as f64 / 5.0;
        let base = transitions[0] as f64;
        let full_match = transitions[..6]
            .iter()
            .enumerate()
            .all(|(ring, &edge)| (edge as f64 - (base + ring as f64 * step)).abs() <= step * 0.65);
        if full_match {
            if let Some(rotation) = find_orientation(binary, width, height, center_x, center_y, false, step) {
                return Some((center_x, center_y, false, step, rotation));
            }
        }
    }
    let step_compact = (transitions[3] - transitions[0]) as f64 / 3.0;
    let base = transitions[0] as f64;
    let compact_match = transitions[..4]
        .iter()
        .enumerate()
        .all(|(ring, &edge)| (edge as f64 - (base + ring as f64 * step_compact)).abs() <= step_compact * 0.65);
    if compact_match {
        if let Some(rotation) = find_orientation(binary, width, height, center_x, center_y, true, step_compact) {
            return Some((center_x, center_y, true, step_compact, rotation));
        }
    }
    None
}

fn find_orientation(
    binary: &[bool],
    width: usize,
    height: usize,
    center_x: f64,
    center_y: f64,
    compact: bool,
    module: f64,
) -> Option<u8> {
    let mark = if compact { 5.0 } else { 7.0 };
    let expected = [
        (-mark, -mark, true),
        (-mark, -mark + 1.0, true),
        (-mark + 1.0, -mark, true),
        (-mark, mark, true),
        (-mark + 1.0, mark, true),
        (mark - 1.0, mark, true),
        (mark, -mark, false),
        (mark, -mark + 1.0, false),
        (mark - 1.0, -mark, false),
    ];
    for rotation in 0u8..4 {
        let matches = expected.iter().all(|&(delta_row, delta_col, wanted)| {
            sample_rotated(
                binary, width, height, center_x, center_y, delta_row, delta_col, module, rotation,
            ) == Some(wanted)
        });
        if matches {
            return Some(rotation);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn read_mode_message(
    binary: &[bool],
    width: usize,
    height: usize,
    center_x: f64,
    center_y: f64,
    compact: bool,
    module: f64,
    rotation: u8,
) -> Option<(usize, usize)> {
    let sample = |delta_row: f64, delta_col: f64| -> Option<bool> {
        sample_rotated(
            binary, width, height, center_x, center_y, delta_row, delta_col, module, rotation,
        )
    };
    let mut bits = Vec::new();
    if compact {
        for index in 0..7 {
            bits.push(sample(-5.0, -3.0 + index as f64)?);
        }
        for index in 0..7 {
            bits.push(sample(-3.0 + index as f64, 5.0)?);
        }
        for index in 0..7 {
            bits.push(sample(5.0, 3.0 - index as f64)?);
        }
        for index in 0..7 {
            bits.push(sample(3.0 - index as f64, -5.0)?);
        }
    } else {
        for index in 0..10 {
            let offset = index + usize::from(index >= 5);
            bits.push(sample(-7.0, -5.0 + offset as f64)?);
        }
        for index in 0..10 {
            let offset = index + usize::from(index >= 5);
            bits.push(sample(-5.0 + offset as f64, 7.0)?);
        }
        for index in 0..10 {
            let offset = index + usize::from(index >= 5);
            bits.push(sample(7.0, 5.0 - offset as f64)?);
        }
        for index in 0..10 {
            let offset = index + usize::from(index >= 5);
            bits.push(sample(5.0 - offset as f64, -7.0)?);
        }
    }

    let mut nibbles: Vec<u16> = bits
        .chunks_exact(4)
        .map(|chunk| chunk.iter().fold(0u16, |value, &bit| (value << 1) | u16::from(bit)))
        .collect();
    let ecc_count = if compact { 5 } else { 6 };
    if !rs_correct(&mut nibbles, ecc_count, 4, 0x13, 1) {
        return None;
    }
    if compact {
        let raw = ((nibbles[0] as usize) << 4) | (nibbles[1] as usize);
        Some((((raw >> 6) & 0x3) + 1, (raw & 0x3F) + 1))
    } else {
        let raw = ((nibbles[0] as usize) << 12)
            | ((nibbles[1] as usize) << 8)
            | ((nibbles[2] as usize) << 4)
            | (nibbles[3] as usize);
        Some((((raw >> 11) & 0x1F) + 1, (raw & 0x7FF) + 1))
    }
}

fn decode_aztec_bitstream(bits: &[bool]) -> Option<Vec<u8>> {
    let mut output = Vec::new();
    let mut latch_mode = MODE_UPPER;
    let mut shift_mode = MODE_UPPER;
    let mut index = 0usize;
    while index < bits.len() {
        let width = if shift_mode == MODE_DIGIT { 4 } else { 5 };
        if index + width > bits.len() {
            break;
        }
        let mut code = 0usize;
        for step in 0..width {
            code = (code << 1) | usize::from(bits[index + step]);
        }
        index += width;
        let current = shift_mode;
        shift_mode = latch_mode;
        match current {
            MODE_UPPER => match code {
                0 => shift_mode = MODE_PUNCT,
                1 => output.push(b' '),
                2..=27 => output.push(UPPER_CHARS[code - 2]),
                28 => {
                    latch_mode = MODE_LOWER;
                    shift_mode = MODE_LOWER;
                }
                29 => {
                    latch_mode = MODE_MIXED;
                    shift_mode = MODE_MIXED;
                }
                30 => {
                    latch_mode = MODE_DIGIT;
                    shift_mode = MODE_DIGIT;
                }
                31 => {
                    if !read_binary_shift(bits, &mut index, &mut output) {
                        break;
                    }
                }
                _ => {}
            },
            MODE_LOWER => match code {
                0 => shift_mode = MODE_PUNCT,
                1 => output.push(b' '),
                2..=27 => output.push(LOWER_CHARS[code - 2]),
                28 => shift_mode = MODE_UPPER,
                29 => {
                    latch_mode = MODE_MIXED;
                    shift_mode = MODE_MIXED;
                }
                30 => {
                    latch_mode = MODE_DIGIT;
                    shift_mode = MODE_DIGIT;
                }
                31 => {
                    if !read_binary_shift(bits, &mut index, &mut output) {
                        break;
                    }
                }
                _ => {}
            },
            MODE_DIGIT => match code {
                0 => shift_mode = MODE_PUNCT,
                1 => output.push(b' '),
                2..=13 => output.push(DIGIT_CHARS[code - 2]),
                14 => {
                    latch_mode = MODE_UPPER;
                    shift_mode = MODE_UPPER;
                }
                15 => shift_mode = MODE_UPPER,
                _ => {}
            },
            MODE_MIXED => match code {
                0 => shift_mode = MODE_PUNCT,
                1..=27 => output.push(MIXED_CHARS[code - 1]),
                28 => {
                    latch_mode = MODE_LOWER;
                    shift_mode = MODE_LOWER;
                }
                29 => {
                    latch_mode = MODE_UPPER;
                    shift_mode = MODE_UPPER;
                }
                30 => {
                    latch_mode = MODE_PUNCT;
                    shift_mode = MODE_PUNCT;
                }
                31 => {
                    if !read_binary_shift(bits, &mut index, &mut output) {
                        break;
                    }
                }
                _ => {}
            },
            MODE_PUNCT => match code {
                0 => {}
                1 => output.push(b'\r'),
                2 => output.extend_from_slice(b"\r\n"),
                3 => output.extend_from_slice(b". "),
                4 => output.extend_from_slice(b", "),
                5 => output.extend_from_slice(b": "),
                6..=30 => output.push(PUNCT_CHARS[code - 1]),
                31 => {
                    latch_mode = MODE_UPPER;
                    shift_mode = MODE_UPPER;
                }
                _ => {}
            },
            _ => {}
        }
    }
    (!output.is_empty()).then_some(output)
}

fn read_binary_shift(bits: &[bool], index: &mut usize, output: &mut Vec<u8>) -> bool {
    if *index + 5 > bits.len() {
        return false;
    }
    let mut length = 0usize;
    for _ in 0..5 {
        length = (length << 1) | usize::from(bits[*index]);
        *index += 1;
    }
    if length == 0 {
        if *index + 11 > bits.len() {
            return false;
        }
        for _ in 0..11 {
            length = (length << 1) | usize::from(bits[*index]);
            *index += 1;
        }
        length += 31;
    }
    if *index + length * 8 > bits.len() {
        return false;
    }
    for _ in 0..length {
        let mut byte = 0u8;
        for _ in 0..8 {
            byte = (byte << 1) | u8::from(bits[*index]);
            *index += 1;
        }
        output.push(byte);
    }
    true
}
