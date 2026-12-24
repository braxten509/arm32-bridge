//! A bzip2 decompressor that takes its input a piece at a time.
//!
//! Used by `super` (the `BZ2_bzRead` calls). Follows the bzip2 1.0.8 library: the same format
//! checks and the same error codes. Uses `super::huffman` and `super::random_table`.
//!
//! Main parts, in order: constants and types, `Decoder::read`, the stream and block readers, and
//! the undoing of the run-length step that bzip2 applies first when compressing.

use super::huffman::HuffmanCode;
use super::random_table::RANDOM_DISTANCES;
use super::{BZ_DATA_ERROR, BZ_DATA_ERROR_MAGIC, BZ_SEQUENCE_ERROR, BZ_UNEXPECTED_EOF};

/// A block holds at most this many bytes times the digit in the stream's header.
const BLOCK_SIZE_STEP: usize = 100_000;
const BLOCK_MAGIC: u64 = 0x3141_5926_5359;
const END_MAGIC: u64 = 0x1772_4538_5090;
const MOST_SELECTORS: usize = 18002;
const FEWEST_TABLES: u32 = 2;
const MOST_TABLES: u32 = 6;
const LONGEST_CODE: i32 = 20;
const SYMBOLS_PER_SELECTOR: usize = 50;
/// The two symbols that spell the length of a run of the front byte.
const RUN_DIGIT_ONE: usize = 0;
const RUN_DIGIT_TWO: usize = 1;
/// A run's place value may not reach this (the library's guard against overflow).
const LARGEST_RUN_PLACE: usize = 2 * 1024 * 1024;
/// Equal bytes in a row after which the next byte says how many more follow.
const RUN_BEFORE_COUNT: u32 = 4;
const CRC_POLYNOMIAL: u32 = 0x04C1_1DB7;
const CRC_TABLE: [u32; 256] = crc_table();

/// Where the compressed bytes come from.
pub(super) trait Source {
    /// Replaces `buffer` with the next bytes (none at the end), or gives a bzip2 error code.
    fn fill(&mut self, buffer: &mut Vec<u8>) -> Result<(), i32>;
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Header,
    Block,
    Ended,
    Failed(i32),
}

/// One bzip2 stream being decompressed.
pub(super) struct Decoder<S> {
    source: S,
    input: Vec<u8>,
    input_position: usize,
    bits: u64,
    bit_count: u32,
    state: State,
    block_limit: usize,
    stream_crc: u32,
    /// The block: each entry's low byte is data, the rest the link of the inverse transform.
    block: Vec<u32>,
    link: usize,
    used: usize,
    stored_block_crc: u32,
    block_crc: u32,
    randomised: bool,
    random_left: u16,
    random_index: usize,
    last_byte: u8,
    run: u32,
    repeat_left: u8,
}

impl<S: Source> Decoder<S> {
    /// `unused` are bytes the caller already took from the source.
    pub(super) fn new(source: S, unused: &[u8]) -> Self {
        Decoder {
            source,
            input: unused.to_vec(),
            input_position: 0,
            bits: 0,
            bit_count: 0,
            state: State::Header,
            block_limit: 0,
            stream_crc: 0,
            block: Vec::new(),
            link: 0,
            used: 0,
            stored_block_crc: 0,
            block_crc: 0,
            randomised: false,
            random_left: 0,
            random_index: 0,
            last_byte: 0,
            run: 0,
            repeat_left: 0,
        }
    }

    /// Fills `output` and says whether the stream has ended; reading past the end is an error.
    pub(super) fn read(&mut self, output: &mut [u8]) -> Result<(usize, bool), i32> {
        match self.state {
            State::Ended => return Err(BZ_SEQUENCE_ERROR),
            State::Failed(code) => return Err(code),
            State::Header => {
                let started = self.stream_header().and_then(|()| self.next_block());
                started.map_err(|code| self.fail(code))?;
            }
            State::Block => {}
        }
        let mut written = 0;
        while self.state == State::Block {
            written += self.emit(&mut output[written..]);
            if self.used < self.block.len() || self.repeat_left > 0 {
                break;
            }
            if !self.block_crc != self.stored_block_crc {
                return Err(self.fail(BZ_DATA_ERROR));
            }
            if let Err(code) = self.next_block() {
                let code = self.fail(code);
                // A full buffer is handed over first; the next call reports the fault.
                if written < output.len() {
                    return Err(code);
                }
            }
        }
        Ok((written, self.state == State::Ended))
    }

    fn fail(&mut self, code: i32) -> i32 {
        self.state = State::Failed(code);
        code
    }

    fn take_bits(&mut self, count: u32) -> Result<u64, i32> {
        while self.bit_count < count {
            if self.input_position == self.input.len() {
                self.source.fill(&mut self.input)?;
                self.input_position = 0;
                if self.input.is_empty() {
                    return Err(BZ_UNEXPECTED_EOF);
                }
            }
            self.bits = (self.bits << 8) | u64::from(self.input[self.input_position]);
            self.input_position += 1;
            self.bit_count += 8;
        }
        self.bit_count -= count;
        Ok((self.bits >> self.bit_count) & ((1u64 << count) - 1))
    }

    fn take(&mut self, count: u32) -> Result<u32, i32> {
        self.take_bits(count).map(|value| value as u32)
    }

    fn stream_header(&mut self) -> Result<(), i32> {
        for expected in *b"BZh" {
            if self.take(8)? != u32::from(expected) {
                return Err(BZ_DATA_ERROR_MAGIC);
            }
        }
        let digit = self.take(8)? as u8;
        if !(b'1'..=b'9').contains(&digit) {
            return Err(BZ_DATA_ERROR_MAGIC);
        }
        self.block_limit = usize::from(digit - b'0') * BLOCK_SIZE_STEP;
        Ok(())
    }

    /// Reads and unpacks the next block, or the end-of-stream marker.
    fn next_block(&mut self) -> Result<(), i32> {
        let magic = self.take_bits(48)?;
        if magic == END_MAGIC {
            if self.take(32)? != self.stream_crc {
                return Err(BZ_DATA_ERROR);
            }
            self.state = State::Ended;
            return Ok(());
        }
        if magic != BLOCK_MAGIC {
            return Err(BZ_DATA_ERROR);
        }
        self.stored_block_crc = self.take(32)?;
        self.stream_crc = self.stream_crc.rotate_left(1) ^ self.stored_block_crc;
        self.randomised = self.take(1)? == 1;
        let original = self.take(24)? as usize;
        let counts = self.block_bytes()?;
        if original >= self.block.len() {
            return Err(BZ_DATA_ERROR);
        }
        self.invert_transform(&counts);
        self.link = (self.block[original] >> 8) as usize;
        self.used = 0;
        self.block_crc = u32::MAX;
        self.random_left = 0;
        self.random_index = 0;
        self.run = 0;
        self.repeat_left = 0;
        self.state = State::Block;
        Ok(())
    }

    /// The byte values the block uses, from its two-level bit map.
    fn used_bytes(&mut self) -> Result<Vec<u8>, i32> {
        let rows = self.take(16)?;
        let mut values = Vec::new();
        for row in 0..16 {
            if rows & (0x8000 >> row) == 0 {
                continue;
            }
            let columns = self.take(16)?;
            for column in 0..16 {
                if columns & (0x8000 >> column) != 0 {
                    values.push((row * 16 + column) as u8);
                }
            }
        }
        if values.is_empty() {
            return Err(BZ_DATA_ERROR);
        }
        Ok(values)
    }

    /// Which Huffman table each group of symbols uses.
    fn selectors(&mut self, tables: u32) -> Result<Vec<u8>, i32> {
        let count = self.take(15)? as usize;
        if count < 1 {
            return Err(BZ_DATA_ERROR);
        }
        let mut order: Vec<u8> = (0..tables as u8).collect();
        let mut selectors = Vec::with_capacity(count.min(MOST_SELECTORS));
        for index in 0..count {
            let mut place = 0;
            while self.take(1)? == 1 {
                place += 1;
                if place >= tables as usize {
                    return Err(BZ_DATA_ERROR);
                }
            }
            if index < MOST_SELECTORS {
                order[..=place].rotate_right(1);
                selectors.push(order[0]);
            }
        }
        Ok(selectors)
    }

    fn huffman_code(&mut self, symbols: usize) -> Result<HuffmanCode, i32> {
        let mut length = self.take(5)? as i32;
        let mut lengths = vec![0u8; symbols];
        for slot in &mut lengths {
            loop {
                if !(1..=LONGEST_CODE).contains(&length) {
                    return Err(BZ_DATA_ERROR);
                }
                if self.take(1)? == 0 {
                    break;
                }
                length += if self.take(1)? == 0 { 1 } else { -1 };
            }
            *slot = length as u8;
        }
        Ok(HuffmanCode::new(&lengths))
    }

    fn symbol(&mut self, code: &HuffmanCode) -> Result<usize, i32> {
        let mut length = code.shortest;
        let mut value = self.take(length as u32)? as i32;
        loop {
            if length > LONGEST_CODE as usize {
                return Err(BZ_DATA_ERROR);
            }
            if let Some(symbol) = code.symbol(length, value) {
                return symbol.ok_or(BZ_DATA_ERROR);
            }
            length += 1;
            value = (value << 1) | self.take(1)? as i32;
        }
    }

    /// Reads the Huffman, move-to-front and zero-run layers into `block`; gives each byte's count.
    fn block_bytes(&mut self) -> Result<[usize; 256], i32> {
        let used_bytes = self.used_bytes()?;
        let end_symbol = used_bytes.len() + 1;
        let tables = self.take(3)?;
        if !(FEWEST_TABLES..=MOST_TABLES).contains(&tables) {
            return Err(BZ_DATA_ERROR);
        }
        let selectors = self.selectors(tables)?;
        let mut codes = Vec::new();
        for _ in 0..tables {
            codes.push(self.huffman_code(used_bytes.len() + 2)?);
        }

        let mut front: Vec<u8> = used_bytes;
        let mut counts = [0usize; 256];
        let mut run_length = 0;
        let mut run_place = 1;
        self.block.clear();
        for index in 0.. {
            let selector = *selectors.get(index / SYMBOLS_PER_SELECTOR).ok_or(BZ_DATA_ERROR)?;
            let symbol = self.symbol(&codes[usize::from(selector)])?;
            if symbol == RUN_DIGIT_ONE || symbol == RUN_DIGIT_TWO {
                if run_place >= LARGEST_RUN_PLACE {
                    return Err(BZ_DATA_ERROR);
                }
                run_length += run_place * (symbol + 1);
                run_place *= 2;
                continue;
            }
            if run_length > 0 {
                let byte = front[0];
                if run_length > self.block_limit - self.block.len() {
                    return Err(BZ_DATA_ERROR);
                }
                counts[usize::from(byte)] += run_length;
                self.block.resize(self.block.len() + run_length, u32::from(byte));
                run_length = 0;
                run_place = 1;
            }
            if symbol == end_symbol {
                break;
            }
            let place = symbol - 1;
            if place >= front.len() || self.block.len() >= self.block_limit {
                return Err(BZ_DATA_ERROR);
            }
            front[..=place].rotate_right(1);
            counts[usize::from(front[0])] += 1;
            self.block.push(u32::from(front[0]));
        }
        Ok(counts)
    }

    /// Links the block's entries for the inverse Burrows-Wheeler transform.
    fn invert_transform(&mut self, counts: &[usize; 256]) {
        let mut next = [0usize; 256];
        let mut total = 0;
        for (slot, count) in next.iter_mut().zip(counts) {
            *slot = total;
            total += count;
        }
        for index in 0..self.block.len() {
            let byte = (self.block[index] & 0xFF) as usize;
            self.block[next[byte]] |= (index as u32) << 8;
            next[byte] += 1;
        }
    }

    fn next_byte(&mut self) -> u8 {
        let entry = self.block[self.link];
        self.link = (entry >> 8) as usize;
        self.used += 1;
        let mut byte = entry as u8;
        if self.randomised {
            if self.random_left == 0 {
                self.random_left = RANDOM_DISTANCES[self.random_index];
                self.random_index = (self.random_index + 1) % RANDOM_DISTANCES.len();
            }
            self.random_left -= 1;
            byte ^= u8::from(self.random_left == 1);
        }
        byte
    }

    /// Writes as much of the block as fits, expanding its runs.
    fn emit(&mut self, output: &mut [u8]) -> usize {
        let mut written = 0;
        while written < output.len() {
            if self.repeat_left > 0 {
                self.repeat_left -= 1;
            } else if self.used >= self.block.len() {
                break;
            } else {
                let byte = self.next_byte();
                if self.run == RUN_BEFORE_COUNT {
                    self.repeat_left = byte;
                    self.run = 0;
                    continue;
                }
                self.run = if self.run > 0 && byte == self.last_byte {
                    self.run + 1
                } else {
                    1
                };
                self.last_byte = byte;
            }
            output[written] = self.last_byte;
            let index = (self.block_crc >> 24) as u8 ^ self.last_byte;
            self.block_crc = (self.block_crc << 8) ^ CRC_TABLE[usize::from(index)];
            written += 1;
        }
        // A count byte that ends the block with nothing to repeat must still be taken.
        if written == output.len() && self.run == RUN_BEFORE_COUNT && self.used + 1 == self.block.len() {
            self.repeat_left = self.next_byte();
            self.run = 0;
        }
        written
    }
}

/// bzip2's CRC-32 table (most significant bit first, unlike zlib's).
const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut value = (i as u32) << 24;
        let mut j = 0;
        while j < 8 {
            let carry = value & 0x8000_0000 != 0;
            value <<= 1;
            if carry {
                value ^= CRC_POLYNOMIAL;
            }
            j += 1;
        }
        table[i] = value;
        i += 1;
    }
    table
}
