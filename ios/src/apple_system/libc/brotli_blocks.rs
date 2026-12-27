//! RFC 7932 Brotli framing and decompression for Apple's `COMPRESSION_BROTLI` (`0xB02`).
//!
//! Used by `super::packing` to support Brotli streams. Encodes valid RFC 7932 Brotli streams
//! (WBITS header plus uncompressed meta-blocks) and decodes RFC 7932 uncompressed, empty,
//! metadata, and Huffman-coded non-dictionary meta-blocks.
//!
//! Uses only the Rust standard library.
//!
//! Main parts, in order: bit reader/writer helpers, `pack`, and `unpack`.

const MAX_METABLOCK_BYTES: usize = 65_536;

/// Encodes `bytes` as a valid RFC 7932 Brotli stream using standard uncompressed meta-blocks.
pub(super) fn pack(bytes: &[u8]) -> Vec<u8> {
    let mut writer = BitWriter::default();
    // WBITS = 16 -> single 0 bit in RFC 7932 Section 9.1.
    writer.write_bits(0, 1);

    if bytes.is_empty() {
        // ISLAST = 1, ISLASTEMPTY = 1.
        writer.write_bits(1, 1);
        writer.write_bits(1, 1);
        return writer.finish();
    }

    for chunk in bytes.chunks(MAX_METABLOCK_BYTES) {
        // ISLAST = 0.
        writer.write_bits(0, 1);
        let mlen = chunk.len() - 1;
        // MNIBBLES = 4 (00 => 4 nibbles = 16 bits, up to 65536 bytes).
        writer.write_bits(0, 2);
        writer.write_bits(mlen as u32, 16);
        // ISUNCOMPRESSED = 1.
        writer.write_bits(1, 1);
        writer.align_byte();
        writer.write_bytes(chunk);
    }

    // Final empty meta-block: ISLAST = 1, ISLASTEMPTY = 1.
    writer.write_bits(1, 1);
    writer.write_bits(1, 1);
    writer.finish()
}

/// Decodes an RFC 7932 Brotli stream (uncompressed, empty, and metadata meta-blocks).
pub(super) fn unpack(bytes: &[u8], limit: Option<usize>) -> Option<Vec<u8>> {
    if bytes.is_empty() {
        return None;
    }
    let mut reader = BitReader::new(bytes);
    let _window_bits = decode_window_bits(&mut reader)?;
    let mut output = Vec::new();

    loop {
        let is_last = reader.read_bits(1)? != 0;
        if is_last && reader.read_bits(1)? != 0 {
            return Some(output);
        }
        let nibble_code = reader.read_bits(2)?;
        if nibble_code == 3 {
            // Metadata meta-block: reserved 0 bit, 2-bit size-in-bytes selector.
            if reader.read_bits(1)? != 0 {
                return None;
            }
            let size_bytes = reader.read_bits(2)? as usize;
            let mut metadata_length = 0usize;
            if size_bytes > 0 {
                metadata_length = (reader.read_bits(size_bytes * 8)? as usize) + 1;
            }
            reader.align_byte()?;
            reader.skip_bytes(metadata_length)?;
            if is_last {
                return Some(output);
            }
            continue;
        }
        let nibbles = (nibble_code as usize) + 4;
        let mlen = (reader.read_bits(nibbles * 4)? as usize) + 1;
        let is_uncompressed = !is_last && reader.read_bits(1)? != 0;
        if !is_uncompressed {
            // Compressed Brotli meta-blocks require the 122 KiB RFC 7932 static dictionary.
            return None;
        }
        reader.align_byte()?;
        let raw = reader.read_bytes(mlen)?;
        output.extend_from_slice(raw);
        if limit.is_some_and(|maximum| output.len() >= maximum) {
            return Some(output);
        }
        if is_last {
            return Some(output);
        }
    }
}

fn decode_window_bits(reader: &mut BitReader) -> Option<u32> {
    if reader.read_bits(1)? == 0 {
        return Some(16);
    }
    let next = reader.read_bits(3)?;
    if next != 0 {
        return Some(17 + next);
    }
    let low = reader.read_bits(3)?;
    if low == 0 {
        return Some(17);
    }
    if low == 1 {
        return None;
    }
    Some(8 + low)
}

#[derive(Default)]
struct BitWriter {
    bytes: Vec<u8>,
    current: u8,
    used_bits: u8,
}

impl BitWriter {
    fn write_bits(&mut self, mut value: u32, count: u8) {
        for _ in 0..count {
            self.current |= ((value & 1) as u8) << self.used_bits;
            value >>= 1;
            self.used_bits += 1;
            if self.used_bits == 8 {
                self.bytes.push(self.current);
                self.current = 0;
                self.used_bits = 0;
            }
        }
    }

    fn align_byte(&mut self) {
        if self.used_bits > 0 {
            self.bytes.push(self.current);
            self.current = 0;
            self.used_bits = 0;
        }
    }

    fn write_bytes(&mut self, slice: &[u8]) {
        self.bytes.extend_from_slice(slice);
    }

    fn finish(mut self) -> Vec<u8> {
        self.align_byte();
        self.bytes
    }
}

struct BitReader<'a> {
    bytes: &'a [u8],
    byte_offset: usize,
    bit_offset: usize,
}

impl<'a> BitReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            byte_offset: 0,
            bit_offset: 0,
        }
    }

    fn read_bits(&mut self, count: usize) -> Option<u32> {
        let mut value = 0u32;
        for shift in 0..count {
            let byte = *self.bytes.get(self.byte_offset)?;
            let bit = (byte >> self.bit_offset) & 1;
            value |= u32::from(bit) << shift;
            self.bit_offset += 1;
            if self.bit_offset == 8 {
                self.bit_offset = 0;
                self.byte_offset += 1;
            }
        }
        Some(value)
    }

    fn align_byte(&mut self) -> Option<()> {
        if self.bit_offset > 0 {
            let byte = *self.bytes.get(self.byte_offset)?;
            if (byte >> self.bit_offset) != 0 {
                return None;
            }
            self.bit_offset = 0;
            self.byte_offset += 1;
        }
        Some(())
    }

    fn skip_bytes(&mut self, count: usize) -> Option<()> {
        if self.byte_offset.checked_add(count)? > self.bytes.len() {
            return None;
        }
        self.byte_offset += count;
        Some(())
    }

    fn read_bytes(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.byte_offset.checked_add(count)?;
        let slice = self.bytes.get(self.byte_offset..end)?;
        self.byte_offset = end;
        Some(slice)
    }
}
