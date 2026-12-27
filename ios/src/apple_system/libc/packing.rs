//! Apple's compression library (`compression.h`): packing and unpacking data in one go or in pieces.
//!
//! Newer games and video players unpack their downloads with it. Supports zlib's plain deflate,
//! LZFSE, LZ4 (marked or raw), LZMA (XZ/LZMA2), LZBITMAP, and Brotli.
//!
//! Used by `super::register`, `crate::apple::core_data::newer` (`NSData`'s own packing calls), and
//! `crate::apple::services::apple_archive`. Uses `lzfse_rust`, `miniz_oxide`, `brotli`,
//! `super::{brotli_blocks, lz4_blocks, lzbitmap_blocks, xz_blocks}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: algorithm constants, `register`, scratch sizes, whole buffers,
//! and the shared one-shot `pack`/`unpack` helpers. Streams are in `super::packing_streams`.

use std::slice::{from_raw_parts, from_raw_parts_mut};

use miniz_oxide::inflate::{decompress_to_vec, TINFLStatus};

use super::packing_streams::{stream_destroy, stream_init, stream_process};
use super::{brotli_blocks, lz4_blocks, lzbitmap_blocks, xz_blocks};
use crate::loader::symbols::Registry;

/// `compression_algorithm`.
pub(crate) const LZ4: u32 = 0x100;
pub(crate) const LZ4_RAW: u32 = 0x101;
pub(crate) const ZLIB: u32 = 0x205;
pub(crate) const LZMA: u32 = 0x306;
pub(crate) const LZBITMAP: u32 = 0x702;
pub(crate) const LZFSE: u32 = 0x801;
pub(crate) const BROTLI: u32 = 0xB02;
/// zlib level 5 is what Apple's encoder uses.
pub(super) const LEVEL: u8 = 5;
/// Scratch buffer size returned for algorithms that accept caller-provided scratch space.
const SCRATCH: usize = 1 << 16;

/// Registers the library's functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("compression_encode_scratch_buffer_size", encode_scratch_size as usize);
    registry.function("compression_decode_scratch_buffer_size", decode_scratch_size as usize);
    registry.function("compression_encode_buffer", encode_buffer as usize);
    registry.function("compression_decode_buffer", decode_buffer as usize);
    registry.function("compression_stream_init", stream_init as usize);
    registry.function("compression_stream_process", stream_process as usize);
    registry.function("compression_stream_destroy", stream_destroy as usize);
}

/// Scratch sizes matching Apple: LZMA/Brotli allocate internally (0), unknown returns 0.
extern "C" fn encode_scratch_size(algorithm: u32) -> usize {
    match algorithm {
        LZFSE | LZ4 | LZ4_RAW | ZLIB | LZBITMAP => SCRATCH,
        _ => 0,
    }
}

/// Scratch sizes matching Apple: LZ4, LZ4_RAW, LZMA, Brotli, and unknown return 0.
extern "C" fn decode_scratch_size(algorithm: u32) -> usize {
    match algorithm {
        LZFSE | ZLIB | LZBITMAP => SCRATCH,
        _ => 0,
    }
}

// ----- Whole buffers -----

/// Gives the packed size, or 0 when it fails or doesn't fit.
unsafe extern "C" fn encode_buffer(
    to: *mut u8,
    room: usize,
    from: *const u8,
    size: usize,
    _scratch: *mut u8,
    algorithm: u32,
) -> usize {
    let source = bytes_at(from, size);
    let Some(packed) = pack(algorithm, source) else {
        return 0;
    };
    // Raw LZ4 has no stored-block header; Apple returns 0 when output does not shrink.
    if algorithm == LZ4_RAW && packed.len() >= source.len() {
        return 0;
    }
    if packed.len() > room {
        return 0;
    }
    put(to, &packed)
}

/// Gives how much was unpacked; LZMA and Brotli return 0 on a too-small buffer, others fill the prefix.
unsafe extern "C" fn decode_buffer(
    to: *mut u8,
    room: usize,
    from: *const u8,
    size: usize,
    _scratch: *mut u8,
    algorithm: u32,
) -> usize {
    let source = bytes_at(from, size);
    if matches!(algorithm, LZMA | BROTLI) {
        let Some(whole) = unpack(algorithm, source, Some(room.saturating_add(1))) else {
            return 0;
        };
        if whole.len() > room {
            return 0;
        }
        return put(to, &whole);
    }
    let whole = unpack(algorithm, source, Some(room)).unwrap_or_default();
    put(to, &whole[..whole.len().min(room)])
}

pub(super) unsafe fn bytes_at<'a>(from: *const u8, size: usize) -> &'a [u8] {
    if from.is_null() || size == 0 {
        &[]
    } else {
        from_raw_parts(from, size)
    }
}

pub(super) unsafe fn put(to: *mut u8, bytes: &[u8]) -> usize {
    if to.is_null() || bytes.is_empty() {
        return 0;
    }
    from_raw_parts_mut(to, bytes.len()).copy_from_slice(bytes);
    bytes.len()
}

// ----- The packers -----

/// The way behind an `NSDataCompressionAlgorithm`.
pub(crate) fn way_of_data(kind: isize) -> Option<u32> {
    match kind {
        0 => Some(LZFSE),
        1 => Some(LZ4),
        2 => Some(LZMA),
        3 => Some(ZLIB),
        _ => None,
    }
}

/// Packs `bytes`; `None` for a way that isn't known here.
pub(crate) fn pack(algorithm: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    match algorithm {
        ZLIB => Some(miniz_oxide::deflate::compress_to_vec(bytes, LEVEL)),
        LZFSE => {
            let mut packed = Vec::new();
            lzfse_rust::encode_bytes(bytes, &mut packed).ok()?;
            Some(packed)
        }
        LZ4 => Some(lz4_blocks::pack_marked(bytes)),
        LZ4_RAW if bytes.is_empty() => None,
        LZ4_RAW => Some(lz4_blocks::pack(bytes)),
        LZMA => Some(xz_blocks::pack(bytes)),
        LZBITMAP => Some(lzbitmap_blocks::pack(bytes)),
        BROTLI => Some(brotli_blocks::pack(bytes)),
        _ => None,
    }
}

/// Unpacks `bytes`; with `most`, data that would be longer gives at least that much of its start.
pub(crate) fn unpack(algorithm: u32, bytes: &[u8], most: Option<usize>) -> Option<Vec<u8>> {
    match algorithm {
        ZLIB => match most {
            None => decompress_to_vec(bytes).ok(),
            Some(most) => match miniz_oxide::inflate::decompress_to_vec_with_limit(bytes, most) {
                Ok(whole) => Some(whole),
                Err(short) if short.status == TINFLStatus::HasMoreOutput => Some(short.output),
                Err(_) => None,
            },
        },
        LZFSE => {
            let mut whole = Vec::new();
            lzfse_rust::decode_bytes(bytes, &mut whole).ok()?;
            Some(whole)
        }
        LZ4 => lz4_blocks::unpack_marked(bytes, most),
        LZ4_RAW => {
            let mut whole = Vec::new();
            lz4_blocks::unpack(bytes, &mut whole, most)?;
            Some(whole)
        }
        LZMA => xz_blocks::unpack(bytes, most),
        LZBITMAP => lzbitmap_blocks::unpack(bytes, most),
        BROTLI => brotli_blocks::unpack(bytes, most),
        _ => {
            crate::log!("packed data of kind {algorithm:#x} can't be read or written here");
            None
        }
    }
}
