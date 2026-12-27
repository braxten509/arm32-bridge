//! ISO BMFF / QuickTime track sample table parsing, copying, and serialization.
//!
//! Used by `super::{movie_header, movie_header_write, movie_tracks, movie_track_edits}` so
//! `AVMovie` headers write real `stsd`/`stts`/`stsc`/`stsz`/`stco`/`co64`/`stss`/`ctts` sample
//! tables and `copySampleData:YES` / `appendSampleBuffer:` write real sample payloads.
//!
//! Uses `super::movie_header::read_moov_from_path` and `super::tracks::boxes`.
//!
//! Main parts, in order: `SampleEntry` and `TrackSampleTable`, MP4 `stbl` parsing, sample copying
//! and appending into `AVMediaDataStorage`, and `stbl` serialization.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};

use super::movie_header::read_moov_from_path;
use super::tracks::boxes;

const BOX_HEADER_SIZE: usize = 8;
const MAX_TRACK_SAMPLES: usize = 200_000;
const MAX_SINGLE_SAMPLE_BYTES: usize = 32 * 1024 * 1024;

/// One media sample entry in a movie track's sample table.
#[derive(Clone, Debug)]
pub(super) struct SampleEntry {
    pub(super) offset: u64,
    pub(super) size: u32,
    pub(super) duration: u32,
    pub(super) composition_offset: i32,
    pub(super) is_sync: bool,
}

/// Complete sample table metadata for one `AVMovieTrack`.
#[derive(Clone, Debug, Default)]
pub(super) struct TrackSampleTable {
    /// Raw payload bytes of the `stsd` full box (starting at version/flags).
    pub(super) stsd_payload: Vec<u8>,
    pub(super) entries: Vec<SampleEntry>,
}

/// Parses `stsd`, `stts`, `stsc`, `stsz`, `stco`/`co64`, `stss`, and `ctts` from a `stbl` box.
pub(super) fn parse_sample_table(stbl: &[u8]) -> TrackSampleTable {
    let stsd_payload = child_box(stbl, b"stsd").map(ToOwned::to_owned).unwrap_or_default();
    let Some(stsz) = child_box(stbl, b"stsz") else {
        return TrackSampleTable {
            stsd_payload,
            entries: Vec::new(),
        };
    };
    let sizes = parse_stsz(stsz);
    if sizes.is_empty() {
        return TrackSampleTable {
            stsd_payload,
            entries: Vec::new(),
        };
    }
    let durations = child_box(stbl, b"stts")
        .map(|box_bytes| parse_stts(box_bytes, sizes.len()))
        .unwrap_or_default();
    let chunks = parse_chunk_offsets(stbl).unwrap_or_default();
    let stsc = child_box(stbl, b"stsc").map(parse_stsc).unwrap_or_default();
    let offsets = compute_sample_offsets(&sizes, &chunks, &stsc);
    let sync_samples = child_box(stbl, b"stss").map(parse_stss);
    let ctts = child_box(stbl, b"ctts")
        .map(|box_bytes| parse_ctts(box_bytes, sizes.len()))
        .unwrap_or_default();

    let mut entries = Vec::with_capacity(offsets.len());
    for (index, (offset, size)) in offsets.into_iter().enumerate() {
        let duration = durations.get(index).copied().unwrap_or(1);
        let composition_offset = ctts.get(index).copied().unwrap_or(0);
        let is_sync = match &sync_samples {
            None => true,
            Some(list) => list.binary_search(&((index + 1) as u32)).is_ok(),
        };
        entries.push(SampleEntry {
            offset,
            size,
            duration,
            composition_offset,
            is_sync,
        });
    }
    TrackSampleTable { stsd_payload, entries }
}

/// Appends raw sample `bytes` into `storage_path`, returning the exact starting byte offset.
pub(super) fn append_bytes_to_storage(storage_path: &str, bytes: &[u8]) -> Result<u64, String> {
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(storage_path)
        .map_err(|error| format!("Cannot open media storage: {error}"))?;
    let offset = file
        .metadata()
        .map_err(|error| format!("Cannot stat media storage: {error}"))?
        .len();
    file.write_all(bytes)
        .map_err(|error| format!("Cannot write sample data: {error}"))?;
    Ok(offset)
}

/// Copies compressed samples overlapping `[range_start_seconds, range_start_seconds + range_duration_seconds)`
/// from `source_path`'s `source_track_id` into `storage_path`, returning `(stsd_payload, entries, timescale)`.
pub(super) fn copy_samples_into_storage(
    source_path: &str,
    source_track_id: i32,
    range_start_seconds: f64,
    range_duration_seconds: f64,
    storage_path: &str,
) -> Result<(Vec<u8>, Vec<SampleEntry>, i32), String> {
    let moov = read_moov_from_path(source_path).ok_or_else(|| "Source movie header cannot be read".to_string())?;
    let mut matched_trak: Option<(&[u8], i32)> = None;
    for (kind, trak) in boxes(&moov) {
        if &kind != b"trak" {
            continue;
        }
        let Some(tkhd) = child_box(trak, b"tkhd") else {
            continue;
        };
        let track_id = if tkhd.first() == Some(&1) {
            be_u32(tkhd, 20)
        } else {
            be_u32(tkhd, 12)
        }
        .unwrap_or(0) as i32;
        if source_track_id != 0 && track_id != source_track_id {
            continue;
        }
        let timescale = child_box(trak, b"mdia")
            .and_then(|mdia| child_box(mdia, b"mdhd"))
            .and_then(|mdhd| {
                if mdhd.first() == Some(&1) {
                    be_u32(mdhd, 20)
                } else {
                    be_u32(mdhd, 12)
                }
            })
            .unwrap_or(600)
            .max(1) as i32;
        matched_trak = Some((trak, timescale));
        break;
    }
    let (trak, timescale) = matched_trak.ok_or_else(|| "Source track not found in movie header".to_string())?;
    let stbl = child_box(trak, b"mdia")
        .and_then(|mdia| child_box(mdia, b"minf"))
        .and_then(|minf| child_box(minf, b"stbl"))
        .ok_or_else(|| "Source track has no sample table".to_string())?;
    let source_table = parse_sample_table(stbl);
    if source_table.entries.is_empty() {
        return Err("Source track has no copyable samples".to_string());
    }
    let mut source_file = File::open(source_path).map_err(|error| format!("Cannot open source file: {error}"))?;
    let mut dest_file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(storage_path)
        .map_err(|error| format!("Cannot open destination storage: {error}"))?;
    let mut dest_offset = dest_file
        .metadata()
        .map_err(|error| format!("Cannot stat destination storage: {error}"))?
        .len();

    let start_ticks = (range_start_seconds.max(0.0) * f64::from(timescale)).round() as u64;
    let end_ticks = if range_duration_seconds.is_finite() {
        start_ticks.saturating_add((range_duration_seconds.max(0.0) * f64::from(timescale)).round() as u64)
    } else {
        u64::MAX
    };
    let mut copied = Vec::new();
    let mut cursor_ticks = 0u64;
    let mut scratch = Vec::new();
    for entry in &source_table.entries {
        let sample_start = cursor_ticks;
        let sample_end = cursor_ticks.saturating_add(u64::from(entry.duration));
        cursor_ticks = sample_end;
        if sample_end <= start_ticks || sample_start >= end_ticks {
            continue;
        }
        let byte_count = entry.size as usize;
        if byte_count > MAX_SINGLE_SAMPLE_BYTES {
            return Err("Source sample exceeds maximum copy size".to_string());
        }
        scratch.resize(byte_count, 0);
        source_file
            .seek(SeekFrom::Start(entry.offset))
            .and_then(|_| source_file.read_exact(&mut scratch))
            .map_err(|error| format!("Cannot read source sample bytes: {error}"))?;
        dest_file
            .write_all(&scratch)
            .map_err(|error| format!("Cannot write copied sample bytes: {error}"))?;
        copied.push(SampleEntry {
            offset: dest_offset,
            size: entry.size,
            duration: entry.duration,
            composition_offset: entry.composition_offset,
            is_sync: entry.is_sync,
        });
        dest_offset = dest_offset.saturating_add(entry.size as u64);
    }
    if copied.is_empty() {
        return Err("No samples matched the requested source time range".to_string());
    }
    Ok((source_table.stsd_payload, copied, timescale))
}

/// Serializes a complete `stbl` box with real `stsd`, `stts`, `stsc`, `stsz`, `stco`/`co64`,
/// and optional `stss` and `ctts` boxes.
pub(super) fn build_stbl_box(table: &TrackSampleTable, media_type: &str, width: u32, height: u32) -> Vec<u8> {
    let mut body = Vec::new();
    if !table.stsd_payload.is_empty() {
        body.extend_from_slice(&wrap_box(b"stsd", &table.stsd_payload));
    } else if !table.entries.is_empty() {
        body.extend_from_slice(&build_minimal_stsd(media_type, width, height));
    } else {
        body.extend_from_slice(&wrap_full_box(b"stsd", 0, 0, &[0u8; 4]));
    }
    body.extend_from_slice(&build_stts(&table.entries));
    body.extend_from_slice(&build_stsc(&table.entries));
    body.extend_from_slice(&build_stsz(&table.entries));
    body.extend_from_slice(&build_chunk_offsets(&table.entries));
    if let Some(stss) = build_stss(&table.entries) {
        body.extend_from_slice(&stss);
    }
    if let Some(ctts) = build_ctts(&table.entries) {
        body.extend_from_slice(&ctts);
    }
    wrap_box(b"stbl", &body)
}

fn build_minimal_stsd(media_type: &str, width: u32, height: u32) -> Vec<u8> {
    let entry = match media_type {
        "vide" => {
            let mut body = vec![0u8; 78];
            body[6..8].copy_from_slice(&1u16.to_be_bytes());
            body[24..26].copy_from_slice(&(width.clamp(1, u32::from(u16::MAX)) as u16).to_be_bytes());
            body[26..28].copy_from_slice(&(height.clamp(1, u32::from(u16::MAX)) as u16).to_be_bytes());
            body[28..32].copy_from_slice(&0x0048_0000u32.to_be_bytes());
            body[32..36].copy_from_slice(&0x0048_0000u32.to_be_bytes());
            body[40..42].copy_from_slice(&1u16.to_be_bytes());
            body[74..76].copy_from_slice(&0x0018u16.to_be_bytes());
            body[76..78].copy_from_slice(&0xFFFFu16.to_be_bytes());
            wrap_box(b"avc1", &body)
        }
        "soun" => {
            let mut body = vec![0u8; 28];
            body[6..8].copy_from_slice(&1u16.to_be_bytes());
            body[16..18].copy_from_slice(&2u16.to_be_bytes());
            body[18..20].copy_from_slice(&16u16.to_be_bytes());
            body[24..28].copy_from_slice(&(44_100u32 << 16).to_be_bytes());
            wrap_box(b"mp4a", &body)
        }
        _ => {
            let mut body = vec![0u8; 8];
            body[6..8].copy_from_slice(&1u16.to_be_bytes());
            wrap_box(b"mebx", &body)
        }
    };
    let mut payload = Vec::with_capacity(4 + entry.len());
    payload.extend_from_slice(&1u32.to_be_bytes());
    payload.extend_from_slice(&entry);
    wrap_full_box(b"stsd", 0, 0, &payload)
}

fn build_stts(entries: &[SampleEntry]) -> Vec<u8> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for entry in entries {
        if let Some(last) = runs.last_mut().filter(|(_, delta)| *delta == entry.duration) {
            last.0 = last.0.saturating_add(1);
        } else {
            runs.push((1, entry.duration));
        }
    }
    let mut body = Vec::with_capacity(4 + runs.len() * 8);
    body.extend_from_slice(&(runs.len() as u32).to_be_bytes());
    for (count, delta) in runs {
        body.extend_from_slice(&count.to_be_bytes());
        body.extend_from_slice(&delta.to_be_bytes());
    }
    wrap_full_box(b"stts", 0, 0, &body)
}

fn build_stsc(entries: &[SampleEntry]) -> Vec<u8> {
    if entries.is_empty() {
        return wrap_full_box(b"stsc", 0, 0, &[0u8; 4]);
    }
    let mut body = Vec::with_capacity(16);
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend_from_slice(&1u32.to_be_bytes());
    wrap_full_box(b"stsc", 0, 0, &body)
}

fn build_stsz(entries: &[SampleEntry]) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + entries.len() * 4);
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for entry in entries {
        body.extend_from_slice(&entry.size.to_be_bytes());
    }
    wrap_full_box(b"stsz", 0, 0, &body)
}

fn build_chunk_offsets(entries: &[SampleEntry]) -> Vec<u8> {
    let needs_64 = entries.iter().any(|entry| entry.offset > u64::from(u32::MAX));
    if needs_64 {
        let mut body = Vec::with_capacity(4 + entries.len() * 8);
        body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for entry in entries {
            body.extend_from_slice(&entry.offset.to_be_bytes());
        }
        wrap_full_box(b"co64", 0, 0, &body)
    } else {
        let mut body = Vec::with_capacity(4 + entries.len() * 4);
        body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for entry in entries {
            body.extend_from_slice(&(entry.offset as u32).to_be_bytes());
        }
        wrap_full_box(b"stco", 0, 0, &body)
    }
}

fn build_stss(entries: &[SampleEntry]) -> Option<Vec<u8>> {
    if entries.is_empty() || entries.iter().all(|entry| entry.is_sync) {
        return None;
    }
    let syncs: Vec<u32> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.is_sync)
        .map(|(index, _)| (index + 1) as u32)
        .collect();
    let mut body = Vec::with_capacity(4 + syncs.len() * 4);
    body.extend_from_slice(&(syncs.len() as u32).to_be_bytes());
    for sample_number in syncs {
        body.extend_from_slice(&sample_number.to_be_bytes());
    }
    Some(wrap_full_box(b"stss", 0, 0, &body))
}

fn build_ctts(entries: &[SampleEntry]) -> Option<Vec<u8>> {
    if !entries.iter().any(|entry| entry.composition_offset != 0) {
        return None;
    }
    let has_negative = entries.iter().any(|entry| entry.composition_offset < 0);
    let mut runs: Vec<(u32, i32)> = Vec::new();
    for entry in entries {
        if let Some(last) = runs
            .last_mut()
            .filter(|(_, offset)| *offset == entry.composition_offset)
        {
            last.0 = last.0.saturating_add(1);
        } else {
            runs.push((1, entry.composition_offset));
        }
    }
    let mut body = Vec::with_capacity(4 + runs.len() * 8);
    body.extend_from_slice(&(runs.len() as u32).to_be_bytes());
    for (count, offset) in runs {
        body.extend_from_slice(&count.to_be_bytes());
        body.extend_from_slice(&offset.to_be_bytes());
    }
    Some(wrap_full_box(b"ctts", u8::from(has_negative), 0, &body))
}

fn wrap_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let total = (body.len() + BOX_HEADER_SIZE) as u32;
    let mut bytes = Vec::with_capacity(body.len() + BOX_HEADER_SIZE);
    bytes.extend_from_slice(&total.to_be_bytes());
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(body);
    bytes
}

fn wrap_full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(body.len() + 4);
    payload.push(version);
    payload.extend_from_slice(&flags.to_be_bytes()[1..4]);
    payload.extend_from_slice(body);
    wrap_box(kind, &payload)
}

fn child_box<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes)
        .into_iter()
        .find(|(box_kind, _)| box_kind == kind)
        .map(|(_, payload)| payload)
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn parse_stsz(stsz: &[u8]) -> Vec<u32> {
    let fixed = be_u32(stsz, 4).unwrap_or(0);
    let count = (be_u32(stsz, 8).unwrap_or(0) as usize).min(MAX_TRACK_SAMPLES);
    if fixed > 0 {
        return vec![fixed; count];
    }
    let available = stsz.len().saturating_sub(12) / 4;
    (0..count.min(available))
        .map(|index| be_u32(stsz, 12 + index * 4).unwrap_or(0))
        .collect()
}

fn parse_stts(stts: &[u8], limit: usize) -> Vec<u32> {
    let count = (be_u32(stts, 4).unwrap_or(0) as usize).min(stts.len().saturating_sub(8) / 8);
    let mut out = Vec::with_capacity(limit.min(4096));
    for index in 0..count {
        if out.len() >= limit {
            break;
        }
        let samples = be_u32(stts, 8 + index * 8).unwrap_or(0) as usize;
        let delta = be_u32(stts, 12 + index * 8).unwrap_or(1);
        out.extend(std::iter::repeat_n(delta, samples.min(limit - out.len())));
    }
    out
}

fn parse_chunk_offsets(stbl: &[u8]) -> Option<Vec<u64>> {
    if let Some(co64) = child_box(stbl, b"co64") {
        let count = (be_u32(co64, 4).unwrap_or(0) as usize).min(co64.len().saturating_sub(8) / 8);
        return Some(
            (0..count)
                .filter_map(|index| {
                    Some(u64::from_be_bytes(
                        co64.get(8 + index * 8..16 + index * 8)?.try_into().ok()?,
                    ))
                })
                .collect(),
        );
    }
    let stco = child_box(stbl, b"stco")?;
    let count = (be_u32(stco, 4).unwrap_or(0) as usize).min(stco.len().saturating_sub(8) / 4);
    Some(
        (0..count)
            .filter_map(|index| be_u32(stco, 8 + index * 4).map(u64::from))
            .collect(),
    )
}

fn parse_stsc(stsc: &[u8]) -> Vec<(usize, usize)> {
    let count = (be_u32(stsc, 4).unwrap_or(0) as usize).min(stsc.len().saturating_sub(8) / 12);
    (0..count)
        .map(|index| {
            (
                be_u32(stsc, 8 + index * 12).unwrap_or(1).max(1) as usize,
                be_u32(stsc, 12 + index * 12).unwrap_or(1) as usize,
            )
        })
        .collect()
}

fn compute_sample_offsets(sizes: &[u32], chunks: &[u64], stsc: &[(usize, usize)]) -> Vec<(u64, u32)> {
    let mut locations = Vec::with_capacity(sizes.len());
    let mut sample_index = 0usize;
    for (chunk_zero, &chunk_offset) in chunks.iter().enumerate() {
        let chunk_number = chunk_zero + 1;
        let per_chunk = stsc
            .iter()
            .rev()
            .find(|&&(first_chunk, _)| first_chunk <= chunk_number)
            .map_or(1, |&(_, count)| count);
        let mut cursor = chunk_offset;
        for _ in 0..per_chunk {
            let Some(&size) = sizes.get(sample_index) else {
                return locations;
            };
            locations.push((cursor, size));
            cursor = cursor.saturating_add(u64::from(size));
            sample_index += 1;
        }
    }
    locations
}

fn parse_stss(stss: &[u8]) -> Vec<u32> {
    let count = (be_u32(stss, 4).unwrap_or(0) as usize).min(stss.len().saturating_sub(8) / 4);
    let mut syncs: Vec<u32> = (0..count).filter_map(|index| be_u32(stss, 8 + index * 4)).collect();
    syncs.sort_unstable();
    syncs
}

fn parse_ctts(ctts: &[u8], limit: usize) -> Vec<i32> {
    let count = (be_u32(ctts, 4).unwrap_or(0) as usize).min(ctts.len().saturating_sub(8) / 8);
    let mut out = Vec::with_capacity(limit.min(4096));
    for index in 0..count {
        if out.len() >= limit {
            break;
        }
        let samples = be_u32(ctts, 8 + index * 8).unwrap_or(0) as usize;
        let offset = be_u32(ctts, 12 + index * 8).unwrap_or(0) as i32;
        out.extend(std::iter::repeat_n(offset, samples.min(limit - out.len())));
    }
    out
}
