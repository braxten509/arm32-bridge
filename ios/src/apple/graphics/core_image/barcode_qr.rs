//! ISO/IEC 18004 QR code encoder and descriptor renderer.
//!
//! Used by `super::barcode_linear` for `CIQRCodeGenerator` and `CIBarcodeGenerator`. Uses
//! `super::barcode_qr_tables`, `super::barcode_rs::rs_encode_qr`, and
//! `super::barcodes::{ALPHANUMERIC_TABLE, QR_FORMAT_MASK, qr_mask_bit}`.
//!
//! Main parts, in order: `encode_qr` / `render_qr_descriptor`, optimal multi-mode segmentation and
//! payload encoding, block interleaving, matrix placement, and mask scoring.

use super::barcode_qr_tables::{
    alignment_centers, data_codeword_capacity, total_codewords, Level, BLOCK_COUNTS, EC_PER_BLOCK,
};
use super::barcode_rs::rs_encode_qr;
use super::barcodes::{qr_mask_bit, ALPHANUMERIC_TABLE, QR_FORMAT_MASK};

/// Encodes `message` into a QR matrix with Apple's 1-module white quiet zone.
pub(super) fn encode_qr(message: &[u8], correction_level: &str) -> Option<(usize, usize, Vec<bool>)> {
    let level = Level::from_name(correction_level)?;
    let (version, data_bytes) = pick_version_and_encode(message, level)?;
    let interleaved = add_ecc_and_interleave(version, level, &data_bytes)?;
    let dimension = version * 4 + 17;
    let (base_grid, function_grid) = build_base_matrix(version, &interleaved);

    let mut best_score = usize::MAX;
    let mut best_grid = Vec::new();
    for mask in 0u8..8 {
        let mut candidate = base_grid.clone();
        apply_mask_and_format(&mut candidate, &function_grid, dimension, level, mask);
        let score = penalty_score(&candidate, dimension);
        if score < best_score {
            best_score = score;
            best_grid = candidate;
        }
    }
    Some(add_quiet_zone(&best_grid, dimension, 1))
}

/// Renders a `CIQRCodeDescriptor` payload with explicit version, mask pattern, and error level.
pub(super) fn render_qr_descriptor(
    payload: &[u8],
    version: isize,
    mask_pattern: u8,
    correction_level: isize,
) -> Option<(usize, usize, Vec<bool>)> {
    if !(1..=40).contains(&version) || mask_pattern > 7 {
        return None;
    }
    let version = version as usize;
    let level = Level::from_code(correction_level)?;
    let capacity = data_codeword_capacity(version, level);
    if payload.len() > capacity {
        return None;
    }
    let mut padded = payload.to_vec();
    let pad_bytes = [0xECu8, 0x11u8];
    let mut pad_index = 0usize;
    while padded.len() < capacity {
        padded.push(pad_bytes[pad_index % 2]);
        pad_index += 1;
    }
    let interleaved = add_ecc_and_interleave(version, level, &padded)?;
    let dimension = version * 4 + 17;
    let (mut grid, function_grid) = build_base_matrix(version, &interleaved);
    apply_mask_and_format(&mut grid, &function_grid, dimension, level, mask_pattern);
    Some(add_quiet_zone(&grid, dimension, 1))
}

fn alphanumeric_value(byte: u8) -> Option<u32> {
    ALPHANUMERIC_TABLE
        .iter()
        .position(|&entry| entry == byte)
        .map(|index| index as u32)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QrMode {
    Numeric = 0,
    Alphanumeric = 1,
    Byte = 2,
}

impl QrMode {
    fn indicator(self) -> u32 {
        match self {
            Self::Numeric => 0b0001,
            Self::Alphanumeric => 0b0010,
            Self::Byte => 0b0100,
        }
    }

    fn count_bits(self, version: usize) -> usize {
        match self {
            Self::Numeric => {
                if version <= 9 {
                    10
                } else if version <= 26 {
                    12
                } else {
                    14
                }
            }
            Self::Alphanumeric => {
                if version <= 9 {
                    9
                } else if version <= 26 {
                    11
                } else {
                    13
                }
            }
            Self::Byte => {
                if version <= 9 {
                    8
                } else {
                    16
                }
            }
        }
    }

    fn accepts(self, byte: u8) -> bool {
        match self {
            Self::Numeric => byte.is_ascii_digit(),
            Self::Alphanumeric => alphanumeric_value(byte).is_some(),
            Self::Byte => true,
        }
    }

    fn payload_bits(self, length: usize) -> usize {
        match self {
            Self::Numeric => {
                (length / 3) * 10
                    + match length % 3 {
                        2 => 7,
                        1 => 4,
                        _ => 0,
                    }
            }
            Self::Alphanumeric => (length / 2) * 11 + (length % 2) * 6,
            Self::Byte => length * 8,
        }
    }
}

/// Finds the minimum-bit sequence of `(mode, start, end)` segments for `message` at `version`.
fn segment_qr_message(message: &[u8], version: usize) -> Vec<(QrMode, usize, usize)> {
    if message.is_empty() {
        return vec![(QrMode::Byte, 0, 0)];
    }
    let length = message.len();
    let modes = [QrMode::Numeric, QrMode::Alphanumeric, QrMode::Byte];
    // Cost in 1/6-bit units (exact integer math for 10/3 and 11/2 bits/char) plus exact transitions.
    // Since runs are short enough or we can track exact modulo position (0..3 for Numeric, 0..2 for Alnum, 0 for Byte),
    // there are only 6 states per byte index!
    // States: 0..3 = Numeric (mod 3 count in run: 0->after 3rd, 1->after 1st, 2->after 2nd),
    //         3..5 = Alphanumeric (mod 2: 3->even, 4->odd),
    //         5    = Byte.
    const INF: usize = usize::MAX / 4;
    let mut best = vec![[INF; 6]; length + 1];
    let mut parent = vec![[(0usize, 0usize); 6]; length + 1];

    let header_bits = [
        4 + QrMode::Numeric.count_bits(version),
        4 + QrMode::Alphanumeric.count_bits(version),
        4 + QrMode::Byte.count_bits(version),
    ];

    // Starting at index 0 with no active segment: first byte opens a new segment.
    let first = message[0];
    if QrMode::Numeric.accepts(first) {
        best[1][1] = header_bits[0] + 4;
        parent[1][1] = (usize::MAX, 0);
    }
    if QrMode::Alphanumeric.accepts(first) {
        best[1][4] = header_bits[1] + 6;
        parent[1][4] = (usize::MAX, 1);
    }
    best[1][5] = header_bits[2] + 8;
    parent[1][5] = (usize::MAX, 2);

    for index in 1..length {
        let byte = message[index];
        for state in 0..6 {
            let cost = best[index][state];
            if cost >= INF {
                continue;
            }
            // Option 1: continue current mode if accepted.
            match state {
                0..=2 if QrMode::Numeric.accepts(byte) => {
                    let (next_state, delta) = match state {
                        0 => (1, 4),
                        1 => (2, 3),
                        _ => (0, 3),
                    };
                    if cost + delta < best[index + 1][next_state] {
                        best[index + 1][next_state] = cost + delta;
                        parent[index + 1][next_state] = (state, 0);
                    }
                }
                3 | 4 if QrMode::Alphanumeric.accepts(byte) => {
                    let (next_state, delta) = if state == 3 { (4, 6) } else { (3, 5) };
                    if cost + delta < best[index + 1][next_state] {
                        best[index + 1][next_state] = cost + delta;
                        parent[index + 1][next_state] = (state, 0);
                    }
                }
                5 => {
                    if cost + 8 < best[index + 1][5] {
                        best[index + 1][5] = cost + 8;
                        parent[index + 1][5] = (state, 0);
                    }
                }
                _ => {}
            }
            // Option 2: close current segment and start a new segment in another mode.
            let current_mode = match state {
                0..=2 => 0,
                3..=4 => 1,
                _ => 2,
            };
            for (mode_index, &mode) in modes.iter().enumerate() {
                if mode_index == current_mode || !mode.accepts(byte) {
                    continue;
                }
                let (next_state, first_bits) = match mode {
                    QrMode::Numeric => (1, 4),
                    QrMode::Alphanumeric => (4, 6),
                    QrMode::Byte => (5, 8),
                };
                let candidate = cost + header_bits[mode_index] + first_bits;
                if candidate < best[index + 1][next_state] {
                    best[index + 1][next_state] = candidate;
                    parent[index + 1][next_state] = (state, mode_index + 1);
                }
            }
        }
    }

    let mut best_state = 5usize;
    let mut best_cost = best[length][5];
    for (state, &cost) in best[length][..5].iter().enumerate() {
        if cost < best_cost {
            best_cost = cost;
            best_state = state;
        }
    }

    let state_mode = |state: usize| match state {
        0..=2 => QrMode::Numeric,
        3..=4 => QrMode::Alphanumeric,
        _ => QrMode::Byte,
    };
    let mut segments = Vec::new();
    let mut cursor = length;
    let mut state = best_state;
    let mut end = length;
    while cursor > 0 {
        let (previous_state, switched) = parent[cursor][state];
        cursor -= 1;
        if previous_state == usize::MAX {
            segments.push((state_mode(state), 0, end));
            break;
        }
        if switched != 0 {
            segments.push((state_mode(state), cursor, end));
            end = cursor;
        }
        state = previous_state;
    }
    segments.reverse();
    segments
}

fn pick_version_and_encode(message: &[u8], level: Level) -> Option<(usize, Vec<u8>)> {
    let mut cached_group = usize::MAX;
    let mut segments = Vec::new();

    for version in 1..=40 {
        let group = if version <= 9 {
            0
        } else if version <= 26 {
            1
        } else {
            2
        };
        if group != cached_group {
            segments = segment_qr_message(message, version);
            cached_group = group;
        }
        let capacity_bits = data_codeword_capacity(version, level) * 8;
        let total_bits: usize = segments
            .iter()
            .map(|&(mode, start, end)| 4 + mode.count_bits(version) + mode.payload_bits(end - start))
            .sum();
        if total_bits > capacity_bits {
            continue;
        }
        let mut bits = Vec::with_capacity(capacity_bits);
        for &(mode, start, end) in &segments {
            let slice = &message[start..end];
            push_bits(&mut bits, mode.indicator(), 4);
            push_bits(&mut bits, slice.len() as u32, mode.count_bits(version));
            match mode {
                QrMode::Numeric => {
                    for chunk in slice.chunks(3) {
                        let mut group_value = 0u32;
                        for &digit in chunk {
                            group_value = group_value * 10 + u32::from(digit - b'0');
                        }
                        let width = match chunk.len() {
                            3 => 10,
                            2 => 7,
                            _ => 4,
                        };
                        push_bits(&mut bits, group_value, width);
                    }
                }
                QrMode::Alphanumeric => {
                    for chunk in slice.chunks(2) {
                        if chunk.len() == 2 {
                            let pair = alphanumeric_value(chunk[0])? * 45 + alphanumeric_value(chunk[1])?;
                            push_bits(&mut bits, pair, 11);
                        } else {
                            push_bits(&mut bits, alphanumeric_value(chunk[0])?, 6);
                        }
                    }
                }
                QrMode::Byte => {
                    for &byte in slice {
                        push_bits(&mut bits, u32::from(byte), 8);
                    }
                }
            }
        }
        let terminator = (capacity_bits - bits.len()).min(4);
        push_bits(&mut bits, 0, terminator);
        while !bits.len().is_multiple_of(8) {
            bits.push(false);
        }
        let mut codewords: Vec<u8> = bits
            .chunks_exact(8)
            .map(|chunk| chunk.iter().fold(0u8, |value, &bit| (value << 1) | u8::from(bit)))
            .collect();
        let pad_bytes = [0xECu8, 0x11u8];
        let mut pad_index = 0usize;
        while codewords.len() < capacity_bits / 8 {
            codewords.push(pad_bytes[pad_index % 2]);
            pad_index += 1;
        }
        return Some((version, codewords));
    }
    None
}

fn push_bits(bits: &mut Vec<bool>, value: u32, count: usize) {
    for shift in (0..count).rev() {
        bits.push(((value >> shift) & 1) != 0);
    }
}

fn add_ecc_and_interleave(version: usize, level: Level, data: &[u8]) -> Option<Vec<u8>> {
    let total = total_codewords(version);
    let ec_length = EC_PER_BLOCK[version - 1][level as usize];
    let block_count = BLOCK_COUNTS[version - 1][level as usize];
    let short_blocks = block_count - (total % block_count);
    let short_data = (total / block_count).checked_sub(ec_length)?;

    let mut data_blocks = Vec::with_capacity(block_count);
    let mut ec_blocks = Vec::with_capacity(block_count);
    let mut offset = 0usize;
    for block_index in 0..block_count {
        let length = short_data + usize::from(block_index >= short_blocks);
        let slice = data.get(offset..offset + length)?;
        offset += length;
        data_blocks.push(slice);
        ec_blocks.push(rs_encode_qr(slice, ec_length));
    }
    let mut output = Vec::with_capacity(total);
    for step in 0..=short_data {
        for (block_index, block) in data_blocks.iter().enumerate() {
            if step < block.len() && !(step == short_data && block_index < short_blocks) {
                output.push(block[step]);
            }
        }
    }
    for step in 0..ec_length {
        for ec_block in &ec_blocks {
            output.push(ec_block[step]);
        }
    }
    Some(output)
}

fn build_base_matrix(version: usize, codewords: &[u8]) -> (Vec<bool>, Vec<bool>) {
    let dimension = version * 4 + 17;
    let mut grid = vec![false; dimension * dimension];
    let mut function = vec![false; dimension * dimension];

    let set_function = |grid: &mut [bool], function: &mut [bool], row: usize, column: usize, dark: bool| {
        grid[row * dimension + column] = dark;
        function[row * dimension + column] = true;
    };

    // Timing patterns.
    for index in 0..dimension {
        set_function(&mut grid, &mut function, 6, index, index.is_multiple_of(2));
        set_function(&mut grid, &mut function, index, 6, index.is_multiple_of(2));
    }
    // Three 7x7 finder patterns with 1-module separators.
    for &(origin_row, origin_column) in &[
        (3isize, 3isize),
        (3, dimension as isize - 4),
        (dimension as isize - 4, 3),
    ] {
        for delta_row in -4..=4 {
            for delta_column in -4..=4 {
                let row = origin_row + delta_row;
                let column = origin_column + delta_column;
                if row < 0 || column < 0 || row >= dimension as isize || column >= dimension as isize {
                    continue;
                }
                let distance = delta_row.abs().max(delta_column.abs());
                let dark = distance != 2 && distance != 4;
                set_function(&mut grid, &mut function, row as usize, column as usize, dark);
            }
        }
    }
    // Alignment patterns.
    let centers = alignment_centers(version);
    for &center_row in &centers {
        for &center_column in &centers {
            let skip = match center_row {
                6 => center_column == 6 || center_column == dimension - 7,
                _ => center_row == dimension - 7 && center_column == 6,
            };
            if skip {
                continue;
            }
            for delta_row in -2isize..=2 {
                for delta_column in -2isize..=2 {
                    let row = (center_row as isize + delta_row) as usize;
                    let column = (center_column as isize + delta_column) as usize;
                    let distance = delta_row.abs().max(delta_column.abs());
                    set_function(&mut grid, &mut function, row, column, distance != 1);
                }
            }
        }
    }
    // Reserve format areas and dark module.
    for index in 0..=8 {
        if index != 6 {
            set_function(&mut grid, &mut function, 8, index, false);
            set_function(&mut grid, &mut function, index, 8, false);
        }
    }
    for index in 0..8 {
        set_function(&mut grid, &mut function, 8, dimension - 1 - index, false);
        set_function(&mut grid, &mut function, dimension - 1 - index, 8, false);
    }
    set_function(&mut grid, &mut function, dimension - 8, 8, true);

    // Version info for versions 7..=40.
    if version >= 7 {
        let mut remainder = version as u32;
        for _ in 0..12 {
            remainder = (remainder << 1) ^ ((remainder >> 11) * 0x1F25);
        }
        let version_bits = ((version as u32) << 12) | remainder;
        for bit_index in 0..18 {
            let dark = ((version_bits >> bit_index) & 1) != 0;
            let major = dimension - 11 + (bit_index % 3);
            let minor = bit_index / 3;
            set_function(&mut grid, &mut function, major, minor, dark);
            set_function(&mut grid, &mut function, minor, major, dark);
        }
    }

    // Place codewords in upward/downward 2-column zigzag.
    let mut bit_index = 0usize;
    let total_bits = codewords.len() * 8;
    let mut upward = true;
    let mut right_column = dimension as isize - 1;
    while right_column >= 1 {
        if right_column == 6 {
            right_column -= 1;
        }
        for step in 0..dimension {
            let row = if upward { dimension - 1 - step } else { step };
            for delta in 0..2 {
                let column = (right_column - delta) as usize;
                if !function[row * dimension + column] {
                    let dark = if bit_index < total_bits {
                        ((codewords[bit_index / 8] >> (7 - (bit_index % 8))) & 1) != 0
                    } else {
                        false
                    };
                    grid[row * dimension + column] = dark;
                    bit_index += 1;
                }
            }
        }
        right_column -= 2;
        upward = !upward;
    }
    (grid, function)
}

fn apply_mask_and_format(grid: &mut [bool], function: &[bool], dimension: usize, level: Level, mask: u8) {
    for row in 0..dimension {
        for column in 0..dimension {
            if !function[row * dimension + column] && qr_mask_bit(mask, row, column) {
                grid[row * dimension + column] = !grid[row * dimension + column];
            }
        }
    }
    let format_data = (level.format_bits() << 3) | u32::from(mask);
    let mut remainder = format_data;
    for _ in 0..10 {
        remainder = (remainder << 1) ^ ((remainder >> 9) * 0x537);
    }
    let format_bits = ((format_data << 10) | remainder) ^ QR_FORMAT_MASK;
    for index in 0..=5 {
        grid[8 * dimension + index] = ((format_bits >> (14 - index)) & 1) != 0;
    }
    grid[8 * dimension + 7] = ((format_bits >> 8) & 1) != 0;
    grid[8 * dimension + 8] = ((format_bits >> 7) & 1) != 0;
    grid[7 * dimension + 8] = ((format_bits >> 6) & 1) != 0;
    for index in 0..6 {
        grid[(5 - index) * dimension + 8] = ((format_bits >> (5 - index)) & 1) != 0;
    }
    for index in 0..8 {
        grid[8 * dimension + (dimension - 1 - index)] = ((format_bits >> index) & 1) != 0;
    }
    for index in 0..7 {
        grid[(dimension - 1 - index) * dimension + 8] = ((format_bits >> (14 - index)) & 1) != 0;
    }
    grid[(dimension - 8) * dimension + 8] = true;
}

fn penalty_score(grid: &[bool], dimension: usize) -> usize {
    let mut penalty = 0usize;
    let mut dark_count = 0usize;

    // Rules N1 (runs of 5+) and N3 (1:1:3:1:1 finder-like pattern with 4-module quiet side).
    for row in 0..dimension {
        let mut run_color = false;
        let mut run_length = 0usize;
        for column in 0..dimension {
            let dark = grid[row * dimension + column];
            dark_count += usize::from(dark);
            if column == 0 || dark != run_color {
                run_color = dark;
                run_length = 1;
            } else {
                run_length += 1;
                if run_length == 5 {
                    penalty += 3;
                } else if run_length > 5 {
                    penalty += 1;
                }
            }
            if column + 7 <= dimension && has_finder_with_border(grid, row * dimension, column, 1, dimension) {
                penalty += 40;
            }
        }
    }
    for column in 0..dimension {
        let mut run_color = false;
        let mut run_length = 0usize;
        for row in 0..dimension {
            let dark = grid[row * dimension + column];
            if row == 0 || dark != run_color {
                run_color = dark;
                run_length = 1;
            } else {
                run_length += 1;
                if run_length == 5 {
                    penalty += 3;
                } else if run_length > 5 {
                    penalty += 1;
                }
            }
            if row + 7 <= dimension && has_finder_with_border(grid, column, row, dimension, dimension) {
                penalty += 40;
            }
        }
    }
    // Rule N2: 2x2 uniform blocks.
    for row in 0..dimension - 1 {
        for column in 0..dimension - 1 {
            let color = grid[row * dimension + column];
            if color == grid[row * dimension + column + 1]
                && color == grid[(row + 1) * dimension + column]
                && color == grid[(row + 1) * dimension + column + 1]
            {
                penalty += 3;
            }
        }
    }
    // Rule N4: balance of dark modules around 50% (10 points per 5%, scaled continuously as 2 points per 1%).
    let total = dimension * dimension;
    let deviation = (dark_count * 200).abs_diff(total * 100) / total;
    penalty + deviation
}

fn has_finder_with_border(grid: &[bool], line_origin: usize, offset: usize, stride: usize, dimension: usize) -> bool {
    const FINDER: [bool; 7] = [true, false, true, true, true, false, true];
    let matches_core = FINDER
        .iter()
        .enumerate()
        .all(|(step, &expected)| grid[line_origin + (offset + step) * stride] == expected);
    if !matches_core {
        return false;
    }
    let white_left = offset >= 4 && (1..=4).all(|step| !grid[line_origin + (offset - step) * stride]);
    let white_right = offset + 11 <= dimension && (7..11).all(|step| !grid[line_origin + (offset + step) * stride]);
    white_left || white_right
}

fn add_quiet_zone(grid: &[bool], dimension: usize, border: usize) -> (usize, usize, Vec<bool>) {
    let full = dimension + border * 2;
    let mut padded = vec![false; full * full];
    for row in 0..dimension {
        for column in 0..dimension {
            padded[(row + border) * full + (column + border)] = grid[row * dimension + column];
        }
    }
    (full, full, padded)
}
