//! Apple's `compression_stream`: packing and unpacking data in pieces, handing out output as it is ready.
//!
//! Used by `super::packing`, which registers these calls. Uses `lzfse_rust`, `miniz_oxide`, `brotli`,
//! `super::{lz4_blocks, xz_blocks, xz_decoder}`, and the algorithm numbers of `super::packing`.
//!
//! Main parts, in order: the stream and codec state, `stream_init`, `stream_process` with its zlib and
//! Brotli steps, `stream_destroy`, and `State::feed` for the block codecs.

use std::io::Write;
use std::slice::from_raw_parts_mut;

use brotli::enc::{BrotliEncoderParams, StandardAlloc};
use brotli::{BrotliDecompressStream, BrotliResult, BrotliState, CompressorWriter};
use miniz_oxide::deflate::core::{create_comp_flags_from_zip_params, CompressorOxide};
use miniz_oxide::deflate::stream::deflate;
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

use super::lz4_blocks;
use super::packing::{bytes_at, put, BROTLI, LEVEL, LZ4, LZFSE, LZMA, ZLIB};
use super::xz_blocks::XzStreamEncoder;
use super::xz_decoder::XzStreamDecoder;

/// `compression_stream_operation` and `compression_stream_flags`.
const ENCODE: u32 = 0;
const DECODE: u32 = 1;
const FINALIZE: i32 = 1;
/// `compression_status`.
const STATUS_OK: i32 = 0;
const STATUS_ERROR: i32 = -1;
const STATUS_END: i32 = 1;
/// Block size used for incremental LZ4 and LZFSE streaming encoders.
const STREAM_BLOCK: usize = 1 << 16;
const BROTLI_QUALITY: i32 = 5;
const BROTLI_WINDOW_BITS: i32 = 22;

/// `compression_stream`: the game moves the first four along with what it gives and takes.
#[repr(C)]
pub(super) struct Stream {
    to: *mut u8,
    room: usize,
    from: *const u8,
    size: usize,
    state: *mut State,
}

enum Codec {
    ZlibDecode {
        state: Box<InflateState>,
        done: bool,
    },
    ZlibEncode {
        state: Box<CompressorOxide>,
        done: bool,
    },
    BrotliDecode {
        state: Box<BrotliState<StandardAlloc, StandardAlloc, StandardAlloc>>,
        done: bool,
    },
    BrotliEncode {
        writer: Option<Box<CompressorWriter<Vec<u8>>>>,
    },
    LzmaEncode {
        encoder: Box<XzStreamEncoder>,
    },
    LzmaDecode {
        decoder: Box<XzStreamDecoder>,
    },
    Lz4Encode {
        pending: Vec<u8>,
    },
    Lz4Decode {
        pending: Vec<u8>,
        cursor: usize,
    },
    LzfseEncode {
        pending: Vec<u8>,
    },
    LzfseDecode {
        pending: Vec<u8>,
    },
}

struct State {
    codec: Codec,
    output: Vec<u8>,
    taken: usize,
    done: bool,
    failed: bool,
}

/// Leaves the buffers as they are: a game may set them before or after.
///
/// Apple does not support `LZ4_RAW` or `LZBITMAP` in the streaming API.
pub(super) unsafe extern "C" fn stream_init(stream: *mut Stream, operation: u32, algorithm: u32) -> i32 {
    let codec = match (operation, algorithm) {
        (DECODE, ZLIB) => Some(Codec::ZlibDecode {
            state: InflateState::new_boxed(DataFormat::Raw),
            done: false,
        }),
        (ENCODE, ZLIB) => {
            let flags = create_comp_flags_from_zip_params(LEVEL as i32, -15, 0);
            Some(Codec::ZlibEncode {
                state: Box::new(CompressorOxide::new(flags)),
                done: false,
            })
        }
        (DECODE, BROTLI) => Some(Codec::BrotliDecode {
            state: Box::new(BrotliState::new(
                StandardAlloc::default(),
                StandardAlloc::default(),
                StandardAlloc::default(),
            )),
            done: false,
        }),
        (ENCODE, BROTLI) => {
            let params = BrotliEncoderParams {
                quality: BROTLI_QUALITY,
                lgwin: BROTLI_WINDOW_BITS,
                ..BrotliEncoderParams::default()
            };
            Some(Codec::BrotliEncode {
                writer: Some(Box::new(CompressorWriter::with_params(Vec::new(), 4096, &params))),
            })
        }
        (ENCODE, LZMA) => Some(Codec::LzmaEncode {
            encoder: Box::new(XzStreamEncoder::new()),
        }),
        (DECODE, LZMA) => Some(Codec::LzmaDecode {
            decoder: Box::new(XzStreamDecoder::new()),
        }),
        (ENCODE, LZ4) => Some(Codec::Lz4Encode { pending: Vec::new() }),
        (DECODE, LZ4) => Some(Codec::Lz4Decode {
            pending: Vec::new(),
            cursor: 0,
        }),
        (ENCODE, LZFSE) => Some(Codec::LzfseEncode { pending: Vec::new() }),
        (DECODE, LZFSE) => Some(Codec::LzfseDecode { pending: Vec::new() }),
        _ => None,
    };
    let Some(codec) = codec else {
        crate::log!("compression_stream_init: way {algorithm:#x} is not known here");
        if !stream.is_null() {
            (*stream).state = std::ptr::null_mut();
        }
        return STATUS_ERROR;
    };
    if stream.is_null() {
        return STATUS_ERROR;
    }
    (*stream).state = Box::into_raw(Box::new(State {
        codec,
        output: Vec::new(),
        taken: 0,
        done: false,
        failed: false,
    }));
    STATUS_OK
}

pub(super) unsafe extern "C" fn stream_process(stream: *mut Stream, flags: i32) -> i32 {
    if stream.is_null() || (*stream).state.is_null() {
        return STATUS_ERROR;
    }
    let stream = &mut *stream;
    let state = &mut *stream.state;
    if state.failed {
        return STATUS_ERROR;
    }
    let last = (flags & FINALIZE) != 0;

    match &mut state.codec {
        Codec::ZlibDecode { state: inflating, done } => {
            if *done {
                return STATUS_END;
            }
            let status = inflate_some(inflating, stream, last);
            if status == STATUS_END {
                *done = true;
            }
            return status;
        }
        Codec::ZlibEncode { state: deflating, done } => {
            if *done {
                return STATUS_END;
            }
            let status = deflate_some(deflating, stream, last);
            if status == STATUS_END {
                *done = true;
            }
            return status;
        }
        Codec::BrotliDecode {
            state: brotli_state,
            done,
        } => {
            if *done {
                return STATUS_END;
            }
            let status = brotli_decode_some(brotli_state, stream, last);
            if status == STATUS_END {
                *done = true;
            }
            return status;
        }
        _ => {}
    }

    if !state.done {
        let input = bytes_at(stream.from, stream.size);
        let consumed = state.feed(input, last, stream.room);
        stream.from = stream.from.wrapping_add(consumed);
        stream.size -= consumed;
    }
    if state.failed {
        return STATUS_ERROR;
    }

    let waiting = &state.output[state.taken..];
    let count = put(stream.to, &waiting[..waiting.len().min(stream.room)]);
    stream.to = stream.to.wrapping_add(count);
    stream.room -= count;
    state.taken += count;
    if state.taken == state.output.len() {
        state.output.clear();
        state.taken = 0;
    } else if state.taken >= STREAM_BLOCK {
        state.output.drain(..state.taken);
        state.taken = 0;
    }

    if state.done && state.taken == state.output.len() {
        STATUS_END
    } else {
        STATUS_OK
    }
}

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
        Ok(_) | Err(MZError::Buf) if !last || stream.room == 0 || went.bytes_written != 0 => STATUS_OK,
        _ => STATUS_ERROR,
    }
}

unsafe fn deflate_some(deflating: &mut CompressorOxide, stream: &mut Stream, last: bool) -> i32 {
    let room = if stream.to.is_null() || stream.room == 0 {
        &mut []
    } else {
        from_raw_parts_mut(stream.to, stream.room)
    };
    let flush = if last { MZFlush::Finish } else { MZFlush::None };
    let went = deflate(deflating, bytes_at(stream.from, stream.size), room, flush);
    stream.from = stream.from.wrapping_add(went.bytes_consumed);
    stream.size -= went.bytes_consumed;
    stream.to = stream.to.wrapping_add(went.bytes_written);
    stream.room -= went.bytes_written;
    match went.status {
        Ok(MZStatus::StreamEnd) => STATUS_END,
        Ok(_) | Err(MZError::Buf) => STATUS_OK,
        _ => STATUS_ERROR,
    }
}

unsafe fn brotli_decode_some(
    state: &mut BrotliState<StandardAlloc, StandardAlloc, StandardAlloc>,
    stream: &mut Stream,
    last: bool,
) -> i32 {
    let input = bytes_at(stream.from, stream.size);
    let room = if stream.to.is_null() || stream.room == 0 {
        &mut []
    } else {
        from_raw_parts_mut(stream.to, stream.room)
    };
    let mut available_in = input.len();
    let mut input_offset = 0usize;
    let mut available_out = room.len();
    let mut output_offset = 0usize;
    let mut total_out = 0usize;
    let status = BrotliDecompressStream(
        &mut available_in,
        &mut input_offset,
        input,
        &mut available_out,
        &mut output_offset,
        room,
        &mut total_out,
        state,
    );
    stream.from = stream.from.wrapping_add(input_offset);
    stream.size -= input_offset;
    stream.to = stream.to.wrapping_add(output_offset);
    stream.room -= output_offset;
    match status {
        BrotliResult::ResultSuccess => STATUS_END,
        BrotliResult::NeedsMoreOutput => STATUS_OK,
        BrotliResult::NeedsMoreInput => {
            if last && stream.size == 0 {
                STATUS_ERROR
            } else {
                STATUS_OK
            }
        }
        BrotliResult::ResultFailure => STATUS_ERROR,
    }
}

pub(super) unsafe extern "C" fn stream_destroy(stream: *mut Stream) -> i32 {
    if stream.is_null() || (*stream).state.is_null() {
        return STATUS_ERROR;
    }
    drop(Box::from_raw((*stream).state));
    (*stream).state = std::ptr::null_mut();
    STATUS_OK
}

impl State {
    /// Feeds `input` into the incremental codec and appends newly ready output bytes. Answers how much input
    /// was taken. `room` is what the caller can receive now.
    fn feed(&mut self, input: &[u8], last: bool, room: usize) -> usize {
        match &mut self.codec {
            Codec::BrotliEncode { writer } => {
                if let Some(compressor) = writer.as_mut() {
                    if !input.is_empty() && compressor.write_all(input).is_err() {
                        self.failed = true;
                        return input.len();
                    }
                    let ready = compressor.get_mut();
                    if !ready.is_empty() {
                        self.output.extend_from_slice(ready);
                        ready.clear();
                    }
                }
                if last {
                    if let Some(compressor) = writer.take() {
                        match compressor.finish() {
                            Ok(tail) => self.output.extend_from_slice(&tail),
                            Err(_) => self.failed = true,
                        }
                    }
                    self.done = true;
                }
                input.len()
            }
            Codec::LzmaEncode { encoder } => {
                encoder.push(input, &mut self.output);
                if last {
                    encoder.finish(&mut self.output);
                    self.done = true;
                }
                input.len()
            }
            Codec::LzmaDecode { decoder } => {
                // A little more than the caller can take now, so that a small file cannot swell without bound.
                let wanted = self.taken + room.max(1);
                let taken_in = if decoder.is_backed_up() { &[][..] } else { input };
                let last = last && taken_in.len() == input.len();
                match decoder.push(taken_in, last, &mut self.output, wanted) {
                    Ok(true) => self.done = true,
                    Ok(false) => {}
                    Err(()) => self.failed = true,
                }
                taken_in.len()
            }
            Codec::Lz4Encode { pending } => {
                pending.extend_from_slice(input);
                while pending.len() >= STREAM_BLOCK {
                    let block: Vec<u8> = pending.drain(..STREAM_BLOCK).collect();
                    let framed = lz4_blocks::pack_marked(&block);
                    // Strip trailing `bv4$` so blocks form one continuous Apple LZ4 stream.
                    self.output
                        .extend_from_slice(&framed[..framed.len() - lz4_blocks::END.len()]);
                }
                if last {
                    self.output.extend_from_slice(&lz4_blocks::pack_marked(pending));
                    pending.clear();
                    self.done = true;
                }
                input.len()
            }
            Codec::Lz4Decode { pending, cursor } => {
                pending.extend_from_slice(input);
                loop {
                    let slice = &pending[*cursor..];
                    if slice.len() < 4 {
                        if last {
                            self.failed = true;
                        }
                        break;
                    }
                    let mark = &slice[..4];
                    if mark == lz4_blocks::END {
                        *cursor += 4;
                        self.done = true;
                        break;
                    } else if mark == b"bv4-" {
                        if slice.len() < 8 {
                            if last {
                                self.failed = true;
                            }
                            break;
                        }
                        let raw_size = u32::from_le_bytes(slice[4..8].try_into().unwrap()) as usize;
                        if slice.len() < 8 + raw_size {
                            if last {
                                self.failed = true;
                            }
                            break;
                        }
                        self.output.extend_from_slice(&slice[8..8 + raw_size]);
                        *cursor += 8 + raw_size;
                    } else if mark == b"bv41" {
                        if slice.len() < 12 {
                            if last {
                                self.failed = true;
                            }
                            break;
                        }
                        let raw_size = u32::from_le_bytes(slice[4..8].try_into().unwrap()) as usize;
                        let packed_size = u32::from_le_bytes(slice[8..12].try_into().unwrap()) as usize;
                        if slice.len() < 12 + packed_size {
                            if last {
                                self.failed = true;
                            }
                            break;
                        }
                        let before = self.output.len();
                        if lz4_blocks::unpack(&slice[12..12 + packed_size], &mut self.output, None).is_none()
                            || self.output.len() - before != raw_size
                        {
                            self.failed = true;
                            break;
                        }
                        *cursor += 12 + packed_size;
                    } else {
                        self.failed = true;
                        break;
                    }
                    if *cursor >= 4096 {
                        pending.drain(..*cursor);
                        *cursor = 0;
                    }
                }
                input.len()
            }
            Codec::LzfseEncode { pending } => {
                pending.extend_from_slice(input);
                while pending.len() >= STREAM_BLOCK {
                    let block: Vec<u8> = pending.drain(..STREAM_BLOCK).collect();
                    let mut packed = Vec::new();
                    if lzfse_rust::encode_bytes(&block, &mut packed).is_err() || packed.len() < 4 {
                        self.failed = true;
                        return input.len();
                    }
                    // Strip intermediate `bvx$` terminator so blocks chain cleanly.
                    if packed.ends_with(b"bvx$") {
                        packed.truncate(packed.len() - 4);
                    }
                    self.output.extend_from_slice(&packed);
                }
                if last {
                    if pending.is_empty() {
                        self.output.extend_from_slice(b"bvx$");
                    } else {
                        let mut packed = Vec::new();
                        if lzfse_rust::encode_bytes(pending, &mut packed).is_err() {
                            self.failed = true;
                            return input.len();
                        }
                        self.output.extend_from_slice(&packed);
                        pending.clear();
                    }
                    self.done = true;
                }
                input.len()
            }
            Codec::LzfseDecode { pending } => {
                pending.extend_from_slice(input);
                // Validate the LZFSE block magic as soon as 4 bytes have arrived.
                if pending.len() >= 4 {
                    let magic = &pending[..4];
                    let valid_magic = matches!(magic, b"bvx-" | b"bvx1" | b"bvx2" | b"bvxn" | b"bvx$");
                    if !valid_magic {
                        self.failed = true;
                        return input.len();
                    }
                } else if last {
                    self.failed = true;
                    return input.len();
                }

                // Decode immediately once the stream end marker is present or on finalize.
                if pending.ends_with(b"bvx$") || last {
                    let mut decoded = Vec::new();
                    match lzfse_rust::decode_bytes(pending, &mut decoded) {
                        Ok(_) => {
                            self.output.extend_from_slice(&decoded);
                            pending.clear();
                            self.done = true;
                        }
                        Err(_) if last => self.failed = true,
                        Err(_) => {}
                    }
                }
                input.len()
            }
            _ => 0,
        }
    }
}
