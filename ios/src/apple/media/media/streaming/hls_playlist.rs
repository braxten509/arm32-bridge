//! RFC 8216 HLS master & media playlist parser, variant selector, and AES-128 segment decryptor.
//!
//! Used by `super::hls_player` to parse multivariant playlists, VOD/EVENT/LIVE media playlists,
//! `EXT-X-MAP` init segments, `EXT-X-BYTERANGE`, discontinuities, AES-128 keys (while rejecting
//! FairPlay/DRM with AVFoundation's protected-content error), and adaptive variant selection.
//!
//! Uses `super::http_source::resolve_url` and `aes` + `cipher` (already in `Cargo.toml`).
//!
//! Main parts, in order: playlist & encryption data types, master/media playlist parsers,
//! variant bandwidth/resolution selection, and AES-128-CBC PKCS#7 whole-segment decryption.

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, KeyInit};
use aes::Aes128;

use super::http_source::resolve_url;
use crate::apple::core_data::dates::days_from_civil;

/// Parsed HLS playlist kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PlaylistKind {
    Vod,
    Event,
    Live,
}

/// One `#EXT-X-MEDIA` rendition from a master playlist.
#[derive(Clone, Debug)]
pub(super) struct MediaRendition {
    pub(super) kind: String,
    pub(super) group_id: String,
    pub(super) name: String,
    pub(super) language: String,
    pub(super) uri: Option<String>,
    pub(super) is_default: bool,
}

/// One `#EXT-X-STREAM-INF` variant entry from a master playlist.
#[derive(Clone, Debug)]
pub(super) struct MasterVariant {
    pub(super) uri: String,
    pub(super) bandwidth: f64,
    pub(super) average_bandwidth: f64,
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) audio_group: Option<String>,
    pub(super) subtitle_group: Option<String>,
}

/// Parsed HLS multivariant (master) playlist.
#[derive(Clone, Debug)]
pub(super) struct MasterPlaylist {
    pub(super) variants: Vec<MasterVariant>,
    pub(super) renditions: Vec<MediaRendition>,
}

/// Encryption descriptor attached to an HLS media segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum SegmentKey {
    None,
    Aes128 {
        uri: String,
        iv: Option<[u8; 16]>,
    },
    Protected(String),
    /// The key line can't be followed (a wrong `IV`).
    Broken(String),
}

/// Initialization segment (`#EXT-X-MAP`) for fMP4 HLS segments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct InitMap {
    pub(super) uri: String,
    pub(super) byte_range: Option<(u64, u64)>,
    /// The key in force where the box was declared, which may differ from a later segment's.
    pub(super) key: SegmentKey,
}

/// One media segment entry in an HLS media playlist.
#[derive(Clone, Debug)]
pub(super) struct MediaSegment {
    pub(super) sequence: u64,
    pub(super) duration: f64,
    pub(super) start_time: f64,
    pub(super) uri: String,
    pub(super) byte_range: Option<(u64, u64)>,
    pub(super) key: SegmentKey,
    pub(super) init_map: Option<InitMap>,
    /// Counts the breaks in the time stamps before this segment.
    pub(super) discontinuity: u64,
    /// The program date of its start, in seconds since 1970.
    pub(super) date: Option<f64>,
}

/// Parsed HLS media playlist (VOD, EVENT, or LIVE).
#[derive(Clone, Debug)]
pub(super) struct MediaPlaylist {
    pub(super) kind: PlaylistKind,
    pub(super) target_duration: f64,
    pub(super) media_sequence: u64,
    pub(super) ended: bool,
    pub(super) segments: Vec<MediaSegment>,
    pub(super) total_duration: f64,
}

/// Either a master playlist or a media playlist parsed from `#EXTM3U` text.
#[derive(Clone, Debug)]
pub(super) enum ParsedPlaylist {
    Master(MasterPlaylist),
    Media(MediaPlaylist),
}

/// Parses an HLS `.m3u8` document into a `MasterPlaylist` or `MediaPlaylist`.
pub(super) fn parse_playlist(text: &str, base_url: &str) -> Result<ParsedPlaylist, String> {
    if !text.contains("#EXTM3U") {
        return Err("Playlist is missing #EXTM3U header".into());
    }
    if text.contains("#EXT-X-STREAM-INF:") {
        Ok(ParsedPlaylist::Master(parse_master(text, base_url)))
    } else {
        Ok(ParsedPlaylist::Media(parse_media(text, base_url)?))
    }
}

fn parse_master(text: &str, base_url: &str) -> MasterPlaylist {
    let mut renditions = Vec::new();
    let mut variants = Vec::new();
    let mut pending: Option<MasterVariant> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA:") {
            let attrs = parse_attributes(rest);
            let kind = attr_get(&attrs, "TYPE").unwrap_or_default().to_ascii_uppercase();
            if !kind.is_empty() {
                renditions.push(MediaRendition {
                    kind,
                    group_id: attr_get(&attrs, "GROUP-ID").unwrap_or_default(),
                    name: attr_get(&attrs, "NAME").unwrap_or_default(),
                    language: attr_get(&attrs, "LANGUAGE").unwrap_or_default(),
                    uri: attr_get(&attrs, "URI").map(|uri| resolve_url(base_url, &uri)),
                    is_default: attr_get(&attrs, "DEFAULT").is_some_and(|value| value.eq_ignore_ascii_case("YES")),
                });
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let attrs = parse_attributes(rest);
            let (width, height) = attr_get(&attrs, "RESOLUTION")
                .and_then(|value| parse_resolution(&value))
                .unwrap_or((0.0, 0.0));
            pending = Some(MasterVariant {
                uri: String::new(),
                bandwidth: attr_get(&attrs, "BANDWIDTH")
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(0.0),
                average_bandwidth: attr_get(&attrs, "AVERAGE-BANDWIDTH")
                    .and_then(|value| value.parse::<f64>().ok())
                    .unwrap_or(0.0),
                width,
                height,
                audio_group: attr_get(&attrs, "AUDIO"),
                subtitle_group: attr_get(&attrs, "SUBTITLES"),
            });
            continue;
        }
        if !line.starts_with('#') {
            if let Some(mut variant) = pending.take() {
                variant.uri = resolve_url(base_url, line);
                variants.push(variant);
            }
        }
    }
    MasterPlaylist { variants, renditions }
}

fn parse_media(text: &str, base_url: &str) -> Result<MediaPlaylist, String> {
    let mut target_duration = 6.0f64;
    let mut media_sequence = 0u64;
    let mut explicit_type: Option<PlaylistKind> = None;
    let mut ended = false;

    let mut current_key = SegmentKey::None;
    let mut current_map: Option<InitMap> = None;
    let mut pending_duration: Option<f64> = None;
    let mut pending_range: Option<(u64, u64)> = None;
    let mut last_byte_range_end: u64 = 0;
    let mut segments = Vec::new();
    let mut timeline_cursor = 0.0f64;
    let mut discontinuity = 0u64;
    let mut date: Option<f64> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXT-X-TARGETDURATION:") {
            if let Ok(value) = rest.trim().parse::<f64>() {
                target_duration = value.max(1.0);
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            if let Ok(value) = rest.trim().parse::<u64>() {
                media_sequence = value;
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-PLAYLIST-TYPE:") {
            match rest.trim().to_ascii_uppercase().as_str() {
                "VOD" => explicit_type = Some(PlaylistKind::Vod),
                "EVENT" => explicit_type = Some(PlaylistKind::Event),
                _ => {}
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-DISCONTINUITY-SEQUENCE:") {
            discontinuity = rest.trim().parse().unwrap_or(0);
        } else if line == "#EXT-X-DISCONTINUITY" {
            discontinuity = discontinuity.saturating_add(1);
            date = None;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-PROGRAM-DATE-TIME:") {
            date = parse_date_time(rest.trim());
        } else if line == "#EXT-X-ENDLIST" {
            ended = true;
        } else if let Some(rest) = line.strip_prefix("#EXT-X-KEY:") {
            current_key = parse_key(rest, base_url);
        } else if let Some(rest) = line.strip_prefix("#EXT-X-MAP:") {
            let attrs = parse_attributes(rest);
            if let Some(uri) = attr_get(&attrs, "URI") {
                let byte_range = attr_get(&attrs, "BYTERANGE").and_then(|value| parse_byte_range(&value, 0));
                current_map = Some(InitMap {
                    uri: resolve_url(base_url, &uri),
                    byte_range,
                    key: current_key.clone(),
                });
            }
        } else if let Some(rest) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            if let Some(range) = parse_byte_range(rest.trim(), last_byte_range_end) {
                last_byte_range_end = range.1.saturating_add(1);
                pending_range = Some(range);
            }
        } else if let Some(rest) = line.strip_prefix("#EXTINF:") {
            let duration_text = rest.split(',').next().unwrap_or("0").trim();
            if let Some(duration) = duration_text
                .parse::<f64>()
                .ok()
                .filter(|duration| duration.is_finite())
            {
                pending_duration = Some(duration.max(0.0));
            }
        } else if !line.starts_with('#') {
            let duration = pending_duration.take().unwrap_or(target_duration);
            // Every number must leave room for the one after it.
            let sequence = media_sequence
                .checked_add(segments.len() as u64)
                .filter(|&sequence| sequence < u64::MAX)
                .ok_or_else(|| "The segment numbers run out".to_string())?;
            let byte_range = pending_range.take();
            if byte_range.is_none() {
                last_byte_range_end = 0;
            }
            segments.push(MediaSegment {
                sequence,
                duration,
                start_time: timeline_cursor,
                uri: resolve_url(base_url, line),
                byte_range,
                key: current_key.clone(),
                init_map: current_map.clone(),
                discontinuity,
                date,
            });
            date = date.map(|date| date + duration);
            timeline_cursor += duration;
        }
    }

    let kind = match explicit_type {
        Some(kind) => kind,
        None if ended => PlaylistKind::Vod,
        None => PlaylistKind::Live,
    };
    Ok(MediaPlaylist {
        kind,
        target_duration,
        media_sequence,
        ended,
        segments,
        total_duration: timeline_cursor,
    })
}

fn parse_key(rest: &str, base_url: &str) -> SegmentKey {
    let attrs = parse_attributes(rest);
    let method = attr_get(&attrs, "METHOD").unwrap_or_default().to_ascii_uppercase();
    let key_format = attr_get(&attrs, "KEYFORMAT").unwrap_or_else(|| "identity".to_string());
    match method.as_str() {
        "" | "NONE" => SegmentKey::None,
        "AES-128" if key_format.eq_ignore_ascii_case("identity") => {
            let Some(uri) = attr_get(&attrs, "URI") else {
                return SegmentKey::Protected("AES-128 key missing URI".to_string());
            };
            if uri.starts_with("skd://") {
                return SegmentKey::Protected("FairPlay Streaming key is not supported".to_string());
            }
            // A wrong IV must not turn into the one counted from the segment number.
            let iv = match attr_get(&attrs, "IV").map(|value| parse_hex_iv(&value)) {
                Some(None) => return SegmentKey::Broken("The key's IV is not 128-bit hex".to_string()),
                told => told.flatten(),
            };
            SegmentKey::Aes128 {
                uri: resolve_url(base_url, &uri),
                iv,
            }
        }
        other => SegmentKey::Protected(format!(
            "Copy-protected HLS encryption ({other}, keyformat={key_format}) is not supported"
        )),
    }
}

/// Selects the best variant index given observed bandwidth (bps) and `AVPlayerItem` limits.
pub(super) fn choose_variant_index(
    variants: &[MasterVariant],
    observed_bps: Option<f64>,
    preferred_peak_bps: f64,
    max_width: f64,
    max_height: f64,
) -> Option<usize> {
    if variants.is_empty() {
        return None;
    }
    let mut candidates: Vec<usize> = (0..variants.len()).collect();
    if max_width > 0.0 || max_height > 0.0 {
        let within_resolution: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&index| {
                let variant = &variants[index];
                (max_width <= 0.0 || variant.width <= 0.0 || variant.width <= max_width + 0.5)
                    && (max_height <= 0.0 || variant.height <= 0.0 || variant.height <= max_height + 0.5)
            })
            .collect();
        if !within_resolution.is_empty() {
            candidates = within_resolution;
        }
    }
    if preferred_peak_bps > 0.0 {
        let within_peak: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&index| variants[index].bandwidth <= preferred_peak_bps)
            .collect();
        if within_peak.is_empty() {
            // Nothing is slow enough: the slowest comes nearest.
            candidates.sort_by(|&left, &right| variants[left].bandwidth.total_cmp(&variants[right].bandwidth));
            candidates.truncate(1);
        } else {
            candidates = within_peak;
        }
    }
    if let Some(measured) = observed_bps.filter(|value| value.is_finite() && *value > 0.0) {
        let budget = measured * 0.85;
        let fitting = candidates
            .iter()
            .copied()
            .filter(|&index| variants[index].bandwidth <= budget)
            .max_by(|&left, &right| variants[left].bandwidth.total_cmp(&variants[right].bandwidth));
        if let Some(chosen) = fitting {
            return Some(chosen);
        }
    }
    // Before any segment was timed the first one listed starts, as the playlist's author ordered.
    if observed_bps.is_none() {
        return candidates.first().copied();
    }
    // Every variant is faster than the line: take the slowest.
    candidates
        .into_iter()
        .min_by(|&left, &right| variants[left].bandwidth.total_cmp(&variants[right].bandwidth))
}

/// Decrypts an AES-128-CBC PKCS#7 padded HLS segment payload in place.
pub(super) fn decrypt_aes128_cbc(ciphertext: &[u8], key: &[u8], iv: [u8; 16]) -> Result<Vec<u8>, String> {
    if key.len() != 16 {
        return Err(format!("AES-128 key must be 16 bytes, got {}", key.len()));
    }
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(16) {
        return Err(format!(
            "AES-128-CBC segment length {} is not a positive multiple of 16",
            ciphertext.len()
        ));
    }
    let cipher = Aes128::new(GenericArray::from_slice(key));
    let mut plaintext = Vec::with_capacity(ciphertext.len());
    let mut previous = iv;
    for chunk in ciphertext.chunks_exact(16) {
        let mut block = [0u8; 16];
        block.copy_from_slice(chunk);
        cipher.decrypt_block(GenericArray::from_mut_slice(&mut block));
        for index in 0..16 {
            block[index] ^= previous[index];
        }
        previous.copy_from_slice(chunk);
        plaintext.extend_from_slice(&block);
    }
    let pad = *plaintext.last().unwrap_or(&0) as usize;
    if pad == 0 || pad > 16 || pad > plaintext.len() {
        return Err("Invalid PKCS#7 padding in AES-128 HLS segment".into());
    }
    if !plaintext[plaintext.len() - pad..]
        .iter()
        .all(|&byte| byte as usize == pad)
    {
        return Err("Corrupt PKCS#7 padding in AES-128 HLS segment".into());
    }
    plaintext.truncate(plaintext.len() - pad);
    Ok(plaintext)
}

/// Derives the default 128-bit big-endian IV from an HLS media sequence number per RFC 8216.
pub(super) fn sequence_iv(sequence: u64) -> [u8; 16] {
    let mut iv = [0u8; 16];
    iv[8..16].copy_from_slice(&sequence.to_be_bytes());
    iv
}

/// An ISO 8601 date and time, `2010-02-19T14:54:23.031+08:00`, as seconds since 1970.
fn parse_date_time(text: &str) -> Option<f64> {
    let (day, clock) = text.split_once(['T', 't'])?;
    let mut day = day.split('-').map(|part| part.parse::<i64>().ok());
    let (year, month, day) = (day.next()??, day.next()??, day.next()??);
    if !(0..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let zone_at = clock.find(['Z', 'z', '+', '-']).unwrap_or(clock.len());
    let (clock, zone) = clock.split_at(zone_at);
    let mut clock = clock.split(':').map(|part| part.parse::<f64>().ok());
    let (hour, minute, second) = (clock.next()??, clock.next()??, clock.next()??);
    let mut offset = 0.0;
    if let Some(sign) = zone.chars().next().filter(|&sign| sign == '+' || sign == '-') {
        let digits: String = zone.chars().filter(char::is_ascii_digit).take(4).collect();
        let hours: f64 = digits.get(..2)?.parse().ok()?;
        let minutes: f64 = digits
            .get(2..)
            .filter(|rest| !rest.is_empty())
            .map_or(Some(0.0), |rest| rest.parse().ok())?;
        offset = (hours * 60.0 + minutes) * if sign == '-' { -60.0 } else { 60.0 };
    }
    let seconds = days_from_civil(year, month, day) as f64 * 86_400.0 + hour * 3600.0 + minute * 60.0 + second;
    Some(seconds - offset).filter(|seconds| seconds.is_finite())
}

fn parse_hex_iv(text: &str) -> Option<[u8; 16]> {
    let text = text.trim();
    let hex = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if hex.is_empty() || hex.len() > 32 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u128::from_str_radix(hex, 16).ok().map(u128::to_be_bytes)
}

fn parse_byte_range(text: &str, default_offset: u64) -> Option<(u64, u64)> {
    let (length_text, offset_text) = match text.split_once('@') {
        Some((len_part, off_part)) => (len_part.trim(), Some(off_part.trim())),
        None => (text.trim(), None),
    };
    let length = length_text.parse::<u64>().ok()?;
    if length == 0 {
        return None;
    }
    let offset = match offset_text {
        Some(value) => value.parse::<u64>().ok()?,
        None => default_offset,
    };
    Some((offset, offset.checked_add(length - 1)?))
}

fn parse_resolution(text: &str) -> Option<(f64, f64)> {
    let (width, height) = text.split_once(['x', 'X'])?;
    Some((width.parse::<f64>().ok()?, height.parse::<f64>().ok()?))
}

fn parse_attributes(input: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    let bytes = input.as_bytes();
    let mut cursor = 0usize;
    while cursor < bytes.len() {
        while cursor < bytes.len() && (bytes[cursor] == b',' || bytes[cursor].is_ascii_whitespace()) {
            cursor += 1;
        }
        let key_start = cursor;
        while cursor < bytes.len() && bytes[cursor] != b'=' && bytes[cursor] != b',' {
            cursor += 1;
        }
        if cursor >= bytes.len() || bytes[cursor] != b'=' {
            break;
        }
        let key = input[key_start..cursor].trim().to_string();
        cursor += 1;
        let value = if cursor < bytes.len() && bytes[cursor] == b'"' {
            cursor += 1;
            let value_start = cursor;
            while cursor < bytes.len() && bytes[cursor] != b'"' {
                cursor += 1;
            }
            let text = input[value_start..cursor].to_string();
            if cursor < bytes.len() {
                cursor += 1;
            }
            text
        } else {
            let value_start = cursor;
            while cursor < bytes.len() && bytes[cursor] != b',' {
                cursor += 1;
            }
            input[value_start..cursor].trim().to_string()
        };
        pairs.push((key, value));
    }
    pairs
}

fn attr_get(pairs: &[(String, String)], name: &str) -> Option<String> {
    pairs
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
}
