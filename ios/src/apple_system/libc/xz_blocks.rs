//! XZ / LZMA2 compression and decompression for Apple's `COMPRESSION_LZMA` (`0x306`).
//!
//! Used by `super::packing` for one-shot buffers, streaming compression, and `NSData` LZMA,
//! and by Apple Archive for `crc32`. Uses `super::lzma_decoder` and `crate::apple::core_data::crypto`.
//!
//! Main parts, in order: XZ constants, `pack` and `unpack`, CRC32/CRC64 check helpers,
//! XZ container parsing, and LZMA2 chunk framing.

use super::lzma_decoder::LzmaDecoder;

const XZ_MAGIC: [u8; 6] = [0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00];
const XZ_FOOTER_MAGIC: [u8; 2] = [0x59, 0x5A];
const CHECK_NONE: u8 = 0x00;
const CHECK_CRC32: u8 = 0x01;
const CHECK_CRC64: u8 = 0x04;
const CHECK_SHA256: u8 = 0x0A;
const FILTER_LZMA2: u64 = 0x21;
const MAXIMUM_UNCOMPRESSED_CHUNK: usize = 65_536;

enum Lzma2Status {
    Finished(usize),
    OutputFull,
}

/// Compresses `bytes` into a standard XZ stream with CRC64 verification and LZMA2 chunks.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len() + 64);
    let flags = [0x00u8, CHECK_CRC64];
    output.extend_from_slice(&XZ_MAGIC);
    output.extend_from_slice(&flags);
    output.extend_from_slice(&crc32(&flags).to_le_bytes());

    let mut records: Vec<(u64, u64)> = Vec::new();
    if !bytes.is_empty() {
        let block_start = output.len();
        let mut header = vec![0x00u8, 0x00u8, FILTER_LZMA2 as u8, 0x01u8, 0x00u8];
        while !(header.len() + 4).is_multiple_of(4) {
            header.push(0);
        }
        header[0] = ((header.len() + 4) / 4 - 1) as u8;
        let header_crc = crc32(&header);
        output.extend_from_slice(&header);
        output.extend_from_slice(&header_crc.to_le_bytes());

        let mut first = true;
        for chunk in bytes.chunks(MAXIMUM_UNCOMPRESSED_CHUNK) {
            output.push(if first { 0x01 } else { 0x02 });
            first = false;
            let stored = (chunk.len() - 1) as u16;
            output.extend_from_slice(&stored.to_be_bytes());
            output.extend_from_slice(chunk);
        }
        output.push(0x00);

        while !(output.len() - block_start).is_multiple_of(4) {
            output.push(0);
        }
        let unpadded_size = (output.len() - block_start + 8) as u64;
        output.extend_from_slice(&crc64(bytes).to_le_bytes());
        records.push((unpadded_size, bytes.len() as u64));
    }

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

        loop {
            let header_byte = *bytes.get(offset)?;
            if header_byte == 0x00 {
                offset = skip_index_and_footer(bytes, offset, flags)?;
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
                    if !verify_check(check_type, block_data, check_bytes) {
                        return None;
                    }
                    offset += check_size;
                }
            }

            if limit.is_some_and(|maximum| output.len() >= maximum) {
                return Some(output);
            }
        }
    }
    Some(output)
}

/// Computes standard IEEE CRC32 (also reused by Apple Archive hash fields).
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut value = 0xFFFF_FFFFu32;
    for &byte in data {
        value ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (value & 1).wrapping_neg();
            value = (value >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !value
}

fn crc64(data: &[u8]) -> u64 {
    let mut value = 0xFFFF_FFFF_FFFF_FFFFu64;
    for &byte in data {
        value ^= u64::from(byte);
        for _ in 0..8 {
            let mask = (value & 1).wrapping_neg();
            value = (value >> 1) ^ (0xC96C_5795_D787_0F42 & mask);
        }
    }
    !value
}

fn check_byte_length(check_type: u8) -> Option<usize> {
    match check_type {
        CHECK_NONE => Some(0),
        CHECK_CRC32 => Some(4),
        CHECK_CRC64 => Some(8),
        CHECK_SHA256 => Some(32),
        _ => None,
    }
}

fn verify_check(check_type: u8, data: &[u8], expected: &[u8]) -> bool {
    match check_type {
        CHECK_NONE => true,
        CHECK_CRC32 => expected == crc32(data).to_le_bytes(),
        CHECK_CRC64 => expected == crc64(data).to_le_bytes(),
        CHECK_SHA256 => expected == crate::apple::core_data::crypto::sha256(data),
        _ => false,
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

fn parse_block_header(header: &[u8]) -> Option<usize> {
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

fn skip_index_and_footer(bytes: &[u8], start: usize, expected_flags: &[u8]) -> Option<usize> {
    let mut offset = start + 1;
    let count = read_variable_integer(bytes, &mut offset)?;
    for _ in 0..count {
        let _ = read_variable_integer(bytes, &mut offset)?;
        let _ = read_variable_integer(bytes, &mut offset)?;
    }
    while !(offset - start).is_multiple_of(4) {
        if *bytes.get(offset)? != 0 {
            return None;
        }
        offset += 1;
    }
    if offset + 4 + 12 > bytes.len() {
        return None;
    }
    let index_crc = u32::from_le_bytes(bytes[offset..offset + 4].try_into().ok()?);
    if crc32(&bytes[start..offset]) != index_crc {
        return None;
    }
    offset += 4;
    let footer_crc = u32::from_le_bytes(bytes[offset..offset + 4].try_into().ok()?);
    let footer_body = &bytes[offset + 4..offset + 10];
    if crc32(footer_body) != footer_crc
        || &bytes[offset + 8..offset + 10] != expected_flags
        || bytes[offset + 10..offset + 12] != XZ_FOOTER_MAGIC
    {
        return None;
    }
    Some(offset + 12)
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
