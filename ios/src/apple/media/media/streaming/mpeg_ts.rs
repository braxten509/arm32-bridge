//! Clean-room MPEG-TS (188-byte packet) demuxer for HLS segments.
//!
//! Used by `super::hls_player` to demux H.264/HEVC video and ADTS AAC/MP3 audio elementary streams
//! out of MPEG-2 Transport Stream segments, preserving 90 kHz PTS/DTS timestamps and parameter sets.
//!
//! Uses `crate::apple::audio::audio_file` and `crate::apple::media::video_toolbox::{bitstream, decoder}`.
//!
//! Main parts, in order: demuxed segment output types, `demux_mpeg_ts` entry point, PAT/PMT table
//! parsers, PES packet timestamp parser, and H.264/HEVC/ADTS elementary-stream extractors.

use crate::apple::audio::audio_file::{self, Asbd};
use crate::apple::media::video_toolbox::bitstream::{parse_h264_sps_dimensions, parse_hevc_sps_dimensions};
use crate::apple::media::video_toolbox::decoder::{CodecConfig, VideoCodec};

/// The 33-bit time stamps start over after this many seconds (about 26.5 hours).
const ROUND_SECONDS: f64 = (1u64 << 33) as f64 / 90_000.0;
const TS_PACKET_SIZE: usize = 188;
const TS_SYNC_BYTE: u8 = 0x47;
const STREAM_TYPE_MP3_MPEG1: u8 = 0x03;
const STREAM_TYPE_MP3_MPEG2: u8 = 0x04;
const STREAM_TYPE_AAC_ADTS: u8 = 0x0F;
const STREAM_TYPE_H264: u8 = 0x1B;
const STREAM_TYPE_HEVC: u8 = 0x24;

const ADTS_SAMPLE_RATES: [u32; 13] = [
    96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025, 8_000, 7_350,
];

/// One demuxed compressed video access unit ready for `VideoDecoder`.
#[derive(Clone, Debug)]
pub(super) struct DemuxedVideoPacket {
    pub(super) data: Vec<u8>,
    pub(super) pts_seconds: f64,
}

/// One demuxed compressed audio packet (raw AAC or MP3 frame) with timestamp.
#[derive(Clone, Debug)]
pub(super) struct DemuxedAudioPacket {
    pub(super) data: Vec<u8>,
    pub(super) pts_seconds: f64,
}

/// Demuxed video and audio contents extracted from one HLS segment (MPEG-TS or fMP4).
#[derive(Default)]
pub(super) struct DemuxedSegment {
    pub(super) video_config: Option<CodecConfig>,
    pub(super) video_packets: Vec<DemuxedVideoPacket>,
    pub(super) audio_format: Option<(Asbd, Vec<u8>)>,
    pub(super) audio_packets: Vec<DemuxedAudioPacket>,
}

/// Reports whether `bytes` looks like an MPEG-2 Transport Stream (188-byte sync cadence).
pub(super) fn looks_like_mpeg_ts(bytes: &[u8]) -> bool {
    if bytes.len() < TS_PACKET_SIZE {
        return false;
    }
    if bytes[0] == TS_SYNC_BYTE && (bytes.len() < TS_PACKET_SIZE * 2 || bytes[TS_PACKET_SIZE] == TS_SYNC_BYTE) {
        return true;
    }
    // Check if an ID3 tag precedes the first TS sync packet.
    if bytes.starts_with(b"ID3") && bytes.len() >= 10 {
        let size = ((bytes[6] as usize & 0x7F) << 21)
            | ((bytes[7] as usize & 0x7F) << 14)
            | ((bytes[8] as usize & 0x7F) << 7)
            | (bytes[9] as usize & 0x7F);
        let offset = 10 + size;
        return bytes.get(offset) == Some(&TS_SYNC_BYTE);
    }
    false
}

/// `time` on the same round of the stamps' clock as `near`.
pub(super) fn near(time: f64, near: f64) -> f64 {
    time - ((time - near) / ROUND_SECONDS).round() * ROUND_SECONDS
}

/// Puts every time of one segment on one round, where the stamps started over inside it.
fn join_round(output: &mut DemuxedSegment) {
    let video = output.video_packets.iter().map(|packet| packet.pts_seconds);
    let Some(first) = video
        .chain(output.audio_packets.iter().map(|packet| packet.pts_seconds))
        .next()
    else {
        return;
    };
    for packet in &mut output.video_packets {
        packet.pts_seconds = near(packet.pts_seconds, first);
    }
    for packet in &mut output.audio_packets {
        packet.pts_seconds = near(packet.pts_seconds, first);
    }
}

/// Demuxes an MPEG-TS segment into video packets (`CodecConfig` + Annex-B access units) and audio packets.
pub(super) fn demux_mpeg_ts(bytes: &[u8]) -> DemuxedSegment {
    let mut start = 0usize;
    if bytes.starts_with(b"ID3") && bytes.len() >= 10 {
        let size = ((bytes[6] as usize & 0x7F) << 21)
            | ((bytes[7] as usize & 0x7F) << 14)
            | ((bytes[8] as usize & 0x7F) << 7)
            | (bytes[9] as usize & 0x7F);
        start = (10 + size).min(bytes.len());
    }
    while start + TS_PACKET_SIZE <= bytes.len() && bytes[start] != TS_SYNC_BYTE {
        start += 1;
    }

    let mut pmt_pid: Option<u16> = None;
    let mut video_pid: Option<(u16, VideoCodec)> = None;
    let mut audio_pid: Option<(u16, u8)> = None;

    let mut video_pes: Vec<u8> = Vec::new();
    let mut audio_pes: Vec<u8> = Vec::new();
    let mut output = DemuxedSegment::default();
    let mut parameter_sets: Vec<Vec<u8>> = Vec::new();
    let mut video_dimensions: (u32, u32) = (0, 0);

    let mut offset = start;
    while offset + TS_PACKET_SIZE <= bytes.len() {
        let packet = &bytes[offset..offset + TS_PACKET_SIZE];
        offset += TS_PACKET_SIZE;
        if packet[0] != TS_SYNC_BYTE {
            continue;
        }
        let payload_start = (packet[1] & 0x40) != 0;
        let pid = (((packet[1] & 0x1F) as u16) << 8) | (packet[2] as u16);
        let adaptation = (packet[3] >> 4) & 0x03;
        if adaptation == 0 || adaptation == 2 {
            continue;
        }
        let mut cursor = 4usize;
        if adaptation == 3 {
            let adaptation_len = packet[4] as usize;
            cursor = 5 + adaptation_len;
        }
        if cursor >= TS_PACKET_SIZE {
            continue;
        }
        let payload = &packet[cursor..];

        if pid == 0x0000 {
            if let Some(found_pmt) = parse_pat(payload, payload_start) {
                pmt_pid = Some(found_pmt);
            }
            continue;
        }
        if Some(pid) == pmt_pid {
            let (found_video, found_audio) = parse_pmt(payload, payload_start);
            if found_video.is_some() {
                video_pid = found_video;
            }
            if found_audio.is_some() {
                audio_pid = found_audio;
            }
            continue;
        }
        if let Some((wanted_pid, codec)) = video_pid {
            if pid == wanted_pid {
                if payload_start && !video_pes.is_empty() {
                    flush_video_pes(
                        &video_pes,
                        codec,
                        &mut parameter_sets,
                        &mut video_dimensions,
                        &mut output.video_packets,
                    );
                    video_pes.clear();
                }
                if payload_start || !video_pes.is_empty() {
                    video_pes.extend_from_slice(payload);
                }
                continue;
            }
        }
        if let Some((wanted_pid, stream_type)) = audio_pid {
            if pid == wanted_pid {
                if payload_start && !audio_pes.is_empty() {
                    flush_audio_pes(
                        &audio_pes,
                        stream_type,
                        &mut output.audio_format,
                        &mut output.audio_packets,
                    );
                    audio_pes.clear();
                }
                if payload_start || !audio_pes.is_empty() {
                    audio_pes.extend_from_slice(payload);
                }
            }
        }
    }

    if let Some((_, codec)) = video_pid {
        if !video_pes.is_empty() {
            flush_video_pes(
                &video_pes,
                codec,
                &mut parameter_sets,
                &mut video_dimensions,
                &mut output.video_packets,
            );
        }
        if !output.video_packets.is_empty() {
            let (width, height) = if video_dimensions.0 > 0 && video_dimensions.1 > 0 {
                video_dimensions
            } else {
                (640, 360)
            };
            output.video_config = Some(CodecConfig {
                codec,
                width,
                height,
                nal_length_size: 0,
                parameter_sets,
            });
        }
    }
    if let Some((_, stream_type)) = audio_pid {
        if !audio_pes.is_empty() {
            flush_audio_pes(
                &audio_pes,
                stream_type,
                &mut output.audio_format,
                &mut output.audio_packets,
            );
        }
    }
    join_round(&mut output);
    output
}

/// Takes apart "packed audio": AAC (ADTS) or MP3 frames with no container, after any ID3 tags.
pub(super) fn demux_packed_audio(bytes: &[u8]) -> Option<DemuxedSegment> {
    let mut rest = bytes;
    while rest.len() >= 10 && rest.starts_with(b"ID3") {
        let size = rest[6..10]
            .iter()
            .fold(0usize, |total, &byte| (total << 7) | usize::from(byte & 0x7F));
        rest = rest.get(10 + size..)?;
    }
    if rest.len() < 7 || rest[0] != 0xFF || rest[1] & 0xE0 != 0xE0 {
        return None;
    }
    let mut output = DemuxedSegment::default();
    if rest[1] & 0xF6 == 0xF0 {
        extract_adts_frames(rest, 0.0, &mut output.audio_format, &mut output.audio_packets);
    } else {
        push_mp3(rest, 0.0, &mut output.audio_format, &mut output.audio_packets);
    }
    (!output.audio_packets.is_empty()).then_some(output)
}

fn parse_pat(payload: &[u8], payload_start: bool) -> Option<u16> {
    let mut offset = 0usize;
    if payload_start {
        offset = 1 + (*payload.first()? as usize);
    }
    let section = payload.get(offset..)?;
    if section.len() < 12 || section[0] != 0x00 {
        return None;
    }
    let section_len = ((((section[1] & 0x0F) as usize) << 8) | (section[2] as usize)).min(section.len() - 3);
    let end = (3 + section_len).saturating_sub(4);
    let mut cursor = 8usize;
    while cursor + 4 <= end {
        let program_number = u16::from_be_bytes([section[cursor], section[cursor + 1]]);
        let pid = (((section[cursor + 2] & 0x1F) as u16) << 8) | (section[cursor + 3] as u16);
        if program_number != 0 {
            return Some(pid);
        }
        cursor += 4;
    }
    None
}

fn parse_pmt(payload: &[u8], payload_start: bool) -> (Option<(u16, VideoCodec)>, Option<(u16, u8)>) {
    let mut offset = 0usize;
    if payload_start {
        let Some(&pointer) = payload.first() else {
            return (None, None);
        };
        offset = 1 + pointer as usize;
    }
    let Some(section) = payload.get(offset..) else {
        return (None, None);
    };
    if section.len() < 16 || section[0] != 0x02 {
        return (None, None);
    }
    let section_len = ((((section[1] & 0x0F) as usize) << 8) | (section[2] as usize)).min(section.len() - 3);
    let end = (3 + section_len).saturating_sub(4);
    let program_info_len = (((section[10] & 0x0F) as usize) << 8) | (section[11] as usize);
    let mut cursor = 12 + program_info_len;
    let mut video = None;
    let mut audio = None;
    while cursor + 5 <= end {
        let stream_type = section[cursor];
        let elementary_pid = (((section[cursor + 1] & 0x1F) as u16) << 8) | (section[cursor + 2] as u16);
        let info_len = (((section[cursor + 3] & 0x0F) as usize) << 8) | (section[cursor + 4] as usize);
        cursor += 5 + info_len;
        match stream_type {
            STREAM_TYPE_H264 if video.is_none() => video = Some((elementary_pid, VideoCodec::H264)),
            STREAM_TYPE_HEVC if video.is_none() => video = Some((elementary_pid, VideoCodec::Hevc)),
            STREAM_TYPE_AAC_ADTS | STREAM_TYPE_MP3_MPEG1 | STREAM_TYPE_MP3_MPEG2 if audio.is_none() => {
                audio = Some((elementary_pid, stream_type));
            }
            _ => {}
        }
    }
    (video, audio)
}

fn parse_pes_header(pes: &[u8]) -> Option<(f64, &[u8])> {
    if pes.len() < 9 || pes[0..3] != [0, 0, 1] {
        return None;
    }
    let flags = pes[7];
    let header_data_len = pes[8] as usize;
    let payload_offset = 9 + header_data_len;
    if payload_offset > pes.len() {
        return None;
    }
    let pts_seconds = if (flags & 0x80) != 0 && pes.len() >= 14 {
        let ticks = parse_pes_timestamp(&pes[9..14]);
        ticks as f64 / 90_000.0
    } else {
        0.0
    };
    Some((pts_seconds, &pes[payload_offset..]))
}

fn parse_pes_timestamp(bytes: &[u8]) -> u64 {
    let top_bits = u64::from((bytes[0] >> 1) & 0x07);
    let second_byte = u64::from(bytes[1]);
    let third_bits = u64::from((bytes[2] >> 1) & 0x7F);
    let fourth_byte = u64::from(bytes[3]);
    let last_bits = u64::from((bytes[4] >> 1) & 0x7F);
    (top_bits << 30) | (second_byte << 22) | (third_bits << 15) | (fourth_byte << 7) | last_bits
}

fn flush_video_pes(
    pes: &[u8],
    codec: VideoCodec,
    parameter_sets: &mut Vec<Vec<u8>>,
    dimensions: &mut (u32, u32),
    out_packets: &mut Vec<DemuxedVideoPacket>,
) {
    let Some((pts_seconds, payload)) = parse_pes_header(pes) else {
        return;
    };
    if payload.is_empty() {
        return;
    }
    for nal in split_annexb_nals(payload) {
        if nal.is_empty() {
            continue;
        }
        let (is_parameter_set, is_sequence_set) = match codec {
            VideoCodec::H264 => {
                let kind = nal[0] & 0x1F;
                (kind == 7 || kind == 8, kind == 7)
            }
            VideoCodec::Hevc => {
                let kind = (nal[0] >> 1) & 0x3F;
                ((32..=34).contains(&kind), kind == 33)
            }
        };
        if !is_parameter_set {
            continue;
        }
        if !parameter_sets.iter().any(|existing| existing.as_slice() == nal) {
            parameter_sets.push(nal.to_vec());
        }
        if is_sequence_set && dimensions.0 == 0 {
            let size = match codec {
                VideoCodec::H264 => parse_h264_sps_dimensions(nal),
                VideoCodec::Hevc => parse_hevc_sps_dimensions(nal),
            };
            if let Some(size) = size {
                *dimensions = size;
            }
        }
    }
    out_packets.push(DemuxedVideoPacket {
        data: payload.to_vec(),
        pts_seconds,
    });
}

fn split_annexb_nals(stream: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut offset = 0usize;
    while offset + 3 <= stream.len() {
        if stream[offset..offset + 3] == [0, 0, 1] {
            starts.push(offset + 3);
            offset += 3;
        } else {
            offset += 1;
        }
    }
    let mut nals = Vec::with_capacity(starts.len());
    for (index, &start) in starts.iter().enumerate() {
        let mut end = starts.get(index + 1).map_or(stream.len(), |&next| next - 3);
        while end > start && stream[end - 1] == 0 {
            end -= 1;
        }
        if end > start {
            nals.push(&stream[start..end]);
        }
    }
    nals
}

fn flush_audio_pes(
    pes: &[u8],
    stream_type: u8,
    audio_format: &mut Option<(Asbd, Vec<u8>)>,
    out_packets: &mut Vec<DemuxedAudioPacket>,
) {
    let Some((base_pts, payload)) = parse_pes_header(pes) else {
        return;
    };
    if stream_type == STREAM_TYPE_AAC_ADTS {
        extract_adts_frames(payload, base_pts, audio_format, out_packets);
    } else {
        push_mp3(payload, base_pts, audio_format, out_packets);
    }
}

fn push_mp3(
    payload: &[u8],
    pts_seconds: f64,
    audio_format: &mut Option<(Asbd, Vec<u8>)>,
    out_packets: &mut Vec<DemuxedAudioPacket>,
) {
    let mut offset = 0usize;
    let mut time = pts_seconds;
    while let Some(frame) = payload.get(offset..).and_then(audio_file::mp3_frame_at) {
        let Some(data) = payload.get(offset..offset + frame.length) else {
            break;
        };
        if audio_format.is_none() {
            let format = Asbd {
                rate: f64::from(frame.rate),
                format: audio_file::four(b".mp3"),
                frames_per_packet: frame.frames,
                channels: frame.channels,
                ..Asbd::default()
            };
            *audio_format = Some((format, Vec::new()));
        }
        out_packets.push(DemuxedAudioPacket {
            data: data.to_vec(),
            pts_seconds: time,
        });
        time += f64::from(frame.frames) / f64::from(frame.rate.max(1));
        offset += frame.length;
    }
}

fn extract_adts_frames(
    payload: &[u8],
    base_pts: f64,
    audio_format: &mut Option<(Asbd, Vec<u8>)>,
    out_packets: &mut Vec<DemuxedAudioPacket>,
) {
    let mut offset = 0usize;
    let mut frame_index = 0u64;
    while offset + 7 <= payload.len() {
        if payload[offset] != 0xFF || (payload[offset + 1] & 0xF6) != 0xF0 {
            offset += 1;
            continue;
        }
        let header_len = if payload[offset + 1] & 1 != 0 { 7 } else { 9 };
        let profile = ((payload[offset + 2] >> 6) & 0x03) as u32;
        let rate_index = ((payload[offset + 2] >> 2) & 0x0F) as usize;
        let channels = ((((payload[offset + 2] & 0x01) as u32) << 2) | ((payload[offset + 3] >> 6) as u32)).max(1);
        let frame_len = (((payload[offset + 3] & 0x03) as usize) << 11)
            | ((payload[offset + 4] as usize) << 3)
            | ((payload[offset + 5] >> 5) as usize);
        let Some(&rate) = ADTS_SAMPLE_RATES.get(rate_index) else {
            break;
        };
        if frame_len <= header_len || offset + frame_len > payload.len() {
            break;
        }
        if audio_format.is_none() {
            let asbd = Asbd {
                rate: f64::from(rate),
                format: audio_file::four(b"aac "),
                frames_per_packet: 1024,
                channels,
                ..Asbd::default()
            };
            let config = audio_file::audio_specific_config(profile + 1, rate, channels);
            let cookie = audio_file::esds_cookie(&config);
            *audio_format = Some((asbd, cookie));
        }
        let pts_seconds = base_pts + (frame_index as f64 * 1024.0) / f64::from(rate);
        out_packets.push(DemuxedAudioPacket {
            data: payload[offset + header_len..offset + frame_len].to_vec(),
            pts_seconds,
        });
        frame_index += 1;
        offset += frame_len;
    }
}
