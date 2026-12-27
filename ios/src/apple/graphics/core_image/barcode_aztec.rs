//! ISO/IEC 24778 Aztec code encoder and descriptor renderer.
//!
//! Used by `super::barcode_linear` for `CIAztecCodeGenerator` and `CIBarcodeGenerator`, and by
//! `super::barcode_aztec_decode` for shared character tables and layer math. Uses
//! `super::barcode_rs::rs_encode_words`.
//!
//! Main parts, in order: mode tables, `encode_aztec` / `render_aztec_descriptor`, spiral matrix
//! placement, and optimal shortest-path mode encoder and bit stuffing.

use super::barcode_rs::rs_encode_words;

pub(super) const MODE_UPPER: usize = 0;
pub(super) const MODE_LOWER: usize = 1;
pub(super) const MODE_DIGIT: usize = 2;
pub(super) const MODE_MIXED: usize = 3;
pub(super) const MODE_PUNCT: usize = 4;

/// Mode-latch sequences `(bits, width)` from `[from_mode][to_mode]`.
const LATCH_TABLE: [[(u32, usize); 5]; 5] = [
    [(0, 0), (28, 5), (30, 5), (29, 5), (0x3BE, 10)],
    [(0x1EE, 9), (0, 0), (30, 5), (29, 5), (0x3BE, 10)],
    [(14, 4), (0x1DC, 9), (0, 0), (0x1DD, 9), (0x3BBE, 14)],
    [(29, 5), (28, 5), (0x3BE, 10), (0, 0), (30, 5)],
    [(31, 5), (0x3FC, 10), (0x3FE, 10), (0x3FD, 10), (0, 0)],
];

/// Single-character shift codes `(bits, width)` from `[from_mode][to_mode]`, or `(0, 0)` if none.
const SHIFT_TABLE: [[(u32, usize); 5]; 5] = [
    [(0, 0), (0, 0), (0, 0), (0, 0), (0, 5)],
    [(28, 5), (0, 0), (0, 0), (0, 0), (0, 5)],
    [(15, 4), (0, 0), (0, 0), (0, 0), (0, 4)],
    [(0, 0), (0, 0), (0, 0), (0, 0), (0, 5)],
    [(0, 0), (0, 0), (0, 0), (0, 0), (0, 0)],
];

pub(super) const UPPER_CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub(super) const LOWER_CHARS: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
/// Mixed mode characters for codes `1..=27` (code `28` is Latch to Lower).
pub(super) const MIXED_CHARS: &[u8] =
    b" \x01\x02\x03\x04\x05\x06\x07\x08\x09\x0A\x0B\x0C\x0D\x1B\x1C\x1D\x1E\x1F@\\^_`|~\x7F";
pub(super) const PUNCT_CHARS: &[u8] = b"\r\x00\x00\x00\x00!\"#$%&'()*+,-./:;<=>?[]{}";
pub(super) const DIGIT_CHARS: &[u8] = b"0123456789,.";

/// Encodes `message` into an Aztec symbol with Apple's 2-module white quiet zone.
pub(super) fn encode_aztec(
    message: &[u8],
    correction_percent: f64,
    forced_layers: Option<isize>,
    forced_compact: Option<bool>,
) -> Option<(usize, usize, Vec<bool>)> {
    if message.is_empty() || message.len() > 3832 {
        return None;
    }
    if !correction_percent.is_finite() || !(5.0..=95.0).contains(&correction_percent) {
        return None;
    }
    if let Some(layers) = forced_layers {
        if !(1..=32).contains(&layers) {
            return None;
        }
        if forced_compact == Some(true) && layers > 4 {
            return None;
        }
    }
    let raw_bits = encode_aztec_bits(message);
    if raw_bits.len() > 2048 * 12 {
        return None;
    }

    let candidates: Vec<(bool, usize)> = match (forced_compact, forced_layers) {
        (Some(true), Some(layers)) => vec![(true, layers as usize)],
        (Some(false), Some(layers)) => vec![(false, layers as usize)],
        (None, Some(layers)) if layers <= 3 => vec![(true, layers as usize), (false, layers as usize)],
        (None, Some(layers)) => vec![(false, layers as usize)],
        (Some(true), None) => (1..=4).map(|layers| (true, layers)).collect(),
        (Some(false), None) => (1..=32).map(|layers| (false, layers)).collect(),
        (None, None) => (1..=3)
            .map(|layers| (true, layers))
            .chain((4..=32).map(|layers| (false, layers)))
            .collect(),
    };

    let needed_bits = ((raw_bits.len() as f64) / (1.0 - correction_percent / 100.0)).ceil() as usize + 11;
    let mut chosen: Option<(bool, usize, usize, Vec<u16>)> = None;
    for (compact, layers) in candidates {
        let word_size = word_size_for(layers);
        let total_bits = total_bits_in_layers(layers, compact);
        let total_words = total_bits / word_size;
        let usable_bits = total_words * word_size;
        if usable_bits < needed_bits {
            continue;
        }
        let max_data = if compact { 64 } else { 2048 };
        let stuffed = stuff_bits(&raw_bits, word_size);
        let data_words = stuffed.len();
        if data_words == 0 || data_words > max_data || data_words + 3 > total_words {
            continue;
        }
        chosen = Some((compact, layers, word_size, stuffed));
        break;
    }
    let (compact, layers, word_size, data_words) = chosen?;
    render_aztec_codewords(compact, layers, word_size, &data_words)
}

/// Renders a `CIAztecCodeDescriptor` directly from its error-corrected payload.
pub(super) fn render_aztec_descriptor(
    payload: &[u8],
    compact: bool,
    layers: isize,
    data_codeword_count: isize,
) -> Option<(usize, usize, Vec<bool>)> {
    let max_layers = if compact { 4 } else { 32 };
    let max_data = if compact { 64 } else { 2048 };
    if layers < 1 || (layers as usize) > max_layers || data_codeword_count < 1 {
        return None;
    }
    let layers = layers as usize;
    let data_count = data_codeword_count as usize;
    let word_size = word_size_for(layers);
    let total_words = total_bits_in_layers(layers, compact) / word_size;
    if data_count > max_data || data_count >= total_words {
        return None;
    }
    let required_bytes = (data_count * word_size).div_ceil(8);
    if payload.len() < required_bytes {
        return None;
    }
    let all_ones = (1u16 << word_size) - 1;
    let mut words = Vec::with_capacity(data_count);
    let mut bit_offset = 0usize;
    for _ in 0..data_count {
        let mut word = 0u16;
        for _ in 0..word_size {
            let bit = (payload[bit_offset / 8] >> (7 - (bit_offset % 8))) & 1;
            word = (word << 1) | u16::from(bit);
            bit_offset += 1;
        }
        if word == 0 || word == all_ones {
            return None;
        }
        words.push(word);
    }
    render_aztec_codewords(compact, layers, word_size, &words)
}

fn render_aztec_codewords(
    compact: bool,
    layers: usize,
    word_size: usize,
    data_words: &[u16],
) -> Option<(usize, usize, Vec<bool>)> {
    let max_data = if compact { 64 } else { 2048 };
    let total_bits = total_bits_in_layers(layers, compact);
    let total_words = total_bits / word_size;
    if data_words.is_empty() || data_words.len() > max_data || data_words.len() >= total_words {
        return None;
    }
    let ecc_words = rs_encode_words(
        data_words,
        total_words - data_words.len(),
        word_size,
        gf_poly(word_size),
        1,
    );
    let leading_zeros = total_bits - total_words * word_size;
    let mut stream = vec![false; leading_zeros];
    for &word in data_words.iter().chain(ecc_words.iter()) {
        for shift in (0..word_size).rev() {
            stream.push(((word >> shift) & 1) != 0);
        }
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
        let center = symbol_size / 2;
        for index in 0..half {
            let shifted = index + index / 15;
            alignment_map[half - index - 1] = center - shifted - 1;
            alignment_map[half + index] = center + shifted + 1;
        }
    }

    let mut grid = vec![false; symbol_size * symbol_size];
    let center = symbol_size / 2;
    draw_bullseye(&mut grid, symbol_size, center, compact);
    draw_mode_message(&mut grid, symbol_size, center, compact, layers, data_words.len());

    let mut row_offset = 0usize;
    for layer in 0..layers {
        let row_size = (layers - layer) * 4 + if compact { 9 } else { 12 };
        let low = layer * 2;
        let high = base_size - 1 - low;
        for step in 0..row_size {
            let column_offset = step * 2;
            for band in 0..2 {
                let first_bit = stream[row_offset + column_offset + band];
                let second_bit = stream[row_offset + 2 * row_size + column_offset + band];
                let third_bit = stream[row_offset + 4 * row_size + column_offset + band];
                let fourth_bit = stream[row_offset + 6 * row_size + column_offset + band];
                grid[alignment_map[low + step] * symbol_size + alignment_map[low + band]] = first_bit;
                grid[alignment_map[high - band] * symbol_size + alignment_map[low + step]] = second_bit;
                grid[alignment_map[high - step] * symbol_size + alignment_map[high - band]] = third_bit;
                grid[alignment_map[low + band] * symbol_size + alignment_map[high - step]] = fourth_bit;
            }
        }
        row_offset += row_size * 8;
    }

    let quiet = 2usize;
    let full = symbol_size + quiet * 2;
    let mut padded = vec![false; full * full];
    for row in 0..symbol_size {
        for column in 0..symbol_size {
            padded[(row + quiet) * full + (column + quiet)] = grid[row * symbol_size + column];
        }
    }
    Some((full, full, padded))
}

fn draw_bullseye(grid: &mut [bool], size: usize, center: usize, compact: bool) {
    if !compact {
        for index in 0..size {
            let dark = index.abs_diff(center).is_multiple_of(2);
            for grid_line in (center % 16..size).step_by(16) {
                grid[grid_line * size + index] = dark;
                grid[index * size + grid_line] = dark;
            }
        }
    }
    let radius = if compact { 4usize } else { 6usize };
    for row in center - radius..=center + radius {
        for column in center - radius..=center + radius {
            grid[row * size + column] = false;
        }
    }
    for ring in (0..=radius).step_by(2) {
        let low = center - ring;
        let high = center + ring;
        for offset in low..=high {
            grid[low * size + offset] = true;
            grid[high * size + offset] = true;
            grid[offset * size + low] = true;
            grid[offset * size + high] = true;
        }
    }
    let mark = radius as isize + 1;
    let offsets = [
        (-mark, -mark),
        (-mark, -mark + 1),
        (-mark + 1, -mark),
        (-mark, mark),
        (-mark + 1, mark),
        (mark - 1, mark),
    ];
    for (delta_row, delta_column) in offsets {
        let row = (center as isize + delta_row) as usize;
        let column = (center as isize + delta_column) as usize;
        grid[row * size + column] = true;
    }
}

fn draw_mode_message(grid: &mut [bool], size: usize, center: usize, compact: bool, layers: usize, data_words: usize) {
    let (mode_nibbles, total_nibbles) = if compact {
        let raw = (((layers - 1) as u16) << 6) | ((data_words - 1) as u16);
        (vec![(raw >> 4) & 0xF, raw & 0xF], 7usize)
    } else {
        let raw = (((layers - 1) as u32) << 11) | ((data_words - 1) as u32);
        (
            vec![
                ((raw >> 12) & 0xF) as u16,
                ((raw >> 8) & 0xF) as u16,
                ((raw >> 4) & 0xF) as u16,
                (raw & 0xF) as u16,
            ],
            10usize,
        )
    };
    let ecc = rs_encode_words(&mode_nibbles, total_nibbles - mode_nibbles.len(), 4, 0x13, 1);
    let mut bits = Vec::with_capacity(total_nibbles * 4);
    for &nibble in mode_nibbles.iter().chain(ecc.iter()) {
        for shift in (0..4).rev() {
            bits.push(((nibble >> shift) & 1) != 0);
        }
    }
    if compact {
        for index in 0..7 {
            grid[(center - 5) * size + (center - 3 + index)] = bits[index];
            grid[(center - 3 + index) * size + (center + 5)] = bits[7 + index];
            grid[(center + 5) * size + (center + 3 - index)] = bits[14 + index];
            grid[(center + 3 - index) * size + (center - 5)] = bits[21 + index];
        }
    } else {
        for index in 0..10 {
            let offset = index + usize::from(index >= 5);
            grid[(center - 7) * size + (center - 5 + offset)] = bits[index];
            grid[(center - 5 + offset) * size + (center + 7)] = bits[10 + index];
            grid[(center + 7) * size + (center + 5 - offset)] = bits[20 + index];
            grid[(center + 5 - offset) * size + (center - 7)] = bits[30 + index];
        }
    }
}

pub(super) fn word_size_for(layers: usize) -> usize {
    if layers <= 2 {
        6
    } else if layers <= 8 {
        8
    } else if layers <= 22 {
        10
    } else {
        12
    }
}

pub(super) fn total_bits_in_layers(layers: usize, compact: bool) -> usize {
    (if compact { 88 } else { 112 } + 16 * layers) * layers
}

/// Applies ISO/IEC 24778 bit stuffing: checks the first `word_size - 1` bits and carries the last bit on.
fn stuff_bits(bits: &[bool], word_size: usize) -> Vec<u16> {
    let mask = (1u16 << word_size) - 1;
    let upper_ones = mask >> 1;
    let mut words = Vec::new();
    let mut index = 0usize;
    while index < bits.len() {
        let mut word = 0u16;
        let mut taken = 0usize;
        while taken < word_size && index < bits.len() {
            word = (word << 1) | u16::from(bits[index]);
            index += 1;
            taken += 1;
        }
        if taken < word_size {
            let pad = word_size - taken;
            word = (word << pad) | ((1u16 << pad) - 1);
        }
        let top_bits = word >> 1;
        if top_bits == 0 {
            words.push(1);
            if taken == word_size {
                index -= 1;
            }
        } else if top_bits == upper_ones {
            words.push(mask - 1);
            if taken == word_size {
                index -= 1;
            }
        } else {
            words.push(word);
        }
    }
    words
}

fn char_code_in_mode(byte: u8, mode: usize) -> Option<(u32, usize)> {
    match mode {
        MODE_UPPER => {
            if byte == b' ' {
                Some((1, 5))
            } else {
                UPPER_CHARS
                    .iter()
                    .position(|&item| item == byte)
                    .map(|i| (i as u32 + 2, 5))
            }
        }
        MODE_LOWER => {
            if byte == b' ' {
                Some((1, 5))
            } else {
                LOWER_CHARS
                    .iter()
                    .position(|&item| item == byte)
                    .map(|i| (i as u32 + 2, 5))
            }
        }
        MODE_DIGIT => {
            if byte == b' ' {
                Some((1, 4))
            } else {
                DIGIT_CHARS
                    .iter()
                    .position(|&item| item == byte)
                    .map(|i| (i as u32 + 2, 4))
            }
        }
        MODE_MIXED => MIXED_CHARS
            .iter()
            .position(|&item| item == byte)
            .map(|i| (i as u32 + 1, 5)),
        MODE_PUNCT => {
            if byte == 0 {
                None
            } else {
                PUNCT_CHARS
                    .iter()
                    .position(|&item| item == byte)
                    .map(|i| (i as u32 + 1, 5))
            }
        }
        _ => None,
    }
}

#[derive(Clone)]
enum TokenStep {
    Bits { value: u32, width: usize },
    BinaryShift { start: usize, length: usize },
}

#[derive(Clone)]
struct EncoderState {
    mode: usize,
    binary_count: usize,
    bit_count: usize,
    steps: Vec<TokenStep>,
}

impl EncoderState {
    fn latch_only(&self, target_mode: usize) -> Self {
        let mut next = self.end_binary_shift();
        if target_mode != next.mode {
            let (latch_bits, latch_width) = LATCH_TABLE[next.mode][target_mode];
            next.steps.push(TokenStep::Bits {
                value: latch_bits,
                width: latch_width,
            });
            next.bit_count += latch_width;
            next.mode = target_mode;
        }
        next
    }

    fn latch_and_append(&self, target_mode: usize, code: u32, width: usize) -> Self {
        let mut next = self.latch_only(target_mode);
        next.steps.push(TokenStep::Bits { value: code, width });
        next.bit_count += width;
        next
    }

    fn shift_and_append(&self, target_mode: usize, code: u32, width: usize) -> Option<Self> {
        let mut next = self.end_binary_shift();
        let (shift_bits, shift_width) = SHIFT_TABLE[next.mode][target_mode];
        if shift_width == 0 {
            return None;
        }
        next.steps.push(TokenStep::Bits {
            value: shift_bits,
            width: shift_width,
        });
        next.steps.push(TokenStep::Bits { value: code, width });
        next.bit_count += shift_width + width;
        Some(next)
    }

    fn add_binary_byte(&self, byte_index: usize) -> Self {
        let mut next = self.clone();
        if next.binary_count == 0 {
            if next.mode == MODE_PUNCT || next.mode == MODE_DIGIT {
                let (latch_bits, latch_width) = LATCH_TABLE[next.mode][MODE_UPPER];
                next.steps.push(TokenStep::Bits {
                    value: latch_bits,
                    width: latch_width,
                });
                next.bit_count += latch_width;
                next.mode = MODE_UPPER;
            }
            next.steps.push(TokenStep::BinaryShift {
                start: byte_index,
                length: 1,
            });
            next.binary_count = 1;
            next.bit_count += 18;
            return next;
        }
        if next.binary_count == 2078 {
            next.steps.push(TokenStep::BinaryShift {
                start: byte_index,
                length: 1,
            });
            next.binary_count = 1;
            next.bit_count += 18;
        } else {
            let delta = if next.binary_count == 31 { 19 } else { 8 };
            if let Some(TokenStep::BinaryShift { length, .. }) = next.steps.last_mut() {
                *length += 1;
            }
            next.binary_count += 1;
            next.bit_count += delta;
        }
        next
    }

    fn end_binary_shift(&self) -> Self {
        if self.binary_count == 0 {
            return self.clone();
        }
        let mut next = self.clone();
        next.binary_count = 0;
        next
    }

    fn binary_header_cost(count: usize) -> usize {
        if count == 0 {
            0
        } else if count <= 31 {
            10
        } else {
            21
        }
    }

    fn dominates(&self, other: &Self) -> bool {
        let mut needed = self.bit_count;
        if self.mode != other.mode {
            needed += LATCH_TABLE[self.mode][other.mode].1;
        }
        if self.binary_count < other.binary_count {
            needed += Self::binary_header_cost(other.binary_count) - Self::binary_header_cost(self.binary_count);
        } else if self.binary_count > other.binary_count && other.binary_count > 0 {
            needed += 11;
        }
        needed <= other.bit_count
    }
}

/// Whether one character of `target_mode` can be borrowed while in `mode`.
fn can_shift(mode: usize, target_mode: usize) -> bool {
    SHIFT_TABLE[mode][target_mode].1 > 0
}

/// Encodes `message` using shortest-path dynamic programming over all Aztec modes and binary shift.
fn encode_aztec_bits(message: &[u8]) -> Vec<bool> {
    let mut states = vec![EncoderState {
        mode: MODE_UPPER,
        binary_count: 0,
        bit_count: 0,
        steps: Vec::new(),
    }];
    for (index, &byte) in message.iter().enumerate() {
        let mut next_states = Vec::new();
        for state in &states {
            let direct = char_code_in_mode(byte, state.mode);
            if let Some((code, width)) = direct {
                next_states.push(state.latch_and_append(state.mode, code, width));
            }
            for target_mode in 0..5 {
                if let Some((code, width)) = char_code_in_mode(byte, target_mode) {
                    if target_mode != state.mode {
                        if let Some(shifted) = state.shift_and_append(target_mode, code, width) {
                            next_states.push(shifted);
                        }
                        next_states.push(state.latch_and_append(target_mode, code, width));
                        for latch_mode in 0..5 {
                            if latch_mode != state.mode
                                && latch_mode != target_mode
                                && can_shift(latch_mode, target_mode)
                            {
                                let latched = state.latch_only(latch_mode);
                                if let Some(shifted) = latched.shift_and_append(target_mode, code, width) {
                                    next_states.push(shifted);
                                }
                            }
                        }
                    }
                }
            }
            if state.binary_count > 0 || direct.is_none() {
                next_states.push(state.add_binary_byte(index));
            }
        }
        states = simplify_states(next_states);
    }

    let best = states.into_iter().min_by_key(|state| state.bit_count).unwrap();
    let mut bits = Vec::with_capacity(best.bit_count);
    for step in best.steps {
        match step {
            TokenStep::Bits { value, width } => push_bits(&mut bits, value, width),
            TokenStep::BinaryShift { start, length } => {
                push_bits(&mut bits, 31, 5);
                if length <= 31 {
                    push_bits(&mut bits, length as u32, 5);
                } else {
                    push_bits(&mut bits, 0, 5);
                    push_bits(&mut bits, (length - 31) as u32, 11);
                }
                for &raw in &message[start..start + length] {
                    push_bits(&mut bits, u32::from(raw), 8);
                }
            }
        }
    }
    bits
}

fn simplify_states(candidates: Vec<EncoderState>) -> Vec<EncoderState> {
    let mut kept: Vec<EncoderState> = Vec::new();
    for candidate in candidates {
        let mut dominated = false;
        let mut index = 0usize;
        while index < kept.len() {
            if kept[index].dominates(&candidate) {
                dominated = true;
                break;
            }
            if candidate.dominates(&kept[index]) {
                kept.swap_remove(index);
            } else {
                index += 1;
            }
        }
        if !dominated {
            kept.push(candidate);
        }
    }
    kept
}

fn push_bits(bits: &mut Vec<bool>, value: u32, count: usize) {
    for shift in (0..count).rev() {
        bits.push(((value >> shift) & 1) != 0);
    }
}

pub(super) fn gf_poly(word_size: usize) -> u32 {
    match word_size {
        4 => 0x13,
        6 => 0x43,
        8 => 0x12D,
        10 => 0x409,
        _ => 0x1069,
    }
}
