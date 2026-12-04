//! Chunk-based audio container parsers for WAV, AIFF/AIFC, and Core Audio Format (CAF).
//!
//! Used by `audio_file::parse` to extract format descriptions, magic cookies, channel layouts,
//! packet tables, and raw audio payloads. Uses `audio_file` format types and byte-reading helpers.
//!
//! Main parts, in order: format tag constants, container parsers (`parse_wav`, `parse_aiff`,
//! `parse_caf`), and private AIFF 80-bit float and CAF variable-length integer decoders.

use super::{
    compressed, four, pcm, read_be16, read_be32, read_be64, read_le16, read_le32, Asbd, Packet, Parsed, FLAG_SIGNED,
    INVALID_FILE, LPCM, UNSUPPORTED_DATA_FORMAT,
};

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_ALAW: u16 = 6;
const WAVE_FORMAT_MULAW: u16 = 7;
const WAVE_FORMAT_DVI_ADPCM: u16 = 0x11;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const DVI_IMA_FOUR_CC: u32 = 0x6D73_0011;
const EXTENDED_FLOAT_BIAS: i32 = 16383 + 63;

/// Parses a RIFF/WAVE container into a `Parsed` description and packet payload.
pub(super) fn parse_wav(bytes: &[u8]) -> Result<Parsed, i32> {
    let mut at = 12;
    let mut format = None;
    let mut data = None;
    while at + 8 <= bytes.len() {
        let size = read_le32(bytes, at + 4).unwrap() as usize;
        let body = at + 8;
        let end = body.saturating_add(size).min(bytes.len());
        match &bytes[at..at + 4] {
            b"fmt " if end >= body + 16 => {
                let mut tag = read_le16(bytes, body).unwrap();
                let channels = read_le16(bytes, body + 2).unwrap() as u32;
                let rate = read_le32(bytes, body + 4).unwrap() as f64;
                let align = read_le16(bytes, body + 12).unwrap() as u32;
                let bits = read_le16(bytes, body + 14).unwrap() as u32;
                let extra = if end >= body + 18 {
                    read_le16(bytes, body + 16).unwrap()
                } else {
                    0
                };
                if tag == WAVE_FORMAT_EXTENSIBLE && end >= body + 26 {
                    tag = read_le16(bytes, body + 24).unwrap();
                }
                if channels == 0 || align == 0 {
                    return Err(UNSUPPORTED_DATA_FORMAT);
                }
                format = Some(match tag {
                    WAVE_FORMAT_PCM => pcm(rate, channels, bits, false, false),
                    WAVE_FORMAT_IEEE_FLOAT => pcm(rate, channels, bits, true, false),
                    WAVE_FORMAT_ALAW | WAVE_FORMAT_MULAW => compressed(
                        rate,
                        four(if tag == WAVE_FORMAT_ALAW { b"alaw" } else { b"ulaw" }),
                        channels,
                        channels,
                        1,
                    ),
                    WAVE_FORMAT_DVI_ADPCM => {
                        // DVI/Intel IMA ADPCM blocks.
                        let per_block = if extra >= 2 && end >= body + 20 {
                            read_le16(bytes, body + 18).unwrap() as u32
                        } else {
                            align.checked_sub(4 * channels).ok_or(UNSUPPORTED_DATA_FORMAT)? * 2 / channels + 1
                        };
                        Asbd {
                            bits: 4,
                            ..compressed(rate, DVI_IMA_FOUR_CC, channels, align, per_block)
                        }
                    }
                    _ => {
                        crate::log!("AudioFile: WAV format {tag:#x} isn't supported");
                        return Err(UNSUPPORTED_DATA_FORMAT);
                    }
                });
            }
            b"data" => data = Some((body, end)),
            _ => {}
        }
        at = body.saturating_add(size + (size & 1));
    }
    let (format, (start, end)) = (format.ok_or(INVALID_FILE)?, data.ok_or(INVALID_FILE)?);
    // A zero-bit or zero-size sample can't be read (and would divide by zero).
    if format.bytes_per_packet == 0 || format.frames_per_packet == 0 || (format.format == LPCM && format.bits == 0) {
        return Err(UNSUPPORTED_DATA_FORMAT);
    }
    let whole = (end - start) / format.bytes_per_packet as usize * format.bytes_per_packet as usize;
    Ok(Parsed {
        file_type: four(b"WAVE"),
        format,
        data: bytes[start..start + whole].to_vec(),
        data_offset: start as u64,
        ..Parsed::default()
    })
}

/// Parses an AIFF or AIFC container into a `Parsed` description and packet payload.
pub(super) fn parse_aiff(bytes: &[u8]) -> Result<Parsed, i32> {
    let mut at = 12;
    let mut format = None;
    let mut data = None;
    while at + 8 <= bytes.len() {
        let size = read_be32(bytes, at + 4).unwrap() as usize;
        let body = at + 8;
        let end = body.saturating_add(size).min(bytes.len());
        match &bytes[at..at + 4] {
            b"COMM" if end >= body + 18 => {
                let channels = read_be16(bytes, body).unwrap() as u32;
                let bits = read_be16(bytes, body + 6).unwrap() as u32;
                let rate = extended_float(&bytes[body + 8..body + 18]);
                let compression = if end >= body + 22 {
                    &bytes[body + 18..body + 22]
                } else {
                    b"NONE"
                };
                format = Some(match compression {
                    b"NONE" | b"twos" => pcm(rate, channels, bits.div_ceil(8) * 8, false, true),
                    b"sowt" => pcm(rate, channels, bits.div_ceil(8) * 8, false, false),
                    b"fl32" | b"FL32" => pcm(rate, channels, 32, true, true),
                    b"fl64" | b"FL64" => pcm(rate, channels, 64, true, true),
                    b"ima4" => compressed(rate, four(b"ima4"), channels, 34 * channels, 64),
                    b"ulaw" | b"ULAW" => compressed(rate, four(b"ulaw"), channels, channels, 1),
                    b"alaw" | b"ALAW" => compressed(rate, four(b"alaw"), channels, channels, 1),
                    other => {
                        crate::log!(
                            "AudioFile: AIFF compression {} isn't supported",
                            String::from_utf8_lossy(other)
                        );
                        return Err(UNSUPPORTED_DATA_FORMAT);
                    }
                });
                // 8-bit AIFF samples are signed.
                if let Some(parsed_format) = format.as_mut() {
                    if parsed_format.format == LPCM && parsed_format.bits == 8 {
                        parsed_format.flags |= FLAG_SIGNED;
                    }
                }
            }
            b"SSND" if end >= body + 8 => {
                let offset = read_be32(bytes, body).unwrap() as usize;
                data = Some(((body + 8 + offset).min(end), end));
            }
            _ => {}
        }
        at = body.saturating_add(size + (size & 1));
    }
    let (format, (start, end)) = (format.ok_or(INVALID_FILE)?, data.ok_or(INVALID_FILE)?);
    if format.channels == 0 || format.bytes_per_packet == 0 || (format.format == LPCM && format.bits == 0) {
        return Err(UNSUPPORTED_DATA_FORMAT);
    }
    let whole = (end - start) / format.bytes_per_packet as usize * format.bytes_per_packet as usize;
    let file_type = four(if &bytes[8..12] == b"AIFC" { b"AIFC" } else { b"AIFF" });
    Ok(Parsed {
        file_type,
        format,
        data: bytes[start..start + whole].to_vec(),
        data_offset: start as u64,
        ..Parsed::default()
    })
}

/// Parses a Core Audio Format (`caff`) container, including packet tables and magic cookies.
pub(super) fn parse_caf(bytes: &[u8]) -> Result<Parsed, i32> {
    let mut at = 8;
    let mut parsed = Parsed {
        file_type: four(b"caff"),
        ..Parsed::default()
    };
    let mut data = None;
    let mut table = None;
    while at + 12 <= bytes.len() {
        let size = read_be64(bytes, at + 4).unwrap() as i64;
        let body = at + 12;
        let end = if size < 0 {
            bytes.len()
        } else {
            body.saturating_add(size as usize).min(bytes.len())
        };
        match &bytes[at..at + 4] {
            b"desc" if end >= body + 32 => {
                let rate = f64::from_bits(read_be64(bytes, body).unwrap());
                let id = read_be32(bytes, body + 8).unwrap();
                let caf_flags = read_be32(bytes, body + 12).unwrap();
                let bytes_per_packet = read_be32(bytes, body + 16).unwrap();
                let frames_per_packet = read_be32(bytes, body + 20).unwrap();
                let channels = read_be32(bytes, body + 24).unwrap();
                let bits = read_be32(bytes, body + 28).unwrap();
                parsed.format = if id == LPCM {
                    let mut format = pcm(rate, channels, bits, caf_flags & 1 != 0, caf_flags & 2 == 0);
                    if bits == 8 {
                        format.flags |= FLAG_SIGNED;
                    }
                    format.bytes_per_packet = bytes_per_packet.max(format.bytes_per_packet);
                    format.bytes_per_frame = format.bytes_per_packet;
                    format
                } else {
                    Asbd {
                        flags: caf_flags,
                        bits,
                        ..compressed(rate, id, channels, bytes_per_packet, frames_per_packet)
                    }
                };
            }
            b"data" if end >= body + 4 => data = Some((body + 4, end)),
            b"pakt" => table = Some((body, end)),
            b"kuki" => parsed.cookie = bytes[body..end].to_vec(),
            b"chan" if end >= body + 12 => {
                // Big-endian AudioChannelLayout: tag, bitmap, count, then 20-byte descriptions.
                parsed.layout = bytes[body..end]
                    .chunks_exact(4)
                    .flat_map(|word| u32::from_be_bytes(word.try_into().unwrap()).to_ne_bytes())
                    .collect();
            }
            _ => {}
        }
        if size < 0 {
            break;
        }
        at = end;
    }
    let (start, end) = data.ok_or(INVALID_FILE)?;
    if parsed.format.format == 0 {
        return Err(INVALID_FILE);
    }
    parsed.data = bytes[start..end].to_vec();
    parsed.data_offset = start as u64;
    let format = parsed.format;
    if format.bytes_per_packet == 0 || format.frames_per_packet == 0 {
        let (body, table_end) = table.ok_or(INVALID_FILE)?;
        let table = &bytes[body..table_end];
        let count = read_be64(table, 0).ok_or(INVALID_FILE)?;
        parsed.priming = read_be32(table, 16).unwrap_or(0);
        parsed.remainder = read_be32(table, 20).unwrap_or(0);
        let mut cursor = 24;
        let mut offset = 0usize;
        for _ in 0..count {
            let size = if format.bytes_per_packet == 0 {
                read_varint(table, &mut cursor).ok_or(INVALID_FILE)? as u32
            } else {
                format.bytes_per_packet
            };
            let frames = if format.frames_per_packet == 0 {
                read_varint(table, &mut cursor).ok_or(INVALID_FILE)? as u32
            } else {
                format.frames_per_packet
            };
            if offset + size as usize > parsed.data.len() {
                break;
            }
            parsed.packets.push(Packet { offset, size, frames });
            offset += size as usize;
        }
    } else {
        let whole = parsed.data.len() / format.bytes_per_packet as usize * format.bytes_per_packet as usize;
        parsed.data.truncate(whole);
        if let Some((body, table_end)) = table {
            parsed.priming = read_be32(&bytes[body..table_end], 16).unwrap_or(0);
            parsed.remainder = read_be32(&bytes[body..table_end], 20).unwrap_or(0);
        }
    }
    Ok(parsed)
}

/// Decodes an 80-bit IEEE 754 extended float (used for AIFF sample rates).
fn extended_float(bytes: &[u8]) -> f64 {
    let exponent = (u16::from_be_bytes([bytes[0], bytes[1]]) & 0x7FFF) as i32;
    let mantissa = u64::from_be_bytes(bytes[2..10].try_into().unwrap());
    if exponent == 0 && mantissa == 0 {
        return 0.0;
    }
    mantissa as f64 * 2f64.powi(exponent - EXTENDED_FLOAT_BIAS)
}

/// Decodes a CAF packet table variable-length integer (7 bits per byte, high bit continues).
fn read_varint(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    loop {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value = (value << 7) | (byte & 0x7F) as u64;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
}
