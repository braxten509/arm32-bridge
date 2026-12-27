//! RFC 7932 Brotli encoding and bounded decoding for Apple's `COMPRESSION_BROTLI` (`0xB02`).
//!
//! Used by `super::packing` for one-shot buffers and streams using `COMPRESSION_BROTLI`.
//! Encodes standard RFC 7932 Brotli streams and decodes all RFC 7932 metablocks (including
//! Huffman, LZ77, and static-dictionary blocks) with bounded output growth.
//!
//! Uses `brotli`.
//!
//! Main parts, in order: codec constants, `pack`, and `unpack`.

use brotli::enc::{BrotliEncoderParams, StandardAlloc};
use brotli::{BrotliCompress, BrotliDecompressStream, BrotliResult, BrotliState};

const COMPRESSION_QUALITY: i32 = 5;
const WINDOW_BITS: i32 = 22;
const DECODE_CHUNK_BYTES: usize = 16_384;

/// Encodes `bytes` into a standard RFC 7932 Brotli stream.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut input = bytes;
    let mut output = Vec::new();
    let parameters = BrotliEncoderParams {
        quality: COMPRESSION_QUALITY,
        lgwin: WINDOW_BITS,
        size_hint: bytes.len(),
        ..BrotliEncoderParams::default()
    };
    let _ = BrotliCompress(&mut input, &mut output, &parameters);
    output
}

/// Decodes a standard RFC 7932 Brotli stream up to an optional `limit`.
pub(super) fn unpack(bytes: &[u8], limit: Option<usize>) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return None;
    }
    let mut available_input = bytes.len();
    let mut input_offset = 0usize;
    let mut total_output = 0usize;
    let mut state = BrotliState::new(
        StandardAlloc::default(),
        StandardAlloc::default(),
        StandardAlloc::default(),
    );
    let mut output = Vec::new();
    let mut scratch = [0u8; DECODE_CHUNK_BYTES];

    loop {
        let chunk_room = match limit {
            Some(maximum) => maximum.saturating_sub(output.len()).min(scratch.len()),
            None => scratch.len(),
        };
        let mut available_output = chunk_room;
        let mut output_offset = 0usize;
        let status = BrotliDecompressStream(
            &mut available_input,
            &mut input_offset,
            bytes,
            &mut available_output,
            &mut output_offset,
            &mut scratch[..chunk_room],
            &mut total_output,
            &mut state,
        );
        output.extend_from_slice(&scratch[..output_offset]);
        match status {
            BrotliResult::ResultSuccess => return Some(output),
            BrotliResult::NeedsMoreOutput => {
                if limit.is_some_and(|maximum| output.len() >= maximum) {
                    return Some(output);
                }
            }
            BrotliResult::NeedsMoreInput | BrotliResult::ResultFailure => return None,
        }
    }
}
