//! LZMA1 range encoder and hash-chain match finder for standard LZMA2 / XZ compression.
//!
//! Used by `super::xz_blocks` when encoding `COMPRESSION_LZMA` one-shot buffers and streams.
//! Uses only the Rust standard library.
//!
//! Main parts, in order: LZMA probability constants, `RangeEncoder`, `LengthEncoder`,
//! `HashMatcher`, and `LzmaEncoder`.

const STATE_COUNT: usize = 12;
const POSITION_STATE_COUNT: usize = 16;
const LENGTH_POSITION_STATE_COUNT: usize = 4;
const MINIMUM_MATCH_LENGTH: usize = 2;
const MAXIMUM_MATCH_LENGTH: usize = 273;
const LOW_LENGTH_SYMBOLS: usize = 8;
const MIDDLE_LENGTH_SYMBOLS: usize = 8;
const HIGH_LENGTH_SYMBOLS: usize = 256;
const POSITION_SLOTS: usize = 64;
const START_POSITION_MODEL_INDEX: usize = 4;
const END_POSITION_MODEL_INDEX: usize = 14;
const FULL_DISTANCE_COUNT: usize = 1 << (END_POSITION_MODEL_INDEX / 2);
const ALIGN_BIT_COUNT: usize = 4;
const ALIGN_TABLE_SIZE: usize = 1 << ALIGN_BIT_COUNT;
const INITIAL_PROBABILITY: u16 = 1024;
const BIT_MODEL_TOTAL_BITS: u32 = 11;
const MOVE_BIT_COUNT: u32 = 5;
const TOP_RANGE_VALUE: u32 = 1 << 24;
const LITERAL_CONTEXT_BITS: u32 = 3;
const POSITION_BITS_MASK: usize = 3;
const HASH_BITS: usize = 15;
const HASH_SIZE: usize = 1 << HASH_BITS;
const MAXIMUM_CHAIN_STEPS: usize = 32;
const MAXIMUM_TWO_BYTE_DISTANCE: usize = 128;

/// Standard LZMA property byte for `lc = 3, lp = 0, pb = 2`.
pub(super) const DEFAULT_PROPERTIES: u8 = 0x5D;
/// Dictionary size (`64 KiB`, encoded in XZ block header as `0x08`).
pub(super) const ENCODER_DICTIONARY_SIZE: usize = 65_536;
/// XZ LZMA2 filter property byte for `ENCODER_DICTIONARY_SIZE`.
pub(super) const ENCODER_DICTIONARY_PROPERTY: u8 = 0x08;

struct RangeEncoder {
    output: Vec<u8>,
    low: u64,
    range: u32,
    cache: u8,
    cache_size: u64,
}

impl RangeEncoder {
    fn new(capacity: usize) -> Self {
        Self {
            output: Vec::with_capacity(capacity),
            low: 0,
            range: u32::MAX,
            cache: 0,
            cache_size: 1,
        }
    }

    fn shift_low(&mut self) {
        let carry = (self.low >> 32) as u32;
        if carry != 0 || self.low < 0xFF00_0000 {
            let mut byte = self.cache;
            loop {
                self.output.push(byte.wrapping_add(carry as u8));
                byte = 0xFF;
                self.cache_size -= 1;
                if self.cache_size == 0 {
                    break;
                }
            }
            self.cache = ((self.low >> 24) & 0xFF) as u8;
        }
        self.cache_size += 1;
        self.low = (self.low & 0x00FF_FFFF) << 8;
    }

    fn encode_bit(&mut self, probability: &mut u16, bit: u32) {
        let bound = (self.range >> BIT_MODEL_TOTAL_BITS) * u32::from(*probability);
        if bit == 0 {
            self.range = bound;
            *probability += ((1u16 << BIT_MODEL_TOTAL_BITS) - *probability) >> MOVE_BIT_COUNT;
        } else {
            self.low += u64::from(bound);
            self.range -= bound;
            *probability -= *probability >> MOVE_BIT_COUNT;
        }
        if self.range < TOP_RANGE_VALUE {
            self.range <<= 8;
            self.shift_low();
        }
    }

    fn encode_bit_tree(&mut self, probabilities: &mut [u16], bits: usize, symbol: usize) {
        let mut model = 1usize;
        for shift in (0..bits).rev() {
            let bit = (symbol >> shift) & 1;
            self.encode_bit(&mut probabilities[model], bit as u32);
            model = (model << 1) | bit;
        }
    }

    fn encode_reverse_bit_tree(&mut self, probabilities: &mut [u16], bits: usize, symbol: usize) {
        let mut model = 1usize;
        for index in 0..bits {
            let bit = (symbol >> index) & 1;
            self.encode_bit(&mut probabilities[model], bit as u32);
            model = (model << 1) | bit;
        }
    }

    fn encode_direct_bits(&mut self, value: usize, count: usize) {
        for shift in (0..count).rev() {
            self.range >>= 1;
            if ((value >> shift) & 1) != 0 {
                self.low += u64::from(self.range);
            }
            if self.range < TOP_RANGE_VALUE {
                self.range <<= 8;
                self.shift_low();
            }
        }
    }

    fn finish(mut self) -> Vec<u8> {
        for _ in 0..5 {
            self.shift_low();
        }
        self.output
    }
}

struct LengthEncoder {
    choice: u16,
    choice_two: u16,
    low: [[u16; LOW_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
    middle: [[u16; MIDDLE_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
    high: [u16; HIGH_LENGTH_SYMBOLS],
}

impl LengthEncoder {
    fn new() -> Self {
        Self {
            choice: INITIAL_PROBABILITY,
            choice_two: INITIAL_PROBABILITY,
            low: [[INITIAL_PROBABILITY; LOW_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
            middle: [[INITIAL_PROBABILITY; MIDDLE_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
            high: [INITIAL_PROBABILITY; HIGH_LENGTH_SYMBOLS],
        }
    }

    fn encode(&mut self, range: &mut RangeEncoder, symbol: usize, position_state: usize) {
        if symbol < LOW_LENGTH_SYMBOLS {
            range.encode_bit(&mut self.choice, 0);
            range.encode_bit_tree(&mut self.low[position_state], 3, symbol);
        } else if symbol < LOW_LENGTH_SYMBOLS + MIDDLE_LENGTH_SYMBOLS {
            range.encode_bit(&mut self.choice, 1);
            range.encode_bit(&mut self.choice_two, 0);
            range.encode_bit_tree(&mut self.middle[position_state], 3, symbol - LOW_LENGTH_SYMBOLS);
        } else {
            range.encode_bit(&mut self.choice, 1);
            range.encode_bit(&mut self.choice_two, 1);
            range.encode_bit_tree(&mut self.high, 8, symbol - LOW_LENGTH_SYMBOLS - MIDDLE_LENGTH_SYMBOLS);
        }
    }
}

/// Sliding-window hash chain locating longest matches up to `ENCODER_DICTIONARY_SIZE`.
struct HashMatcher {
    heads: Vec<usize>,
    links: Vec<usize>,
    window_mask: usize,
}

impl HashMatcher {
    fn new() -> Self {
        Self {
            heads: vec![0; HASH_SIZE],
            links: vec![0; ENCODER_DICTIONARY_SIZE],
            window_mask: ENCODER_DICTIONARY_SIZE - 1,
        }
    }

    fn hash_three(window: &[u8], position: usize) -> usize {
        let first = usize::from(window[position]);
        let second = usize::from(window[position + 1]);
        let third = usize::from(window[position + 2]);
        let mixed = (first << 16) ^ (second << 8) ^ third;
        ((mixed.wrapping_mul(2_654_435_761)) >> (usize::BITS as usize - HASH_BITS)) & (HASH_SIZE - 1)
    }

    fn insert(&mut self, window: &[u8], position: usize) {
        if position + 3 > window.len() {
            return;
        }
        let slot = Self::hash_three(window, position);
        let previous = self.heads[slot];
        self.links[position & self.window_mask] = previous;
        self.heads[slot] = position + 1;
    }

    /// Finds `(distance, length)` for the best match at `position` within `window`.
    fn find_best(&self, window: &[u8], position: usize, max_length: usize) -> Option<(usize, usize)> {
        if position + 3 > window.len() || max_length < 3 {
            return None;
        }
        let slot = Self::hash_three(window, position);
        let mut cursor = self.heads[slot];
        let mut best_length = 2usize;
        let mut best_distance = 0usize;
        let mut steps = 0usize;

        while cursor > 0 && steps < MAXIMUM_CHAIN_STEPS {
            let candidate = cursor - 1;
            if candidate >= position {
                break;
            }
            let distance = position - candidate - 1;
            if distance >= ENCODER_DICTIONARY_SIZE {
                break;
            }
            if window[candidate + best_length] == window[position + best_length]
                && window[candidate] == window[position]
            {
                let mut length = 0usize;
                while length < max_length && window[candidate + length] == window[position + length] {
                    length += 1;
                }
                if length > best_length {
                    best_length = length;
                    best_distance = distance;
                    if best_length == max_length {
                        break;
                    }
                }
            }
            cursor = self.links[candidate & self.window_mask];
            steps += 1;
        }

        if best_length >= 3 {
            Some((best_distance, best_length))
        } else {
            None
        }
    }
}

/// LZMA1 probability model encoding one self-contained LZMA2 chunk over a sliding history window.
pub(super) struct LzmaEncoder {
    state: usize,
    recent_distances: [usize; 4],
    is_match: [[u16; POSITION_STATE_COUNT]; STATE_COUNT],
    is_repeat: [u16; STATE_COUNT],
    is_repeat_group_zero: [u16; STATE_COUNT],
    is_repeat_group_one: [u16; STATE_COUNT],
    is_repeat_group_two: [u16; STATE_COUNT],
    is_short_repeat: [[u16; POSITION_STATE_COUNT]; STATE_COUNT],
    position_slot: [[u16; POSITION_SLOTS]; LENGTH_POSITION_STATE_COUNT],
    position_decoders: [u16; 1 + FULL_DISTANCE_COUNT - END_POSITION_MODEL_INDEX],
    align_decoder: [u16; ALIGN_TABLE_SIZE],
    literal_probabilities: Vec<u16>,
    length_encoder: LengthEncoder,
    repeat_length_encoder: LengthEncoder,
}

impl LzmaEncoder {
    /// Creates a fresh LZMA1 encoder initialized to default probabilities.
    pub(super) fn new() -> Self {
        Self {
            state: 0,
            recent_distances: [0; 4],
            is_match: [[INITIAL_PROBABILITY; POSITION_STATE_COUNT]; STATE_COUNT],
            is_repeat: [INITIAL_PROBABILITY; STATE_COUNT],
            is_repeat_group_zero: [INITIAL_PROBABILITY; STATE_COUNT],
            is_repeat_group_one: [INITIAL_PROBABILITY; STATE_COUNT],
            is_repeat_group_two: [INITIAL_PROBABILITY; STATE_COUNT],
            is_short_repeat: [[INITIAL_PROBABILITY; POSITION_STATE_COUNT]; STATE_COUNT],
            position_slot: [[INITIAL_PROBABILITY; POSITION_SLOTS]; LENGTH_POSITION_STATE_COUNT],
            position_decoders: [INITIAL_PROBABILITY; 1 + FULL_DISTANCE_COUNT - END_POSITION_MODEL_INDEX],
            align_decoder: [INITIAL_PROBABILITY; ALIGN_TABLE_SIZE],
            literal_probabilities: vec![INITIAL_PROBABILITY; 0x300 << LITERAL_CONTEXT_BITS],
            length_encoder: LengthEncoder::new(),
            repeat_length_encoder: LengthEncoder::new(),
        }
    }

    /// Encodes `window[chunk_start..]` using prior bytes in `window[..chunk_start]` as history.
    ///
    /// `absolute_start` is the decoder's dictionary offset at `chunk_start` (modulo `ENCODER_DICTIONARY_SIZE`),
    /// keeping `position_state` aligned with the decoder across multiple LZMA2 chunks.
    pub(super) fn encode_chunk(window: &[u8], chunk_start: usize, absolute_start: usize) -> Vec<u8> {
        let mut encoder = Self::new();
        let mut range = RangeEncoder::new(window.len().saturating_sub(chunk_start));
        let mut matcher = HashMatcher::new();

        let history_begin = chunk_start.saturating_sub(ENCODER_DICTIONARY_SIZE);
        for index in history_begin..chunk_start {
            matcher.insert(window, index);
        }

        let mut position = chunk_start;
        while position < window.len() {
            let remaining = window.len() - position;
            let max_length = remaining.min(MAXIMUM_MATCH_LENGTH);
            let dictionary_position = absolute_start + (position - chunk_start);
            let position_state = dictionary_position & POSITION_BITS_MASK;

            // Check repeat distances first.
            let mut best_repeat_index = None;
            let mut best_repeat_length = 0usize;
            for rep_index in 0..4 {
                let distance = encoder.recent_distances[rep_index];
                if position <= distance || distance >= ENCODER_DICTIONARY_SIZE {
                    continue;
                }
                let origin = position - distance - 1;
                let mut length = 0usize;
                while length < max_length && window[origin + length] == window[position + length] {
                    length += 1;
                }
                if length > best_repeat_length {
                    best_repeat_length = length;
                    best_repeat_index = Some(rep_index);
                }
            }

            let normal_match = matcher.find_best(window, position, max_length);
            let short_match = if normal_match.is_none() && max_length >= MINIMUM_MATCH_LENGTH {
                find_short_two_byte(window, position)
            } else {
                None
            };
            let best_normal = normal_match.or(short_match);

            // Prefer a repeat match if it is at least 2 bytes and competitive with normal matches.
            if let Some(rep_index) = best_repeat_index {
                let normal_length = best_normal.map_or(0, |(_, length)| length);
                if best_repeat_length >= MINIMUM_MATCH_LENGTH && best_repeat_length + 1 >= normal_length {
                    encoder.encode_repeat(&mut range, position_state, rep_index, best_repeat_length);
                    for step in 0..best_repeat_length {
                        matcher.insert(window, position + step);
                    }
                    position += best_repeat_length;
                    continue;
                }
                if rep_index == 0 && best_repeat_length == 1 && normal_length < 3 {
                    encoder.encode_short_repeat(&mut range, position_state);
                    matcher.insert(window, position);
                    position += 1;
                    continue;
                }
            }

            if let Some((distance, length)) = best_normal {
                encoder.encode_match(&mut range, position_state, distance, length);
                for step in 0..length {
                    matcher.insert(window, position + step);
                }
                position += length;
                continue;
            }

            encoder.encode_literal(&mut range, window, position, position_state);
            matcher.insert(window, position);
            position += 1;
        }

        range.finish()
    }

    fn encode_literal(&mut self, range: &mut RangeEncoder, window: &[u8], position: usize, position_state: usize) {
        range.encode_bit(&mut self.is_match[self.state][position_state], 0);
        let byte = window[position];
        let previous = if position > 0 { window[position - 1] } else { 0 };
        let table_index = usize::from(previous) >> (8 - LITERAL_CONTEXT_BITS);
        let probabilities = &mut self.literal_probabilities[table_index * 0x300..(table_index + 1) * 0x300];

        let mut symbol = 1usize;
        if self.state >= 7 {
            let match_byte = if position > self.recent_distances[0] {
                window[position - self.recent_distances[0] - 1]
            } else {
                0
            };
            let mut matched = true;
            for shift in (0..8).rev() {
                let bit = usize::from((byte >> shift) & 1);
                if matched {
                    let match_bit = usize::from((match_byte >> shift) & 1);
                    range.encode_bit(&mut probabilities[((1 + match_bit) << 8) + symbol], bit as u32);
                    if match_bit != bit {
                        matched = false;
                    }
                } else {
                    range.encode_bit(&mut probabilities[symbol], bit as u32);
                }
                symbol = (symbol << 1) | bit;
            }
        } else {
            for shift in (0..8).rev() {
                let bit = usize::from((byte >> shift) & 1);
                range.encode_bit(&mut probabilities[symbol], bit as u32);
                symbol = (symbol << 1) | bit;
            }
        }

        self.state = match self.state {
            0..=3 => 0,
            4..=9 => self.state - 3,
            _ => self.state - 6,
        };
    }

    fn encode_short_repeat(&mut self, range: &mut RangeEncoder, position_state: usize) {
        range.encode_bit(&mut self.is_match[self.state][position_state], 1);
        range.encode_bit(&mut self.is_repeat[self.state], 1);
        range.encode_bit(&mut self.is_repeat_group_zero[self.state], 0);
        range.encode_bit(&mut self.is_short_repeat[self.state][position_state], 0);
        self.state = if self.state < 7 { 9 } else { 11 };
    }

    fn encode_repeat(&mut self, range: &mut RangeEncoder, position_state: usize, rep_index: usize, length: usize) {
        range.encode_bit(&mut self.is_match[self.state][position_state], 1);
        range.encode_bit(&mut self.is_repeat[self.state], 1);
        if rep_index == 0 {
            range.encode_bit(&mut self.is_repeat_group_zero[self.state], 0);
            range.encode_bit(&mut self.is_short_repeat[self.state][position_state], 1);
        } else {
            range.encode_bit(&mut self.is_repeat_group_zero[self.state], 1);
            let distance = self.recent_distances[rep_index];
            if rep_index == 1 {
                range.encode_bit(&mut self.is_repeat_group_one[self.state], 0);
            } else {
                range.encode_bit(&mut self.is_repeat_group_one[self.state], 1);
                if rep_index == 2 {
                    range.encode_bit(&mut self.is_repeat_group_two[self.state], 0);
                    self.recent_distances[2] = self.recent_distances[1];
                } else {
                    range.encode_bit(&mut self.is_repeat_group_two[self.state], 1);
                    self.recent_distances[3] = self.recent_distances[2];
                    self.recent_distances[2] = self.recent_distances[1];
                }
            }
            self.recent_distances[1] = self.recent_distances[0];
            self.recent_distances[0] = distance;
        }
        self.state = if self.state < 7 { 8 } else { 11 };
        self.repeat_length_encoder
            .encode(range, length - MINIMUM_MATCH_LENGTH, position_state);
    }

    fn encode_match(&mut self, range: &mut RangeEncoder, position_state: usize, distance: usize, length: usize) {
        range.encode_bit(&mut self.is_match[self.state][position_state], 1);
        range.encode_bit(&mut self.is_repeat[self.state], 0);
        self.recent_distances[3] = self.recent_distances[2];
        self.recent_distances[2] = self.recent_distances[1];
        self.recent_distances[1] = self.recent_distances[0];
        self.recent_distances[0] = distance;

        self.length_encoder
            .encode(range, length - MINIMUM_MATCH_LENGTH, position_state);
        self.state = if self.state < 7 { 7 } else { 10 };

        let length_state = (length - MINIMUM_MATCH_LENGTH).min(LENGTH_POSITION_STATE_COUNT - 1);
        let slot = distance_slot(distance);
        range.encode_bit_tree(&mut self.position_slot[length_state], 6, slot);

        if slot >= START_POSITION_MODEL_INDEX {
            let direct_bits = (slot >> 1) - 1;
            let base = (2 | (slot & 1)) << direct_bits;
            let remainder = distance - base;
            if slot < END_POSITION_MODEL_INDEX {
                range.encode_reverse_bit_tree(&mut self.position_decoders[base - slot..], direct_bits, remainder);
            } else {
                range.encode_direct_bits(remainder >> ALIGN_BIT_COUNT, direct_bits - ALIGN_BIT_COUNT);
                range.encode_reverse_bit_tree(
                    &mut self.align_decoder,
                    ALIGN_BIT_COUNT,
                    remainder & (ALIGN_TABLE_SIZE - 1),
                );
            }
        }
    }
}

/// Computes the 6-bit LZMA distance slot for `distance`.
fn distance_slot(distance: usize) -> usize {
    if distance < START_POSITION_MODEL_INDEX {
        return distance;
    }
    let msb = (usize::BITS - 1 - distance.leading_zeros()) as usize;
    (msb << 1) + ((distance >> (msb - 1)) & 1)
}

/// Looks back a short distance for a 2-byte match when no 3-byte match exists.
fn find_short_two_byte(window: &[u8], position: usize) -> Option<(usize, usize)> {
    let limit = position.min(MAXIMUM_TWO_BYTE_DISTANCE);
    for distance in 0..limit {
        let origin = position - distance - 1;
        if window[origin] == window[position] && window[origin + 1] == window[position + 1] {
            return Some((distance, 2));
        }
    }
    None
}
