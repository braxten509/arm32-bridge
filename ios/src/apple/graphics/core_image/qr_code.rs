//! ISO/IEC 18004 QR Code encoder for Core Image's `CIQRCodeGenerator`.
//!
//! Supports versions 1 through 40, error correction levels L, M, Q, and H, numeric/alphanumeric/byte
//! encoding, GF(256) Reed-Solomon block interleaving, all eight mask patterns with the four
//! standard penalty rules, and BCH format and version information.
//!
//! Used by `super::extra_warps::QrCodeGenerator`. Uses the standard library only.
//!
//! Main parts, in order: error correction table and geometry helpers, bitstream encoding,
//! Reed-Solomon error correction, matrix layout and masking, and the public `encode_qr` entry point.

/// Error correction level from `inputCorrectionLevel`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum CorrectionLevel {
    Low = 0,
    Medium = 1,
    Quartile = 2,
    High = 3,
}

impl CorrectionLevel {
    pub(super) fn from_text(text: &str) -> Self {
        match text.trim().to_ascii_uppercase().as_str() {
            "L" => Self::Low,
            "Q" => Self::Quartile,
            "H" => Self::High,
            _ => Self::Medium,
        }
    }

    /// Two-bit format indicator defined by ISO/IEC 18004 Table 12.
    fn format_bits(self) -> u32 {
        match self {
            Self::Low => 0b01,
            Self::Medium => 0b00,
            Self::Quartile => 0b11,
            Self::High => 0b10,
        }
    }
}

/// Encoded QR symbol as a row-major dark-module grid (`row = 0` is the top row).
pub(super) struct QrSymbol {
    pub(super) side: usize,
    pub(super) dark: Vec<bool>,
}

/// `(ec_codewords_per_block, total_blocks)` per version (1..=40) and level `[L, M, Q, H]`
/// from ISO/IEC 18004 Table 9.
const BLOCK_TABLE: [[(u8, u8); 4]; 40] = [
    [(7, 1), (10, 1), (13, 1), (17, 1)],
    [(10, 1), (16, 1), (22, 1), (28, 1)],
    [(15, 1), (26, 1), (18, 2), (22, 2)],
    [(20, 1), (18, 2), (26, 2), (16, 4)],
    [(26, 1), (24, 2), (18, 4), (22, 4)],
    [(18, 2), (16, 4), (24, 4), (28, 4)],
    [(20, 2), (18, 4), (18, 6), (26, 5)],
    [(24, 2), (22, 4), (22, 6), (26, 6)],
    [(30, 2), (22, 5), (20, 8), (24, 8)],
    [(18, 4), (26, 5), (24, 8), (28, 8)],
    [(20, 4), (30, 5), (28, 8), (24, 11)],
    [(24, 4), (22, 8), (26, 10), (28, 11)],
    [(26, 4), (22, 9), (24, 12), (22, 16)],
    [(30, 4), (24, 9), (20, 16), (24, 16)],
    [(22, 6), (24, 10), (30, 12), (24, 18)],
    [(24, 6), (28, 10), (24, 17), (30, 16)],
    [(28, 6), (28, 11), (28, 16), (28, 19)],
    [(30, 6), (26, 13), (28, 18), (28, 21)],
    [(28, 7), (26, 14), (26, 21), (26, 25)],
    [(28, 8), (26, 16), (30, 20), (28, 25)],
    [(28, 8), (26, 17), (28, 23), (30, 25)],
    [(28, 9), (28, 17), (30, 23), (24, 34)],
    [(30, 9), (28, 18), (30, 25), (30, 30)],
    [(30, 10), (28, 20), (30, 27), (30, 32)],
    [(26, 12), (28, 21), (30, 29), (30, 35)],
    [(28, 12), (28, 23), (28, 34), (30, 37)],
    [(30, 12), (28, 25), (30, 34), (30, 40)],
    [(30, 13), (28, 26), (30, 35), (30, 42)],
    [(30, 14), (28, 28), (30, 38), (30, 45)],
    [(30, 15), (28, 29), (30, 40), (30, 48)],
    [(30, 16), (28, 31), (30, 43), (30, 51)],
    [(30, 17), (28, 33), (30, 45), (30, 54)],
    [(30, 18), (28, 35), (30, 48), (30, 57)],
    [(30, 19), (28, 37), (30, 51), (30, 60)],
    [(30, 19), (28, 38), (30, 53), (30, 63)],
    [(30, 20), (28, 40), (30, 56), (30, 66)],
    [(30, 21), (28, 43), (30, 59), (30, 70)],
    [(30, 22), (28, 45), (30, 62), (30, 74)],
    [(30, 24), (28, 47), (30, 65), (30, 77)],
    [(30, 25), (28, 49), (30, 68), (30, 81)],
];

const ALPHANUMERIC_CHARS: &[u8; 45] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ $%*+-./:";

/// Alignment pattern center coordinates for `version` (ISO/IEC 18004 Annex E).
fn alignment_centers(version: usize) -> Vec<usize> {
    if version <= 1 {
        return Vec::new();
    }
    let count = version / 7 + 2;
    let last = version * 4 + 10;
    let step = if version == 32 {
        26
    } else {
        let raw = (last - 6).div_ceil(count - 1);
        if raw % 2 == 1 {
            raw + 1
        } else {
            raw
        }
    };
    let mut centers = vec![0usize; count];
    centers[0] = 6;
    let mut place = last;
    for slot in (1..count).rev() {
        centers[slot] = place;
        place = place.saturating_sub(step);
    }
    centers
}

/// Total raw data+EC codewords available in `version`.
fn total_codewords(version: usize) -> usize {
    let side = version * 4 + 17;
    let mut bits = side * side - 223 - 2 * (side - 16);
    if version >= 2 {
        let count = version / 7 + 2;
        bits -= (count * count - 3) * 25 - 2 * (count - 2) * 5;
    }
    if version >= 7 {
        bits -= 36;
    }
    bits / 8
}

fn data_codeword_capacity(version: usize, level: CorrectionLevel) -> usize {
    let (ec_per_block, blocks) = BLOCK_TABLE[version - 1][level as usize];
    total_codewords(version) - usize::from(ec_per_block) * usize::from(blocks)
}

#[derive(Clone, Copy)]
enum Mode {
    Numeric,
    Alphanumeric,
    Byte,
}

impl Mode {
    fn for_message(message: &[u8]) -> Self {
        if !message.is_empty() && message.iter().all(|byte| byte.is_ascii_digit()) {
            Self::Numeric
        } else if !message.is_empty() && message.iter().all(|byte| ALPHANUMERIC_CHARS.contains(byte)) {
            Self::Alphanumeric
        } else {
            Self::Byte
        }
    }

    fn indicator(self) -> u32 {
        match self {
            Self::Numeric => 0b0001,
            Self::Alphanumeric => 0b0010,
            Self::Byte => 0b0100,
        }
    }

    fn count_bits(self, version: usize) -> usize {
        match (self, version) {
            (Self::Numeric, 1..=9) => 10,
            (Self::Numeric, 10..=26) => 12,
            (Self::Numeric, _) => 14,
            (Self::Alphanumeric, 1..=9) => 9,
            (Self::Alphanumeric, 10..=26) => 11,
            (Self::Alphanumeric, _) => 13,
            (Self::Byte, 1..=9) => 8,
            (Self::Byte, _) => 16,
        }
    }

    fn payload_bits(self, length: usize) -> usize {
        match self {
            Self::Numeric => {
                (length / 3) * 10
                    + match length % 3 {
                        1 => 4,
                        2 => 7,
                        _ => 0,
                    }
            }
            Self::Alphanumeric => (length / 2) * 11 + (length % 2) * 6,
            Self::Byte => length * 8,
        }
    }
}

struct BitWriter {
    bytes: Vec<u8>,
    bit_count: usize,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            bit_count: 0,
        }
    }

    fn push(&mut self, value: u32, width: usize) {
        for shift in (0..width).rev() {
            let bit = ((value >> shift) & 1) as u8;
            if self.bit_count.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if bit != 0 {
                let last = self.bytes.len() - 1;
                self.bytes[last] |= 1 << (7 - (self.bit_count % 8));
            }
            self.bit_count += 1;
        }
    }
}

fn encode_data_codewords(message: &[u8], mode: Mode, version: usize, level: CorrectionLevel) -> Vec<u8> {
    let capacity_bytes = data_codeword_capacity(version, level);
    let capacity_bits = capacity_bytes * 8;
    let mut writer = BitWriter::new();
    writer.push(mode.indicator(), 4);
    writer.push(message.len() as u32, mode.count_bits(version));
    match mode {
        Mode::Numeric => {
            for chunk in message.chunks(3) {
                let mut number = 0u32;
                for &digit in chunk {
                    number = number * 10 + u32::from(digit - b'0');
                }
                let width = match chunk.len() {
                    1 => 4,
                    2 => 7,
                    _ => 10,
                };
                writer.push(number, width);
            }
        }
        Mode::Alphanumeric => {
            let lookup = |byte: u8| ALPHANUMERIC_CHARS.iter().position(|&item| item == byte).unwrap_or(0) as u32;
            for chunk in message.chunks(2) {
                if chunk.len() == 2 {
                    writer.push(lookup(chunk[0]) * 45 + lookup(chunk[1]), 11);
                } else {
                    writer.push(lookup(chunk[0]), 6);
                }
            }
        }
        Mode::Byte => {
            for &byte in message {
                writer.push(u32::from(byte), 8);
            }
        }
    }
    let terminator = (capacity_bits - writer.bit_count).min(4);
    writer.push(0, terminator);
    let align = (8 - (writer.bit_count % 8)) % 8;
    writer.push(0, align);
    let mut pad_toggle = false;
    while writer.bytes.len() < capacity_bytes {
        writer.bytes.push(if pad_toggle { 0x11 } else { 0xEC });
        pad_toggle = !pad_toggle;
    }
    writer.bytes
}

// ----- GF(256) Reed-Solomon (x^8 + x^4 + x^3 + x^2 + 1) -----

fn gf_multiply(mut left: u8, mut right: u8) -> u8 {
    let mut product = 0u8;
    for _ in 0..8 {
        if right & 1 != 0 {
            product ^= left;
        }
        let carry = left & 0x80 != 0;
        left <<= 1;
        if carry {
            left ^= 0x1D;
        }
        right >>= 1;
    }
    product
}

fn reed_solomon_generator(degree: usize) -> Vec<u8> {
    let mut poly = vec![0u8; degree];
    poly[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for index in 0..degree {
            let next = if index + 1 < degree { poly[index + 1] } else { 0 };
            poly[index] = gf_multiply(poly[index], root) ^ next;
        }
        root = gf_multiply(root, 2);
    }
    poly
}

fn reed_solomon_remainder(data: &[u8], generator: &[u8]) -> Vec<u8> {
    let degree = generator.len();
    let mut remainder = vec![0u8; degree];
    for &byte in data {
        let factor = byte ^ remainder[0];
        remainder.copy_within(1..degree, 0);
        remainder[degree - 1] = 0;
        for (slot, &coeff) in remainder.iter_mut().zip(generator) {
            *slot ^= gf_multiply(coeff, factor);
        }
    }
    remainder
}

fn interleave_codewords(data: &[u8], version: usize, level: CorrectionLevel) -> Vec<u8> {
    let (ec_per_block, blocks) = BLOCK_TABLE[version - 1][level as usize];
    let ec_len = usize::from(ec_per_block);
    let block_count = usize::from(blocks);
    let short_len = data.len() / block_count;
    let long_blocks = data.len() % block_count;
    let short_blocks = block_count - long_blocks;
    let generator = reed_solomon_generator(ec_len);

    let mut data_blocks: Vec<&[u8]> = Vec::with_capacity(block_count);
    let mut ec_blocks: Vec<Vec<u8>> = Vec::with_capacity(block_count);
    let mut cursor = 0;
    for index in 0..block_count {
        let length = short_len + usize::from(index >= short_blocks);
        let slice = &data[cursor..cursor + length];
        cursor += length;
        data_blocks.push(slice);
        ec_blocks.push(reed_solomon_remainder(slice, &generator));
    }

    let mut result = Vec::with_capacity(total_codewords(version));
    for column in 0..=short_len {
        for slice in &data_blocks {
            if let Some(&byte) = slice.get(column) {
                result.push(byte);
            }
        }
    }
    for column in 0..ec_len {
        for block in &ec_blocks {
            result.push(block[column]);
        }
    }
    result
}

// ----- Matrix construction, masking, and BCH format/version bits -----

struct Matrix {
    side: usize,
    dark: Vec<bool>,
    function: Vec<bool>,
}

impl Matrix {
    fn new(version: usize) -> Self {
        let side = version * 4 + 17;
        Self {
            side,
            dark: vec![false; side * side],
            function: vec![false; side * side],
        }
    }

    fn set_function(&mut self, row: usize, column: usize, is_dark: bool) {
        let index = row * self.side + column;
        self.dark[index] = is_dark;
        self.function[index] = true;
    }

    fn draw_finder(&mut self, top: usize, left: usize) {
        for dy in -1i32..=7 {
            for dx in -1i32..=7 {
                let row = top as i32 + dy;
                let col = left as i32 + dx;
                if row < 0 || col < 0 || row >= self.side as i32 || col >= self.side as i32 {
                    continue;
                }
                let in_box = (0..=6).contains(&dx) && (0..=6).contains(&dy);
                let dist = (dx - 3).abs().max((dy - 3).abs());
                let is_dark = in_box && (dist == 3 || dist <= 1);
                self.set_function(row as usize, col as usize, is_dark);
            }
        }
    }

    fn draw_alignment(&mut self, center_row: usize, center_col: usize) {
        for dy in -2i32..=2 {
            for dx in -2i32..=2 {
                let is_dark = dx.abs().max(dy.abs()) != 1;
                self.set_function(
                    (center_row as i32 + dy) as usize,
                    (center_col as i32 + dx) as usize,
                    is_dark,
                );
            }
        }
    }

    fn draw_fixed_patterns(&mut self, version: usize) {
        let side = self.side;
        self.draw_finder(0, 0);
        self.draw_finder(0, side - 7);
        self.draw_finder(side - 7, 0);

        for index in 8..side - 8 {
            let is_dark = index.is_multiple_of(2);
            self.set_function(6, index, is_dark);
            self.set_function(index, 6, is_dark);
        }

        let centers = alignment_centers(version);
        let last_index = centers.len().saturating_sub(1);
        for (row_index, &row) in centers.iter().enumerate() {
            for (col_index, &col) in centers.iter().enumerate() {
                let over_finder = (row_index == 0 && (col_index == 0 || col_index == last_index))
                    || (row_index == last_index && col_index == 0);
                if !over_finder {
                    self.draw_alignment(row, col);
                }
            }
        }

        // Reserve format areas and set the mandatory dark module.
        for index in 0..9 {
            if index != 6 {
                self.set_function(8, index, false);
                self.set_function(index, 8, false);
            }
        }
        for index in 0..8 {
            self.set_function(8, side - 1 - index, false);
            self.set_function(side - 1 - index, 8, false);
        }
        self.set_function(side - 8, 8, true);

        if version >= 7 {
            let bits = version_info_bits(version);
            for bit_index in 0..18 {
                let is_dark = ((bits >> bit_index) & 1) != 0;
                let major = bit_index / 3;
                let minor = side - 11 + (bit_index % 3);
                self.set_function(major, minor, is_dark);
                self.set_function(minor, major, is_dark);
            }
        }
    }

    fn draw_format(&mut self, level: CorrectionLevel, mask: u8) {
        let bits = format_info_bits(level, mask);
        let side = self.side;
        for index in 0..6 {
            self.set_function(index, 8, ((bits >> index) & 1) != 0);
        }
        self.set_function(7, 8, ((bits >> 6) & 1) != 0);
        self.set_function(8, 8, ((bits >> 7) & 1) != 0);
        self.set_function(8, 7, ((bits >> 8) & 1) != 0);
        for index in 9..15 {
            self.set_function(8, 14 - index, ((bits >> index) & 1) != 0);
        }
        for index in 0..8 {
            self.set_function(8, side - 1 - index, ((bits >> index) & 1) != 0);
        }
        for index in 8..15 {
            self.set_function(side - 15 + index, 8, ((bits >> index) & 1) != 0);
        }
        self.set_function(side - 8, 8, true);
    }

    fn place_codewords(&mut self, codewords: &[u8]) {
        let side = self.side;
        let mut bit_index = 0usize;
        let total_bits = codewords.len() * 8;
        let mut right = side as isize - 1;
        let mut upward = true;
        while right >= 1 {
            if right == 6 {
                right -= 1;
            }
            for step in 0..side {
                let row = if upward { side - 1 - step } else { step };
                for offset in 0..2 {
                    let col = (right - offset) as usize;
                    let slot = row * side + col;
                    if !self.function[slot] {
                        let is_dark = if bit_index < total_bits {
                            ((codewords[bit_index / 8] >> (7 - (bit_index % 8))) & 1) != 0
                        } else {
                            false
                        };
                        self.dark[slot] = is_dark;
                        bit_index += 1;
                    }
                }
            }
            upward = !upward;
            right -= 2;
        }
    }

    fn apply_mask(&mut self, mask: u8) {
        let side = self.side;
        for row in 0..side {
            for col in 0..side {
                let slot = row * side + col;
                if !self.function[slot] && mask_matches(mask, row, col) {
                    self.dark[slot] = !self.dark[slot];
                }
            }
        }
    }
}

fn mask_matches(mask: u8, row: usize, col: usize) -> bool {
    match mask {
        0 => (row + col).is_multiple_of(2),
        1 => row.is_multiple_of(2),
        2 => col.is_multiple_of(3),
        3 => (row + col).is_multiple_of(3),
        4 => (row / 2 + col / 3).is_multiple_of(2),
        5 => (row * col) % 2 + (row * col) % 3 == 0,
        6 => ((row * col) % 2 + (row * col) % 3).is_multiple_of(2),
        _ => ((row + col) % 2 + (row * col) % 3).is_multiple_of(2),
    }
}

fn format_info_bits(level: CorrectionLevel, mask: u8) -> u32 {
    let data = (level.format_bits() << 3) | u32::from(mask & 7);
    let mut remainder = data << 10;
    for shift in (0..5).rev() {
        if (remainder >> (shift + 10)) & 1 != 0 {
            remainder ^= 0x537 << shift;
        }
    }
    ((data << 10) | remainder) ^ 0x5412
}

fn version_info_bits(version: usize) -> u32 {
    let data = version as u32;
    let mut remainder = data << 12;
    for shift in (0..6).rev() {
        if (remainder >> (shift + 12)) & 1 != 0 {
            remainder ^= 0x1F25 << shift;
        }
    }
    (data << 12) | remainder
}

fn line_penalty(line: &[bool]) -> usize {
    let mut score = 0usize;
    let mut run = 1usize;
    for index in 1..line.len() {
        if line[index] == line[index - 1] {
            run += 1;
        } else {
            if run >= 5 {
                score += 3 + (run - 5);
            }
            run = 1;
        }
    }
    if run >= 5 {
        score += 3 + (run - 5);
    }
    const FINDER_LEFT: [bool; 11] = [true, false, true, true, true, false, true, false, false, false, false];
    const FINDER_RIGHT: [bool; 11] = [false, false, false, false, true, false, true, true, true, false, true];
    for window in line.windows(11) {
        if window == FINDER_LEFT || window == FINDER_RIGHT {
            score += 40;
        }
    }
    score
}

fn penalty_score(dark: &[bool], side: usize) -> usize {
    let mut score = 0usize;
    let mut column_buffer = vec![false; side];
    for row in 0..side {
        score += line_penalty(&dark[row * side..(row + 1) * side]);
        for col in 0..side {
            column_buffer[col] = dark[col * side + row];
        }
        score += line_penalty(&column_buffer);
    }
    for row in 0..side - 1 {
        for col in 0..side - 1 {
            let color = dark[row * side + col];
            if color == dark[row * side + col + 1]
                && color == dark[(row + 1) * side + col]
                && color == dark[(row + 1) * side + col + 1]
            {
                score += 3;
            }
        }
    }
    let dark_count = dark.iter().filter(|&&cell| cell).count();
    let total = side * side;
    let deviation = ((dark_count * 20) as isize - (total * 10) as isize).unsigned_abs() / total;
    score + deviation * 10
}

/// Encodes `message` as a standard ISO/IEC 18004 QR Code at `level`, or `None` if it exceeds version 40.
pub(super) fn encode_qr(message: &[u8], level: CorrectionLevel) -> Option<QrSymbol> {
    let mode = Mode::for_message(message);
    let version = (1..=40).find(|&ver| {
        let needed_bits = 4 + mode.count_bits(ver) + mode.payload_bits(message.len());
        needed_bits <= data_codeword_capacity(ver, level) * 8
    })?;
    let data = encode_data_codewords(message, mode, version, level);
    let codewords = interleave_codewords(&data, version, level);

    let mut base = Matrix::new(version);
    base.draw_fixed_patterns(version);
    base.place_codewords(&codewords);

    let mut best_penalty = usize::MAX;
    let mut best_dark = Vec::new();
    for mask in 0..8u8 {
        let mut candidate = Matrix {
            side: base.side,
            dark: base.dark.clone(),
            function: base.function.clone(),
        };
        candidate.apply_mask(mask);
        candidate.draw_format(level, mask);
        let penalty = penalty_score(&candidate.dark, candidate.side);
        if penalty < best_penalty {
            best_penalty = penalty;
            best_dark = candidate.dark;
        }
    }
    Some(QrSymbol {
        side: base.side,
        dark: best_dark,
    })
}
