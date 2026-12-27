//! QuickTime and MP4 linear PCM (`lpcm`, `sowt`, `twos`, `raw `) audio track parser.
//!
//! Used by `super::{mod, streams}` when an MP4 or QuickTime `.mov` file contains uncompressed PCM
//! audio (such as QuickTime Sound Sample Description v2 `lpcm` written by `AVAssetWriter`), which
//! `symphonia`'s `IsoMp4Reader` does not decode.
//!
//! Uses `super::{pcm, read_be16, read_be32, read_be64, Asbd, Parsed, FILE_NOT_FOUND, INVALID_FILE,
//! LPCM, UNSUPPORTED_DATA_FORMAT}` and `std::io`.
//!
//! Main parts, in order: public path/reader entry points, ISO BMFF box walkers, `stsd`/`chan`
//! sample-description decoders, and PCM chunk reader.

use std::io::{Read, Seek, SeekFrom};

use super::{
    pcm, read_be16, read_be32, read_be64, Asbd, Parsed, FILE_NOT_FOUND, INVALID_FILE, LPCM, UNSUPPORTED_DATA_FORMAT,
};

/// Limits on what a file may claim, far past any real one.
const MOST_CHANNELS: u32 = 64;
const MOST_BITS: u32 = 64;
const MOST_PACKET_BYTES: u32 = 1 << 20;
const MOST_MOVIE_BOX_BYTES: u64 = 256 << 20;
const MOST_SOUND_BYTES: u64 = 512 << 20;

/// Parses a QuickTime or MP4 file on disk whose audio track uses uncompressed PCM.
pub(super) fn parse_mp4_pcm_path(path: &str, file_type: u32) -> Result<Parsed, i32> {
    let mut file = std::fs::File::open(path).map_err(|_| FILE_NOT_FOUND)?;
    let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    parse_mp4_pcm_reader(&mut file, length, file_type)
}

/// Parses a seekable QuickTime or MP4 stream whose audio track uses uncompressed PCM.
pub(super) fn parse_mp4_pcm_reader<Reader: Read + Seek>(
    reader: &mut Reader,
    file_length: u64,
    file_type: u32,
) -> Result<Parsed, i32> {
    let moov = find_top_box(reader, file_length, b"moov").ok_or(INVALID_FILE)?;
    for (kind, trak) in iso_boxes(&moov) {
        if &kind != b"trak" {
            continue;
        }
        let Some(mdia) = iso_child(trak, b"mdia") else {
            continue;
        };
        let handler = iso_child(mdia, b"hdlr").and_then(|bytes| bytes.get(8..12));
        if handler != Some(b"soun") {
            continue;
        }
        let mdhd_rate = iso_child(mdia, b"mdhd")
            .and_then(|header| {
                if header.first() == Some(&1) {
                    read_be32(header, 20)
                } else {
                    read_be32(header, 12)
                }
            })
            .unwrap_or(44_100);
        let Some(stbl) = iso_child(mdia, b"minf").and_then(|info| iso_child(info, b"stbl")) else {
            continue;
        };
        let Some(stsd) = iso_child(stbl, b"stsd").filter(|bytes| bytes.len() >= 16) else {
            continue;
        };
        let Some((format, layout)) = parse_pcm_stsd(&stsd[8..], mdhd_rate) else {
            continue;
        };
        let frame_bytes = format.bytes_per_frame.max(1) as usize;
        let data = read_pcm_chunks(reader, file_length, stbl, frame_bytes)?;
        return Ok(Parsed {
            file_type,
            format,
            layout,
            data,
            ..Parsed::default()
        });
    }
    Err(UNSUPPORTED_DATA_FORMAT)
}

fn find_top_box<Reader: Read + Seek>(reader: &mut Reader, file_length: u64, target: &[u8; 4]) -> Option<Vec<u8>> {
    let mut offset = 0u64;
    while offset + 8 <= file_length {
        reader.seek(SeekFrom::Start(offset)).ok()?;
        let mut header = [0u8; 16];
        let count = reader.read(&mut header).ok()?;
        if count < 8 {
            break;
        }
        let mut size = u32::from_be_bytes(header[..4].try_into().ok()?) as u64;
        let mut skip = 8u64;
        if size == 1 && count >= 16 {
            size = u64::from_be_bytes(header[8..16].try_into().ok()?);
            skip = 16;
        } else if size == 0 {
            size = file_length - offset;
        }
        if size < skip || size > file_length - offset {
            break;
        }
        if &header[4..8] == target {
            if size - skip > MOST_MOVIE_BOX_BYTES {
                return None;
            }
            let mut body = vec![0u8; (size - skip) as usize];
            reader.seek(SeekFrom::Start(offset + skip)).ok()?;
            reader.read_exact(&mut body).ok()?;
            return Some(body);
        }
        offset += size;
    }
    None
}

fn iso_boxes(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut list = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= bytes.len() {
        let mut size = read_be32(bytes, offset).unwrap_or(0) as u64;
        let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap();
        let mut skip = 8usize;
        if size == 1 {
            size = read_be64(bytes, offset + 8).unwrap_or(0);
            skip = 16;
        } else if size == 0 {
            size = (bytes.len() - offset) as u64;
        }
        if size < skip as u64 || size > (bytes.len() - offset) as u64 {
            break;
        }
        list.push((kind, &bytes[offset + skip..offset + size as usize]));
        offset += size as usize;
    }
    list
}

fn iso_child<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    iso_boxes(bytes)
        .into_iter()
        .find(|(box_kind, _)| box_kind == kind)
        .map(|(_, body)| body)
}

fn parse_pcm_stsd(entries: &[u8], fallback_rate: u32) -> Option<(Asbd, Vec<u8>)> {
    let (kind, body) = iso_boxes(entries).into_iter().next()?;
    let version = read_be16(body, 8).unwrap_or(0);
    let (asbd, child_offset) = if &kind == b"lpcm" && version == 2 && body.len() >= 64 {
        let rate = f64::from_be_bytes(body[32..40].try_into().ok()?);
        let channels = read_be32(body, 40)?.max(1);
        let bits = read_be32(body, 48)?.max(8);
        if channels > MOST_CHANNELS || bits > MOST_BITS {
            return None;
        }
        let flags = read_be32(body, 52)?;
        let bytes_per_packet = read_be32(body, 56)?.max(channels * bits.div_ceil(8));
        let frames_per_packet = read_be32(body, 60)?.max(1);
        if bytes_per_packet > MOST_PACKET_BYTES || frames_per_packet > bytes_per_packet {
            return None;
        }
        let asbd = Asbd {
            rate: if rate > 0.0 { rate } else { f64::from(fallback_rate) },
            format: LPCM,
            flags,
            bytes_per_packet,
            frames_per_packet,
            bytes_per_frame: bytes_per_packet / frames_per_packet,
            channels,
            bits,
            reserved: 0,
        };
        (asbd, 64usize)
    } else if matches!(
        &kind,
        b"lpcm" | b"sowt" | b"twos" | b"raw " | b"fl32" | b"fl64" | b"in24" | b"in32"
    ) && body.len() >= 28
    {
        let channels = u32::from(read_be16(body, 16)?.max(1));
        let raw_bits = u32::from(read_be16(body, 18)?);
        if channels > MOST_CHANNELS || raw_bits > MOST_BITS {
            return None;
        }
        let fixed_rate = read_be32(body, 24)? >> 16;
        let rate = if fixed_rate > 0 { fixed_rate } else { fallback_rate };
        let (bits, float, big_endian) = match &kind {
            b"raw " => (8, false, false),
            b"twos" => (if raw_bits > 0 { raw_bits } else { 16 }, false, true),
            b"fl32" => (32, true, true),
            b"fl64" => (64, true, true),
            b"in24" => (24, false, true),
            b"in32" => (32, false, true),
            _ => (if raw_bits > 0 { raw_bits } else { 16 }, false, false),
        };
        let asbd = pcm(f64::from(rate), channels, bits, float, big_endian);
        let offset = if version == 1 && body.len() >= 44 { 44 } else { 28 };
        (asbd, offset)
    } else {
        return None;
    };
    let layout = body
        .get(child_offset..)
        .and_then(|tail| iso_child(tail, b"chan"))
        .and_then(parse_chan_box)
        .unwrap_or_default();
    Some((asbd, layout))
}

fn parse_chan_box(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < 16 {
        return None;
    }
    let tag = read_be32(payload, 4)?;
    let bitmap = read_be32(payload, 8)?;
    // No more channel descriptions than the box holds.
    let count = read_be32(payload, 12)?.min(u32::try_from((payload.len() - 16) / 20).ok()?);
    let mut native = Vec::with_capacity(12 + (count as usize) * 20);
    native.extend_from_slice(&tag.to_ne_bytes());
    native.extend_from_slice(&bitmap.to_ne_bytes());
    native.extend_from_slice(&count.to_ne_bytes());
    for index in 0..count as usize {
        let base = 16 + index * 20;
        if base + 20 > payload.len() {
            break;
        }
        native.extend_from_slice(&read_be32(payload, base)?.to_ne_bytes());
        native.extend_from_slice(&read_be32(payload, base + 4)?.to_ne_bytes());
        for coord in 0..3 {
            let bits = read_be32(payload, base + 8 + coord * 4)?;
            native.extend_from_slice(&f32::from_bits(bits).to_ne_bytes());
        }
    }
    Some(native)
}

/// A table's count, no more than the entries of `width` bytes the box holds after `head` bytes.
fn entry_count(table: &[u8], count_at: usize, width: usize) -> Result<usize, i32> {
    let told = read_be32(table, count_at).ok_or(INVALID_FILE)? as usize;
    let held = table.len().saturating_sub(count_at + 4) / width;
    (told <= held).then_some(told).ok_or(INVALID_FILE)
}

fn read_pcm_chunks<Reader: Read + Seek>(
    reader: &mut Reader,
    file_length: u64,
    stbl: &[u8],
    frame_bytes: usize,
) -> Result<Vec<u8>, i32> {
    let stsz = iso_child(stbl, b"stsz").ok_or(INVALID_FILE)?;
    let sample_size = read_be32(stsz, 4).ok_or(INVALID_FILE)? as usize;
    let total_samples = read_be32(stsz, 8).ok_or(INVALID_FILE)? as usize;
    let unit_bytes = if sample_size > 0 { sample_size } else { frame_bytes };
    let offsets: Vec<u64> = if let Some(co64) = iso_child(stbl, b"co64") {
        let count = entry_count(co64, 4, 8)?;
        (0..count).filter_map(|index| read_be64(co64, 8 + index * 8)).collect()
    } else {
        let stco = iso_child(stbl, b"stco").ok_or(INVALID_FILE)?;
        let count = entry_count(stco, 4, 4)?;
        (0..count)
            .filter_map(|index| read_be32(stco, 8 + index * 4).map(u64::from))
            .collect()
    };
    let stsc = iso_child(stbl, b"stsc").ok_or(INVALID_FILE)?;
    let runs: Vec<(usize, usize)> = (0..entry_count(stsc, 4, 12)?)
        .filter_map(|index| {
            let first = read_be32(stsc, 8 + index * 12)? as usize;
            let per_chunk = read_be32(stsc, 12 + index * 12)? as usize;
            Some((first, per_chunk))
        })
        .collect();
    // Chunks that lie apart never add up to more than the file.
    let most = file_length.min(MOST_SOUND_BYTES);
    let mut data = Vec::new();
    let mut remaining = total_samples;
    let mut run = 0usize;
    for (chunk_index, &offset) in offsets.iter().enumerate() {
        if remaining == 0 {
            break;
        }
        // Runs are listed by the number of their first chunk, counted from 1.
        while runs.get(run + 1).is_some_and(|&(first, _)| first <= chunk_index + 1) {
            run += 1;
        }
        let per_chunk = runs.get(run).map_or(1, |&(_, count)| count).min(remaining);
        let byte_count = per_chunk.checked_mul(unit_bytes).ok_or(INVALID_FILE)?;
        let end = offset.checked_add(byte_count as u64).ok_or(INVALID_FILE)?;
        let start = data.len();
        if end > file_length || (start as u64).saturating_add(byte_count as u64) > most {
            return Err(INVALID_FILE);
        }
        data.resize(start + byte_count, 0);
        reader.seek(SeekFrom::Start(offset)).map_err(|_| INVALID_FILE)?;
        reader.read_exact(&mut data[start..]).map_err(|_| INVALID_FILE)?;
        remaining -= per_chunk;
    }
    Ok(data)
}
