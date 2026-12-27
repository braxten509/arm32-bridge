//! Apple Archive's compression methods and the packing of one block with them.
//!
//! Used by `super::compression_streams` (`pbz` blocks), `super::encryption_seal` and
//! `super::encryption_open` (encrypted segments), and `super::encryption_context`. Uses
//! `crate::apple_system::libc::packing`, `super::lzvn_blocks`, `lzfse_rust` and `miniz_oxide`.
//!
//! Main parts, in order: the method letters, `is_known_compression_algorithm`, the letter and number
//! of each method, `compress_block`, `decompress_block`, the same for encrypted segments, and LZFSE
//! unpacking with a bound.

use std::io::Write;

use super::lzvn_blocks;
use super::{
    COMPRESSION_LZ4, COMPRESSION_LZBITMAP, COMPRESSION_LZFSE, COMPRESSION_LZMA, COMPRESSION_LZVN, COMPRESSION_NONE,
    COMPRESSION_ZLIB,
};
use crate::apple_system::libc::packing;

/// How hard zlib blocks are packed.
const ZLIB_LEVEL: u8 = 5;
/// Every method with the letter that names it in a file.
const METHODS: [(u32, u8); 7] = [
    (COMPRESSION_NONE, b'-'),
    (COMPRESSION_LZ4, b'4'),
    (COMPRESSION_ZLIB, b'z'),
    (COMPRESSION_LZMA, b'x'),
    (COMPRESSION_LZBITMAP, b'b'),
    (COMPRESSION_LZFSE, b'e'),
    (COMPRESSION_LZVN, b'f'),
];

/// Returns whether `algorithm` is a supported Apple Archive compression identifier.
pub(super) fn is_known_compression_algorithm(algorithm: u32) -> bool {
    algorithm_code_byte(algorithm).is_some()
}

/// The letter that names `algorithm` in a file.
pub(super) fn algorithm_code_byte(algorithm: u32) -> Option<u8> {
    METHODS
        .iter()
        .find(|(number, _)| *number == algorithm)
        .map(|(_, letter)| *letter)
}

/// The compression identifier a file's letter names.
pub(super) fn algorithm_from_code_byte(code: u8) -> Option<u32> {
    METHODS
        .iter()
        .find(|(_, letter)| *letter == code)
        .map(|(number, _)| *number)
}

/// Packs one block. A caller stores the block as it is when this is not smaller.
///
/// Unlike `packing`, blocks of the zlib kind have zlib's header and checksum around them.
pub(super) fn compress_block(algorithm: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    match algorithm {
        COMPRESSION_NONE => Some(bytes.to_vec()),
        COMPRESSION_ZLIB => Some(miniz_oxide::deflate::compress_to_vec_zlib(bytes, ZLIB_LEVEL)),
        COMPRESSION_LZVN => Some(lzvn_blocks::pack(bytes)),
        _ => packing::pack(packing_code(algorithm)?, bytes),
    }
}

/// Unpacks one block of a known plain size; a block of that very size is stored as it is.
///
/// Gives nothing when the block unpacks to any other size. Zlib blocks are read with and without
/// their header.
pub(super) fn decompress_block(algorithm: u32, packed: &[u8], plain_size: usize) -> Option<Vec<u8>> {
    if packed.len() == plain_size {
        return Some(packed.to_vec());
    }
    let room = plain_size.saturating_add(1);
    let unpacked = match algorithm {
        COMPRESSION_NONE => return None,
        COMPRESSION_LZFSE => unpack_lzfse(packed, plain_size)?,
        COMPRESSION_LZVN if packed.starts_with(b"bvx") => unpack_lzfse(packed, plain_size)?,
        COMPRESSION_LZVN => unpack_lzfse(&as_lzfse_stream(packed, plain_size)?, plain_size)?,
        COMPRESSION_ZLIB => match miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, room) {
            Ok(unpacked) => unpacked,
            Err(_) => packing::unpack(packing::ZLIB, packed, Some(room))?,
        },
        _ => packing::unpack(packing_code(algorithm)?, packed, Some(room))?,
    };
    (unpacked.len() == plain_size).then_some(unpacked)
}

/// Packs one segment of an encrypted archive, where LZ4 data is a bare block without Apple's frame.
pub(super) fn compress_segment(algorithm: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    match algorithm {
        COMPRESSION_LZ4 => packing::pack(packing::LZ4_RAW, bytes),
        _ => compress_block(algorithm, bytes),
    }
}

/// Unpacks one segment of an encrypted archive, as `decompress_block` does a block.
pub(super) fn decompress_segment(algorithm: u32, packed: &[u8], plain_size: usize) -> Option<Vec<u8>> {
    if algorithm != COMPRESSION_LZ4 || packed.len() == plain_size {
        return decompress_block(algorithm, packed, plain_size);
    }
    let unpacked = packing::unpack(packing::LZ4_RAW, packed, Some(plain_size.saturating_add(1)))?;
    (unpacked.len() == plain_size).then_some(unpacked)
}

/// The `packing` code of the methods it serves unchanged.
fn packing_code(algorithm: u32) -> Option<u32> {
    match algorithm {
        COMPRESSION_LZ4 => Some(packing::LZ4),
        COMPRESSION_LZMA => Some(packing::LZMA),
        COMPRESSION_LZBITMAP => Some(packing::LZBITMAP),
        COMPRESSION_LZFSE => Some(packing::LZFSE),
        _ => None,
    }
}

/// A bare LZVN stream as the one block of an LZFSE stream.
fn as_lzfse_stream(packed: &[u8], plain_size: usize) -> Option<Vec<u8>> {
    let mut stream = b"bvxn".to_vec();
    stream.extend_from_slice(&u32::try_from(plain_size).ok()?.to_le_bytes());
    stream.extend_from_slice(&u32::try_from(packed.len()).ok()?.to_le_bytes());
    stream.extend_from_slice(packed);
    stream.extend_from_slice(b"bvx$");
    Some(stream)
}

/// Unpacks an LZFSE stream, giving up as soon as it grows past `most` bytes.
fn unpack_lzfse(packed: &[u8], most: usize) -> Option<Vec<u8>> {
    let mut sink = BoundedSink {
        bytes: Vec::new(),
        most,
    };
    let mut source = packed;
    lzfse_rust::LzfseRingDecoder::default()
        .decode(&mut source, &mut sink)
        .ok()?;
    Some(sink.bytes)
}

/// Collects unpacked bytes and refuses any past its bound.
struct BoundedSink {
    bytes: Vec<u8>,
    most: usize,
}

impl Write for BoundedSink {
    fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
        if buffer.len() > self.most - self.bytes.len() {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        self.bytes.extend_from_slice(buffer);
        Ok(buffer.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
