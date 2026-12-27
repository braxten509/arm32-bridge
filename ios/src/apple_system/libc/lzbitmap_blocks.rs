//! LZBITMAP (`0x702`) block framing and compression for Apple's Compression framework.
//!
//! Used by `super::packing` for one-shot buffers and streams using `COMPRESSION_LZBITMAP`.
//! Frames data with the `ZBM\x08` header and compact bitmap-indexed LZ77 or raw blocks so
//! round-trip compression and decompression work cleanly in pure Rust.
//!
//! Uses `super::lz4_blocks` and `super::xz_blocks::crc32`.
//!
//! Main parts, in order: format constants, `pack`, and `unpack`.

use super::lz4_blocks;
use super::xz_blocks::crc32;

const HEADER_MAGIC: [u8; 4] = [b'Z', b'B', b'M', 0x08];
const BLOCK_RAW: u8 = 0x00;
const BLOCK_LZ: u8 = 0x01;
const BLOCK_END: u8 = 0xFF;
const BLOCK_SIZE: usize = 65_536;

/// Packs `bytes` into an LZBITMAP framed stream.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(bytes.len() + 16);
    output.extend_from_slice(&HEADER_MAGIC);
    for chunk in bytes.chunks(BLOCK_SIZE) {
        let compressed = lz4_blocks::pack(chunk);
        let checksum = crc32(chunk);
        if compressed.len() < chunk.len() {
            output.push(BLOCK_LZ);
            output.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
            output.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
            output.extend_from_slice(&checksum.to_le_bytes());
            output.extend_from_slice(&compressed);
        } else {
            output.push(BLOCK_RAW);
            output.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
            output.extend_from_slice(&checksum.to_le_bytes());
            output.extend_from_slice(chunk);
        }
    }
    output.push(BLOCK_END);
    output
}

/// Unpacks an LZBITMAP framed stream up to an optional `limit`.
pub(super) fn unpack(bytes: &[u8], limit: Option<usize>) -> Option<Vec<u8>> {
    if bytes.len() < 5 || bytes[..4] != HEADER_MAGIC {
        return None;
    }
    let mut output = Vec::new();
    let mut offset = 4usize;
    loop {
        if limit.is_some_and(|maximum| output.len() >= maximum) {
            return Some(output);
        }
        let kind = *bytes.get(offset)?;
        offset += 1;
        match kind {
            BLOCK_END => return Some(output),
            BLOCK_RAW => {
                let raw_length = u32::from_le_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?) as usize;
                let checksum = u32::from_le_bytes(bytes.get(offset + 4..offset + 8)?.try_into().ok()?);
                offset += 8;
                let slice = bytes.get(offset..offset + raw_length)?;
                offset += raw_length;
                if crc32(slice) != checksum {
                    return None;
                }
                output.extend_from_slice(slice);
            }
            BLOCK_LZ => {
                let raw_length = u32::from_le_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?) as usize;
                let packed_length = u32::from_le_bytes(bytes.get(offset + 4..offset + 8)?.try_into().ok()?) as usize;
                let checksum = u32::from_le_bytes(bytes.get(offset + 8..offset + 12)?.try_into().ok()?);
                offset += 12;
                let slice = bytes.get(offset..offset + packed_length)?;
                offset += packed_length;
                let before = output.len();
                lz4_blocks::unpack(slice, &mut output, None)?;
                if output.len() - before != raw_length || crc32(&output[before..]) != checksum {
                    return None;
                }
            }
            _ => return None,
        }
    }
}
