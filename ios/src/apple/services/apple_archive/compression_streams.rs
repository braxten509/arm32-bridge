//! Apple Archive compression and decompression byte streams (`AACompression*`, `AADecompression*`).
//!
//! Used by `super::byte_streams` and `super::encryption`. Uses `crate::apple_system::libc::packing`
//! and `super::byte_streams` I/O helpers.
//!
//! Main parts, in order: `register`, payload compression helpers, `CompressionWriter`,
//! `DecompressionReader` with sequential and random-access block reading, and C entry points.

use super::byte_streams::{
    read_all_bytes, read_at_bytes, read_exact_or_eof, seek_bytes, wrap_stream, write_all_bytes, ByteStream,
    ByteStreamKind,
};
use super::{
    COMPRESSION_LZ4, COMPRESSION_LZBITMAP, COMPRESSION_LZFSE, COMPRESSION_LZMA, COMPRESSION_LZRAVEN, COMPRESSION_NONE,
    COMPRESSION_ZLIB, STATUS_ERROR, STATUS_OK,
};
use crate::apple_system::libc::packing;
use crate::loader::symbols::Registry;

const PARALLEL_BLOCK_MAGIC: [u8; 4] = *b"PBZE";
const DEFAULT_BLOCK_SIZE: usize = 1 << 20;

/// Registers the compression and decompression byte-stream C entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AACompressionOutputStreamOpen", compression_output_stream_open as usize);
    registry.function(
        "AACompressionOutputStreamOpenExisting",
        compression_output_stream_open_existing as usize,
    );
    registry.function(
        "AADecompressionInputStreamOpen",
        decompression_input_stream_open as usize,
    );
    registry.function(
        "AADecompressionRandomAccessInputStreamOpen",
        decompression_random_access_input_stream_open as usize,
    );
}

/// Maps an Apple Archive compression identifier to a `packing` algorithm code, or `None` for raw.
pub(super) fn map_compression_algorithm(algorithm: u32) -> Option<u32> {
    match algorithm {
        COMPRESSION_NONE => None,
        COMPRESSION_LZ4 => Some(packing::LZ4),
        COMPRESSION_ZLIB => Some(packing::ZLIB),
        COMPRESSION_LZMA => Some(packing::LZMA),
        COMPRESSION_LZBITMAP => Some(packing::LZBITMAP),
        COMPRESSION_LZFSE | COMPRESSION_LZRAVEN => Some(packing::LZFSE),
        _ => Some(packing::LZFSE),
    }
}

/// Compresses one payload block according to an Apple Archive compression identifier.
pub(super) fn compress_payload(algorithm: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    match map_compression_algorithm(algorithm) {
        None => Some(bytes.to_vec()),
        Some(code) => packing::pack(code, bytes),
    }
}

/// Decompresses one payload block according to an Apple Archive compression identifier.
pub(super) fn decompress_payload(algorithm: u32, bytes: &[u8]) -> Option<Vec<u8>> {
    match map_compression_algorithm(algorithm) {
        None => Some(bytes.to_vec()),
        Some(code) => packing::unpack(code, bytes, None),
    }
}

pub(super) struct CompressionWriter {
    target: *mut ByteStream,
    algorithm: u32,
    block_size: usize,
    pending: Vec<u8>,
    header_written: bool,
}

impl CompressionWriter {
    fn ensure_header(&mut self) -> Result<(), ()> {
        if self.header_written {
            return Ok(());
        }
        let mut header = Vec::with_capacity(12);
        header.extend_from_slice(&PARALLEL_BLOCK_MAGIC);
        header.extend_from_slice(&self.algorithm.to_le_bytes());
        header.extend_from_slice(&(self.block_size as u32).to_le_bytes());
        unsafe { write_all_bytes(self.target, &header)? };
        self.header_written = true;
        Ok(())
    }

    fn flush_block(&mut self) -> Result<(), ()> {
        self.ensure_header()?;
        if self.pending.is_empty() {
            return Ok(());
        }
        let packed = compress_payload(self.algorithm, &self.pending).ok_or(())?;
        let mut prefix = [0u8; 8];
        prefix[..4].copy_from_slice(&(self.pending.len() as u32).to_le_bytes());
        prefix[4..8].copy_from_slice(&(packed.len() as u32).to_le_bytes());
        unsafe {
            write_all_bytes(self.target, &prefix)?;
            write_all_bytes(self.target, &packed)?;
        }
        self.pending.clear();
        Ok(())
    }

    /// Buffers uncompressed bytes and flushes complete compressed blocks to `target`.
    pub(super) fn write(&mut self, bytes: &[u8]) -> isize {
        self.pending.extend_from_slice(bytes);
        while self.pending.len() >= self.block_size {
            let remainder = self.pending.split_off(self.block_size);
            if self.flush_block().is_err() {
                return -1;
            }
            self.pending = remainder;
        }
        bytes.len() as isize
    }

    /// Flushes any trailing buffered data before closing the compression stream.
    pub(super) fn finish(&mut self) -> i32 {
        if self.ensure_header().is_err() || self.flush_block().is_err() {
            return STATUS_ERROR;
        }
        STATUS_OK
    }
}

struct BlockIndexEntry {
    raw_offset: u64,
    raw_size: usize,
    source_offset: i64,
    packed_size: usize,
}

pub(super) struct DecompressionReader {
    source: *mut ByteStream,
    algorithm: u32,
    random_access: bool,
    header_loaded: bool,
    plain_payload: Option<Vec<u8>>,
    block_index: Vec<BlockIndexEntry>,
    cached_block_number: Option<usize>,
    cached_block_bytes: Vec<u8>,
    current_chunk: Vec<u8>,
    current_chunk_offset: usize,
    logical_offset: u64,
    total_raw_size: u64,
    reached_end: bool,
}

impl DecompressionReader {
    fn new(source: *mut ByteStream, random_access: bool) -> Self {
        Self {
            source,
            algorithm: COMPRESSION_NONE,
            random_access,
            header_loaded: false,
            plain_payload: None,
            block_index: Vec::new(),
            cached_block_number: None,
            cached_block_bytes: Vec::new(),
            current_chunk: Vec::new(),
            current_chunk_offset: 0,
            logical_offset: 0,
            total_raw_size: 0,
            reached_end: false,
        }
    }

    fn load_header(&mut self) -> Result<(), ()> {
        if self.header_loaded {
            return Ok(());
        }
        self.header_loaded = true;
        if self.random_access {
            return self.index_random_access();
        }
        let Some(magic) = (unsafe { read_exact_or_eof(self.source, 4)? }) else {
            self.reached_end = true;
            return Ok(());
        };
        if magic == PARALLEL_BLOCK_MAGIC {
            let rest = unsafe { read_exact_or_eof(self.source, 8)? }.ok_or(())?;
            self.algorithm = u32::from_le_bytes(rest[..4].try_into().map_err(|_| ())?);
            return Ok(());
        }
        let mut whole = magic;
        whole.extend_from_slice(&unsafe { read_all_bytes(self.source)? });
        let unpacked = unpack_detected_raw_stream(&whole).ok_or(())?;
        self.total_raw_size = unpacked.len() as u64;
        self.plain_payload = Some(unpacked);
        Ok(())
    }

    fn index_random_access(&mut self) -> Result<(), ()> {
        let mut header = [0u8; 12];
        let got = unsafe { read_at_bytes(self.source, &mut header, 0) };
        if got == 0 {
            self.total_raw_size = 0;
            return Ok(());
        }
        if got == 12 && header[..4] == PARALLEL_BLOCK_MAGIC {
            self.algorithm = u32::from_le_bytes(header[4..8].try_into().map_err(|_| ())?);
            let mut file_offset = 12i64;
            let mut raw_offset = 0u64;
            loop {
                let mut prefix = [0u8; 8];
                let count = unsafe { read_at_bytes(self.source, &mut prefix, file_offset) };
                if count == 0 {
                    break;
                }
                if count != 8 {
                    return Err(());
                }
                let raw_size = u32::from_le_bytes(prefix[..4].try_into().map_err(|_| ())?) as usize;
                let packed_size = u32::from_le_bytes(prefix[4..8].try_into().map_err(|_| ())?) as usize;
                file_offset += 8;
                if raw_size == 0 && packed_size == 0 {
                    break;
                }
                self.block_index.push(BlockIndexEntry {
                    raw_offset,
                    raw_size,
                    source_offset: file_offset,
                    packed_size,
                });
                raw_offset += raw_size as u64;
                file_offset += packed_size as i64;
            }
            self.total_raw_size = raw_offset;
            return Ok(());
        }
        unsafe { seek_bytes(self.source, 0, libc::SEEK_SET) };
        let whole = unsafe { read_all_bytes(self.source)? };
        let unpacked = unpack_detected_raw_stream(&whole).ok_or(())?;
        self.total_raw_size = unpacked.len() as u64;
        self.plain_payload = Some(unpacked);
        Ok(())
    }

    /// Reads sequential decompressed bytes into `output`.
    pub(super) fn read(&mut self, output: &mut [u8]) -> isize {
        if output.is_empty() {
            return 0;
        }
        if self.load_header().is_err() {
            return -1;
        }
        if self.random_access || self.plain_payload.is_some() {
            let count = self.read_at(output, self.logical_offset as i64);
            if count > 0 {
                self.logical_offset += count as u64;
            }
            return count;
        }
        let mut copied = 0usize;
        while copied < output.len() {
            if self.current_chunk_offset < self.current_chunk.len() {
                let available = self.current_chunk.len() - self.current_chunk_offset;
                let take = available.min(output.len() - copied);
                output[copied..copied + take]
                    .copy_from_slice(&self.current_chunk[self.current_chunk_offset..self.current_chunk_offset + take]);
                self.current_chunk_offset += take;
                copied += take;
                self.logical_offset += take as u64;
                continue;
            }
            if self.reached_end {
                break;
            }
            let prefix = match unsafe { read_exact_or_eof(self.source, 8) } {
                Ok(Some(bytes)) => bytes,
                Ok(None) => {
                    self.reached_end = true;
                    break;
                }
                Err(()) => return -1,
            };
            let raw_size = u32::from_le_bytes(prefix[..4].try_into().unwrap()) as usize;
            let packed_size = u32::from_le_bytes(prefix[4..8].try_into().unwrap()) as usize;
            if raw_size == 0 && packed_size == 0 {
                self.reached_end = true;
                break;
            }
            let Ok(Some(packed)) = (unsafe { read_exact_or_eof(self.source, packed_size) }) else {
                return -1;
            };
            let Some(unpacked) = decompress_payload(self.algorithm, &packed) else {
                return -1;
            };
            self.current_chunk = unpacked;
            self.current_chunk_offset = 0;
        }
        copied as isize
    }

    /// Reads decompressed bytes starting at logical `offset`.
    pub(super) fn read_at(&mut self, output: &mut [u8], offset: i64) -> isize {
        if offset < 0 || self.load_header().is_err() {
            return -1;
        }
        if let Some(plain) = &self.plain_payload {
            let start = (offset as usize).min(plain.len());
            let count = (plain.len() - start).min(output.len());
            output[..count].copy_from_slice(&plain[start..start + count]);
            return count as isize;
        }
        if !self.random_access {
            return -1;
        }
        let mut cursor = offset as u64;
        let mut copied = 0usize;
        while copied < output.len() && cursor < self.total_raw_size {
            let Some(block_number) = self
                .block_index
                .iter()
                .position(|entry| cursor >= entry.raw_offset && cursor < entry.raw_offset + entry.raw_size as u64)
            else {
                break;
            };
            if self.cached_block_number != Some(block_number) {
                let entry = &self.block_index[block_number];
                let mut packed = vec![0u8; entry.packed_size];
                if unsafe { read_at_bytes(self.source, &mut packed, entry.source_offset) } != entry.packed_size as isize
                {
                    return -1;
                }
                let Some(unpacked) = decompress_payload(self.algorithm, &packed) else {
                    return -1;
                };
                self.cached_block_bytes = unpacked;
                self.cached_block_number = Some(block_number);
            }
            let inside = (cursor - self.block_index[block_number].raw_offset) as usize;
            let available = self.cached_block_bytes.len().saturating_sub(inside);
            if available == 0 {
                break;
            }
            let take = available.min(output.len() - copied);
            output[copied..copied + take].copy_from_slice(&self.cached_block_bytes[inside..inside + take]);
            copied += take;
            cursor += take as u64;
        }
        copied as isize
    }

    /// Repositions the logical cursor on a random-access decompression stream.
    pub(super) fn seek(&mut self, offset: i64, origin: i32) -> i64 {
        if !self.random_access || self.load_header().is_err() {
            return -1;
        }
        let base = match origin {
            libc::SEEK_SET => 0i64,
            libc::SEEK_CUR => self.logical_offset as i64,
            libc::SEEK_END => self.total_raw_size as i64,
            _ => return -1,
        };
        let Some(next) = base.checked_add(offset) else {
            return -1;
        };
        if next < 0 {
            return -1;
        }
        self.logical_offset = next as u64;
        next
    }
}

fn unpack_detected_raw_stream(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    if bytes.len() >= 6 && bytes[..6] == [0xFD, 0x37, 0x7A, 0x58, 0x5A, 0x00] {
        return packing::unpack(packing::LZMA, bytes, None);
    }
    if bytes.len() >= 4 && &bytes[..4] == b"ZBM\x08" {
        return packing::unpack(packing::LZBITMAP, bytes, None);
    }
    if bytes.len() >= 4 && matches!(&bytes[..4], b"bvx2" | b"bvx1" | b"bvx-" | b"bvxn") {
        return packing::unpack(packing::LZFSE, bytes, None);
    }
    if bytes.len() >= 4 && matches!(&bytes[..4], b"bv41" | b"bv4-") {
        return packing::unpack(packing::LZ4, bytes, None);
    }
    packing::unpack(packing::ZLIB, bytes, None)
}

unsafe extern "C" fn compression_output_stream_open(
    target: *mut ByteStream,
    algorithm: u32,
    block_size: usize,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    if target.is_null() {
        return std::ptr::null_mut();
    }
    wrap_stream(ByteStreamKind::CompressionOutput(CompressionWriter {
        target,
        algorithm,
        block_size: if block_size == 0 {
            DEFAULT_BLOCK_SIZE
        } else {
            block_size
        },
        pending: Vec::new(),
        header_written: false,
    }))
}

unsafe extern "C" fn compression_output_stream_open_existing(
    target: *mut ByteStream,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    if target.is_null() {
        return std::ptr::null_mut();
    }
    let mut header = [0u8; 12];
    if read_at_bytes(target, &mut header, 0) != 12 || header[..4] != PARALLEL_BLOCK_MAGIC {
        return std::ptr::null_mut();
    }
    let algorithm = u32::from_le_bytes(header[4..8].try_into().unwrap());
    let block_size = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
    if seek_bytes(target, 0, libc::SEEK_END) < 0 {
        return std::ptr::null_mut();
    }
    wrap_stream(ByteStreamKind::CompressionOutput(CompressionWriter {
        target,
        algorithm,
        block_size: block_size.max(4096),
        pending: Vec::new(),
        header_written: true,
    }))
}

unsafe extern "C" fn decompression_input_stream_open(
    source: *mut ByteStream,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    wrap_stream(ByteStreamKind::DecompressionInput(DecompressionReader::new(
        source, false,
    )))
}

unsafe extern "C" fn decompression_random_access_input_stream_open(
    source: *mut ByteStream,
    _limit: usize,
    _flags: u64,
    _threads: i32,
) -> *mut ByteStream {
    if source.is_null() {
        return std::ptr::null_mut();
    }
    wrap_stream(ByteStreamKind::DecompressionInput(DecompressionReader::new(
        source, true,
    )))
}
