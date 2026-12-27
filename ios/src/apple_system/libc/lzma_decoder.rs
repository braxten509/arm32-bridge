//! LZMA1 range decoder and probability state machine for LZMA2 streams.
//!
//! Used by `super::xz_blocks` when decoding compressed LZMA2 chunks inside XZ containers.
//! Uses only the Rust standard library.
//!
//! Main parts, in order: LZMA probability constants, `RangeDecoder`, `LengthDecoder`,
//! and `LzmaDecoder`.

const STATE_COUNT: usize = 12;
const POSITION_BITS_MAXIMUM: usize = 4;
const POSITION_STATE_COUNT: usize = 1 << POSITION_BITS_MAXIMUM;
const LENGTH_POSITION_STATE_COUNT: usize = 4;
const MINIMUM_MATCH_LENGTH: usize = 2;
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

struct RangeDecoder<'a> {
    input: &'a [u8],
    offset: usize,
    range: u32,
    code: u32,
}

impl<'a> RangeDecoder<'a> {
    fn new(input: &'a [u8]) -> Option<Self> {
        if input.len() < 5 || input[0] != 0 {
            return None;
        }
        let code = u32::from_be_bytes([input[1], input[2], input[3], input[4]]);
        Some(Self {
            input,
            offset: 5,
            range: u32::MAX,
            code,
        })
    }

    fn normalize(&mut self) {
        if self.range < TOP_RANGE_VALUE {
            self.range <<= 8;
            let next = self.input.get(self.offset).copied().unwrap_or(0);
            if self.offset < self.input.len() {
                self.offset += 1;
            }
            self.code = (self.code << 8) | u32::from(next);
        }
    }

    fn decode_bit(&mut self, probability: &mut u16) -> u32 {
        self.normalize();
        let bound = (self.range >> BIT_MODEL_TOTAL_BITS) * u32::from(*probability);
        if self.code < bound {
            self.range = bound;
            *probability += ((1u16 << BIT_MODEL_TOTAL_BITS) - *probability) >> MOVE_BIT_COUNT;
            0
        } else {
            self.range -= bound;
            self.code -= bound;
            *probability -= *probability >> MOVE_BIT_COUNT;
            1
        }
    }

    fn decode_bit_tree(&mut self, probabilities: &mut [u16], bits: usize) -> usize {
        let mut symbol = 1usize;
        for _ in 0..bits {
            symbol = (symbol << 1) | (self.decode_bit(&mut probabilities[symbol]) as usize);
        }
        symbol - (1 << bits)
    }

    fn decode_reverse_bit_tree(&mut self, probabilities: &mut [u16], bits: usize) -> usize {
        let mut model = 1usize;
        let mut symbol = 0usize;
        for index in 0..bits {
            let bit = self.decode_bit(&mut probabilities[model]) as usize;
            model = (model << 1) | bit;
            symbol |= bit << index;
        }
        symbol
    }

    fn decode_direct_bits(&mut self, count: usize) -> usize {
        let mut result = 0usize;
        for _ in 0..count {
            self.normalize();
            self.range >>= 1;
            let subtracted = self.code.wrapping_sub(self.range) >> 31;
            self.code = self.code.wrapping_sub(self.range & subtracted.wrapping_sub(1));
            result = (result << 1) | ((1 - subtracted) as usize);
        }
        result
    }
}

struct LengthDecoder {
    choice: u16,
    choice_two: u16,
    low: [[u16; LOW_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
    middle: [[u16; MIDDLE_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
    high: [u16; HIGH_LENGTH_SYMBOLS],
}

impl LengthDecoder {
    fn new() -> Self {
        Self {
            choice: INITIAL_PROBABILITY,
            choice_two: INITIAL_PROBABILITY,
            low: [[INITIAL_PROBABILITY; LOW_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
            middle: [[INITIAL_PROBABILITY; MIDDLE_LENGTH_SYMBOLS]; POSITION_STATE_COUNT],
            high: [INITIAL_PROBABILITY; HIGH_LENGTH_SYMBOLS],
        }
    }

    fn reset(&mut self) {
        *self = Self::new();
    }

    fn decode(&mut self, range: &mut RangeDecoder, position_state: usize) -> usize {
        if range.decode_bit(&mut self.choice) == 0 {
            return range.decode_bit_tree(&mut self.low[position_state], 3);
        }
        if range.decode_bit(&mut self.choice_two) == 0 {
            return LOW_LENGTH_SYMBOLS + range.decode_bit_tree(&mut self.middle[position_state], 3);
        }
        LOW_LENGTH_SYMBOLS + MIDDLE_LENGTH_SYMBOLS + range.decode_bit_tree(&mut self.high, 8)
    }
}

enum MatchStep {
    SingleByte(u8),
    CopyLength(usize),
}

/// Sliding-dictionary LZMA1 decoder driven chunk by chunk from LZMA2 framing.
pub(super) struct LzmaDecoder {
    dictionary: Vec<u8>,
    dictionary_size: usize,
    dictionary_offset: usize,
    dictionary_full: bool,
    literal_context_bits: u32,
    literal_position_bits: u32,
    position_bits_mask: usize,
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
    length_decoder: LengthDecoder,
    repeat_length_decoder: LengthDecoder,
}

impl LzmaDecoder {
    /// Creates a decoder with at least a 4 KiB sliding dictionary.
    pub(super) fn new(dictionary_size: usize) -> Self {
        let size = dictionary_size.max(4096);
        Self {
            dictionary: vec![0u8; size],
            dictionary_size: size,
            dictionary_offset: 0,
            dictionary_full: false,
            literal_context_bits: 3,
            literal_position_bits: 0,
            position_bits_mask: 3,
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
            literal_probabilities: vec![INITIAL_PROBABILITY; 0x300 << 3],
            length_decoder: LengthDecoder::new(),
            repeat_length_decoder: LengthDecoder::new(),
        }
    }

    /// Parses the LZMA1 property byte encoding literal context, literal position, and position bits.
    pub(super) fn set_properties(&mut self, byte: u8) -> Option<()> {
        if byte >= 9 * 5 * 5 {
            return None;
        }
        let context_bits = u32::from(byte % 9);
        let remainder = byte / 9;
        let position_bits = u32::from(remainder % 5);
        let alignment_bits = u32::from(remainder / 5);
        if context_bits + position_bits > 4 {
            return None;
        }
        self.literal_context_bits = context_bits;
        self.literal_position_bits = position_bits;
        self.position_bits_mask = (1usize << alignment_bits) - 1;
        self.literal_probabilities = vec![INITIAL_PROBABILITY; 0x300 << (context_bits + position_bits)];
        Some(())
    }

    /// Clears the sliding dictionary window.
    pub(super) fn reset_dictionary(&mut self) {
        self.dictionary_offset = 0;
        self.dictionary_full = false;
    }

    /// Resets all probability models and repeat distance history without dropping the dictionary.
    pub(super) fn reset_state(&mut self) {
        self.state = 0;
        self.recent_distances = [0; 4];
        self.is_match = [[INITIAL_PROBABILITY; POSITION_STATE_COUNT]; STATE_COUNT];
        self.is_repeat = [INITIAL_PROBABILITY; STATE_COUNT];
        self.is_repeat_group_zero = [INITIAL_PROBABILITY; STATE_COUNT];
        self.is_repeat_group_one = [INITIAL_PROBABILITY; STATE_COUNT];
        self.is_repeat_group_two = [INITIAL_PROBABILITY; STATE_COUNT];
        self.is_short_repeat = [[INITIAL_PROBABILITY; POSITION_STATE_COUNT]; STATE_COUNT];
        self.position_slot = [[INITIAL_PROBABILITY; POSITION_SLOTS]; LENGTH_POSITION_STATE_COUNT];
        self.position_decoders = [INITIAL_PROBABILITY; 1 + FULL_DISTANCE_COUNT - END_POSITION_MODEL_INDEX];
        self.align_decoder = [INITIAL_PROBABILITY; ALIGN_TABLE_SIZE];
        self.literal_probabilities.fill(INITIAL_PROBABILITY);
        self.length_decoder.reset();
        self.repeat_length_decoder.reset();
    }

    /// Feeds uncompressed bytes into the dictionary so later LZMA chunks can reference them.
    pub(super) fn append_raw(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.push_byte(byte);
        }
    }

    fn push_byte(&mut self, byte: u8) {
        self.dictionary[self.dictionary_offset] = byte;
        self.dictionary_offset += 1;
        if self.dictionary_offset == self.dictionary_size {
            self.dictionary_offset = 0;
            self.dictionary_full = true;
        }
    }

    fn get_byte(&self, distance: usize) -> Option<u8> {
        let available = if self.dictionary_full {
            self.dictionary_size
        } else {
            self.dictionary_offset
        };
        if distance >= available {
            return None;
        }
        let index = if self.dictionary_offset > distance {
            self.dictionary_offset - distance - 1
        } else {
            self.dictionary_size + self.dictionary_offset - distance - 1
        };
        Some(self.dictionary[index])
    }

    /// Decodes `expected_length` bytes from one range-coded LZMA chunk into `output`.
    pub(super) fn decode_chunk(&mut self, payload: &[u8], expected_length: usize, output: &mut Vec<u8>) -> Option<()> {
        let mut range = RangeDecoder::new(payload)?;
        let mut written = 0usize;
        while written < expected_length {
            let position_state = self.dictionary_offset & self.position_bits_mask;
            if range.decode_bit(&mut self.is_match[self.state][position_state]) == 0 {
                let byte = self.decode_literal(&mut range)?;
                self.push_byte(byte);
                output.push(byte);
                written += 1;
                continue;
            }
            match self.decode_match_or_short_repeat(&mut range, position_state, expected_length - written)? {
                MatchStep::SingleByte(byte) => {
                    self.push_byte(byte);
                    output.push(byte);
                    written += 1;
                }
                MatchStep::CopyLength(length) => {
                    for _ in 0..length {
                        let byte = self.get_byte(self.recent_distances[0])?;
                        self.push_byte(byte);
                        output.push(byte);
                    }
                    written += length;
                }
            }
        }
        Some(())
    }

    fn decode_literal(&mut self, range: &mut RangeDecoder) -> Option<u8> {
        let previous = self.get_byte(0).unwrap_or(0);
        let literal_position_mask = (1usize << self.literal_position_bits) - 1;
        let table_index = ((self.dictionary_offset & literal_position_mask) << self.literal_context_bits)
            + (usize::from(previous) >> (8 - self.literal_context_bits));
        let match_byte_start = if self.state >= 7 {
            Some(usize::from(self.get_byte(self.recent_distances[0])?))
        } else {
            None
        };
        let probabilities = &mut self.literal_probabilities[table_index * 0x300..(table_index + 1) * 0x300];
        let mut symbol = 1usize;
        if let Some(mut match_byte) = match_byte_start {
            while symbol < 0x100 {
                let match_bit = (match_byte >> 7) & 1;
                match_byte <<= 1;
                let bit = range.decode_bit(&mut probabilities[((1 + match_bit) << 8) + symbol]) as usize;
                symbol = (symbol << 1) | bit;
                if match_bit != bit {
                    break;
                }
            }
        }
        while symbol < 0x100 {
            symbol = (symbol << 1) | (range.decode_bit(&mut probabilities[symbol]) as usize);
        }
        self.state = match self.state {
            0..=3 => 0,
            4..=9 => self.state - 3,
            _ => self.state - 6,
        };
        Some((symbol - 0x100) as u8)
    }

    fn decode_match_or_short_repeat(
        &mut self,
        range: &mut RangeDecoder,
        position_state: usize,
        remaining: usize,
    ) -> Option<MatchStep> {
        let length = if range.decode_bit(&mut self.is_repeat[self.state]) == 1 {
            if range.decode_bit(&mut self.is_repeat_group_zero[self.state]) == 0 {
                if range.decode_bit(&mut self.is_short_repeat[self.state][position_state]) == 0 {
                    self.state = if self.state < 7 { 9 } else { 11 };
                    return Some(MatchStep::SingleByte(self.get_byte(self.recent_distances[0])?));
                }
            } else {
                let distance = if range.decode_bit(&mut self.is_repeat_group_one[self.state]) == 0 {
                    self.recent_distances[1]
                } else if range.decode_bit(&mut self.is_repeat_group_two[self.state]) == 0 {
                    let value = self.recent_distances[2];
                    self.recent_distances[2] = self.recent_distances[1];
                    value
                } else {
                    let value = self.recent_distances[3];
                    self.recent_distances[3] = self.recent_distances[2];
                    self.recent_distances[2] = self.recent_distances[1];
                    value
                };
                self.recent_distances[1] = self.recent_distances[0];
                self.recent_distances[0] = distance;
            }
            self.state = if self.state < 7 { 8 } else { 11 };
            self.repeat_length_decoder.decode(range, position_state) + MINIMUM_MATCH_LENGTH
        } else {
            self.recent_distances[3] = self.recent_distances[2];
            self.recent_distances[2] = self.recent_distances[1];
            self.recent_distances[1] = self.recent_distances[0];
            let decoded_length = self.length_decoder.decode(range, position_state) + MINIMUM_MATCH_LENGTH;
            self.state = if self.state < 7 { 7 } else { 10 };
            let length_state = (decoded_length - MINIMUM_MATCH_LENGTH).min(LENGTH_POSITION_STATE_COUNT - 1);
            let slot = range.decode_bit_tree(&mut self.position_slot[length_state], 6);
            self.recent_distances[0] = self.decode_distance(range, slot);
            decoded_length
        };
        if length > remaining {
            return None;
        }
        Some(MatchStep::CopyLength(length))
    }

    fn decode_distance(&mut self, range: &mut RangeDecoder, slot: usize) -> usize {
        if slot < START_POSITION_MODEL_INDEX {
            return slot;
        }
        let direct_bits = (slot >> 1) - 1;
        let mut distance = (2 | (slot & 1)) << direct_bits;
        if slot < END_POSITION_MODEL_INDEX {
            distance += range.decode_reverse_bit_tree(&mut self.position_decoders[distance - slot..], direct_bits);
        } else {
            distance += range.decode_direct_bits(direct_bits - ALIGN_BIT_COUNT) << ALIGN_BIT_COUNT;
            distance += range.decode_reverse_bit_tree(&mut self.align_decoder, ALIGN_BIT_COUNT);
        }
        distance
    }
}
