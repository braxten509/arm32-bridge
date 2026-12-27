//! ISO BMFF / QuickTime `moov` inspection and fragment (`mvex`/`moof`) scanning.
//!
//! Used by `super::{asset_metadata, fragmented, media_selection, movie_metadata, movies}` to read
//! edit lists, alternate groups, languages, and movie fragment durations from MP4/MOV files.
//!
//! Uses `super::tracks::boxes` and `crate::apple::media::core_video::{CmTime, CmTimeMapping, CmTimeRange}`.
//!
//! Main parts, in order: container constants and parsed types, `moov` readers, fragment scanners,
//! `segments_from_detail`, and private ISO BMFF box parsers.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

use super::movie_samples::{parse_sample_table, TrackSampleTable};
use super::tracks::boxes;
use crate::apple::media::core_video::{CmTime, CmTimeMapping, CmTimeRange};

const BOX_HEADER_SIZE: usize = 8;
const EXTENDED_BOX_HEADER_SIZE: usize = 16;
const FIXED_POINT_SCALE: f64 = 65_536.0;
const DEFAULT_MOVIE_TIMESCALE: u32 = 600;
const MAX_MOOV_BYTES: u64 = 64 << 20;
const MAX_MOOF_BYTES: u64 = 16 << 20;

/// One parsed edit-list entry from an MP4/MOV `elst` box.
#[derive(Clone, Copy, Debug)]
pub(super) struct EditEntry {
    pub(super) segment_duration: u64,
    pub(super) media_time: i64,
    pub(super) media_rate_integer: i16,
    pub(super) media_rate_fraction: i16,
}

/// Detailed track fields parsed from an MP4/MOV `trak` box beyond basic `TrackInfo`.
#[derive(Clone, Debug, Default)]
pub(super) struct TrackDetail {
    pub(super) track_id: i32,
    pub(super) media_type: &'static str,
    pub(super) codec: u32,
    pub(super) timescale: i32,
    pub(super) duration: i64,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) alternate_group: i16,
    pub(super) language_code: Option<String>,
    pub(super) extended_language_tag: Option<String>,
    pub(super) display_name: Option<String>,
    pub(super) total_sample_bytes: i64,
    pub(super) has_composition_offsets: bool,
    pub(super) edits: Vec<EditEntry>,
    pub(super) preferred_volume: f32,
    pub(super) sample_table: TrackSampleTable,
}

/// Summary of movie fragments (`mvex` and `moof` boxes) in an MP4/MOV file or byte buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct FragmentScan {
    pub(super) can_contain_fragments: bool,
    pub(super) fragment_count: usize,
    pub(super) movie_timescale: u32,
    pub(super) moov_duration: u64,
    /// Per-track `(track_id, timescale, base_duration, fragment_duration)` totals.
    pub(super) track_durations: Vec<(i32, u32, u64, u64)>,
}

/// Reads the `moov` box payload from a local file at `path`.
pub(super) fn read_moov_from_path(path: &str) -> Option<Vec<u8>> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut offset = 0u64;
    while offset + BOX_HEADER_SIZE as u64 <= length {
        let mut header = [0u8; EXTENDED_BOX_HEADER_SIZE];
        file.seek(SeekFrom::Start(offset)).ok()?;
        let read_bytes = file.read(&mut header).ok()?;
        if read_bytes < BOX_HEADER_SIZE {
            break;
        }
        let (size, skip) = parse_box_header(&header[..read_bytes], length - offset)?;
        if &header[4..8] == b"moov" {
            let payload_len = size - skip;
            if payload_len > MAX_MOOV_BYTES {
                return None;
            }
            let mut payload = vec![0u8; payload_len as usize];
            file.seek(SeekFrom::Start(offset + skip)).ok()?;
            file.read_exact(&mut payload).ok()?;
            return Some(payload);
        }
        offset += size;
    }
    None
}

/// Extracts the `moov` box payload from in-memory MP4/MOV bytes.
pub(super) fn read_moov_from_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    boxes(bytes)
        .into_iter()
        .find(|(kind, _)| kind == b"moov")
        .map(|(_, payload)| payload.to_vec())
}

/// Parses movie timescale and detailed track records from a `moov` payload.
pub(super) fn parse_moov_details(moov: &[u8]) -> (u32, Vec<TrackDetail>) {
    let movie_timescale = child_box(moov, b"mvhd")
        .and_then(|mvhd| {
            if mvhd.first() == Some(&1) {
                big_endian_u32(mvhd, 20)
            } else {
                big_endian_u32(mvhd, 12)
            }
        })
        .unwrap_or(DEFAULT_MOVIE_TIMESCALE)
        .max(1);
    let mut details = Vec::new();
    for (kind, trak) in boxes(moov) {
        if &kind != b"trak" {
            continue;
        }
        if let Some(detail) = parse_trak_detail(trak) {
            details.push(detail);
        }
    }
    (movie_timescale, details)
}

/// Where one sound sample lies in its file, and when it plays.
#[derive(Clone, Copy)]
pub(in crate::apple::media) struct SoundSample {
    pub(in crate::apple::media) offset: u64,
    pub(in crate::apple::media) size: u32,
    /// Seconds, with the edit list's start taken off.
    pub(in crate::apple::media) time: f64,
}

/// The `moov` payload and every sample of the first AAC sound track of the MP4/MOV file at `path`.
pub(in crate::apple::media) fn aac_samples(path: &str) -> Option<(Vec<u8>, Vec<SoundSample>)> {
    let moov = read_moov_from_path(path)?;
    let (_, tracks) = parse_moov_details(&moov);
    let track = tracks
        .into_iter()
        .find(|track| track.media_type == "soun" && track.codec == u32::from_be_bytes(*b"mp4a"))?;
    let scale = f64::from(track.timescale.max(1));
    let start = track
        .edits
        .iter()
        .find(|edit| edit.media_time >= 0)
        .map_or(0, |edit| edit.media_time);
    let mut decoded = -start;
    let samples = track
        .sample_table
        .entries
        .iter()
        .map(|entry| {
            let sample = SoundSample {
                offset: entry.offset,
                size: entry.size,
                time: decoded as f64 / scale,
            };
            decoded += i64::from(entry.duration);
            sample
        })
        .collect();
    Some((moov, samples))
}

/// Scans an MP4/MOV file at `path` for `moov`/`mvex` and every appended `moof` fragment.
pub(super) fn scan_fragments_path(path: &str) -> Option<FragmentScan> {
    let mut file = File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    let mut scan = FragmentScan {
        movie_timescale: DEFAULT_MOVIE_TIMESCALE,
        ..FragmentScan::default()
    };
    let mut defaults: Vec<(i32, u32)> = Vec::new();
    let mut offset = 0u64;
    while offset + BOX_HEADER_SIZE as u64 <= length {
        let mut header = [0u8; EXTENDED_BOX_HEADER_SIZE];
        file.seek(SeekFrom::Start(offset)).ok()?;
        let read_bytes = file.read(&mut header).ok()?;
        if read_bytes < BOX_HEADER_SIZE {
            break;
        }
        let Some((size, skip)) = parse_box_header(&header[..read_bytes], length - offset) else {
            break;
        };
        let payload_len = size - skip;
        if &header[4..8] == b"moov" && payload_len <= MAX_MOOV_BYTES {
            let mut moov = vec![0u8; payload_len as usize];
            file.seek(SeekFrom::Start(offset + skip)).ok()?;
            file.read_exact(&mut moov).ok()?;
            apply_moov_to_scan(&moov, &mut scan, &mut defaults);
        } else if &header[4..8] == b"moof" && payload_len <= MAX_MOOF_BYTES {
            let mut moof = vec![0u8; payload_len as usize];
            file.seek(SeekFrom::Start(offset + skip)).ok()?;
            file.read_exact(&mut moof).ok()?;
            apply_moof_to_scan(&moof, &mut scan, &defaults);
        }
        offset += size;
    }
    Some(scan)
}

/// Scans an in-memory MP4/MOV byte slice for `moov`/`mvex` and every `moof` fragment.
pub(super) fn scan_fragments_bytes(bytes: &[u8]) -> FragmentScan {
    let mut scan = FragmentScan {
        movie_timescale: DEFAULT_MOVIE_TIMESCALE,
        ..FragmentScan::default()
    };
    let mut defaults: Vec<(i32, u32)> = Vec::new();
    for (kind, payload) in boxes(bytes) {
        if &kind == b"moov" {
            apply_moov_to_scan(payload, &mut scan, &mut defaults);
        } else if &kind == b"moof" {
            apply_moof_to_scan(payload, &mut scan, &defaults);
        }
    }
    scan
}

/// Builds `CmTimeMapping` segments from a track's parsed `elst` edits, or one default full segment.
pub(super) fn segments_from_detail(detail: &TrackDetail, movie_timescale: u32) -> Vec<CmTimeMapping> {
    let media_scale = detail.timescale.max(1);
    let movie_scale = movie_timescale.max(1) as i32;
    if detail.edits.is_empty() {
        let range = CmTimeRange {
            start: CmTime::new(0, media_scale),
            duration: CmTime::new(detail.duration.max(0), media_scale),
        };
        return vec![CmTimeMapping {
            source: range,
            target: range,
        }];
    }
    let mut mappings = Vec::with_capacity(detail.edits.len());
    let mut cursor_ticks = 0i64;
    for edit in &detail.edits {
        let target_duration = CmTime::new(edit.segment_duration as i64, movie_scale);
        let target = CmTimeRange {
            start: CmTime::new(cursor_ticks, movie_scale),
            duration: target_duration,
        };
        cursor_ticks = cursor_ticks.saturating_add(edit.segment_duration as i64);
        let source = if edit.media_time < 0 {
            CmTimeRange {
                start: CmTime::INVALID,
                duration: CmTime::INVALID,
            }
        } else {
            let rate = f64::from(edit.media_rate_integer) + f64::from(edit.media_rate_fraction) / FIXED_POINT_SCALE;
            let effective_rate = if rate > 0.0 { rate } else { 1.0 };
            let source_seconds = target_duration.seconds() * effective_rate;
            CmTimeRange {
                start: CmTime::new(edit.media_time, media_scale),
                duration: CmTime::new((source_seconds * f64::from(media_scale)).round() as i64, media_scale),
            }
        };
        mappings.push(CmTimeMapping { source, target });
    }
    mappings
}

fn parse_box_header(header: &[u8], remaining: u64) -> Option<(u64, u64)> {
    let mut size = u32::from_be_bytes(header.get(..4)?.try_into().ok()?) as u64;
    let mut skip = BOX_HEADER_SIZE as u64;
    if size == 1 && header.len() >= EXTENDED_BOX_HEADER_SIZE {
        size = u64::from_be_bytes(header[8..16].try_into().ok()?);
        skip = EXTENDED_BOX_HEADER_SIZE as u64;
    } else if size == 0 {
        size = remaining;
    }
    (size >= skip && size <= remaining).then_some((size, skip))
}

fn big_endian_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?))
}

fn big_endian_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn big_endian_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(offset..offset + 8)?.try_into().ok()?))
}

fn child_box<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes)
        .into_iter()
        .find(|(box_kind, _)| box_kind == kind)
        .map(|(_, payload)| payload)
}

impl TrackDetail {
    /// The track's own long language name, or its short one unless that says "undetermined".
    pub(super) fn language_tag(&self) -> Option<String> {
        let short = || self.language_code.as_ref().filter(|code| *code != "und");
        self.extended_language_tag.as_ref().or_else(short).cloned()
    }
}

fn decode_iso_language(packed: u16) -> Option<String> {
    let first = ((packed >> 10) & 0x1F) as u8;
    let second = ((packed >> 5) & 0x1F) as u8;
    let third = (packed & 0x1F) as u8;
    if first == 0 || second == 0 || third == 0 {
        return None;
    }
    String::from_utf8(vec![first + 0x60, second + 0x60, third + 0x60]).ok()
}

fn parse_trak_detail(trak: &[u8]) -> Option<TrackDetail> {
    let tkhd = child_box(trak, b"tkhd")?;
    let mdia = child_box(trak, b"mdia")?;
    let version_one = tkhd.first() == Some(&1);
    let track_id = big_endian_u32(tkhd, if version_one { 20 } else { 12 })? as i32;
    let alternate_group = big_endian_u16(tkhd, if version_one { 46 } else { 34 }).unwrap_or(0) as i16;
    let volume_raw = big_endian_u16(tkhd, if version_one { 48 } else { 36 }).unwrap_or(0);
    let size_offset = if version_one { 88 } else { 76 };
    let width = big_endian_u32(tkhd, size_offset).unwrap_or(0) as f64 / FIXED_POINT_SCALE;
    let height = big_endian_u32(tkhd, size_offset + 4).unwrap_or(0) as f64 / FIXED_POINT_SCALE;
    let handler = child_box(mdia, b"hdlr")
        .and_then(|header| header.get(8..12))
        .unwrap_or(b"????");
    let media_type = match handler {
        b"vide" => "vide",
        b"soun" => "soun",
        b"text" | b"sbtl" => "sbtl",
        b"clcp" => "clcp",
        _ => "meta",
    };
    let mdhd = child_box(mdia, b"mdhd");
    let (timescale, duration, language_code) = mdhd
        .map(|header| {
            if header.first() == Some(&1) {
                (
                    big_endian_u32(header, 20).unwrap_or(0) as i32,
                    big_endian_u64(header, 24).unwrap_or(0) as i64,
                    big_endian_u16(header, 32).and_then(decode_iso_language),
                )
            } else {
                (
                    big_endian_u32(header, 12).unwrap_or(0) as i32,
                    big_endian_u32(header, 16).unwrap_or(0) as i64,
                    big_endian_u16(header, 20).and_then(decode_iso_language),
                )
            }
        })
        .unwrap_or((0, 0, None));
    let extended_language_tag = child_box(mdia, b"elng")
        .and_then(|elng| elng.get(4..))
        .map(|raw| String::from_utf8_lossy(raw).trim_end_matches('\0').to_string())
        .filter(|text| !text.is_empty());
    let display_name = child_box(trak, b"udta")
        .and_then(|udta| child_box(udta, b"name"))
        .map(|raw| String::from_utf8_lossy(raw).trim_end_matches('\0').to_string())
        .filter(|text| !text.is_empty());
    let sample_table = child_box(mdia, b"minf").and_then(|minf| child_box(minf, b"stbl"));
    let codec = sample_table
        .and_then(|table| child_box(table, b"stsd"))
        .and_then(|stsd| big_endian_u32(stsd, 12))
        .unwrap_or(0);
    let total_sample_bytes = sample_table
        .and_then(|table| child_box(table, b"stsz"))
        .map(parse_stsz_total_bytes)
        .unwrap_or(0);
    let has_composition_offsets = sample_table.and_then(|table| child_box(table, b"ctts")).is_some();
    let edits = child_box(trak, b"edts")
        .and_then(|edts| child_box(edts, b"elst"))
        .map(parse_elst)
        .unwrap_or_default();
    let preferred_volume = if volume_raw > 0 {
        f32::from(volume_raw) / 256.0
    } else if media_type == "soun" {
        1.0
    } else {
        0.0
    };
    let sample_table_parsed = sample_table.map(parse_sample_table).unwrap_or_default();
    Some(TrackDetail {
        track_id,
        media_type,
        codec,
        timescale,
        duration,
        width,
        height,
        alternate_group,
        language_code,
        extended_language_tag,
        display_name,
        total_sample_bytes,
        has_composition_offsets,
        edits,
        preferred_volume,
        sample_table: sample_table_parsed,
    })
}

fn parse_stsz_total_bytes(stsz: &[u8]) -> i64 {
    let fixed = big_endian_u32(stsz, 4).unwrap_or(0) as i64;
    let count = big_endian_u32(stsz, 8).unwrap_or(0) as usize;
    if fixed > 0 {
        return fixed.saturating_mul(count as i64);
    }
    let available = stsz.len().saturating_sub(12) / 4;
    (0..count.min(available))
        .map(|i| big_endian_u32(stsz, 12 + i * 4).unwrap_or(0) as i64)
        .sum()
}

fn parse_elst(elst: &[u8]) -> Vec<EditEntry> {
    let version_one = elst.first() == Some(&1);
    let stride = if version_one { 20 } else { 12 };
    let count = (big_endian_u32(elst, 4).unwrap_or(0) as usize).min(elst.len().saturating_sub(8) / stride);
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let base = 8 + i * stride;
        let (segment_duration, media_time, rate_offset) = if version_one {
            (
                big_endian_u64(elst, base).unwrap_or(0),
                big_endian_u64(elst, base + 8).unwrap_or(0) as i64,
                base + 16,
            )
        } else {
            (
                u64::from(big_endian_u32(elst, base).unwrap_or(0)),
                i64::from(big_endian_u32(elst, base + 4).unwrap_or(0) as i32),
                base + 8,
            )
        };
        let media_rate_integer = big_endian_u16(elst, rate_offset).unwrap_or(1) as i16;
        let media_rate_fraction = big_endian_u16(elst, rate_offset + 2).unwrap_or(0) as i16;
        entries.push(EditEntry {
            segment_duration,
            media_time,
            media_rate_integer,
            media_rate_fraction,
        });
    }
    entries
}

fn apply_moov_to_scan(moov: &[u8], scan: &mut FragmentScan, defaults: &mut Vec<(i32, u32)>) {
    let (scale, details) = parse_moov_details(moov);
    scan.movie_timescale = scale;
    if let Some(mvhd) = child_box(moov, b"mvhd") {
        scan.moov_duration = if mvhd.first() == Some(&1) {
            big_endian_u64(mvhd, 24).unwrap_or(0)
        } else {
            u64::from(big_endian_u32(mvhd, 16).unwrap_or(0))
        };
    }
    for detail in details {
        scan.track_durations.push((
            detail.track_id,
            detail.timescale.max(1) as u32,
            detail.duration.max(0) as u64,
            0,
        ));
    }
    if let Some(mvex) = child_box(moov, b"mvex") {
        scan.can_contain_fragments = true;
        for (kind, payload) in boxes(mvex) {
            if &kind == b"trex" && payload.len() >= 16 {
                let track_id = big_endian_u32(payload, 4).unwrap_or(0) as i32;
                let default_duration = big_endian_u32(payload, 12).unwrap_or(0);
                defaults.push((track_id, default_duration));
            }
        }
    }
}

fn apply_moof_to_scan(moof: &[u8], scan: &mut FragmentScan, defaults: &[(i32, u32)]) {
    scan.fragment_count += 1;
    scan.can_contain_fragments = true;
    for (kind, traf) in boxes(moof) {
        if &kind != b"traf" {
            continue;
        }
        let Some(tfhd) = child_box(traf, b"tfhd") else {
            continue;
        };
        if tfhd.len() < 8 {
            continue;
        }
        let tfhd_flags = ((u32::from(tfhd[1])) << 16) | ((u32::from(tfhd[2])) << 8) | u32::from(tfhd[3]);
        let track_id = big_endian_u32(tfhd, 4).unwrap_or(0) as i32;
        let mut cursor = 8usize;
        if tfhd_flags & 0x01 != 0 {
            cursor += 8;
        }
        if tfhd_flags & 0x02 != 0 {
            cursor += 4;
        }
        let default_duration = if tfhd_flags & 0x08 != 0 {
            big_endian_u32(tfhd, cursor).unwrap_or(0)
        } else {
            defaults
                .iter()
                .find(|&&(id, _)| id == track_id)
                .map(|&(_, duration)| duration)
                .unwrap_or(0)
        };
        let mut added = 0u64;
        for (child_kind, trun) in boxes(traf) {
            if &child_kind != b"trun" || trun.len() < 8 {
                continue;
            }
            let flags = ((u32::from(trun[1])) << 16) | ((u32::from(trun[2])) << 8) | u32::from(trun[3]);
            let sample_count = big_endian_u32(trun, 4).unwrap_or(0) as usize;
            let mut position = 8usize;
            if flags & 0x0001 != 0 {
                position += 4;
            }
            if flags & 0x0004 != 0 {
                position += 4;
            }
            let has_duration = flags & 0x0100 != 0;
            let has_size = flags & 0x0200 != 0;
            let has_flags = flags & 0x0400 != 0;
            let has_offset = flags & 0x0800 != 0;
            if !has_duration {
                added = added.saturating_add((sample_count as u64).saturating_mul(u64::from(default_duration)));
                continue;
            }
            let entry_bytes =
                (usize::from(has_duration) + usize::from(has_size) + usize::from(has_flags) + usize::from(has_offset))
                    * 4;
            let max_entries = trun.len().saturating_sub(position) / entry_bytes.max(1);
            for i in 0..sample_count.min(max_entries) {
                let entry_start = position + i * entry_bytes;
                let duration = big_endian_u32(trun, entry_start).unwrap_or(default_duration);
                added = added.saturating_add(u64::from(duration));
            }
        }
        if let Some(entry) = scan.track_durations.iter_mut().find(|entry| entry.0 == track_id) {
            entry.3 = entry.3.saturating_add(added);
        } else {
            scan.track_durations
                .push((track_id, scan.movie_timescale.max(1), 0, added));
        }
    }
}
