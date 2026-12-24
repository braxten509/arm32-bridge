//! MP4/MOV video track demuxer for H.264 and HEVC files.
//!
//! Used by `super::video_stream` and `crate::apple::media::video_assets::tracks`. Uses
//! `super::{bitstream, decoder, format_description}` and `crate::apple::media::core_video::CmTime`.
//!
//! Main parts, in order: ISO BMFF box constants, `VideoPacket` and `Mp4VideoTrack`, and the
//! private box, edit-list and sample-table parsers.

use super::bitstream::{parse_avcc, parse_h264_sps_dimensions, parse_hevc_sps_dimensions, parse_hvcc};
use super::decoder::{codec_from_fourcc, CodecConfig, VideoCodec};
use super::format_description::make_format_description_for_config;
use crate::apple::media::core_video::CmTime;
use crate::apple_objects::runtime::Id;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

const BOX_HEADER_SIZE: usize = 8;
const EXTENDED_BOX_HEADER_SIZE: usize = 16;
const VISUAL_SAMPLE_ENTRY_HEADER_SIZE: usize = 78;
const FIXED_POINT_SCALE: f64 = 65_536.0;
const DEFAULT_NAL_LENGTH_SIZE: usize = 4;
/// Ten hours at 100 frames a second: a damaged sample count must not exhaust memory.
const MAX_SAMPLES: usize = 3_600_000;
/// The largest compressed frame read from a file.
const MAX_PACKET_BYTES: usize = 64 << 20;

/// Location and timing metadata for one compressed video sample inside an MP4/MOV file.
#[derive(Clone, Copy, Debug)]
pub struct VideoPacket {
    pub file_offset: u64,
    pub byte_size: usize,
    pub presentation_time: i64,
    pub decode_time: i64,
    pub duration: i64,
    pub keyframe: bool,
}

/// Parsed video track metadata, codec configuration, and sample table from an MP4/MOV file.
#[derive(Clone, Debug)]
pub struct Mp4VideoTrack {
    pub track_id: i32,
    pub codec_fourcc: u32,
    pub timescale: i32,
    pub duration: i64,
    pub config: CodecConfig,
    pub packets: Vec<VideoPacket>,
}

impl Mp4VideoTrack {
    /// Opens an MP4/MOV file at `path` and parses the wanted video track, or else the first one.
    pub fn open(path: &str, wanted_track_id: Option<i32>) -> Result<Self, String> {
        let moov = read_moov_box(path)?;
        parse_video_track(&moov, wanted_track_id)
    }

    /// Reads the compressed bytes for sample `index` from `file`.
    pub fn read_packet_bytes(&self, file: &mut File, index: usize) -> Result<Vec<u8>, String> {
        let packet = self
            .packets
            .get(index)
            .ok_or_else(|| format!("video sample index {index} out of bounds"))?;
        if packet.byte_size > MAX_PACKET_BYTES {
            return Err(format!("video sample {index} claims {} bytes", packet.byte_size));
        }
        let mut bytes = vec![0u8; packet.byte_size];
        file.seek(SeekFrom::Start(packet.file_offset))
            .map_err(|error| format!("seek failed: {error}"))?;
        file.read_exact(&mut bytes)
            .map_err(|error| format!("read failed: {error}"))?;
        Ok(bytes)
    }

    /// Creates a `+1` retained `CMVideoFormatDescription` matching this track's codec config.
    pub fn make_format_description(&self) -> Id {
        make_format_description_for_config(self.codec_fourcc, &self.config)
    }

    /// Converts a track-timescale timestamp into a `CmTime`.
    pub fn cm_time(&self, value: i64) -> CmTime {
        CmTime::new(value, self.timescale.max(1))
    }

    /// Returns the presentation timestamp of packet `index` in seconds.
    pub fn packet_seconds(&self, index: usize) -> f64 {
        let Some(packet) = self.packets.get(index) else {
            return 0.0;
        };
        packet.presentation_time as f64 / self.timescale.max(1) as f64
    }

    /// Finds the packet index with the highest presentation time at or before `target_seconds`.
    pub fn sample_index_at_time(&self, target_seconds: f64) -> Option<usize> {
        if self.packets.is_empty() {
            return None;
        }
        let target_ticks = (target_seconds.max(0.0) * self.timescale.max(1) as f64).round() as i64;
        let mut best_index = None;
        let mut best_pts = i64::MIN;
        for (index, packet) in self.packets.iter().enumerate() {
            if packet.presentation_time <= target_ticks && packet.presentation_time >= best_pts {
                best_pts = packet.presentation_time;
                best_index = Some(index);
            }
        }
        best_index.or(Some(0))
    }

    /// Finds the closest preceding keyframe index at or before `sample_index`.
    pub fn preceding_keyframe(&self, sample_index: usize) -> usize {
        let clamped = sample_index.min(self.packets.len().saturating_sub(1));
        for index in (0..=clamped).rev() {
            if self.packets.get(index).is_some_and(|packet| packet.keyframe) {
                return index;
            }
        }
        0
    }
}

fn read_moov_box(path: &str) -> Result<Vec<u8>, String> {
    let mut file = File::open(path).map_err(|error| format!("{path}: {error}"))?;
    let length = file.metadata().map(|metadata| metadata.len()).unwrap_or(0);
    let mut offset = 0u64;
    while offset + BOX_HEADER_SIZE as u64 <= length {
        let mut header = [0u8; EXTENDED_BOX_HEADER_SIZE];
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| format!("{path}: {error}"))?;
        let read_bytes = file.read(&mut header).map_err(|error| format!("{path}: {error}"))?;
        if read_bytes < BOX_HEADER_SIZE {
            break;
        }
        let mut size = u32::from_be_bytes(header[..4].try_into().unwrap()) as u64;
        let mut header_size = BOX_HEADER_SIZE as u64;
        if size == 1 && read_bytes >= EXTENDED_BOX_HEADER_SIZE {
            size = u64::from_be_bytes(header[8..16].try_into().unwrap());
            header_size = EXTENDED_BOX_HEADER_SIZE as u64;
        } else if size == 0 {
            size = length - offset;
        }
        if size < header_size || size > length - offset {
            break;
        }
        if &header[4..8] == b"moov" {
            let mut moov = vec![0u8; (size - header_size) as usize];
            file.seek(SeekFrom::Start(offset + header_size))
                .map_err(|error| format!("{path}: {error}"))?;
            file.read_exact(&mut moov).map_err(|error| format!("{path}: {error}"))?;
            return Ok(moov);
        }
        offset += size;
    }
    Err(format!("{path}: no MP4/MOV movie header"))
}

fn parse_video_track(moov: &[u8], wanted_track_id: Option<i32>) -> Result<Mp4VideoTrack, String> {
    boxes(moov)
        .into_iter()
        .filter(|(kind, _)| kind == b"trak")
        .filter_map(|(_, trak)| parse_single_trak(trak))
        .find(|track| wanted_track_id.is_none_or(|wanted| wanted == track.track_id))
        .ok_or_else(|| "no supported H.264/HEVC video track found in movie".to_string())
}

fn parse_single_trak(trak: &[u8]) -> Option<Mp4VideoTrack> {
    let tkhd = child_box(trak, b"tkhd")?;
    let mdia = child_box(trak, b"mdia")?;
    let handler = child_box(mdia, b"hdlr")?.get(8..12)?;
    if handler != b"vide" {
        return None;
    }
    let version_one = tkhd.first() == Some(&1);
    let track_id = read_be_u32(tkhd, if version_one { 20 } else { 12 })? as i32;
    let dimension_offset = if version_one { 88 } else { 76 };
    let track_width = (read_be_u32(tkhd, dimension_offset).unwrap_or(0) as f64 / FIXED_POINT_SCALE).round() as u32;
    let track_height = (read_be_u32(tkhd, dimension_offset + 4).unwrap_or(0) as f64 / FIXED_POINT_SCALE).round() as u32;

    let mdhd = child_box(mdia, b"mdhd")?;
    let (timescale, duration) = if mdhd.first() == Some(&1) {
        (read_be_u32(mdhd, 20)? as i32, read_be_u64(mdhd, 24)? as i64)
    } else {
        (read_be_u32(mdhd, 12)? as i32, read_be_u32(mdhd, 16)? as i64)
    };
    let stbl = child_box(child_box(mdia, b"minf")?, b"stbl")?;
    let (codec_fourcc, mut config) = parse_stsd(child_box(stbl, b"stsd")?)?;
    if config.width == 0 {
        config.width = track_width;
    }
    if config.height == 0 {
        config.height = track_height;
    }
    let mut packets = parse_sample_table(stbl)?;
    // A fragmented movie keeps its samples elsewhere; there is nothing here to play.
    if packets.is_empty() {
        return None;
    }
    let start = edit_start(trak);
    for packet in &mut packets {
        packet.presentation_time = packet.presentation_time.saturating_sub(start);
        packet.decode_time = packet.decode_time.saturating_sub(start);
    }
    Some(Mp4VideoTrack {
        track_id,
        codec_fourcc,
        timescale: timescale.max(1),
        duration,
        config,
        packets,
    })
}

/// Returns the media time the edit list starts showing at, in track ticks.
///
/// Encoders that reorder frames use it to put the first picture at time zero. Later edits and
/// empty (delaying) edits are not applied.
fn edit_start(trak: &[u8]) -> i64 {
    let Some(list) = child_box(trak, b"edts").and_then(|edits| child_box(edits, b"elst")) else {
        return 0;
    };
    let long = list.first() == Some(&1);
    let entry_bytes = if long { 20 } else { 12 };
    let entry_count = (read_be_u32(list, 4).unwrap_or(0) as usize).min(list.len().saturating_sub(8) / entry_bytes);
    (0..entry_count)
        .filter_map(|i| {
            let entry = 8 + i * entry_bytes;
            if long {
                read_be_u64(list, entry + 8).map(|value| value as i64)
            } else {
                read_be_u32(list, entry + 4).map(|value| value as i32 as i64)
            }
        })
        .find(|&media_time| media_time >= 0)
        .unwrap_or(0)
}

fn parse_stsd(stsd: &[u8]) -> Option<(u32, CodecConfig)> {
    let entry_payload = stsd.get(8..)?;
    for (entry_kind, sample_entry) in boxes(entry_payload) {
        let codec_fourcc = u32::from_be_bytes(entry_kind);
        let Some(codec) = codec_from_fourcc(codec_fourcc) else {
            continue;
        };
        let entry_width = read_be_u16(sample_entry, 24).unwrap_or(0) as u32;
        let entry_height = read_be_u16(sample_entry, 26).unwrap_or(0) as u32;
        let children = sample_entry.get(VISUAL_SAMPLE_ENTRY_HEADER_SIZE..).unwrap_or(&[]);
        let (nal_length_size, parameter_sets) = match codec {
            VideoCodec::H264 => child_box(children, b"avcC")
                .and_then(parse_avcc)
                .unwrap_or((DEFAULT_NAL_LENGTH_SIZE, Vec::new())),
            VideoCodec::Hevc => child_box(children, b"hvcC")
                .and_then(parse_hvcc)
                .unwrap_or((DEFAULT_NAL_LENGTH_SIZE, Vec::new())),
        };
        let (mut width, mut height) = (entry_width, entry_height);
        if width == 0 || height == 0 {
            let parsed_size = match codec {
                VideoCodec::H264 => parameter_sets.iter().find_map(|set| parse_h264_sps_dimensions(set)),
                VideoCodec::Hevc => parameter_sets.iter().find_map(|set| parse_hevc_sps_dimensions(set)),
            };
            if let Some((sps_width, sps_height)) = parsed_size {
                width = sps_width;
                height = sps_height;
            }
        }
        return Some((
            codec_fourcc,
            CodecConfig {
                codec,
                width,
                height,
                nal_length_size,
                parameter_sets,
            },
        ));
    }
    None
}

fn parse_sample_table(stbl: &[u8]) -> Option<Vec<VideoPacket>> {
    let sizes = parse_sample_sizes(stbl)?;
    let total_samples = sizes.len();
    if total_samples == 0 {
        return Some(Vec::new());
    }
    let chunk_offsets = parse_chunk_offsets(stbl)?;
    let stsc_entries = parse_stsc(child_box(stbl, b"stsc")?)?;
    let sample_offsets = expand_sample_offsets(&sizes, &chunk_offsets, &stsc_entries);
    let sample_count = total_samples.min(sample_offsets.len());
    let (decode_times, durations) = parse_stts(child_box(stbl, b"stts")?, sample_count);
    let composition_offsets = child_box(stbl, b"ctts")
        .map(|ctts| parse_ctts(ctts, sample_count))
        .unwrap_or_default();
    let sync_samples = child_box(stbl, b"stss").map(parse_stss);

    let mut packets = Vec::with_capacity(sample_count);
    for i in 0..sample_count {
        let decode_time = decode_times.get(i).copied().unwrap_or(0);
        let duration = durations.get(i).copied().unwrap_or(1);
        let composition_offset = composition_offsets.get(i).copied().unwrap_or(0);
        let keyframe = match &sync_samples {
            Some(set) => set.contains(&((i + 1) as u32)),
            None => true,
        };
        packets.push(VideoPacket {
            file_offset: sample_offsets[i],
            byte_size: sizes[i],
            presentation_time: decode_time + composition_offset,
            decode_time,
            duration,
            keyframe,
        });
    }
    Some(packets)
}

fn parse_sample_sizes(stbl: &[u8]) -> Option<Vec<usize>> {
    if let Some(stsz) = child_box(stbl, b"stsz") {
        let uniform_size = read_be_u32(stsz, 4)? as usize;
        let sample_count = read_be_u32(stsz, 8)? as usize;
        if sample_count > MAX_SAMPLES {
            return None;
        }
        if uniform_size != 0 {
            return Some(vec![uniform_size; sample_count]);
        }
        let max_entries = stsz.len().saturating_sub(12) / 4;
        let count = sample_count.min(max_entries);
        let mut sizes = Vec::with_capacity(count);
        for i in 0..count {
            sizes.push(read_be_u32(stsz, 12 + i * 4)? as usize);
        }
        return Some(sizes);
    }
    let stz2 = child_box(stbl, b"stz2")?;
    let field_size = *stz2.get(7)? as usize;
    let sample_count = read_be_u32(stz2, 8)? as usize;
    if sample_count > MAX_SAMPLES {
        return None;
    }
    let payload = stz2.get(12..)?;
    let mut sizes = Vec::with_capacity(sample_count);
    match field_size {
        4 => {
            for i in 0..sample_count.min(payload.len() * 2) {
                let byte = payload[i / 2];
                let nibble = if i % 2 == 0 { byte >> 4 } else { byte & 0x0F };
                sizes.push(nibble as usize);
            }
        }
        8 => {
            for &byte in payload.iter().take(sample_count) {
                sizes.push(byte as usize);
            }
        }
        16 => {
            let count = sample_count.min(payload.len() / 2);
            for i in 0..count {
                sizes.push(read_be_u16(payload, i * 2)? as usize);
            }
        }
        _ => return None,
    }
    Some(sizes)
}

fn parse_chunk_offsets(stbl: &[u8]) -> Option<Vec<u64>> {
    if let Some(stco) = child_box(stbl, b"stco") {
        let entry_count = (read_be_u32(stco, 4)? as usize).min(stco.len().saturating_sub(8) / 4);
        let mut offsets = Vec::with_capacity(entry_count);
        for i in 0..entry_count {
            offsets.push(read_be_u32(stco, 8 + i * 4)? as u64);
        }
        return Some(offsets);
    }
    let co64 = child_box(stbl, b"co64")?;
    let entry_count = (read_be_u32(co64, 4)? as usize).min(co64.len().saturating_sub(8) / 8);
    let mut offsets = Vec::with_capacity(entry_count);
    for i in 0..entry_count {
        offsets.push(read_be_u64(co64, 8 + i * 8)?);
    }
    Some(offsets)
}

fn parse_stsc(stsc: &[u8]) -> Option<Vec<(u32, u32)>> {
    let entry_count = (read_be_u32(stsc, 4)? as usize).min(stsc.len().saturating_sub(8) / 12);
    let mut runs = Vec::with_capacity(entry_count);
    for i in 0..entry_count {
        let base = 8 + i * 12;
        let first_chunk = read_be_u32(stsc, base)?;
        let samples_per_chunk = read_be_u32(stsc, base + 4)?;
        runs.push((first_chunk, samples_per_chunk));
    }
    Some(runs)
}

fn expand_sample_offsets(sizes: &[usize], chunk_offsets: &[u64], stsc_runs: &[(u32, u32)]) -> Vec<u64> {
    let mut offsets = Vec::with_capacity(sizes.len());
    let mut sample_index = 0usize;
    let mut run_index = 0usize;
    for (chunk_zero_based, &chunk_offset) in chunk_offsets.iter().enumerate() {
        let chunk_number = (chunk_zero_based + 1) as u32;
        while run_index + 1 < stsc_runs.len() && stsc_runs[run_index + 1].0 <= chunk_number {
            run_index += 1;
        }
        let samples_in_chunk = stsc_runs.get(run_index).map(|&(_, count)| count as usize).unwrap_or(0);
        let mut cursor = chunk_offset;
        for _ in 0..samples_in_chunk {
            if sample_index >= sizes.len() {
                return offsets;
            }
            offsets.push(cursor);
            cursor = cursor.saturating_add(sizes[sample_index] as u64);
            sample_index += 1;
        }
    }
    offsets
}

fn parse_stts(stts: &[u8], sample_count: usize) -> (Vec<i64>, Vec<i64>) {
    let entry_count = (read_be_u32(stts, 4).unwrap_or(0) as usize).min(stts.len().saturating_sub(8) / 8);
    let mut decode_times = Vec::with_capacity(sample_count);
    let mut durations = Vec::with_capacity(sample_count);
    let mut clock = 0i64;
    for i in 0..entry_count {
        let count = read_be_u32(stts, 8 + i * 8).unwrap_or(0) as usize;
        let delta = read_be_u32(stts, 12 + i * 8).unwrap_or(0) as i64;
        for _ in 0..count {
            if decode_times.len() >= sample_count {
                return (decode_times, durations);
            }
            decode_times.push(clock);
            durations.push(delta);
            clock = clock.saturating_add(delta);
        }
    }
    (decode_times, durations)
}

fn parse_ctts(ctts: &[u8], sample_count: usize) -> Vec<i64> {
    let entry_count = (read_be_u32(ctts, 4).unwrap_or(0) as usize).min(ctts.len().saturating_sub(8) / 8);
    let mut offsets = Vec::with_capacity(sample_count);
    for i in 0..entry_count {
        let count = read_be_u32(ctts, 8 + i * 8).unwrap_or(0) as usize;
        // Signed in both versions: QuickTime writers put negative offsets in version 0 too.
        let offset = i64::from(read_be_u32(ctts, 12 + i * 8).unwrap_or(0) as i32);
        for _ in 0..count {
            if offsets.len() >= sample_count {
                return offsets;
            }
            offsets.push(offset);
        }
    }
    offsets
}

fn parse_stss(stss: &[u8]) -> HashSet<u32> {
    let entry_count = (read_be_u32(stss, 4).unwrap_or(0) as usize).min(stss.len().saturating_sub(8) / 4);
    let mut keyframes = HashSet::with_capacity(entry_count);
    for i in 0..entry_count {
        if let Some(sample_number) = read_be_u32(stss, 8 + i * 4) {
            keyframes.insert(sample_number);
        }
    }
    keyframes
}

fn boxes(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut found = Vec::new();
    let mut offset = 0usize;
    while offset + BOX_HEADER_SIZE <= bytes.len() {
        let mut size = read_be_u32(bytes, offset).unwrap_or(0) as u64;
        let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap();
        let mut header = BOX_HEADER_SIZE;
        if size == 1 {
            size = read_be_u64(bytes, offset + 8).unwrap_or(0);
            header = EXTENDED_BOX_HEADER_SIZE;
        } else if size == 0 {
            size = (bytes.len() - offset) as u64;
        }
        if size < header as u64 || size > (bytes.len() - offset) as u64 {
            break;
        }
        let size = size as usize;
        found.push((kind, &bytes[offset + header..offset + size]));
        offset += size;
    }
    found
}

fn child_box<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes)
        .into_iter()
        .find(|(box_kind, _)| box_kind == kind)
        .map(|(_, payload)| payload)
}

fn read_be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?))
}

fn read_be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn read_be_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(offset..offset + 8)?.try_into().ok()?))
}
