//! Incremental XZ / LZMA2 decoding, which hands out output as each chunk arrives.
//!
//! Used by `super::packing` for `compression_stream` decoding of `COMPRESSION_LZMA`. Uses the
//! container helpers of `super::xz_blocks` and `super::lzma_decoder`.
//!
//! Main parts, in order: the decoder phases, `XzStreamDecoder`, then index and footer parsing.
//!
//! The index at the end of a stream must list the blocks really read, and the footer must give its real length.

use super::lzma_decoder::LzmaDecoder;
use super::xz_blocks::{
    check_byte_length, crc32, parse_block_header, RunningCheck, CHECK_NONE, XZ_FOOTER_MAGIC, XZ_MAGIC,
};

/// How much input may wait inside a decoder that is stopped for want of room before it takes no more.
const HELD_INPUT_LIMIT: usize = 128 * 1024;

/// The sizes of one block, as the index at the end of its stream gives them.
#[derive(Clone, Copy)]
pub(super) struct BlockSizes {
    /// Header, compressed data and check, without the padding.
    pub(super) unpadded: u64,
    pub(super) uncompressed: u64,
}

/// Decoder phase for incremental XZ / LZMA2 streaming.
enum XzDecodePhase {
    StreamHeader,
    BlockHeader,
    Lzma2Chunks {
        decoder: Box<LzmaDecoder>,
        need_dictionary_reset: bool,
        need_properties: bool,
        sizes: BlockSizes,
        check: RunningCheck,
    },
    BlockTrailer {
        padding: usize,
        sizes: BlockSizes,
        check: RunningCheck,
    },
    IndexAndFooter,
    Done,
}

/// Incremental XZ / LZMA2 decoder that validates headers immediately and streams chunks as they arrive.
pub(super) struct XzStreamDecoder {
    input: Vec<u8>,
    cursor: usize,
    flags: [u8; 2],
    check_type: u8,
    check_size: usize,
    phase: XzDecodePhase,
    /// The blocks of the stream read so far, to hold against its index.
    blocks: Vec<BlockSizes>,
    /// Whether the last `push` stopped because enough output was waiting.
    stopped: bool,
}

impl XzStreamDecoder {
    /// Creates a new streaming XZ decoder.
    pub(super) fn new() -> Self {
        Self {
            input: Vec::new(),
            cursor: 0,
            flags: [0; 2],
            check_type: CHECK_NONE,
            check_size: 0,
            phase: XzDecodePhase::StreamHeader,
            blocks: Vec::new(),
            stopped: false,
        }
    }

    /// Whether so much input already waits for room in the output that no more should be handed in.
    pub(super) fn is_backed_up(&self) -> bool {
        self.stopped && self.input.len() - self.cursor >= HELD_INPUT_LIMIT
    }

    /// Feeds compressed bytes, emitting decoded output into `output`.
    ///
    /// No further chunk is decoded once `output` holds `wanted` bytes; the input left over is kept.
    ///
    /// Returns `Ok(true)` when the XZ stream is complete, `Ok(false)` when it has to be called again,
    /// and `Err(())` immediately upon corrupt headers, bad CRCs, or truncated input at `finalize`.
    pub(super) fn push(
        &mut self,
        bytes: &[u8],
        finalize: bool,
        output: &mut Vec<u8>,
        wanted: usize,
    ) -> Result<bool, ()> {
        self.input.extend_from_slice(bytes);
        self.stopped = false;
        loop {
            let available = &self.input[self.cursor..];
            match &mut self.phase {
                XzDecodePhase::Done => return Ok(true),
                XzDecodePhase::StreamHeader => {
                    let check_len = available.len().min(XZ_MAGIC.len());
                    if available[..check_len] != XZ_MAGIC[..check_len] {
                        return Err(());
                    }
                    if available.len() < 12 {
                        return if finalize { Err(()) } else { Ok(false) };
                    }
                    let flags = [available[6], available[7]];
                    if flags[0] != 0 {
                        return Err(());
                    }
                    let expected_crc = u32::from_le_bytes(available[8..12].try_into().map_err(|_| ())?);
                    if crc32(&flags) != expected_crc {
                        return Err(());
                    }
                    let check_type = flags[1] & 0x0F;
                    let check_size = check_byte_length(check_type).ok_or(())?;
                    self.flags = flags;
                    self.check_type = check_type;
                    self.check_size = check_size;
                    self.cursor += 12;
                    self.phase = XzDecodePhase::BlockHeader;
                }
                XzDecodePhase::BlockHeader => {
                    let Some(&header_byte) = available.first() else {
                        return if finalize { Err(()) } else { Ok(false) };
                    };
                    if header_byte == 0x00 {
                        self.phase = XzDecodePhase::IndexAndFooter;
                        continue;
                    }
                    let header_size = (usize::from(header_byte) + 1) * 4;
                    if available.len() < header_size {
                        return if finalize { Err(()) } else { Ok(false) };
                    }
                    let header_bytes = &available[..header_size - 4];
                    let header_crc =
                        u32::from_le_bytes(available[header_size - 4..header_size].try_into().map_err(|_| ())?);
                    if crc32(header_bytes) != header_crc {
                        return Err(());
                    }
                    let dictionary_size = parse_block_header(header_bytes).ok_or(())?;
                    self.cursor += header_size;
                    self.phase = XzDecodePhase::Lzma2Chunks {
                        decoder: Box::new(LzmaDecoder::new(dictionary_size)),
                        need_dictionary_reset: true,
                        need_properties: true,
                        sizes: BlockSizes {
                            unpadded: header_size as u64,
                            uncompressed: 0,
                        },
                        check: RunningCheck::new(self.check_type),
                    };
                }
                XzDecodePhase::Lzma2Chunks {
                    decoder,
                    need_dictionary_reset,
                    need_properties,
                    sizes,
                    check,
                } => {
                    let Some(&control) = available.first() else {
                        return if finalize { Err(()) } else { Ok(false) };
                    };
                    if control == 0x00 {
                        self.cursor += 1;
                        sizes.unpadded += 1;
                        let padding = (4 - (sizes.unpadded % 4) as usize) % 4;
                        let sizes = *sizes;
                        let check = std::mem::replace(check, RunningCheck::None);
                        self.phase = XzDecodePhase::BlockTrailer { padding, sizes, check };
                        continue;
                    }
                    if output.len() >= wanted {
                        self.stopped = true;
                        return Ok(false);
                    }
                    if control == 0x01 || control == 0x02 {
                        if control == 0x02 && *need_dictionary_reset {
                            return Err(());
                        }
                        if available.len() < 3 {
                            return if finalize { Err(()) } else { Ok(false) };
                        }
                        let length = usize::from(u16::from_be_bytes([available[1], available[2]])) + 1;
                        if available.len() < 3 + length {
                            return if finalize { Err(()) } else { Ok(false) };
                        }
                        if control == 0x01 {
                            *need_dictionary_reset = false;
                            decoder.reset_dictionary();
                        }
                        let raw = &available[3..3 + length];
                        output.extend_from_slice(raw);
                        check.update(raw);
                        decoder.append_raw(raw);
                        self.cursor += 3 + length;
                        sizes.unpadded += (3 + length) as u64;
                        sizes.uncompressed += length as u64;
                        self.compact_input();
                        continue;
                    }
                    if control < 0x80 {
                        return Err(());
                    }
                    let reset_mode = (control >> 5) & 0x03;
                    let header_len = if reset_mode >= 2 { 6 } else { 5 };
                    if available.len() < header_len {
                        return if finalize { Err(()) } else { Ok(false) };
                    }
                    let uncompressed_high = usize::from(control & 0x1F) << 16;
                    let uncompressed_low = usize::from(u16::from_be_bytes([available[1], available[2]]));
                    let uncompressed_size = (uncompressed_high | uncompressed_low) + 1;
                    let compressed_size = usize::from(u16::from_be_bytes([available[3], available[4]])) + 1;
                    if available.len() < header_len + compressed_size {
                        return if finalize { Err(()) } else { Ok(false) };
                    }
                    if reset_mode >= 2 {
                        decoder.set_properties(available[5]).ok_or(())?;
                        *need_properties = false;
                    } else if *need_properties {
                        return Err(());
                    }
                    if reset_mode == 3 {
                        decoder.reset_dictionary();
                        *need_dictionary_reset = false;
                    } else if *need_dictionary_reset {
                        return Err(());
                    }
                    if reset_mode >= 1 {
                        decoder.reset_state();
                    }
                    let payload = &available[header_len..header_len + compressed_size];
                    let before = output.len();
                    decoder.decode_chunk(payload, uncompressed_size, output).ok_or(())?;
                    check.update(&output[before..]);
                    self.cursor += header_len + compressed_size;
                    sizes.unpadded += (header_len + compressed_size) as u64;
                    sizes.uncompressed += (output.len() - before) as u64;
                    self.compact_input();
                }
                XzDecodePhase::BlockTrailer { padding, sizes, check } => {
                    let needed = *padding + self.check_size;
                    if available.len() < needed {
                        return if finalize { Err(()) } else { Ok(false) };
                    }
                    if available[..*padding].iter().any(|&byte| byte != 0) {
                        return Err(());
                    }
                    let check_bytes = &available[*padding..needed];
                    if !check.matches(check_bytes) {
                        return Err(());
                    }
                    self.blocks.push(BlockSizes {
                        unpadded: sizes.unpadded + self.check_size as u64,
                        uncompressed: sizes.uncompressed,
                    });
                    self.cursor += needed;
                    self.compact_input();
                    self.phase = XzDecodePhase::BlockHeader;
                }
                XzDecodePhase::IndexAndFooter => match try_parse_index_and_footer(available, &self.flags, &self.blocks)
                {
                    IndexParse::Complete(consumed) => {
                        self.cursor += consumed;
                        self.compact_input();
                        self.phase = XzDecodePhase::Done;
                        return Ok(true);
                    }
                    IndexParse::NeedMore => {
                        return if finalize { Err(()) } else { Ok(false) };
                    }
                    IndexParse::Invalid => return Err(()),
                },
            }
        }
    }

    fn compact_input(&mut self) {
        if self.cursor >= 4096 {
            self.input.drain(..self.cursor);
            self.cursor = 0;
        }
    }
}

pub(super) enum IndexParse {
    Complete(usize),
    NeedMore,
    Invalid,
}

pub(super) fn try_parse_index_and_footer(bytes: &[u8], expected_flags: &[u8], blocks: &[BlockSizes]) -> IndexParse {
    if bytes.is_empty() || bytes[0] != 0x00 {
        return IndexParse::Invalid;
    }
    let mut offset = 1usize;
    let count = match read_varint_streaming(bytes, &mut offset) {
        Ok(value) => value,
        Err(need_more) => {
            return if need_more {
                IndexParse::NeedMore
            } else {
                IndexParse::Invalid
            }
        }
    };
    if count != blocks.len() as u64 {
        return IndexParse::Invalid;
    }
    for block in blocks {
        for seen in [block.unpadded, block.uncompressed] {
            match read_varint_streaming(bytes, &mut offset) {
                Ok(listed) if listed == seen => {}
                Ok(_) => return IndexParse::Invalid,
                Err(need_more) => {
                    return if need_more {
                        IndexParse::NeedMore
                    } else {
                        IndexParse::Invalid
                    }
                }
            }
        }
    }
    while !offset.is_multiple_of(4) {
        let Some(&byte) = bytes.get(offset) else {
            return IndexParse::NeedMore;
        };
        if byte != 0 {
            return IndexParse::Invalid;
        }
        offset += 1;
    }
    if offset + 4 + 12 > bytes.len() {
        return IndexParse::NeedMore;
    }
    let index_crc = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    if crc32(&bytes[..offset]) != index_crc {
        return IndexParse::Invalid;
    }
    offset += 4;
    // The footer gives the length of the index, the check value included, in words of four bytes, less one.
    let index_words = (offset / 4 - 1) as u64;
    let footer_crc = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    let footer_body = &bytes[offset + 4..offset + 10];
    let backward_size = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
    if crc32(footer_body) != footer_crc
        || u64::from(backward_size) != index_words
        || &bytes[offset + 8..offset + 10] != expected_flags
        || bytes[offset + 10..offset + 12] != XZ_FOOTER_MAGIC
    {
        return IndexParse::Invalid;
    }
    IndexParse::Complete(offset + 12)
}

fn read_varint_streaming(bytes: &[u8], offset: &mut usize) -> Result<u64, bool> {
    let mut result = 0u64;
    for shift in (0..63).step_by(7) {
        let Some(&byte) = bytes.get(*offset) else {
            return Err(true);
        };
        *offset += 1;
        result |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
    }
    Err(false)
}
