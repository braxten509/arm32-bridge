//! Fragmented MP4 (`EXT-X-MAP` init + `moof`/`mdat` media fragments) parser for HLS playback.
//!
//! Used by `super::hls_player` to parse `moov`/`mvex`/`trex` initialization segments and
//! `moof`/`traf`/`tfhd`/`tfdt`/`trun` + `mdat` fragments into decoded-ready video and audio packets.
//!
//! Uses `super::mpeg_ts::{DemuxedAudioPacket, DemuxedSegment, DemuxedVideoPacket}`,
//! `crate::apple::audio::audio_file`, and `crate::apple::media::video_toolbox::{bitstream, decoder}`.
//!
//! Main parts, in order: `Fmp4Init` / `TrackDefaults`, `parse_init_segment`, `parse_media_fragment`,
//! and ISO BMFF box parsing helpers.

use super::mpeg_ts::{DemuxedAudioPacket, DemuxedSegment, DemuxedVideoPacket};
use crate::apple::audio::audio_file::{self, Asbd};
use crate::apple::media::video_toolbox::bitstream::{parse_avcc, parse_hvcc};
use crate::apple::media::video_toolbox::decoder::{codec_from_fourcc, CodecConfig};

/// The most samples one segment may name; a minute of video and sound holds far fewer.
const MOST_SAMPLES: usize = 200_000;

/// Parsed track metadata from an HLS `#EXT-X-MAP` initialization segment (`moov`).
#[derive(Clone, Debug, Default)]
pub(super) struct Fmp4Init {
    pub(super) video_track_id: Option<u32>,
    pub(super) video_timescale: u32,
    pub(super) video_config: Option<CodecConfig>,
    pub(super) video_default_duration: u32,
    pub(super) video_default_size: u32,
    pub(super) audio_track_id: Option<u32>,
    pub(super) audio_timescale: u32,
    pub(super) audio_format: Option<(Asbd, Vec<u8>)>,
    pub(super) audio_default_duration: u32,
    pub(super) audio_default_size: u32,
}

/// Parses an fMP4 initialization segment (`ftyp` + `moov`) into `Fmp4Init`.
pub(super) fn parse_init_segment(bytes: &[u8]) -> Result<Fmp4Init, String> {
    let moov = find_box(bytes, b"moov").ok_or_else(|| "fMP4 init segment is missing moov box".to_string())?;
    let mut init = Fmp4Init::default();
    for (kind, payload) in walk_boxes(moov) {
        if &kind == b"trak" {
            parse_init_track(payload, &mut init);
        } else if &kind == b"mvex" {
            for (child_kind, child_payload) in walk_boxes(payload) {
                if &child_kind == b"trex" && child_payload.len() >= 24 {
                    let track_id = be_u32(child_payload, 4).unwrap_or(0);
                    let default_duration = be_u32(child_payload, 12).unwrap_or(0);
                    let default_size = be_u32(child_payload, 16).unwrap_or(0);
                    if init.video_track_id == Some(track_id) {
                        init.video_default_duration = default_duration;
                        init.video_default_size = default_size;
                    } else if init.audio_track_id == Some(track_id) {
                        init.audio_default_duration = default_duration;
                        init.audio_default_size = default_size;
                    }
                }
            }
        }
    }
    if init.video_track_id.is_none() && init.audio_track_id.is_none() {
        return Err("fMP4 init segment has no supported video or audio track".to_string());
    }
    Ok(init)
}

/// Parses one or more `moof` + `mdat` fragment pairs using track metadata from `init`.
pub(super) fn parse_media_fragment(init: &Fmp4Init, bytes: &[u8]) -> Result<DemuxedSegment, String> {
    let mut output = DemuxedSegment {
        video_config: init.video_config.clone(),
        video_packets: Vec::new(),
        audio_format: init.audio_format.clone(),
        audio_packets: Vec::new(),
    };
    let mut offset = 0usize;
    let mut current_moof_offset = 0usize;
    let mut current_moof: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let (kind, box_start, payload, next_offset) = next_box(bytes, offset)?;
        offset = next_offset;
        if &kind == b"moof" {
            current_moof_offset = box_start;
            current_moof = Some(payload);
        } else if &kind == b"mdat" {
            if let Some(moof) = current_moof.take() {
                extract_moof_samples(init, moof, current_moof_offset, bytes, &mut output)?;
            }
        }
    }
    Ok(output)
}

/// How many samples and bytes of them `output` holds.
fn taken(output: &DemuxedSegment) -> (usize, usize) {
    let video = output.video_packets.iter().map(|packet| packet.data.len());
    let audio = output.audio_packets.iter().map(|packet| packet.data.len());
    (
        output.video_packets.len() + output.audio_packets.len(),
        video.chain(audio).sum(),
    )
}

fn parse_init_track(trak: &[u8], init: &mut Fmp4Init) {
    let Some(tkhd) = find_box(trak, b"tkhd") else {
        return;
    };
    let Some(mdia) = find_box(trak, b"mdia") else {
        return;
    };
    let track_id = if tkhd.first() == Some(&1) {
        be_u32(tkhd, 20).unwrap_or(0)
    } else {
        be_u32(tkhd, 12).unwrap_or(0)
    };
    let timescale = find_box(mdia, b"mdhd")
        .and_then(|header| {
            if header.first() == Some(&1) {
                be_u32(header, 20)
            } else {
                be_u32(header, 12)
            }
        })
        .unwrap_or(90_000)
        .max(1);
    let handler = find_box(mdia, b"hdlr").and_then(|bytes| bytes.get(8..12));
    let Some(stsd) = find_box(mdia, b"minf")
        .and_then(|minf| find_box(minf, b"stbl"))
        .and_then(|stbl| find_box(stbl, b"stsd"))
    else {
        return;
    };
    if stsd.len() < 16 {
        return;
    }
    let Some((entry_kind, entry_body)) = walk_boxes(&stsd[8..]).into_iter().next() else {
        return;
    };
    if handler == Some(b"vide") && init.video_track_id.is_none() {
        let fourcc = u32::from_be_bytes(entry_kind);
        let Some(codec) = codec_from_fourcc(fourcc) else {
            return;
        };
        let width = be_u16(entry_body, 24).unwrap_or(640) as u32;
        let height = be_u16(entry_body, 26).unwrap_or(360) as u32;
        let tail = entry_body.get(78..).unwrap_or(&[]);
        let parsed = find_box(tail, b"avcC")
            .and_then(parse_avcc)
            .or_else(|| find_box(tail, b"hvcC").and_then(parse_hvcc));
        let (nal_length_size, parameter_sets) = parsed.unwrap_or((4, Vec::new()));
        init.video_track_id = Some(track_id);
        init.video_timescale = timescale;
        init.video_config = Some(CodecConfig {
            codec,
            width,
            height,
            nal_length_size,
            parameter_sets,
        });
    } else if handler == Some(b"soun") && init.audio_track_id.is_none() && entry_body.len() >= 28 {
        let channels = u32::from(be_u16(entry_body, 16).unwrap_or(2).max(1));
        let rate = (be_u32(entry_body, 24).unwrap_or(44_100 << 16) >> 16).max(1);
        let rate = if rate == 0 { timescale } else { rate };
        let tail = entry_body.get(28..).unwrap_or(&[]);
        let cookie = find_box(tail, b"esds")
            .and_then(|esds| esds.get(4..))
            .map(|body| body.to_vec())
            .unwrap_or_else(|| audio_file::esds_cookie(&audio_file::audio_specific_config(2, rate, channels)));
        let asbd = Asbd {
            rate: f64::from(rate),
            format: audio_file::four(b"aac "),
            frames_per_packet: 1024,
            channels,
            ..Asbd::default()
        };
        init.audio_track_id = Some(track_id);
        init.audio_timescale = timescale;
        init.audio_format = Some((asbd, cookie));
    }
}

fn extract_moof_samples(
    init: &Fmp4Init,
    moof: &[u8],
    moof_offset: usize,
    segment_bytes: &[u8],
    output: &mut DemuxedSegment,
) -> Result<(), String> {
    // Over the whole segment: samples that lie apart never add up to more than it holds.
    let (mut samples, mut copied) = taken(output);
    for (kind, traf) in walk_boxes(moof) {
        if &kind != b"traf" {
            continue;
        }
        let Some(tfhd) = find_box(traf, b"tfhd") else {
            continue;
        };
        if tfhd.len() < 8 {
            continue;
        }
        let tf_flags = ((tfhd[1] as u32) << 16) | ((tfhd[2] as u32) << 8) | (tfhd[3] as u32);
        let track_id = be_u32(tfhd, 4).unwrap_or(0);
        let is_video = init.video_track_id == Some(track_id);
        let is_audio = init.audio_track_id == Some(track_id);
        if !is_video && !is_audio {
            continue;
        }
        let mut cursor = 8usize;
        let base_data_offset = if (tf_flags & 0x000001) != 0 {
            let value = be_u64(tfhd, cursor).unwrap_or(moof_offset as u64) as usize;
            cursor += 8;
            value
        } else {
            moof_offset
        };
        if (tf_flags & 0x000002) != 0 {
            cursor += 4;
        }
        let default_duration = if (tf_flags & 0x000008) != 0 {
            let value = be_u32(tfhd, cursor).unwrap_or(0);
            cursor += 4;
            value
        } else if is_video {
            init.video_default_duration
        } else {
            init.audio_default_duration
        };
        let default_size = if (tf_flags & 0x000010) != 0 {
            be_u32(tfhd, cursor).unwrap_or(0)
        } else if is_video {
            init.video_default_size
        } else {
            init.audio_default_size
        };
        let mut decode_time = find_box(traf, b"tfdt")
            .and_then(|tfdt| {
                if tfdt.first() == Some(&1) {
                    be_u64(tfdt, 4)
                } else {
                    be_u32(tfdt, 4).map(u64::from)
                }
            })
            .unwrap_or(0);
        let timescale = if is_video {
            init.video_timescale.max(1)
        } else {
            init.audio_timescale.max(1)
        };

        for (child_kind, trun) in walk_boxes(traf) {
            if &child_kind != b"trun" || trun.len() < 8 {
                continue;
            }
            let version = trun[0];
            let tr_flags = ((trun[1] as u32) << 16) | ((trun[2] as u32) << 8) | (trun[3] as u32);
            let sample_count = be_u32(trun, 4).unwrap_or(0) as usize;
            let mut tr_cursor = 8usize;
            let data_offset = if (tr_flags & 0x000001) != 0 {
                let signed = be_u32(trun, tr_cursor).unwrap_or(0) as i32;
                tr_cursor += 4;
                base_data_offset.wrapping_add_signed(signed as isize)
            } else {
                base_data_offset
            };
            if (tr_flags & 0x000004) != 0 {
                tr_cursor += 4;
            }
            let mut sample_offset = data_offset;
            let fields = [0x000100, 0x000200, 0x000400, 0x000800]
                .iter()
                .filter(|&&field| tr_flags & field != 0)
                .count();
            let told = trun.len().saturating_sub(tr_cursor) / (fields.max(1) * 4);
            samples = samples.saturating_add(sample_count);
            if samples > MOST_SAMPLES || (fields > 0 && sample_count > told) {
                return Err("A fragment names more samples than it can hold".to_string());
            }
            for _ in 0..sample_count {
                let duration = if (tr_flags & 0x000100) != 0 {
                    let value = be_u32(trun, tr_cursor).unwrap_or(default_duration);
                    tr_cursor += 4;
                    value
                } else {
                    default_duration
                };
                let size = if (tr_flags & 0x000200) != 0 {
                    let value = be_u32(trun, tr_cursor).unwrap_or(default_size);
                    tr_cursor += 4;
                    value
                } else {
                    default_size
                } as usize;
                // Per-sample flags only say which pictures stand alone; the decoder finds that itself.
                if (tr_flags & 0x000400) != 0 {
                    tr_cursor += 4;
                }
                let cts_offset = if (tr_flags & 0x000800) != 0 {
                    let raw = be_u32(trun, tr_cursor).unwrap_or(0);
                    tr_cursor += 4;
                    if version == 0 {
                        i64::from(raw)
                    } else {
                        i64::from(raw as i32)
                    }
                } else {
                    0
                };
                let present_ticks = (decode_time as i64).saturating_add(cts_offset);
                let pts_seconds = present_ticks as f64 / f64::from(timescale);
                decode_time = decode_time.saturating_add(u64::from(duration));
                copied = copied.saturating_add(size);
                let end = sample_offset.checked_add(size);
                let Some(sample_bytes) = end
                    .filter(|_| size > 0 && copied <= segment_bytes.len())
                    .and_then(|end| segment_bytes.get(sample_offset..end))
                else {
                    return Err("A fragment's samples don't fit in the segment".to_string());
                };
                sample_offset += size;
                if is_video {
                    output.video_packets.push(DemuxedVideoPacket {
                        data: sample_bytes.to_vec(),
                        pts_seconds,
                    });
                } else {
                    output.audio_packets.push(DemuxedAudioPacket {
                        data: sample_bytes.to_vec(),
                        pts_seconds,
                    });
                }
            }
        }
    }
    Ok(())
}

fn next_box(bytes: &[u8], offset: usize) -> Result<([u8; 4], usize, &[u8], usize), String> {
    let mut size = be_u32(bytes, offset).ok_or_else(|| "Truncated fMP4 box header".to_string())? as u64;
    let kind: [u8; 4] = bytes[offset + 4..offset + 8].try_into().unwrap();
    let mut header_len = 8usize;
    if size == 1 {
        size = be_u64(bytes, offset + 8).ok_or_else(|| "Truncated 64-bit fMP4 box".to_string())?;
        header_len = 16;
    } else if size == 0 {
        size = (bytes.len() - offset) as u64;
    }
    if size < header_len as u64 || size > (bytes.len() - offset) as u64 {
        return Err("Invalid fMP4 box length".to_string());
    }
    let end = offset + size as usize;
    Ok((kind, offset, &bytes[offset + header_len..end], end))
}

fn walk_boxes(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut boxes = Vec::new();
    let mut offset = 0usize;
    while offset + 8 <= bytes.len() {
        let Ok((kind, _, payload, next)) = next_box(bytes, offset) else {
            break;
        };
        boxes.push((kind, payload));
        offset = next;
    }
    boxes
}

fn find_box<'a>(bytes: &'a [u8], wanted: &[u8; 4]) -> Option<&'a [u8]> {
    walk_boxes(bytes)
        .into_iter()
        .find(|(kind, _)| kind == wanted)
        .map(|(_, payload)| payload)
}

fn be_u16(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(offset..offset + 2)?.try_into().ok()?))
}

fn be_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(offset..offset + 4)?.try_into().ok()?))
}

fn be_u64(bytes: &[u8], offset: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(offset..offset + 8)?.try_into().ok()?))
}
