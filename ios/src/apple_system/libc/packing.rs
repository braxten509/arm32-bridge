//! Apple's compression library (`compression.h`): packing and unpacking data in one go or in pieces.
//!
//! Newer games and video players unpack their downloads with it. Supports zlib's plain deflate,
//! LZFSE, LZ4 (marked or raw), LZMA (XZ/LZMA2), LZBITMAP, and Brotli.
//!
//! Used by `super::register`, `crate::apple::core_data::newer` (`NSData`'s own packing calls), and
//! `crate::apple::services::apple_archive`. Uses `lzfse_rust`, `miniz_oxide`,
//! `super::{brotli_blocks, lz4_blocks, lzbitmap_blocks, xz_blocks}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: the ways, `register`, whole buffers, streams, and the packers themselves.

use std::slice::{from_raw_parts, from_raw_parts_mut};

use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::inflate::{decompress_to_vec, TINFLStatus};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

use super::{brotli_blocks, lz4_blocks, lzbitmap_blocks, xz_blocks};
use crate::loader::symbols::Registry;

/// `compression_algorithm`.
pub(crate) const LZ4: u32 = 0x100;
const LZ4_RAW: u32 = 0x101;
pub(crate) const ZLIB: u32 = 0x205;
pub(crate) const LZMA: u32 = 0x306;
pub(crate) const LZBITMAP: u32 = 0x702;
pub(crate) const LZFSE: u32 = 0x801;
pub(crate) const BROTLI: u32 = 0xB02;
/// zlib level 5 is what Apple's encoder uses.
const LEVEL: u8 = 5;
/// `compression_stream_operation` and `compression_stream_flags`.
const ENCODE: u32 = 0;
const DECODE: u32 = 1;
const FINALIZE: i32 = 1;
/// `compression_status`.
const STATUS_OK: i32 = 0;
const STATUS_ERROR: i32 = -1;
const STATUS_END: i32 = 1;
/// Room Apple's functions may ask for; ours need none, but a game makes a buffer of this size.
const SCRATCH: usize = 1 << 16;

/// Registers the library's functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("compression_encode_scratch_buffer_size", scratch_size as usize);
    registry.function("compression_decode_scratch_buffer_size", scratch_size as usize);
    registry.function("compression_encode_buffer", encode_buffer as usize);
    registry.function("compression_decode_buffer", decode_buffer as usize);
    registry.function("compression_stream_init", stream_init as usize);
    registry.function("compression_stream_process", stream_process as usize);
    registry.function("compression_stream_destroy", stream_destroy as usize);
}

extern "C" fn scratch_size(_algorithm: u32) -> usize {
    SCRATCH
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
    match pack(algorithm, bytes_at(from, size)) {
        Some(packed) if packed.len() <= room => put(to, &packed),
        _ => 0,
    }
}

/// Gives how much was unpacked; what doesn't fit is left out, as Apple does.
unsafe extern "C" fn decode_buffer(
    to: *mut u8,
    room: usize,
    from: *const u8,
    size: usize,
    _scratch: *mut u8,
    algorithm: u32,
) -> usize {
    let whole = unpack(algorithm, bytes_at(from, size), Some(room)).unwrap_or_default();
    put(to, &whole[..whole.len().min(room)])
}

unsafe fn bytes_at<'a>(from: *const u8, size: usize) -> &'a [u8] {
    if from.is_null() || size == 0 {
        &[]
    } else {
        from_raw_parts(from, size)
    }
}

unsafe fn put(to: *mut u8, bytes: &[u8]) -> usize {
    if to.is_null() || bytes.is_empty() {
        return 0;
    }
    from_raw_parts_mut(to, bytes.len()).copy_from_slice(bytes);
    bytes.len()
}

// ----- Streams -----

/// `compression_stream`: the game moves the first four along with what it gives and takes.
#[repr(C)]
struct Stream {
    to: *mut u8,
    room: usize,
    from: *const u8,
    size: usize,
    state: *mut State,
}

/// What came in is kept until it can be worked on as a whole; what came out waits until taken.
struct State {
    algorithm: u32,
    encodes: bool,
    /// Plain deflate is unpacked as it comes, without keeping any of it.
    inflating: Option<Box<InflateState>>,
    came: Vec<u8>,
    made: Vec<u8>,
    taken: usize,
    done: bool,
    failed: bool,
}

/// Leaves the buffers as they are: a game may set them before or after. Apple streams no plain LZ4,
/// which can't show where it ends.
unsafe extern "C" fn stream_init(stream: *mut Stream, operation: u32, algorithm: u32) -> i32 {
    let known = matches!(algorithm, LZ4 | ZLIB | LZMA | LZBITMAP | LZFSE | BROTLI);
    if stream.is_null() || !known || !matches!(operation, ENCODE | DECODE) {
        crate::log!("compression_stream_init: way {algorithm:#x} is not known here");
        // The game may still use and close the stream, whose memory it never cleared.
        if !stream.is_null() {
            (*stream).state = std::ptr::null_mut();
        }
        return STATUS_ERROR;
    }
    (*stream).state = Box::into_raw(Box::new(State {
        algorithm,
        encodes: operation == ENCODE,
        inflating: (operation == DECODE && algorithm == ZLIB).then(|| InflateState::new_boxed(DataFormat::Raw)),
        came: Vec::new(),
        made: Vec::new(),
        taken: 0,
        done: false,
        failed: false,
    }));
    STATUS_OK
}

unsafe extern "C" fn stream_process(stream: *mut Stream, flags: i32) -> i32 {
    if stream.is_null() || (*stream).state.is_null() {
        return STATUS_ERROR;
    }
    let stream = &mut *stream;
    let state = &mut *stream.state;
    if let Some(inflating) = state.inflating.as_mut() {
        return inflate_some(inflating, stream, flags & FINALIZE != 0);
    }
    if !state.done {
        state.came.extend_from_slice(bytes_at(stream.from, stream.size));
        stream.from = stream.from.wrapping_add(stream.size);
        stream.size = 0;
        state.work(flags & FINALIZE != 0);
    }
    if state.failed {
        return STATUS_ERROR;
    }
    let waiting = &state.made[state.taken..];
    let count = put(stream.to, &waiting[..waiting.len().min(stream.room)]);
    stream.to = stream.to.wrapping_add(count);
    stream.room -= count;
    state.taken += count;
    if state.done && state.taken == state.made.len() {
        STATUS_END
    } else {
        STATUS_OK
    }
}

/// Unpacks as much as there is of both what came and room for it.
unsafe fn inflate_some(inflating: &mut InflateState, stream: &mut Stream, last: bool) -> i32 {
    let room = if stream.to.is_null() || stream.room == 0 {
        &mut []
    } else {
        from_raw_parts_mut(stream.to, stream.room)
    };
    let went = inflate(inflating, bytes_at(stream.from, stream.size), room, MZFlush::None);
    stream.from = stream.from.wrapping_add(went.bytes_consumed);
    stream.size -= went.bytes_consumed;
    stream.to = stream.to.wrapping_add(went.bytes_written);
    stream.room -= went.bytes_written;
    match went.status {
        Ok(MZStatus::StreamEnd) => STATUS_END,
        // Nothing more could be done: fine while there may be more data or more room later.
        Ok(_) | Err(MZError::Buf) if !last || stream.room == 0 || went.bytes_written != 0 => STATUS_OK,
        _ => STATUS_ERROR,
    }
}

unsafe extern "C" fn stream_destroy(stream: *mut Stream) -> i32 {
    if stream.is_null() || (*stream).state.is_null() {
        return STATUS_ERROR;
    }
    drop(Box::from_raw((*stream).state));
    (*stream).state = std::ptr::null_mut();
    STATUS_OK
}

impl State {
    /// Works once everything has come: when the game says so, or when the packed data shows its end.
    fn work(&mut self, last: bool) {
        if self.encodes {
            if last {
                self.finish(pack(self.algorithm, &self.came));
            }
            return;
        }
        if !last && !self.may_be_whole() {
            return;
        }
        let whole = unpack(self.algorithm, &self.came, None);
        if whole.is_some() || last {
            self.finish(whole);
        }
    }

    /// Each try reads everything again, so only try where the end is plain to see.
    fn may_be_whole(&self) -> bool {
        match self.algorithm {
            LZFSE => self.came.ends_with(b"bvx$"),
            LZ4 => self.came.ends_with(lz4_blocks::END),
            LZMA => self.came.len() >= 24 && self.came.ends_with(&[0x59, 0x5A]),
            _ => false,
        }
    }

    fn finish(&mut self, made: Option<Vec<u8>>) {
        self.done = true;
        self.failed = made.is_none();
        self.made = made.unwrap_or_default();
        self.came = Vec::new();
    }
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
