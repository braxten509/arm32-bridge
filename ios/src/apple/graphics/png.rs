//! Minimal uncompressed PNG encoder for saving RGBA frames and test fixtures.
//!
//! Used by `super::eagl` to dump presented OpenGL frames to disk and by UIKit/nib/storyboard
//! tests to synthesize PNG files. Uses only the Rust standard library.
//!
//! Main parts, in order: PNG/zlib/checksum constants, `encode` (public entry point), and private
//! checksum and chunk-writing helpers (`crc32`, `adler32`, `chunk`).

const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
const ZLIB_NO_COMPRESSION_HEADER: [u8; 2] = [0x78, 0x01];
const EMPTY_STORED_BLOCK: [u8; 5] = [1, 0, 0, 0xFF, 0xFF];
const MAX_STORED_BLOCK_BYTES: usize = 65_535;
/// 8-bit depth, RGBA colour type (6), deflate (0), standard filtering (0), non-interlaced (0).
const RGBA_HEADER_FLAGS: [u8; 5] = [8, 6, 0, 0, 0];
const CRC32_POLYNOMIAL: u32 = 0xEDB8_8320;
const ADLER32_MODULUS: u32 = 65_521;

/// Encodes RGBA pixels as an uncompressed PNG (rows top-to-bottom, or bottom-to-top with `flip`).
pub fn encode(width: u32, height: u32, rgba: &[u8], flip: bool) -> Vec<u8> {
    let row_bytes = width as usize * 4;
    let mut raw = Vec::with_capacity((row_bytes + 1) * height as usize);
    for y in 0..height as usize {
        let source = if flip { height as usize - 1 - y } else { y };
        raw.push(0);
        raw.extend_from_slice(&rgba[source * row_bytes..source * row_bytes + row_bytes]);
    }
    let mut zlib = ZLIB_NO_COMPRESSION_HEADER.to_vec();
    let mut blocks = raw.chunks(MAX_STORED_BLOCK_BYTES).peekable();
    if blocks.peek().is_none() {
        zlib.extend_from_slice(&EMPTY_STORED_BLOCK);
    }
    while let Some(block) = blocks.next() {
        zlib.push(if blocks.peek().is_none() { 1 } else { 0 });
        let length = block.len() as u16;
        zlib.extend_from_slice(&length.to_le_bytes());
        zlib.extend_from_slice(&(!length).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut output = PNG_SIGNATURE.to_vec();
    let mut header = Vec::with_capacity(13);
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&RGBA_HEADER_FLAGS);
    chunk(&mut output, b"IHDR", &header);
    chunk(&mut output, b"IDAT", &zlib);
    chunk(&mut output, b"IEND", &[]);
    output
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ CRC32_POLYNOMIAL
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut low_sum, mut high_sum) = (1u32, 0u32);
    for &byte in bytes {
        low_sum = (low_sum + byte as u32) % ADLER32_MODULUS;
        high_sum = (high_sum + low_sum) % ADLER32_MODULUS;
    }
    (high_sum << 16) | low_sum
}

fn chunk(output: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    output.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let start = output.len();
    output.extend_from_slice(kind);
    output.extend_from_slice(data);
    let crc = crc32(&output[start..]);
    output.extend_from_slice(&crc.to_be_bytes());
}
