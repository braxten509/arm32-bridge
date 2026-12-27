//! Metal's compressed resource files: the calls that write them, and reading them back.
//!
//! Used by `super::register` and `super::loading`. Apple's own file layout is not public, so files
//! made here use a layout of their own, in chunks. Uses `miniz_oxide`, `lzfse_rust` and `core_data`.
//!
//! Main parts, in order: `register`, the compression context calls, packing one chunk, reading a file.

use std::fs::File;
use std::io::Write as _;

use crate::loader::symbols::Registry;

/// The first bytes of a file written here.
const MAGIC: &[u8; 4] = b"GBIO";
const DEFAULT_CHUNK_BYTES: usize = 64 * 1024;
const MOST_CHUNK_BYTES: usize = 16 * 1024 * 1024;
/// `MTLIOCompressionMethod`.
const ZLIB: isize = 0;
const LZFSE: isize = 1;
const LZ4: isize = 2;
/// `MTLIOCompressionStatus`.
const COMPLETE: isize = 0;
const ERROR: isize = 1;
/// How a chunk is packed; a method with no packer here leaves its chunks as they are.
const STORED: u8 = 0;
const PACKED_ZLIB: u8 = 1;
const PACKED_LZFSE: u8 = 2;
const PACKED_LZ4: u8 = 3;
const ZLIB_LEVEL: u8 = 6;

/// A file being written.
struct Context {
    file: File,
    method: isize,
    chunk_bytes: usize,
    pending: Vec<u8>,
    failed: bool,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("MTLIOCreateCompressionContext", create as usize);
    registry.function("MTLIOCompressionContextAppendData", append as usize);
    registry.function("MTLIOFlushAndDestroyCompressionContext", finish as usize);
    registry.function("MTLIOCompressionContextDefaultChunkSize", default_chunk as usize);
}

extern "C" fn default_chunk() -> usize {
    DEFAULT_CHUNK_BYTES
}

extern "C" fn create(path: *const std::ffi::c_char, method: isize, chunk_bytes: usize) -> *mut Context {
    if path.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: the game gives a C string.
    let path = unsafe { std::ffi::CStr::from_ptr(path) }.to_string_lossy().into_owned();
    let Ok(mut file) = File::create(path) else {
        return std::ptr::null_mut();
    };
    if file.write_all(MAGIC).is_err() {
        return std::ptr::null_mut();
    }
    Box::into_raw(Box::new(Context {
        file,
        method,
        chunk_bytes: match chunk_bytes {
            0 => DEFAULT_CHUNK_BYTES,
            bytes => bytes.min(MOST_CHUNK_BYTES),
        },
        pending: Vec::new(),
        failed: false,
    }))
}

extern "C" fn append(context: *mut Context, data: *const u8, size: usize) {
    if context.is_null() || data.is_null() {
        return;
    }
    // SAFETY: the context came from `create`, and the game gives `size` bytes at `data`.
    let (context, bytes) = unsafe { (&mut *context, std::slice::from_raw_parts(data, size)) };
    context.pending.extend_from_slice(bytes);
    let whole = context.pending.len() / context.chunk_bytes * context.chunk_bytes;
    let chunks: Vec<u8> = context.pending.drain(..whole).collect();
    for chunk in chunks.chunks(context.chunk_bytes) {
        write_chunk(context, chunk);
    }
}

extern "C" fn finish(context: *mut Context) -> isize {
    if context.is_null() {
        return ERROR;
    }
    // SAFETY: the context came from `create` and is not used again.
    let mut context = unsafe { Box::from_raw(context) };
    let rest = std::mem::take(&mut context.pending);
    if !rest.is_empty() {
        write_chunk(&mut context, &rest);
    }
    if context.failed || context.file.flush().is_err() {
        ERROR
    } else {
        COMPLETE
    }
}

fn write_chunk(context: &mut Context, chunk: &[u8]) {
    let (packing, packed) = pack(context.method, chunk);
    let (packing, packed) = if packed.len() < chunk.len() {
        (packing, packed)
    } else {
        (STORED, chunk.to_vec())
    };
    let mut head = Vec::with_capacity(9);
    head.extend_from_slice(&(packed.len() as u32).to_le_bytes());
    head.extend_from_slice(&(chunk.len() as u32).to_le_bytes());
    head.push(packing);
    if context.file.write_all(&head).is_err() || context.file.write_all(&packed).is_err() {
        context.failed = true;
    }
}

fn pack(method: isize, chunk: &[u8]) -> (u8, Vec<u8>) {
    match method {
        ZLIB => (
            PACKED_ZLIB,
            miniz_oxide::deflate::compress_to_vec_zlib(chunk, ZLIB_LEVEL),
        ),
        LZFSE => {
            let mut out = Vec::new();
            match lzfse_rust::encode_bytes(chunk, &mut out) {
                Ok(_) => (PACKED_LZFSE, out),
                Err(_) => (STORED, chunk.to_vec()),
            }
        }
        LZ4 => (PACKED_LZ4, lz4_pack(chunk)),
        _ => (STORED, chunk.to_vec()),
    }
}

fn unpack(packing: u8, packed: &[u8], length: usize) -> Option<Vec<u8>> {
    let out = match packing {
        STORED => packed.to_vec(),
        PACKED_ZLIB => miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(packed, length).ok()?,
        PACKED_LZFSE => {
            let mut out = Vec::new();
            lzfse_rust::decode_bytes(packed, &mut out).ok()?;
            out
        }
        PACKED_LZ4 => lz4_unpack(packed, length)?,
        _ => return None,
    };
    (out.len() == length).then_some(out)
}

/// The bytes of a file written here, unpacked.
pub(super) fn read_file(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let mut out = Vec::new();
    while !rest.is_empty() {
        let head = rest.get(..9)?;
        let packed = u32::from_le_bytes(head[..4].try_into().ok()?) as usize;
        let length = u32::from_le_bytes(head[4..8].try_into().ok()?) as usize;
        let body = rest.get(9..9 + packed)?;
        out.extend(unpack(head[8], body, length.min(MOST_CHUNK_BYTES))?);
        rest = &rest[9 + packed..];
    }
    Some(out)
}

/// Writes a length of 15 or more as LZ4 does: bytes of 255 and then the rest.
fn lz4_length(out: &mut Vec<u8>, mut length: usize) {
    while length >= 255 {
        out.push(255);
        length -= 255;
    }
    out.push(length as u8);
}

/// An LZ4 block: repeats of four bytes or more found through a table of where each four last stood.
fn lz4_pack(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut table = vec![usize::MAX; 1 << 14];
    let mut start = 0;
    let mut place = 0;
    // The format keeps the last bytes of a block as they are.
    let last_match_start = input.len().saturating_sub(12);
    while place < last_match_start {
        let four = u32::from_le_bytes([input[place], input[place + 1], input[place + 2], input[place + 3]]);
        let slot = (four.wrapping_mul(2_654_435_761) >> 18) as usize;
        let before = std::mem::replace(&mut table[slot], place);
        let matches =
            before != usize::MAX && place - before <= 0xFFFF && input[before..before + 4] == input[place..place + 4];
        if !matches {
            place += 1;
            continue;
        }
        let mut length = 4;
        while place + length < input.len() - 5 && input[before + length] == input[place + length] {
            length += 1;
        }
        let literals = place - start;
        out.push(((literals.min(15) as u8) << 4) | (length - 4).min(15) as u8);
        if literals >= 15 {
            lz4_length(&mut out, literals - 15);
        }
        out.extend_from_slice(&input[start..place]);
        out.extend_from_slice(&((place - before) as u16).to_le_bytes());
        if length - 4 >= 15 {
            lz4_length(&mut out, length - 19);
        }
        place += length;
        start = place;
    }
    let literals = input.len() - start;
    out.push((literals.min(15) as u8) << 4);
    if literals >= 15 {
        lz4_length(&mut out, literals - 15);
    }
    out.extend_from_slice(&input[start..]);
    out
}

fn lz4_unpack(input: &[u8], length: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(length);
    let mut place = 0;
    let longer = |place: &mut usize, mut value: usize| -> Option<usize> {
        if value == 15 {
            loop {
                let byte = *input.get(*place)?;
                *place += 1;
                value += usize::from(byte);
                if byte != 255 {
                    break;
                }
            }
        }
        Some(value)
    };
    while place < input.len() {
        let token = input[place];
        place += 1;
        let literals = longer(&mut place, usize::from(token >> 4))?;
        out.extend_from_slice(input.get(place..place + literals)?);
        place += literals;
        if place >= input.len() {
            break;
        }
        let back = usize::from(u16::from_le_bytes([*input.get(place)?, *input.get(place + 1)?]));
        place += 2;
        let count = longer(&mut place, usize::from(token & 15))? + 4;
        let from = out.len().checked_sub(back)?;
        if back == 0 || out.len() + count > length {
            return None;
        }
        for step in 0..count {
            out.push(out[from + step]);
        }
    }
    Some(out)
}
