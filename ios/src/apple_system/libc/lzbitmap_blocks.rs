//! Apple LZBITMAP (`0x702`) stream encoding and decoding for Apple's Compression framework.
//!
//! Used by `super::packing` for one-shot buffers and streams using `COMPRESSION_LZBITMAP`.
//! Encodes real `ZBM\x09` streams (32 KiB compressed bitmap-step chunks with stored fallback and
//! 6-byte end chunk) and decodes with `apple_lzbitmap`.
//!
//! Uses `apple_lzbitmap`.
//!
//! Main parts, in order: format constants, `pack`, `unpack`, compressed chunk encoder, and bit
//! packing helpers.

const STREAM_MAGIC: [u8; 4] = *b"ZBM\x09";
const END_CHUNK: [u8; 6] = [0x06, 0x00, 0x00, 0x00, 0x00, 0x00];
const CHUNK_HEADER_SIZE: usize = 6;
const COMPRESSED_HEADER_SIZE: usize = 15;
const TABLE_SIZE: usize = 17;
const TABLE_ENTRY_BYTES: usize = 15;
const TABLE_ENTRIES: usize = 12;
const FIRST_TABLE_SELECTOR: u8 = 3;
const REPEAT_NIBBLE: u8 = 15;
const REPEAT_BASE: usize = 4;
const MAXIMUM_CHUNK_DECODED: usize = 0x8000;
const STEP_BYTES: usize = 8;
const MINIMUM_DISTANCE: usize = 8;
const MAXIMUM_SINGLE_BYTE_DISTANCE: usize = 0xFF;
const MAXIMUM_DISTANCE: usize = 0xFFFF;
const TOKEN_SPACE: usize = 3 * 256;
const HASH_BITS: u32 = 14;
const HASH_MULTIPLIER: u32 = 2_654_435_761;

struct NibbleWriter {
    bytes: Vec<u8>,
    low_written: bool,
}

impl NibbleWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            low_written: false,
        }
    }

    fn push(&mut self, nibble: u8) {
        let masked = nibble & 0x0F;
        if self.low_written {
            if let Some(last) = self.bytes.last_mut() {
                *last |= masked << 4;
            }
            self.low_written = false;
        } else {
            self.bytes.push(masked);
            self.low_written = true;
        }
    }

    fn finish(self) -> Vec<u8> {
        self.bytes
    }
}

/// Packs `bytes` into a real Apple LZBITMAP (`ZBM\x09`) stream.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len() + STREAM_MAGIC.len() + END_CHUNK.len() + CHUNK_HEADER_SIZE);
    output.extend_from_slice(&STREAM_MAGIC);
    let mut last_seen = vec![0usize; 1 << HASH_BITS];
    let mut chunk_start = 0usize;
    while chunk_start < bytes.len() {
        let chunk_end = (chunk_start + MAXIMUM_CHUNK_DECODED).min(bytes.len());
        encode_chunk(bytes, chunk_start, chunk_end, &mut last_seen, &mut output);
        chunk_start = chunk_end;
    }
    output.extend_from_slice(&END_CHUNK);
    output
}

/// Unpacks an Apple LZBITMAP stream up to an optional `limit`.
pub(super) fn unpack(bytes: &[u8], limit: Option<usize>) -> Option<Vec<u8>> {
    let maximum = match limit {
        None => return apple_lzbitmap::decode_to_vec(bytes, usize::MAX).ok(),
        Some(maximum) => maximum,
    };
    match apple_lzbitmap::decode_to_vec(bytes, maximum) {
        Ok(decoded) => Some(decoded),
        Err(apple_lzbitmap::Error::OutputTooLong { .. }) => unpack_prefix(bytes, maximum),
        Err(_) => None,
    }
}

fn unpack_prefix(bytes: &[u8], maximum: usize) -> Option<Vec<u8>> {
    if maximum == 0 {
        return Some(Vec::new());
    }
    let mut offset = STREAM_MAGIC.len();
    let mut cumulative = 0usize;
    while cumulative < maximum {
        let header = bytes.get(offset..offset + CHUNK_HEADER_SIZE)?;
        let chunk_length = read_three_byte_number([header[0], header[1], header[2]]);
        let decoded_length = read_three_byte_number([header[3], header[4], header[5]]);
        if decoded_length == 0 || decoded_length > MAXIMUM_CHUNK_DECODED || chunk_length < CHUNK_HEADER_SIZE {
            return None;
        }
        offset = offset.checked_add(chunk_length)?;
        if offset > bytes.len() {
            return None;
        }
        cumulative = cumulative.checked_add(decoded_length)?;
    }
    let mut prefix_stream = Vec::with_capacity(offset + END_CHUNK.len());
    prefix_stream.extend_from_slice(&bytes[..offset]);
    prefix_stream.extend_from_slice(&END_CHUNK);
    let mut decoded = apple_lzbitmap::decode_to_vec(&prefix_stream, cumulative).ok()?;
    decoded.truncate(maximum);
    Some(decoded)
}

fn encode_chunk(bytes: &[u8], chunk_start: usize, chunk_end: usize, last_seen: &mut [usize], output: &mut Vec<u8>) {
    let chunk_length = chunk_end - chunk_start;
    let step_count = chunk_length.div_ceil(STEP_BYTES);
    let mut literals = Vec::new();
    let mut distances = Vec::new();
    let mut step_tokens: Vec<(u8, u8)> = Vec::with_capacity(step_count);
    let mut current_distance = MINIMUM_DISTANCE;

    let mut step_start = chunk_start;
    while step_start < chunk_end {
        let step_length = (chunk_end - step_start).min(STEP_BYTES);
        let (mask, width, chosen_distance) =
            choose_step(bytes, step_start, step_length, chunk_end, current_distance, last_seen);

        for i in 0..step_length {
            if (mask >> i) & 1 != 0 {
                literals.push(bytes[step_start + i]);
            }
        }
        if width == 1 {
            distances.push(chosen_distance as u8);
            current_distance = chosen_distance;
        } else if width == 2 {
            distances.extend_from_slice(&(chosen_distance as u16).to_le_bytes());
            current_distance = chosen_distance;
        }
        step_tokens.push((mask, width));

        for position in step_start..step_start + step_length {
            if position + 4 <= bytes.len() {
                last_seen[hash_four(bytes, position)] = position + 1;
            }
        }
        step_start += step_length;
    }

    let (table, selector_map) = build_descriptor_table(&step_tokens);
    let mut masks = Vec::new();
    let mut raw_selectors = Vec::with_capacity(step_tokens.len());
    for &(mask, width) in &step_tokens {
        let mapped = selector_map[token_index(mask, width)];
        if mapped >= FIRST_TABLE_SELECTOR {
            raw_selectors.push(mapped);
        } else {
            raw_selectors.push(width);
            masks.push(mask);
        }
    }
    let selector_bytes = encode_selectors(&raw_selectors);
    let literals_end = COMPRESSED_HEADER_SIZE + literals.len();
    let distances_end = literals_end + distances.len();
    let selectors_start = distances_end + masks.len();
    let compressed_length = selectors_start + selector_bytes.len() + TABLE_SIZE;

    if compressed_length < chunk_length + CHUNK_HEADER_SIZE {
        push_three_byte_number(output, compressed_length);
        push_three_byte_number(output, chunk_length);
        push_three_byte_number(output, literals_end);
        push_three_byte_number(output, distances_end);
        push_three_byte_number(output, selectors_start);
        output.extend_from_slice(&literals);
        output.extend_from_slice(&distances);
        output.extend_from_slice(&masks);
        output.extend_from_slice(&selector_bytes);
        write_descriptor_table(&table, output);
    } else {
        push_three_byte_number(output, chunk_length + CHUNK_HEADER_SIZE);
        push_three_byte_number(output, chunk_length);
        output.extend_from_slice(&bytes[chunk_start..chunk_end]);
    }
}

fn choose_step(
    bytes: &[u8],
    step_start: usize,
    step_length: usize,
    chunk_end: usize,
    current_distance: usize,
    last_seen: &[usize],
) -> (u8, u8, usize) {
    let all_literals = 0xFFu8 >> (STEP_BYTES - step_length);
    let mut best_mask = all_literals;
    let mut best_width = 0u8;
    let mut best_distance = current_distance;
    let mut best_cost = step_length;

    if current_distance >= MINIMUM_DISTANCE && current_distance <= step_start {
        let mask = difference_mask(bytes, step_start, step_length, current_distance);
        let cost = mask.count_ones() as usize;
        if cost < best_cost {
            best_mask = mask;
            best_width = 0;
            best_distance = current_distance;
            best_cost = cost;
        }
    }

    if best_cost > 0 {
        let probe_offsets = [0usize, 4usize];
        for offset in probe_offsets {
            let probe = step_start + offset;
            if probe + 4 > chunk_end {
                continue;
            }
            let earlier = last_seen[hash_four(bytes, probe)];
            let Some(matched_probe) = earlier.checked_sub(1) else {
                continue;
            };
            let Some(origin) = matched_probe.checked_sub(offset) else {
                continue;
            };
            if origin >= step_start {
                continue;
            }
            let distance = step_start - origin;
            if !(MINIMUM_DISTANCE..=MAXIMUM_DISTANCE).contains(&distance) {
                continue;
            }
            let width = if distance == current_distance {
                0u8
            } else if distance <= MAXIMUM_SINGLE_BYTE_DISTANCE {
                1u8
            } else {
                2u8
            };
            let mask = difference_mask(bytes, step_start, step_length, distance);
            let cost = (mask.count_ones() as usize) + usize::from(width);
            if cost < best_cost {
                best_mask = mask;
                best_width = width;
                best_distance = distance;
                best_cost = cost;
            }
        }
    }

    (best_mask, best_width, best_distance)
}

fn difference_mask(bytes: &[u8], step_start: usize, step_length: usize, distance: usize) -> u8 {
    let source_start = step_start - distance;
    let mut mask = 0u8;
    for i in 0..step_length {
        if bytes[step_start + i] != bytes[source_start + i] {
            mask |= 1u8 << i;
        }
    }
    mask
}

fn build_descriptor_table(step_tokens: &[(u8, u8)]) -> ([(u8, u8); TABLE_ENTRIES], [u8; TOKEN_SPACE]) {
    let mut counts = [0u32; TOKEN_SPACE];
    for &(mask, width) in step_tokens {
        counts[token_index(mask, width)] += 1;
    }
    let mut candidates: Vec<(u32, usize)> = counts
        .iter()
        .enumerate()
        .filter_map(|(index, &count)| (count > 0).then_some((count, index)))
        .collect();
    candidates.sort_by(|left, right| right.0.cmp(&left.0).then_with(|| left.1.cmp(&right.1)));

    let mut table = [(0u8, 0u8); TABLE_ENTRIES];
    let mut selector_map = [0u8; TOKEN_SPACE];
    for (slot, &(_, index)) in candidates.iter().take(TABLE_ENTRIES).enumerate() {
        let mask = (index & 0xFF) as u8;
        let width = (index >> 8) as u8;
        table[slot] = (mask, width);
        selector_map[index] = FIRST_TABLE_SELECTOR + (slot as u8);
    }
    (table, selector_map)
}

fn encode_selectors(selectors: &[u8]) -> Vec<u8> {
    let mut writer = NibbleWriter::new();
    let mut index = 0usize;
    while index < selectors.len() {
        let selector = selectors[index];
        let mut run_length = 1usize;
        while index + run_length < selectors.len() && selectors[index + run_length] == selector {
            run_length += 1;
        }
        if run_length < REPEAT_BASE {
            for _ in 0..run_length {
                writer.push(selector);
            }
        } else {
            writer.push(selector);
            writer.push(REPEAT_NIBBLE);
            let mut remaining = run_length - REPEAT_BASE;
            while remaining >= usize::from(REPEAT_NIBBLE) {
                writer.push(REPEAT_NIBBLE);
                remaining -= usize::from(REPEAT_NIBBLE);
            }
            writer.push(remaining as u8);
        }
        index += run_length;
    }
    writer.finish()
}

fn write_descriptor_table(table: &[(u8, u8); TABLE_ENTRIES], output: &mut Vec<u8>) {
    let mut packed = 0u128;
    for (i, &(mask, width)) in table.iter().enumerate() {
        let entry = (u128::from(width) << 8) | u128::from(mask);
        packed |= entry << (10 * i);
    }
    let bytes = packed.to_le_bytes();
    output.extend_from_slice(&bytes[..TABLE_ENTRY_BYTES]);
    output.extend_from_slice(&[0u8, 0u8]);
}

fn token_index(mask: u8, width: u8) -> usize {
    (usize::from(width) << 8) | usize::from(mask)
}

fn hash_four(bytes: &[u8], offset: usize) -> usize {
    let word = u32::from_le_bytes([bytes[offset], bytes[offset + 1], bytes[offset + 2], bytes[offset + 3]]);
    (word.wrapping_mul(HASH_MULTIPLIER) >> (u32::BITS - HASH_BITS)) as usize
}

fn read_three_byte_number(bytes: [u8; 3]) -> usize {
    usize::from(bytes[0]) | (usize::from(bytes[1]) << 8) | (usize::from(bytes[2]) << 16)
}

fn push_three_byte_number(output: &mut Vec<u8>, value: usize) {
    output.push((value & 0xFF) as u8);
    output.push(((value >> 8) & 0xFF) as u8);
    output.push(((value >> 16) & 0xFF) as u8);
}
