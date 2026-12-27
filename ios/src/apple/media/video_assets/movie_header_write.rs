//! QuickTime and ISO MP4 movie header serialization (`ftyp` + `moov` with `elst` and `dref`).
//!
//! Used by `super::movies` to generate `NSData` movie headers and write header files for
//! `AVMovie` and `AVMutableMovie`.
//!
//! Uses `crate::apple::media::core_video::CmTimeMapping`.
//!
//! Main parts, in order: box constants, `MovieHeaderTrack`, `serialize_movie_header`, and private
//! ISO BMFF box builders (`ftyp`, `mvhd`, `trak`, `edts`/`elst`, `mdia`, and metadata atoms).

use super::movie_samples::{build_stbl_box, TrackSampleTable};
use crate::apple::media::core_video::CmTimeMapping;

const BOX_HEADER_SIZE: usize = 8;
const FIXED_ONE: u32 = 0x0001_0000;
const FIXED_W_ONE: u32 = 0x4000_0000;
const FULL_BOX_FLAGS_ENABLED: u32 = 0x0000_0003;
const SOUND_FULL_VOLUME: u16 = 0x0100;
const QUICKTIME_DATA_UTF8: u32 = 1;

/// Track definition used to serialize an `AVMovie` header (`ftyp` + `moov`).
#[derive(Clone, Debug)]
pub(super) struct MovieHeaderTrack {
    pub(super) track_id: u32,
    pub(super) media_type: String,
    pub(super) timescale: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) volume: f32,
    pub(super) enabled: bool,
    pub(super) alternate_group: i16,
    pub(super) language: String,
    pub(super) transform: [f64; 6],
    pub(super) segments: Vec<CmTimeMapping>,
    pub(super) reference_url: Option<String>,
    pub(super) sample_table: TrackSampleTable,
}

/// Builds a complete QuickTime (`.mov`) or MP4 (`.mp4`) movie header (`ftyp` + `moov`).
pub(super) fn serialize_movie_header(
    movie_timescale: u32,
    tracks: &[MovieHeaderTrack],
    metadata_pairs: &[(String, String)],
    quicktime: bool,
) -> Vec<u8> {
    let scale = movie_timescale.max(1);
    let mut output = build_ftyp(quicktime);
    let movie_duration = tracks
        .iter()
        .map(|track| track_target_duration(track, scale))
        .max()
        .unwrap_or(0);
    let next_track_id = tracks
        .iter()
        .map(|track| track.track_id)
        .max()
        .unwrap_or(0)
        .saturating_add(1)
        .max(1);
    let mut moov_body = Vec::new();
    moov_body.extend_from_slice(&build_mvhd(scale, movie_duration, next_track_id));
    for track in tracks {
        moov_body.extend_from_slice(&build_header_trak(track, scale, quicktime));
    }
    if !metadata_pairs.is_empty() {
        moov_body.extend_from_slice(&build_metadata_box(metadata_pairs, quicktime));
    }
    output.extend_from_slice(&wrap_box(b"moov", &moov_body));
    output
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

fn build_ftyp(quicktime: bool) -> Vec<u8> {
    let mut body = Vec::new();
    if quicktime {
        body.extend_from_slice(b"qt  ");
        body.extend_from_slice(&0x0000_0200u32.to_be_bytes());
        body.extend_from_slice(b"qt  ");
    } else {
        body.extend_from_slice(b"mp42");
        body.extend_from_slice(&0u32.to_be_bytes());
        body.extend_from_slice(b"mp42");
        body.extend_from_slice(b"isom");
    }
    wrap_box(b"ftyp", &body)
}

fn track_target_duration(track: &MovieHeaderTrack, movie_scale: u32) -> u64 {
    let seg_seconds: f64 = track
        .segments
        .iter()
        .filter(|mapping| mapping.target.duration.is_numeric())
        .map(|mapping| mapping.target.duration.seconds().max(0.0))
        .sum();
    let sample_seconds = if !track.sample_table.entries.is_empty() {
        let ticks: u64 = track
            .sample_table
            .entries
            .iter()
            .map(|entry| u64::from(entry.duration))
            .sum();
        ticks as f64 / f64::from(track.timescale.max(1))
    } else {
        0.0
    };
    (seg_seconds.max(sample_seconds) * f64::from(movie_scale))
        .round()
        .max(0.0) as u64
}

fn build_mvhd(scale: u32, duration: u64, next_track_id: u32) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&scale.to_be_bytes());
    body.extend_from_slice(&duration.to_be_bytes());
    body.extend_from_slice(&FIXED_ONE.to_be_bytes());
    body.extend_from_slice(&SOUND_FULL_VOLUME.to_be_bytes());
    body.extend_from_slice(&[0u8; 10]);
    for entry in [FIXED_ONE, 0, 0, 0, FIXED_ONE, 0, 0, 0, FIXED_W_ONE] {
        body.extend_from_slice(&entry.to_be_bytes());
    }
    body.extend_from_slice(&[0u8; 24]);
    body.extend_from_slice(&next_track_id.to_be_bytes());
    wrap_full_box(b"mvhd", 1, 0, &body)
}

fn build_header_trak(track: &MovieHeaderTrack, movie_scale: u32, quicktime: bool) -> Vec<u8> {
    let duration = track_target_duration(track, movie_scale);
    let flags = if track.enabled { FULL_BOX_FLAGS_ENABLED } else { 0 };
    let volume_u16 = (track.volume.clamp(0.0, 1.0) * 256.0).round() as u16;
    let mut tkhd_body = Vec::new();
    tkhd_body.extend_from_slice(&0u64.to_be_bytes());
    tkhd_body.extend_from_slice(&0u64.to_be_bytes());
    tkhd_body.extend_from_slice(&track.track_id.to_be_bytes());
    tkhd_body.extend_from_slice(&0u32.to_be_bytes());
    tkhd_body.extend_from_slice(&duration.to_be_bytes());
    tkhd_body.extend_from_slice(&[0u8; 8]);
    tkhd_body.extend_from_slice(&0i16.to_be_bytes());
    tkhd_body.extend_from_slice(&track.alternate_group.to_be_bytes());
    tkhd_body.extend_from_slice(&volume_u16.to_be_bytes());
    tkhd_body.extend_from_slice(&0u16.to_be_bytes());
    let fixed_16 = |value: f64| (value * f64::from(FIXED_ONE)).round() as i32 as u32;
    for entry in [
        fixed_16(track.transform[0]),
        fixed_16(track.transform[1]),
        0,
        fixed_16(track.transform[2]),
        fixed_16(track.transform[3]),
        0,
        fixed_16(track.transform[4]),
        fixed_16(track.transform[5]),
        FIXED_W_ONE,
    ] {
        tkhd_body.extend_from_slice(&entry.to_be_bytes());
    }
    tkhd_body.extend_from_slice(&(track.width << 16).to_be_bytes());
    tkhd_body.extend_from_slice(&(track.height << 16).to_be_bytes());

    let mut body = Vec::new();
    body.extend_from_slice(&wrap_full_box(b"tkhd", 1, flags, &tkhd_body));
    if !track.segments.is_empty() {
        body.extend_from_slice(&build_edts(track, movie_scale));
    }
    body.extend_from_slice(&build_header_mdia(track, quicktime));
    wrap_box(b"trak", &body)
}

fn build_edts(track: &MovieHeaderTrack, movie_scale: u32) -> Vec<u8> {
    let media_scale = track.timescale.max(1);
    let mut elst_body = Vec::new();
    elst_body.extend_from_slice(&(track.segments.len() as u32).to_be_bytes());
    for mapping in &track.segments {
        let target_seconds = mapping.target.duration.seconds().max(0.0);
        let segment_duration = (target_seconds * f64::from(movie_scale)).round() as u64;
        let (media_time, rate_fixed) = if !mapping.source.start.is_numeric() || !mapping.source.duration.is_numeric() {
            (-1i64, FIXED_ONE)
        } else {
            let source_start = (mapping.source.start.seconds().max(0.0) * f64::from(media_scale)).round() as i64;
            let source_duration = mapping.source.duration.seconds().max(0.0);
            let rate = if target_seconds > 0.0 && source_duration > 0.0 {
                (source_duration / target_seconds).clamp(0.01, 256.0)
            } else {
                1.0
            };
            (source_start, (rate * f64::from(FIXED_ONE)).round() as u32)
        };
        elst_body.extend_from_slice(&segment_duration.to_be_bytes());
        elst_body.extend_from_slice(&media_time.to_be_bytes());
        elst_body.extend_from_slice(&rate_fixed.to_be_bytes());
    }
    let elst = wrap_full_box(b"elst", 1, 0, &elst_body);
    wrap_box(b"edts", &elst)
}

fn build_header_mdia(track: &MovieHeaderTrack, quicktime: bool) -> Vec<u8> {
    let scale = track.timescale.max(1);
    let seg_duration: u64 = track
        .segments
        .iter()
        .filter(|mapping| mapping.source.duration.is_numeric())
        .map(|mapping| (mapping.source.duration.seconds().max(0.0) * f64::from(scale)).round() as u64)
        .sum();
    let sample_duration: u64 = track
        .sample_table
        .entries
        .iter()
        .map(|entry| u64::from(entry.duration))
        .sum();
    let media_duration = seg_duration.max(sample_duration);
    let mut mdhd_body = Vec::new();
    mdhd_body.extend_from_slice(&0u64.to_be_bytes());
    mdhd_body.extend_from_slice(&0u64.to_be_bytes());
    mdhd_body.extend_from_slice(&scale.to_be_bytes());
    mdhd_body.extend_from_slice(&media_duration.to_be_bytes());
    mdhd_body.extend_from_slice(&encode_iso_language(&track.language).to_be_bytes());
    mdhd_body.extend_from_slice(&0u16.to_be_bytes());

    let handler_bytes: &[u8; 4] = match track.media_type.as_str() {
        "vide" => b"vide",
        "soun" => b"soun",
        "text" | "sbtl" => b"sbtl",
        _ => b"meta",
    };
    let mut hdlr_body = Vec::new();
    hdlr_body.extend_from_slice(if quicktime { b"mhlr" } else { &[0u8; 4] });
    hdlr_body.extend_from_slice(handler_bytes);
    hdlr_body.extend_from_slice(&[0u8; 12]);
    hdlr_body.push(0);

    let mut minf_body = Vec::new();
    match handler_bytes {
        b"vide" => minf_body.extend_from_slice(&wrap_full_box(b"vmhd", 0, 1, &[0u8; 8])),
        b"soun" => minf_body.extend_from_slice(&wrap_full_box(b"smhd", 0, 0, &[0u8; 4])),
        _ => minf_body.extend_from_slice(&wrap_full_box(b"nmhd", 0, 0, &[])),
    }
    let url_box = match &track.reference_url {
        Some(location) if !location.is_empty() => {
            let mut bytes = location.as_bytes().to_vec();
            bytes.push(0);
            wrap_full_box(b"url ", 0, 0, &bytes)
        }
        _ => wrap_full_box(b"url ", 0, 1, &[]),
    };
    let mut dref_body = Vec::with_capacity(4 + url_box.len());
    dref_body.extend_from_slice(&1u32.to_be_bytes());
    dref_body.extend_from_slice(&url_box);
    minf_body.extend_from_slice(&wrap_box(b"dinf", &wrap_full_box(b"dref", 0, 0, &dref_body)));

    minf_body.extend_from_slice(&build_stbl_box(
        &track.sample_table,
        &track.media_type,
        track.width,
        track.height,
    ));

    let mut mdia_body = Vec::new();
    mdia_body.extend_from_slice(&wrap_full_box(b"mdhd", 1, 0, &mdhd_body));
    mdia_body.extend_from_slice(&wrap_full_box(b"hdlr", 0, 0, &hdlr_body));
    mdia_body.extend_from_slice(&wrap_box(b"minf", &minf_body));
    wrap_box(b"mdia", &mdia_body)
}

fn encode_iso_language(code: &str) -> u16 {
    let bytes = code.as_bytes();
    if bytes.len() == 3 && bytes.iter().all(|byte| byte.is_ascii_lowercase()) {
        (u16::from(bytes[0] - 0x60) << 10) | (u16::from(bytes[1] - 0x60) << 5) | u16::from(bytes[2] - 0x60)
    } else {
        (21u16 << 10) | (14u16 << 5) | 4u16
    }
}

fn build_metadata_box(pairs: &[(String, String)], quicktime: bool) -> Vec<u8> {
    let mut hdlr_body = Vec::new();
    hdlr_body.extend_from_slice(&0u32.to_be_bytes());
    hdlr_body.extend_from_slice(b"mdta");
    hdlr_body.extend_from_slice(&[0u8; 12]);
    hdlr_body.push(0);
    let hdlr = wrap_full_box(b"hdlr", 0, 0, &hdlr_body);
    let mut keys_body = Vec::new();
    keys_body.extend_from_slice(&(pairs.len() as u32).to_be_bytes());
    let mut ilst_body = Vec::new();
    for (index, (key, value)) in pairs.iter().enumerate() {
        keys_body.extend_from_slice(&wrap_box(b"mdta", key.as_bytes()));
        let mut data_body = Vec::with_capacity(8 + value.len());
        data_body.extend_from_slice(&QUICKTIME_DATA_UTF8.to_be_bytes());
        data_body.extend_from_slice(&0u32.to_be_bytes());
        data_body.extend_from_slice(value.as_bytes());
        let item_index = ((index as u32) + 1).to_be_bytes();
        ilst_body.extend_from_slice(&wrap_box(&item_index, &wrap_box(b"data", &data_body)));
    }
    let keys = wrap_full_box(b"keys", 0, 0, &keys_body);
    let ilst = wrap_box(b"ilst", &ilst_body);
    let mut body = Vec::with_capacity(hdlr.len() + keys.len() + ilst.len());
    body.extend_from_slice(&hdlr);
    body.extend_from_slice(&keys);
    body.extend_from_slice(&ilst);
    if quicktime {
        wrap_box(b"meta", &body)
    } else {
        wrap_box(b"udta", &wrap_full_box(b"meta", 0, 0, &body))
    }
}
