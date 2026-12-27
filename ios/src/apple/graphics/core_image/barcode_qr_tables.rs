//! ISO/IEC 18004 QR version capacity, block-count, alignment, and deinterleaving tables.
//!
//! Used by `super::barcode_qr` for QR generation and `super::barcodes` for decoding across all
//! 40 QR versions. Uses no other modules.
//!
//! Main parts, in order: `EC_PER_BLOCK`, `BLOCK_COUNTS`, `Level`, capacity and alignment
//! helpers, `is_function_module`, and `deinterleave_data`.

/// Error correction codewords per block for versions 1..=40 across levels `[L, M, Q, H]`.
pub(super) const EC_PER_BLOCK: [[usize; 4]; 40] = [
    [7, 10, 13, 17],
    [10, 16, 22, 28],
    [15, 26, 18, 22],
    [20, 18, 26, 16],
    [26, 24, 18, 22],
    [18, 16, 24, 28],
    [20, 18, 18, 26],
    [24, 22, 22, 26],
    [30, 22, 20, 24],
    [18, 26, 24, 28],
    [20, 30, 28, 24],
    [24, 22, 26, 28],
    [26, 22, 24, 22],
    [30, 24, 20, 24],
    [22, 24, 30, 24],
    [24, 28, 24, 30],
    [28, 28, 28, 28],
    [30, 26, 28, 28],
    [28, 26, 26, 26],
    [28, 26, 30, 28],
    [28, 26, 28, 30],
    [28, 28, 30, 24],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [26, 28, 30, 30],
    [28, 28, 28, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
    [30, 28, 30, 30],
];

/// Total Reed-Solomon block count for versions 1..=40 across levels `[L, M, Q, H]`.
pub(super) const BLOCK_COUNTS: [[usize; 4]; 40] = [
    [1, 1, 1, 1],
    [1, 1, 1, 1],
    [1, 1, 2, 2],
    [1, 2, 2, 4],
    [1, 2, 4, 4],
    [2, 4, 4, 4],
    [2, 4, 6, 5],
    [2, 4, 6, 6],
    [2, 5, 8, 8],
    [4, 5, 8, 8],
    [4, 5, 8, 11],
    [4, 8, 10, 11],
    [4, 9, 12, 16],
    [4, 9, 16, 16],
    [6, 10, 12, 18],
    [6, 10, 17, 16],
    [6, 11, 16, 19],
    [6, 13, 18, 21],
    [7, 14, 21, 25],
    [8, 16, 20, 25],
    [8, 17, 23, 25],
    [9, 17, 23, 34],
    [9, 18, 25, 30],
    [10, 20, 27, 32],
    [12, 21, 29, 35],
    [12, 23, 34, 37],
    [12, 25, 34, 40],
    [13, 26, 35, 42],
    [14, 28, 38, 45],
    [15, 29, 40, 48],
    [16, 31, 43, 51],
    [17, 33, 45, 54],
    [18, 35, 48, 57],
    [19, 37, 51, 60],
    [19, 38, 53, 63],
    [20, 40, 56, 66],
    [21, 43, 59, 70],
    [22, 45, 62, 74],
    [24, 47, 65, 77],
    [25, 49, 68, 81],
];

/// QR error correction level index (`0=L, 1=M, 2=Q, 3=H`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Level {
    Low = 0,
    Medium = 1,
    Quartile = 2,
    High = 3,
}

impl Level {
    pub(super) fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_uppercase().as_str() {
            "L" => Some(Self::Low),
            "M" => Some(Self::Medium),
            "Q" => Some(Self::Quartile),
            "H" => Some(Self::High),
            _ => None,
        }
    }

    pub(super) fn from_code(code: isize) -> Option<Self> {
        match code as u8 {
            b'L' => Some(Self::Low),
            b'M' => Some(Self::Medium),
            b'Q' => Some(Self::Quartile),
            b'H' => Some(Self::High),
            _ => None,
        }
    }

    pub(super) fn format_bits(self) -> u32 {
        match self {
            Self::Low => 1,
            Self::Medium => 0,
            Self::Quartile => 3,
            Self::High => 2,
        }
    }
}

/// Total raw data + ECC codeword capacity of a QR symbol of `version`.
pub(super) fn total_codewords(version: usize) -> usize {
    let dimension = version * 4 + 17;
    let mut raw_modules = dimension * dimension;
    raw_modules -= 192;
    raw_modules -= 2 * (dimension - 16);
    raw_modules -= 1;
    raw_modules -= 30;
    if version >= 7 {
        raw_modules -= 36;
    }
    let count = alignment_centers(version).len();
    if count >= 2 {
        let patterns = count * count - 3;
        let timing_overlaps = (count - 2) * 2;
        raw_modules -= patterns * 25 - timing_overlaps * 5;
    }
    raw_modules / 8
}

/// Data codeword capacity for a QR symbol of `version` at `level`.
pub(super) fn data_codeword_capacity(version: usize, level: Level) -> usize {
    let total = total_codewords(version);
    let ec_length = EC_PER_BLOCK[version - 1][level as usize];
    let block_count = BLOCK_COUNTS[version - 1][level as usize];
    total - ec_length * block_count
}

/// Alignment pattern center coordinates for a QR symbol of `version`.
pub(super) fn alignment_centers(version: usize) -> Vec<usize> {
    if version <= 1 {
        return Vec::new();
    }
    let count = version / 7 + 2;
    let dimension = version * 4 + 17;
    let step = if version == 32 {
        26
    } else {
        ((version * 4 + count * 2 + 1) / (count * 2 - 2)) * 2
    };
    let mut centers = vec![0usize; count];
    centers[0] = 6;
    for index in (1..count).rev() {
        centers[index] = dimension - 7 - (count - 1 - index) * step;
    }
    centers
}

/// Returns whether `(row, column)` is a function module for a QR symbol of `version`.
pub(super) fn is_function_module(version: usize, row: usize, column: usize) -> bool {
    let dimension = version * 4 + 17;
    if row == 6 || column == 6 {
        return true;
    }
    if row < 9 && column < 9 {
        return true;
    }
    if row < 9 && column >= dimension - 8 {
        return true;
    }
    if row >= dimension - 8 && column < 9 {
        return true;
    }
    if version >= 7 && ((row < 6 && column >= dimension - 11) || (column < 6 && row >= dimension - 11)) {
        return true;
    }
    let centers = alignment_centers(version);
    for &center_row in &centers {
        for &center_column in &centers {
            let near_top_left = center_row == 6 && center_column == 6;
            let near_top_right = center_row == 6 && center_column == dimension - 7;
            let near_bottom_left = center_row == dimension - 7 && center_column == 6;
            if near_top_left || near_top_right || near_bottom_left {
                continue;
            }
            if row.abs_diff(center_row) <= 2 && column.abs_diff(center_column) <= 2 {
                return true;
            }
        }
    }
    false
}

/// Reverses QR block interleaving and Reed-Solomon corrects every block for the reader.
///
/// Requires the complete codeword stream (data plus error-correction bytes) and returns `None`
/// if the stream is truncated or any block has uncorrectable errors.
pub(super) fn deinterleave_data(version: usize, correction_level: isize, raw_bytes: &[u8]) -> Option<Vec<u8>> {
    if !(1..=40).contains(&version) {
        return None;
    }
    let level = Level::from_code(correction_level)?;
    let total = total_codewords(version);
    let ec_length = EC_PER_BLOCK[version - 1][level as usize];
    let block_count = BLOCK_COUNTS[version - 1][level as usize];
    let data_total = total.checked_sub(ec_length * block_count)?;
    if raw_bytes.len() < total {
        return None;
    }
    let short_blocks = block_count - (total % block_count);
    let short_length = data_total / block_count;
    let mut blocks: Vec<Vec<u16>> = (0..block_count)
        .map(|block| {
            let size = short_length + usize::from(block >= short_blocks) + ec_length;
            Vec::with_capacity(size)
        })
        .collect();
    let mut offset = 0usize;
    for byte_step in 0..=short_length {
        for (block_index, block) in blocks.iter_mut().enumerate() {
            if byte_step == short_length && block_index < short_blocks {
                continue;
            }
            block.push(u16::from(raw_bytes[offset]));
            offset += 1;
        }
    }
    for _ in 0..ec_length {
        for block in &mut blocks {
            block.push(u16::from(raw_bytes[offset]));
            offset += 1;
        }
    }
    let mut output = Vec::with_capacity(data_total);
    for (block_index, mut block) in blocks.into_iter().enumerate() {
        if !super::barcode_rs::rs_correct(&mut block, ec_length, 8, 0x11D, 0) {
            return None;
        }
        let data_len = short_length + usize::from(block_index >= short_blocks);
        for &word in &block[..data_len] {
            output.push(word as u8);
        }
    }
    Some(output)
}
