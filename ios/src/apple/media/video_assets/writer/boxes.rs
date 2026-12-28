//! QuickTime and ISO BMFF boxes for `AVAssetWriter`: `ftyp`, `moov`, tracks, sample tables, and facts.
//!
//! Used by `super::movie` to build the file-type header and final movie metadata header. Uses only
//! `super::movie` types (`Entry`, `Media`, `Track`, `MOVIE_SCALE`).
//!
//! Main parts, in order: box-packing primitives, `file_type`, `movie_header`, track box builders,
//! sample-table builders (`stsd`, `stts`, `ctts`, `stss`, `stsc`, `stsz`, `co64`), and metadata boxes.

use super::edit_list::{build_edts, Placement};
use super::movie::{Entry, Media, Track, MOVIE_SCALE};

const FULL_BOX_FLAGS_ENABLED: u32 = 0x0000_0003;
pub(super) const FIXED_ONE: u32 = 0x0001_0000;
const FIXED_W_ONE: u32 = 0x4000_0000;
const SOUND_FULL_VOLUME: u16 = 0x0100;
const DEFAULT_VIDEO_DEPTH: u16 = 0x0018;
const DEFAULT_DPI_FIXED: u32 = 0x0048_0000;
const SOUND_BITS_PER_SAMPLE: u16 = 16;
const QUICKTIME_DATA_UTF8: u32 = 1;
const MIN_TICK_DURATION: u32 = 1;

/// Builds the leading `ftyp` box for either QuickTime (`.mov`) or ISO MP4 (`.mp4`).
pub(super) fn file_type(quicktime: bool) -> Vec<u8> {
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
        body.extend_from_slice(b"iso2");
        body.extend_from_slice(b"avc1");
    }
    wrap_box(b"ftyp", &body)
}

/// Builds the complete `moov` box; every chunk offset is shifted forward by `shift` bytes.
pub(super) fn movie_header(tracks: &[Track], facts: &[(String, String)], quicktime: bool, shift: u64) -> Vec<u8> {
    let movie_duration = tracks
        .iter()
        .map(|track| Placement::of(track).duration())
        .max()
        .unwrap_or(0);
    let next_track_id = (tracks.len() as u32).saturating_add(1).max(1);
    let mut body = Vec::new();
    body.extend_from_slice(&build_mvhd(movie_duration, next_track_id));
    for (index, track) in tracks.iter().enumerate() {
        let track_id = (index as u32) + 1;
        body.extend_from_slice(&build_trak(track, track_id, movie_duration, quicktime, shift));
    }
    if !facts.is_empty() {
        body.extend_from_slice(&build_movie_metadata(facts, quicktime));
    }
    wrap_box(b"moov", &body)
}

pub(super) fn wrap_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let total = (body.len() + 8) as u32;
    let mut bytes = Vec::with_capacity(body.len() + 8);
    bytes.extend_from_slice(&total.to_be_bytes());
    bytes.extend_from_slice(kind);
    bytes.extend_from_slice(body);
    bytes
}

pub(super) fn wrap_full_box(kind: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut payload = Vec::with_capacity(body.len() + 4);
    payload.push(version);
    payload.extend_from_slice(&flags.to_be_bytes()[1..4]);
    payload.extend_from_slice(body);
    wrap_box(kind, &payload)
}

fn push_identity_matrix(target: &mut Vec<u8>) {
    let entries = [FIXED_ONE, 0, 0, 0, FIXED_ONE, 0, 0, 0, FIXED_W_ONE];
    for entry in entries {
        target.extend_from_slice(&entry.to_be_bytes());
    }
}

fn push_transform_matrix(target: &mut Vec<u8>, transform: [f64; 6]) {
    let fixed_16 = |value: f64| (value * f64::from(FIXED_ONE)).round() as i32;
    let entries: [u32; 9] = [
        fixed_16(transform[0]) as u32,
        fixed_16(transform[1]) as u32,
        0,
        fixed_16(transform[2]) as u32,
        fixed_16(transform[3]) as u32,
        0,
        fixed_16(transform[4]) as u32,
        fixed_16(transform[5]) as u32,
        FIXED_W_ONE,
    ];
    for entry in entries {
        target.extend_from_slice(&entry.to_be_bytes());
    }
}

fn track_duration_ticks(track: &Track) -> u64 {
    let total: i64 = track.entries.iter().map(|entry| entry.duration.max(0)).sum();
    if total > 0 {
        return total as u64;
    }
    let last_end = track
        .entries
        .iter()
        .map(|entry| entry.present.max(entry.decode).saturating_add(entry.duration.max(0)))
        .max()
        .unwrap_or(0);
    last_end.max(0) as u64
}

pub(super) fn track_duration_in_movie_scale(track: &Track) -> u64 {
    let ticks = track_duration_ticks(track);
    let scale = u64::from(track.scale.max(1));
    (ticks.saturating_mul(u64::from(MOVIE_SCALE)) + scale / 2) / scale
}

fn encode_language(code: &str) -> u16 {
    let bytes = code.as_bytes();
    if bytes.len() == 3 && bytes.iter().all(|byte| byte.is_ascii_lowercase()) {
        let first = u16::from(bytes[0] - 0x60);
        let second = u16::from(bytes[1] - 0x60);
        let third = u16::from(bytes[2] - 0x60);
        (first << 10) | (second << 5) | third
    } else {
        // ISO-639-2 code "und" (undetermined).
        ((21u16) << 10) | ((14u16) << 5) | 4u16
    }
}

fn build_mvhd(duration: u64, next_track_id: u32) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&MOVIE_SCALE.to_be_bytes());
    body.extend_from_slice(&duration.to_be_bytes());
    body.extend_from_slice(&FIXED_ONE.to_be_bytes());
    body.extend_from_slice(&SOUND_FULL_VOLUME.to_be_bytes());
    body.extend_from_slice(&[0u8; 10]);
    push_identity_matrix(&mut body);
    body.extend_from_slice(&[0u8; 24]);
    body.extend_from_slice(&next_track_id.to_be_bytes());
    wrap_full_box(b"mvhd", 1, 0, &body)
}

fn build_trak(track: &Track, track_id: u32, movie_duration: u64, quicktime: bool, shift: u64) -> Vec<u8> {
    let placement = Placement::of(track);
    let mut body = Vec::new();
    body.extend_from_slice(&build_tkhd(track, track_id, placement.duration().min(movie_duration)));
    if let Some(edits) = build_edts(track, &placement) {
        body.extend_from_slice(&edits);
    }
    body.extend_from_slice(&build_mdia(track, quicktime, shift));
    wrap_box(b"trak", &body)
}

fn build_tkhd(track: &Track, track_id: u32, duration: u64) -> Vec<u8> {
    let (width, height, volume) = match &track.media {
        Media::Video { width, height, .. } => (*width, *height, 0u16),
        Media::Pcm { .. } | Media::Aac { .. } | Media::Alac { .. } => (0, 0, SOUND_FULL_VOLUME),
        Media::Text | Media::Metadata { .. } => (0, 0, 0),
    };
    let mut body = Vec::new();
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&track_id.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&duration.to_be_bytes());
    body.extend_from_slice(&[0u8; 8]);
    body.extend_from_slice(&0i16.to_be_bytes());
    body.extend_from_slice(&0i16.to_be_bytes());
    body.extend_from_slice(&volume.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    push_transform_matrix(&mut body, track.transform);
    body.extend_from_slice(&(width << 16).to_be_bytes());
    body.extend_from_slice(&(height << 16).to_be_bytes());
    // A track that lies wholly past the session's end is kept, switched off.
    let hidden = !track.entries.is_empty() && Placement::of(track).shown == 0;
    let flags = if hidden { 0 } else { FULL_BOX_FLAGS_ENABLED };
    wrap_full_box(b"tkhd", 1, flags, &body)
}

fn build_mdia(track: &Track, quicktime: bool, shift: u64) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&build_mdhd(track));
    body.extend_from_slice(&build_hdlr(track, quicktime));
    body.extend_from_slice(&build_minf(track, shift));
    wrap_box(b"mdia", &body)
}

fn build_mdhd(track: &Track) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&0u64.to_be_bytes());
    body.extend_from_slice(&track.scale.max(1).to_be_bytes());
    body.extend_from_slice(&track_duration_ticks(track).to_be_bytes());
    body.extend_from_slice(&encode_language(&track.language).to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    wrap_full_box(b"mdhd", 1, 0, &body)
}

fn build_hdlr(track: &Track, quicktime: bool) -> Vec<u8> {
    let (handler_type, label) = match &track.media {
        Media::Video { .. } => (b"vide", b"VideoHandler\0".as_slice()),
        Media::Pcm { .. } | Media::Aac { .. } | Media::Alac { .. } => (b"soun", b"SoundHandler\0".as_slice()),
        Media::Text => (b"sbtl", b"SubtitleHandler\0".as_slice()),
        Media::Metadata { .. } => (b"meta", b"MetadataHandler\0".as_slice()),
    };
    let mut body = Vec::new();
    body.extend_from_slice(if quicktime { b"mhlr" } else { &[0u8; 4] });
    body.extend_from_slice(handler_type);
    body.extend_from_slice(&[0u8; 12]);
    body.extend_from_slice(label);
    wrap_full_box(b"hdlr", 0, 0, &body)
}

fn build_minf(track: &Track, shift: u64) -> Vec<u8> {
    let mut body = Vec::new();
    match &track.media {
        Media::Video { .. } => body.extend_from_slice(&wrap_full_box(b"vmhd", 0, 1, &[0u8; 8])),
        Media::Pcm { .. } | Media::Aac { .. } | Media::Alac { .. } => {
            body.extend_from_slice(&wrap_full_box(b"smhd", 0, 0, &[0u8; 4]));
        }
        Media::Text | Media::Metadata { .. } => body.extend_from_slice(&wrap_full_box(b"nmhd", 0, 0, &[])),
    }
    body.extend_from_slice(&build_dinf());
    body.extend_from_slice(&build_stbl(track, shift));
    wrap_box(b"minf", &body)
}

fn build_dinf() -> Vec<u8> {
    let url_box = wrap_full_box(b"url ", 0, 1, &[]);
    let mut dref_body = Vec::with_capacity(4 + url_box.len());
    dref_body.extend_from_slice(&1u32.to_be_bytes());
    dref_body.extend_from_slice(&url_box);
    let dref = wrap_full_box(b"dref", 0, 0, &dref_body);
    wrap_box(b"dinf", &dref)
}

fn build_stbl(track: &Track, shift: u64) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&build_stsd(&track.media));
    body.extend_from_slice(&build_stts(&track.entries));
    if let Some(ctts) = build_ctts(&track.entries) {
        body.extend_from_slice(&ctts);
    }
    if matches!(track.media, Media::Video { .. }) {
        if let Some(stss) = build_stss(&track.entries) {
            body.extend_from_slice(&stss);
        }
    }
    body.extend_from_slice(&build_stsc(&track.entries));
    body.extend_from_slice(&build_stsz(&track.media, &track.entries));
    body.extend_from_slice(&build_co64(&track.entries, shift));
    wrap_box(b"stbl", &body)
}

fn build_stsd(media: &Media) -> Vec<u8> {
    let entry = match media {
        Media::Video {
            codec,
            width,
            height,
            atom,
        } => build_video_sample_entry(*codec, *width as u16, *height as u16, atom),
        Media::Pcm {
            rate,
            channels,
            bits,
            flags,
            channel_layout,
        } => build_lpcm_sample_entry(*rate, *channels, *bits, *flags, channel_layout),
        Media::Aac {
            rate,
            channels,
            setup,
            channel_layout,
        } => build_audio_sample_entry(
            b"mp4a",
            *rate,
            *channels,
            SOUND_BITS_PER_SAMPLE,
            &build_esds(setup),
            channel_layout,
        ),
        Media::Alac { rate, channels, cookie } => {
            // The sixth of Apple's setup bytes is the depth of the samples.
            let bits = cookie.get(5).map_or(SOUND_BITS_PER_SAMPLE, |&bits| u16::from(bits));
            let setup = wrap_full_box(b"alac", 0, 0, cookie);
            build_audio_sample_entry(b"alac", *rate, *channels, bits, &setup, &[])
        }
        Media::Text => build_text_sample_entry(),
        Media::Metadata { keys } => build_metadata_sample_entry(keys),
    };
    let mut body = Vec::with_capacity(4 + entry.len());
    body.extend_from_slice(&1u32.to_be_bytes());
    body.extend_from_slice(&entry);
    wrap_full_box(b"stsd", 0, 0, &body)
}

fn build_video_sample_entry(codec: [u8; 4], width: u16, height: u16, atom: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0u8; 6]);
    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&[0u8; 16]);
    body.extend_from_slice(&width.to_be_bytes());
    body.extend_from_slice(&height.to_be_bytes());
    body.extend_from_slice(&DEFAULT_DPI_FIXED.to_be_bytes());
    body.extend_from_slice(&DEFAULT_DPI_FIXED.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&[0u8; 32]);
    body.extend_from_slice(&DEFAULT_VIDEO_DEPTH.to_be_bytes());
    body.extend_from_slice(&(-1i16).to_be_bytes());
    if !atom.is_empty() {
        let config_kind = if &codec == b"hvc1" || &codec == b"hev1" {
            b"hvcC"
        } else {
            b"avcC"
        };
        body.extend_from_slice(&wrap_box(config_kind, atom));
    }
    wrap_box(&codec, &body)
}

/// Builds a QuickTime Sound Sample Description Version 2 (`lpcm`) box matching Apple's writer.
fn build_lpcm_sample_entry(rate: u32, channels: u16, bits: u16, flags: u32, channel_layout: &[u8]) -> Vec<u8> {
    let channel_count = u32::from(channels.max(1));
    let bit_depth = u32::from(bits.max(8));
    let bytes_per_packet = channel_count * bit_depth.div_ceil(8);
    let mut body = Vec::with_capacity(64 + channel_layout.len());
    body.extend_from_slice(&[0u8; 6]);
    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&2u16.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&3u16.to_be_bytes());
    body.extend_from_slice(&16u16.to_be_bytes());
    body.extend_from_slice(&(-2i16).to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&FIXED_ONE.to_be_bytes());
    body.extend_from_slice(&72u32.to_be_bytes());
    body.extend_from_slice(&f64::from(rate.max(1)).to_be_bytes());
    body.extend_from_slice(&channel_count.to_be_bytes());
    body.extend_from_slice(&0x7F00_0000u32.to_be_bytes());
    body.extend_from_slice(&bit_depth.to_be_bytes());
    body.extend_from_slice(&flags.to_be_bytes());
    body.extend_from_slice(&bytes_per_packet.to_be_bytes());
    body.extend_from_slice(&1u32.to_be_bytes());
    if !channel_layout.is_empty() {
        body.extend_from_slice(&build_chan_box(channel_layout));
    }
    wrap_box(b"lpcm", &body)
}

fn build_audio_sample_entry(
    codec: &[u8; 4],
    rate: u32,
    channels: u16,
    bits: u16,
    setup: &[u8],
    channel_layout: &[u8],
) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0u8; 6]);
    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&[0u8; 8]);
    body.extend_from_slice(&channels.max(1).to_be_bytes());
    body.extend_from_slice(&bits.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&0u16.to_be_bytes());
    body.extend_from_slice(&((rate.min(u16::MAX as u32)) << 16).to_be_bytes());
    body.extend_from_slice(setup);
    if !channel_layout.is_empty() {
        body.extend_from_slice(&build_chan_box(channel_layout));
    }
    wrap_box(codec, &body)
}

/// Serializes a native-endian CoreAudio `AudioChannelLayout` into a big-endian QuickTime `chan` box.
fn build_chan_box(layout: &[u8]) -> Vec<u8> {
    if layout.len() < 12 {
        return Vec::new();
    }
    let tag = u32::from_ne_bytes(layout[0..4].try_into().unwrap());
    let bitmap = u32::from_ne_bytes(layout[4..8].try_into().unwrap());
    let count = u32::from_ne_bytes(layout[8..12].try_into().unwrap());
    let mut body = Vec::with_capacity(12 + (count as usize) * 20);
    body.extend_from_slice(&tag.to_be_bytes());
    body.extend_from_slice(&bitmap.to_be_bytes());
    body.extend_from_slice(&count.to_be_bytes());
    for index in 0..count as usize {
        let base = 12 + index * 20;
        if base + 20 > layout.len() {
            break;
        }
        let label = u32::from_ne_bytes(layout[base..base + 4].try_into().unwrap());
        let flags = u32::from_ne_bytes(layout[base + 4..base + 8].try_into().unwrap());
        body.extend_from_slice(&label.to_be_bytes());
        body.extend_from_slice(&flags.to_be_bytes());
        for coord in 0..3 {
            let offset = base + 8 + coord * 4;
            let value = f32::from_ne_bytes(layout[offset..offset + 4].try_into().unwrap());
            body.extend_from_slice(&value.to_be_bytes());
        }
    }
    wrap_full_box(b"chan", 0, 0, &body)
}

/// Builds an MPEG-4 `esds` descriptor wrapping raw `AudioSpecificConfig` bytes.
fn build_esds(setup: &[u8]) -> Vec<u8> {
    let specific = descriptor(0x05, setup);
    let mut decoder_config = Vec::with_capacity(13 + specific.len());
    decoder_config.push(0x40);
    decoder_config.push(0x15);
    decoder_config.extend_from_slice(&[0, 0, 0]);
    decoder_config.extend_from_slice(&128_000u32.to_be_bytes());
    decoder_config.extend_from_slice(&128_000u32.to_be_bytes());
    decoder_config.extend_from_slice(&specific);
    let decoder_box = descriptor(0x04, &decoder_config);
    let sync_layer = descriptor(0x06, &[0x02]);
    let mut elementary = Vec::with_capacity(3 + decoder_box.len() + sync_layer.len());
    elementary.extend_from_slice(&1u16.to_be_bytes());
    elementary.push(0);
    elementary.extend_from_slice(&decoder_box);
    elementary.extend_from_slice(&sync_layer);
    wrap_full_box(b"esds", 0, 0, &descriptor(0x03, &elementary))
}

fn descriptor(tag: u8, payload: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(payload.len() + 5);
    bytes.push(tag);
    let mut length = payload.len();
    let mut parts = [0u8; 4];
    for slot in (0..4).rev() {
        parts[slot] = (length & 0x7F) as u8;
        length >>= 7;
    }
    for byte in &mut parts[..3] {
        *byte |= 0x80;
    }
    bytes.extend_from_slice(&parts);
    bytes.extend_from_slice(payload);
    bytes
}

fn build_text_sample_entry() -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0u8; 6]);
    body.extend_from_slice(&1u16.to_be_bytes());
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&[1, 255]);
    body.extend_from_slice(&[0, 0, 0, 0]);
    body.extend_from_slice(&[0u8; 8]);
    body.extend_from_slice(&[0u8; 12]);
    let mut font_table = Vec::new();
    font_table.extend_from_slice(&1u16.to_be_bytes());
    font_table.extend_from_slice(&1u16.to_be_bytes());
    font_table.push(9);
    font_table.extend_from_slice(b"Helvetica");
    body.extend_from_slice(&wrap_box(b"ftab", &font_table));
    wrap_box(b"tx3g", &body)
}

fn build_metadata_sample_entry(keys: &[String]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&[0u8; 6]);
    body.extend_from_slice(&1u16.to_be_bytes());
    for (index, name) in keys.iter().enumerate() {
        let local_id = (index as u32) + 1;
        let mut entry = Vec::new();
        entry.extend_from_slice(&wrap_box(b"keyd", &local_id.to_be_bytes()));
        let mut key_value = Vec::with_capacity(4 + name.len());
        key_value.extend_from_slice(b"mdta");
        key_value.extend_from_slice(name.as_bytes());
        entry.extend_from_slice(&wrap_box(b"keyv", &key_value));
        entry.extend_from_slice(&wrap_box(b"dtyp", &QUICKTIME_DATA_UTF8.to_be_bytes()));
        body.extend_from_slice(&wrap_box(b"keys", &entry));
    }
    wrap_box(b"mebx", &body)
}

fn build_stts(entries: &[Entry]) -> Vec<u8> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for entry in entries {
        let count = entry.count.max(1);
        let delta = if count > 1 {
            MIN_TICK_DURATION
        } else {
            entry.duration.max(i64::from(MIN_TICK_DURATION)) as u32
        };
        if let Some(last) = runs.last_mut().filter(|(_, previous)| *previous == delta) {
            last.0 = last.0.saturating_add(count);
        } else {
            runs.push((count, delta));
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

fn build_ctts(entries: &[Entry]) -> Option<Vec<u8>> {
    if !entries.iter().any(|entry| entry.present != entry.decode) {
        return None;
    }
    let mut runs: Vec<(u32, i32)> = Vec::new();
    for entry in entries {
        let offset = (entry.present - entry.decode).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        if let Some(last) = runs.last_mut().filter(|(_, previous)| *previous == offset) {
            last.0 = last.0.saturating_add(entry.count.max(1));
        } else {
            runs.push((entry.count.max(1), offset));
        }
    }
    let mut body = Vec::with_capacity(4 + runs.len() * 8);
    body.extend_from_slice(&(runs.len() as u32).to_be_bytes());
    for (count, offset) in runs {
        body.extend_from_slice(&count.to_be_bytes());
        body.extend_from_slice(&offset.to_be_bytes());
    }
    Some(wrap_full_box(b"ctts", 1, 0, &body))
}

fn build_stss(entries: &[Entry]) -> Option<Vec<u8>> {
    let keys: Vec<u32> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.key)
        .map(|(index, _)| (index as u32) + 1)
        .collect();
    if keys.is_empty() || keys.len() == entries.len() {
        return None;
    }
    let mut body = Vec::with_capacity(4 + keys.len() * 4);
    body.extend_from_slice(&(keys.len() as u32).to_be_bytes());
    for sample_number in keys {
        body.extend_from_slice(&sample_number.to_be_bytes());
    }
    Some(wrap_full_box(b"stss", 0, 0, &body))
}

fn build_stsc(entries: &[Entry]) -> Vec<u8> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let per_chunk = entry.count.max(1);
        if runs.last().is_none_or(|&(_, previous)| previous != per_chunk) {
            runs.push(((index as u32) + 1, per_chunk));
        }
    }
    let mut body = Vec::with_capacity(4 + runs.len() * 12);
    body.extend_from_slice(&(runs.len() as u32).to_be_bytes());
    for (first_chunk, per_chunk) in runs {
        body.extend_from_slice(&first_chunk.to_be_bytes());
        body.extend_from_slice(&per_chunk.to_be_bytes());
        body.extend_from_slice(&1u32.to_be_bytes());
    }
    wrap_full_box(b"stsc", 0, 0, &body)
}

fn build_stsz(media: &Media, entries: &[Entry]) -> Vec<u8> {
    if let Media::Pcm { channels, bits, .. } = *media {
        let frame_bytes = u32::from(channels.max(1)) * u32::from(bits.max(8)).div_ceil(8);
        let total_samples: u32 = entries.iter().map(|entry| entry.count).sum();
        let mut body = Vec::with_capacity(8);
        body.extend_from_slice(&frame_bytes.to_be_bytes());
        body.extend_from_slice(&total_samples.to_be_bytes());
        return wrap_full_box(b"stsz", 0, 0, &body);
    }
    let mut body = Vec::with_capacity(8 + entries.len() * 4);
    body.extend_from_slice(&0u32.to_be_bytes());
    body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for entry in entries {
        body.extend_from_slice(&entry.size.to_be_bytes());
    }
    wrap_full_box(b"stsz", 0, 0, &body)
}

fn build_co64(entries: &[Entry], shift: u64) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + entries.len() * 8);
    body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for entry in entries {
        body.extend_from_slice(&entry.offset.saturating_add(shift).to_be_bytes());
    }
    wrap_full_box(b"co64", 0, 0, &body)
}

fn build_movie_metadata(facts: &[(String, String)], quicktime: bool) -> Vec<u8> {
    let mut hdlr_body = Vec::new();
    hdlr_body.extend_from_slice(&0u32.to_be_bytes());
    hdlr_body.extend_from_slice(b"mdta");
    hdlr_body.extend_from_slice(&[0u8; 12]);
    hdlr_body.push(0);
    let hdlr = wrap_full_box(b"hdlr", 0, 0, &hdlr_body);

    let mut keys_body = Vec::new();
    keys_body.extend_from_slice(&(facts.len() as u32).to_be_bytes());
    let mut list_body = Vec::new();
    for (index, (key, value)) in facts.iter().enumerate() {
        let mut key_entry = Vec::with_capacity(4 + key.len());
        key_entry.extend_from_slice(b"mdta");
        key_entry.extend_from_slice(key.as_bytes());
        keys_body.extend_from_slice(&wrap_box(b"mdta", &key_entry));

        let mut data_body = Vec::with_capacity(8 + value.len());
        data_body.extend_from_slice(&QUICKTIME_DATA_UTF8.to_be_bytes());
        data_body.extend_from_slice(&0u32.to_be_bytes());
        data_body.extend_from_slice(value.as_bytes());
        let data_box = wrap_box(b"data", &data_body);
        let item_index = ((index as u32) + 1).to_be_bytes();
        list_body.extend_from_slice(&wrap_box(&item_index, &data_box));
    }
    let keys = wrap_full_box(b"keys", 0, 0, &keys_body);
    let ilst = wrap_box(b"ilst", &list_body);
    let mut meta_body = Vec::with_capacity(hdlr.len() + keys.len() + ilst.len());
    meta_body.extend_from_slice(&hdlr);
    meta_body.extend_from_slice(&keys);
    meta_body.extend_from_slice(&ilst);
    if quicktime {
        wrap_box(b"meta", &meta_body)
    } else {
        wrap_box(b"udta", &wrap_full_box(b"meta", 0, 0, &meta_body))
    }
}
