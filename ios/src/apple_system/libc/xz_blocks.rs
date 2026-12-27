//! XZ / LZMA2 compression, decompression, and streaming for Apple's `COMPRESSION_LZMA` (`0x306`).
//!
//! Used by `super::packing` for one-shot buffers, streaming compression, and `NSData` LZMA,
//! and by Apple Archive for `crc32`. Uses `super::{lzma_decoder, lzma_encoder}` and
//! `crate::apple::core_data::crypto`.
//!
//! Main parts, in order: XZ constants, one-shot `pack` and `unpack`, `XzStreamEncoder`,
//! CRC32/CRC64 check helpers and the running block check, XZ container parsing, and LZMA2 chunk framing. The streaming decoder
//! is in `super::xz_decoder`.

use super::lzma_decoder::LzmaDecoder;
use super::lzma_encoder::{LzmaEncoder, DEFAULT_PROPERTIES, ENCODER_DICTIONARY_PROPERTY, ENCODER_DICTIONARY_SIZE};
use super::xz_decoder::{try_parse_index_and_footer, BlockSizes, IndexParse};
use crate::apple::core_data::crypto::RunningSha256;

pub(super) const XZ_MAGIC: [u8; 6] = [0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00];
pub(super) const XZ_FOOTER_MAGIC: [u8; 2] = [0x59, 0x5A];
pub(super) const CHECK_NONE: u8 = 0x00;
const CHECK_CRC32: u8 = 0x01;
const CHECK_CRC64: u8 = 0x04;
const CHECK_SHA256: u8 = 0x0A;
const FILTER_LZMA2: u64 = 0x21;
const MAXIMUM_COMPRESSED_CHUNK_IN: usize = 32_768;
const MAXIMUM_LZMA2_COMPRESSED_OUT: usize = 65_536;
const MAXIMUM_UNCOMPRESSED_CHUNK: usize = 65_536;

enum Lzma2Status {
    Finished(usize),
    OutputFull,
}

/// Compresses `bytes` into a standard XZ stream with CRC64 verification and compressed LZMA2 chunks.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = XzStreamEncoder::new();
    let mut output = Vec::with_capacity(bytes.len() / 2 + 64);
    encoder.push(bytes, &mut output);
    encoder.finish(&mut output);
    output
}

/// Decompresses an XZ stream (single or concatenated) with LZMA2 blocks.
pub(super) fn unpack(bytes: &[u8], limit: Option<usize>) -> Option<Vec<u8>> {
    if bytes.len() < 12 || bytes[..6] != XZ_MAGIC {
        return None;
    }
    let mut output = Vec::new();
    let mut offset = 0usize;

    while offset < bytes.len() {
        while offset + 4 <= bytes.len() && bytes[offset..offset + 4] == [0, 0, 0, 0] {
            offset += 4;
        }
        if offset >= bytes.len() {
            break;
        }
        if offset + 12 > bytes.len() || bytes[offset..offset + 6] != XZ_MAGIC {
            return None;
        }
        let flags = &bytes[offset + 6..offset + 8];
        if flags[0] != 0 {
            return None;
        }
        let expected_crc = u32::from_le_bytes(bytes[offset + 8..offset + 12].try_into().ok()?);
        if crc32(flags) != expected_crc {
            return None;
        }
        let check_type = flags[1] & 0x0F;
        let check_size = check_byte_length(check_type)?;
        offset += 12;
        let mut blocks = Vec::new();

        loop {
            let header_byte = *bytes.get(offset)?;
            if header_byte == 0x00 {
                offset = skip_index_and_footer(bytes, offset, flags, &blocks)?;
                break;
            }
            let header_size = (usize::from(header_byte) + 1) * 4;
            if offset + header_size > bytes.len() {
                return None;
            }
            let header_bytes = &bytes[offset..offset + header_size - 4];
            let header_crc = u32::from_le_bytes(bytes[offset + header_size - 4..offset + header_size].try_into().ok()?);
            if crc32(header_bytes) != header_crc {
                return None;
            }
            let dictionary_size = parse_block_header(header_bytes)?;
            offset += header_size;

            let before = output.len();
            match decode_lzma2(&bytes[offset..], dictionary_size, &mut output, limit)? {
                Lzma2Status::OutputFull => return Some(output),
                Lzma2Status::Finished(consumed) => {
                    offset += consumed;
                    let padding = (4 - (consumed % 4)) % 4;
                    if offset + padding + check_size > bytes.len() {
                        return None;
                    }
                    if bytes[offset..offset + padding].iter().any(|&byte| byte != 0) {
                        return None;
                    }
                    offset += padding;
                    let block_data = &output[before..];
                    let check_bytes = &bytes[offset..offset + check_size];
                    let mut check = RunningCheck::new(check_type);
                    check.update(block_data);
                    if !check.matches(check_bytes) {
                        return None;
                    }
                    offset += check_size;
                    blocks.push(BlockSizes {
                        unpadded: (header_size + consumed + check_size) as u64,
                        uncompressed: (output.len() - before) as u64,
                    });
                }
            }

            if limit.is_some_and(|maximum| output.len() >= maximum) {
                return Some(output);
            }
        }
    }
    Some(output)
}

/// Incremental XZ / LZMA2 encoder that emits chunks as input arrives instead of waiting for finish.
pub(super) struct XzStreamEncoder {
    header_written: bool,
    block_started: bool,
    dictionary_initialized: bool,
    properties_sent: bool,
    block_header_bytes: usize,
    compressed_bytes: usize,
    uncompressed_bytes: u64,
    running_crc64: u64,
    history: Vec<u8>,
    pending_start: usize,
}

impl XzStreamEncoder {
    /// Creates a new streaming XZ encoder.
    pub(super) fn new() -> Self {
        Self {
            header_written: false,
            block_started: false,
            dictionary_initialized: false,
            properties_sent: false,
            block_header_bytes: 0,
            compressed_bytes: 0,
            uncompressed_bytes: 0,
            running_crc64: u64::MAX,
            history: Vec::new(),
            pending_start: 0,
        }
    }

    /// Feeds uncompressed bytes and emits any complete compressed LZMA2 chunks into `output`.
    pub(super) fn push(&mut self, bytes: &[u8], output: &mut Vec<u8>) {
        if !self.header_written {
            self.write_stream_header(output);
        }
        if bytes.is_empty() {
            return;
        }
        let mut cursor = 0usize;
        while cursor < bytes.len() {
            let pending = self.history.len() - self.pending_start;
            let room = MAXIMUM_COMPRESSED_CHUNK_IN - pending;
            let take = (bytes.len() - cursor).min(room);
            self.history.extend_from_slice(&bytes[cursor..cursor + take]);
            cursor += take;
            if self.history.len() - self.pending_start == MAXIMUM_COMPRESSED_CHUNK_IN {
                self.flush_pending_chunk(output);
            }
        }
    }

    /// Flushes remaining input and writes the XZ block check, index, and footer.
    pub(super) fn finish(&mut self, output: &mut Vec<u8>) {
        if !self.header_written {
            self.write_stream_header(output);
        }
        if self.history.len() > self.pending_start {
            self.flush_pending_chunk(output);
        }

        let mut records: Vec<(u64, u64)> = Vec::new();
        if self.block_started {
            output.push(0x00);
            self.compressed_bytes += 1;
            let unpadded_size = (self.block_header_bytes + self.compressed_bytes + 8) as u64;
            let padding = (4 - (self.compressed_bytes % 4)) % 4;
            for _ in 0..padding {
                output.push(0);
            }
            let final_crc64 = !self.running_crc64;
            output.extend_from_slice(&final_crc64.to_le_bytes());
            records.push((unpadded_size, self.uncompressed_bytes));
        }

        let flags = [0x00u8, CHECK_CRC64];
        let mut index = vec![0x00u8];
        write_variable_integer(&mut index, records.len() as u64);
        for (unpadded, uncompressed) in records {
            write_variable_integer(&mut index, unpadded);
            write_variable_integer(&mut index, uncompressed);
        }
        while !(index.len() + 4).is_multiple_of(4) {
            index.push(0);
        }
        let index_crc = crc32(&index);
        let backward_size = ((index.len() + 4) / 4 - 1) as u32;
        output.extend_from_slice(&index);
        output.extend_from_slice(&index_crc.to_le_bytes());

        let mut footer_body = Vec::with_capacity(6);
        footer_body.extend_from_slice(&backward_size.to_le_bytes());
        footer_body.extend_from_slice(&flags);
        output.extend_from_slice(&crc32(&footer_body).to_le_bytes());
        output.extend_from_slice(&footer_body);
        output.extend_from_slice(&XZ_FOOTER_MAGIC);
    }

    fn write_stream_header(&mut self, output: &mut Vec<u8>) {
        let flags = [0x00u8, CHECK_CRC64];
        output.extend_from_slice(&XZ_MAGIC);
        output.extend_from_slice(&flags);
        output.extend_from_slice(&crc32(&flags).to_le_bytes());
        self.header_written = true;
    }

    fn ensure_block_header(&mut self, output: &mut Vec<u8>) {
        if self.block_started {
            return;
        }
        let mut header = vec![0x00u8, 0x00u8, FILTER_LZMA2 as u8, 0x01u8, ENCODER_DICTIONARY_PROPERTY];
        while !(header.len() + 4).is_multiple_of(4) {
            header.push(0);
        }
        header[0] = ((header.len() + 4) / 4 - 1) as u8;
        let header_crc = crc32(&header);
        output.extend_from_slice(&header);
        output.extend_from_slice(&header_crc.to_le_bytes());
        self.block_header_bytes = header.len() + 4;
        self.block_started = true;
    }

    fn flush_pending_chunk(&mut self, output: &mut Vec<u8>) {
        let raw_len = self.history.len() - self.pending_start;
        if raw_len == 0 {
            return;
        }
        self.ensure_block_header(output);

        let raw_slice = &self.history[self.pending_start..];
        self.running_crc64 = crc64_update(self.running_crc64, raw_slice);
        let absolute_start = self.uncompressed_bytes as usize;
        let encoded = LzmaEncoder::encode_chunk(&self.history, self.pending_start, absolute_start);
        let before = output.len();

        let use_compressed = encoded.len() < raw_len && encoded.len() <= MAXIMUM_LZMA2_COMPRESSED_OUT;
        if use_compressed {
            let reset_mode: u8 = if !self.dictionary_initialized {
                3
            } else if !self.properties_sent {
                2
            } else {
                1
            };
            let uncompressed_minus_one = raw_len - 1;
            let control = 0x80 | (reset_mode << 5) | (((uncompressed_minus_one >> 16) & 0x1F) as u8);
            output.push(control);
            output.extend_from_slice(&((uncompressed_minus_one & 0xFFFF) as u16).to_be_bytes());
            output.extend_from_slice(&((encoded.len() - 1) as u16).to_be_bytes());
            if reset_mode >= 2 {
                output.push(DEFAULT_PROPERTIES);
                self.properties_sent = true;
            }
            output.extend_from_slice(&encoded);
            self.dictionary_initialized = true;
        } else {
            let control = if !self.dictionary_initialized { 0x01u8 } else { 0x02u8 };
            output.push(control);
            output.extend_from_slice(&((raw_len - 1) as u16).to_be_bytes());
            output.extend_from_slice(raw_slice);
            self.dictionary_initialized = true;
        }

        self.compressed_bytes += output.len() - before;
        self.uncompressed_bytes += raw_len as u64;
        self.pending_start = self.history.len();

        // Keep at most ENCODER_DICTIONARY_SIZE bytes of history.
        if self.history.len() > ENCODER_DICTIONARY_SIZE {
            let drop_count = self.history.len() - ENCODER_DICTIONARY_SIZE;
            self.history.drain(..drop_count);
            self.pending_start -= drop_count;
        }
    }
}

/// Computes standard IEEE CRC32 (also reused by Apple Archive hash fields).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    !crc32_update(u32::MAX, data)
}

fn crc32_update(mut value: u32, data: &[u8]) -> u32 {
    for &byte in data {
        value ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (value & 1).wrapping_neg();
            value = (value >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    value
}

fn crc64_update(mut value: u64, data: &[u8]) -> u64 {
    for &byte in data {
        value ^= u64::from(byte);
        for _ in 0..8 {
            let mask = (value & 1).wrapping_neg();
            value = (value >> 1) ^ (0xC96C_5795_D787_0F42 & mask);
        }
    }
    value
}

pub(super) fn check_byte_length(check_type: u8) -> Option<usize> {
    match check_type {
        CHECK_NONE => Some(0),
        CHECK_CRC32 => Some(4),
        CHECK_CRC64 => Some(8),
        CHECK_SHA256 => Some(32),
        _ => None,
    }
}

/// A block check kept up to date as the decoded bytes appear, so that none of them has to be kept for it.
#[derive(Clone)]
pub(super) enum RunningCheck {
    None,
    Crc32(u32),
    Crc64(u64),
    Sha256(Box<RunningSha256>),
    Unknown,
}

impl RunningCheck {
    pub(super) fn new(check_type: u8) -> Self {
        match check_type {
            CHECK_NONE => Self::None,
            CHECK_CRC32 => Self::Crc32(u32::MAX),
            CHECK_CRC64 => Self::Crc64(u64::MAX),
            CHECK_SHA256 => Self::Sha256(Box::default()),
            _ => Self::Unknown,
        }
    }

    pub(super) fn update(&mut self, data: &[u8]) {
        match self {
            Self::Crc32(value) => *value = crc32_update(*value, data),
            Self::Crc64(value) => *value = crc64_update(*value, data),
            Self::Sha256(hash) => hash.update(data),
            Self::None | Self::Unknown => {}
        }
    }

    pub(super) fn matches(&self, expected: &[u8]) -> bool {
        match self {
            Self::None => true,
            Self::Crc32(value) => expected == (!value).to_le_bytes(),
            Self::Crc64(value) => expected == (!value).to_le_bytes(),
            Self::Sha256(hash) => expected == hash.as_ref().clone().finish(),
            Self::Unknown => false,
        }
    }
}

fn write_variable_integer(output: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        output.push(((value as u8) & 0x7F) | 0x80);
        value >>= 7;
    }
    output.push(value as u8);
}

fn read_variable_integer(bytes: &[u8], offset: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    for shift in (0..63).step_by(7) {
        let byte = *bytes.get(*offset)?;
        *offset += 1;
        result |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some(result);
        }
    }
    None
}

pub(super) fn parse_block_header(header: &[u8]) -> Option<usize> {
    let flags = *header.get(1)?;
    let filter_count = usize::from(flags & 0x03) + 1;
    if filter_count != 1 {
        return None;
    }
    let mut offset = 2usize;
    if flags & 0x40 != 0 {
        let _ = read_variable_integer(header, &mut offset)?;
    }
    if flags & 0x80 != 0 {
        let _ = read_variable_integer(header, &mut offset)?;
    }
    let filter_id = read_variable_integer(header, &mut offset)?;
    if filter_id != FILTER_LZMA2 {
        return None;
    }
    let property_size = read_variable_integer(header, &mut offset)? as usize;
    if property_size != 1 {
        return None;
    }
    let property = *header.get(offset)?;
    let bits = property & 0x3F;
    if bits > 40 {
        return None;
    }
    let dictionary_size = if bits == 40 {
        1usize << 30
    } else {
        let base = 2usize | usize::from(bits & 1);
        base << (usize::from(bits / 2) + 11)
    };
    Some(dictionary_size.min(64 * 1024 * 1024))
}

fn skip_index_and_footer(bytes: &[u8], start: usize, expected_flags: &[u8], blocks: &[BlockSizes]) -> Option<usize> {
    match try_parse_index_and_footer(&bytes[start..], expected_flags, blocks) {
        IndexParse::Complete(consumed) => Some(start + consumed),
        IndexParse::NeedMore | IndexParse::Invalid => None,
    }
}

fn decode_lzma2(
    input: &[u8],
    dictionary_size: usize,
    output: &mut Vec<u8>,
    limit: Option<usize>,
) -> Option<Lzma2Status> {
    let mut offset = 0usize;
    let mut decoder = LzmaDecoder::new(dictionary_size);
    let mut need_dictionary_reset = true;
    let mut need_properties = true;
    let _ = MAXIMUM_UNCOMPRESSED_CHUNK;

    loop {
        if limit.is_some_and(|maximum| output.len() >= maximum) {
            if input.get(offset) == Some(&0x00) {
                return Some(Lzma2Status::Finished(offset + 1));
            }
            return Some(Lzma2Status::OutputFull);
        }
        let control = *input.get(offset)?;
        offset += 1;
        if control == 0x00 {
            return Some(Lzma2Status::Finished(offset));
        }
        if control == 0x01 || control == 0x02 {
            if control == 0x01 {
                need_dictionary_reset = false;
                decoder.reset_dictionary();
            } else if need_dictionary_reset {
                return None;
            }
            let length = usize::from(u16::from_be_bytes(input.get(offset..offset + 2)?.try_into().ok()?)) + 1;
            offset += 2;
            let raw = input.get(offset..offset + length)?;
            offset += length;
            output.extend_from_slice(raw);
            decoder.append_raw(raw);
            continue;
        }
        if control < 0x80 {
            return None;
        }
        let reset_mode = (control >> 5) & 0x03;
        let uncompressed_high = usize::from(control & 0x1F) << 16;
        let uncompressed_low = usize::from(u16::from_be_bytes(input.get(offset..offset + 2)?.try_into().ok()?));
        offset += 2;
        let uncompressed_size = (uncompressed_high | uncompressed_low) + 1;
        let compressed_size = usize::from(u16::from_be_bytes(input.get(offset..offset + 2)?.try_into().ok()?)) + 1;
        offset += 2;

        if reset_mode >= 2 {
            let property_byte = *input.get(offset)?;
            offset += 1;
            decoder.set_properties(property_byte)?;
            need_properties = false;
        } else if need_properties {
            return None;
        }
        if reset_mode == 3 {
            decoder.reset_dictionary();
            need_dictionary_reset = false;
        } else if need_dictionary_reset {
            return None;
        }
        if reset_mode >= 1 {
            decoder.reset_state();
        }
        let payload = input.get(offset..offset + compressed_size)?;
        offset += compressed_size;
        decoder.decode_chunk(payload, uncompressed_size, output)?;
    }
}
