//! Fetching one HLS segment: its bytes, its key, its start-up box, and taking it apart.
//!
//! Used by `super::hls_player`. All requests go through `super::http_source::fetch_get` (and so
//! through `media::web`). Uses `super::{fmp4, hls_playlist, mpeg_ts}` and the subtitle parser.
//!
//! Main parts, in order: `SegmentStore`, `fetch_segment` with its decrypting and demuxing, packed
//! audio, and WebVTT segments with their `X-TIMESTAMP-MAP`.

use std::collections::HashMap;
use std::sync::Arc;

use super::fmp4::{self, Fmp4Init};
use super::hls_playlist::{decrypt_aes128_cbc, sequence_iv, MediaSegment, SegmentKey};
use super::http_source::{fetch_get, HttpError, HttpFetch, MOST_KEY_BYTES, MOST_SEGMENT_BYTES, MOST_TEXT_BYTES};
use super::mpeg_ts::{self, DemuxedSegment};
use super::transport_security::TransportSecurity;
use crate::apple::media::media::legible_parse::{parse_webvtt, SubtitleCue};

/// AVFoundation's "content is protected" error.
pub(super) const PROTECTED_CONTENT_ERROR: isize = -11835;
/// AVFoundation's "failed to parse" error.
pub(super) const UNREADABLE_ERROR: isize = -11853;
/// Ticks a second of MPEG-TS time stamps.
const STAMPS_PER_SECOND: f64 = 90_000.0;

/// Where a start-up box lies, and the key and IV that open it.
type StartPlace = (String, Option<(u64, u64)>, Option<(String, Option<[u8; 16]>)>);

/// Keys and start-up boxes already fetched, and what may be fetched.
#[derive(Default)]
pub(super) struct SegmentStore {
    keys: HashMap<String, Vec<u8>>,
    starts: HashMap<StartPlace, Fmp4Init>,
    pub(super) security: Arc<TransportSecurity>,
}

impl SegmentStore {
    /// An empty store that fetches only what `security` allows.
    pub(super) fn allowing(security: Arc<TransportSecurity>) -> SegmentStore {
        SegmentStore {
            security,
            ..SegmentStore::default()
        }
    }
}

/// A segment taken apart, with what fetching it cost.
pub(super) struct FetchedSegment {
    pub(super) demuxed: DemuxedSegment,
    pub(super) bytes: u64,
    pub(super) seconds: f64,
    pub(super) host: String,
}

/// Fetches `segment`, undoes its AES-128 encryption and takes it apart.
pub(super) fn fetch_segment(segment: &MediaSegment, store: &mut SegmentStore) -> Result<FetchedSegment, HttpError> {
    if let SegmentKey::Protected(reason) = &segment.key {
        return Err(HttpError::av_error(
            PROTECTED_CONTENT_ERROR,
            reason.clone(),
            &segment.uri,
        ));
    }
    if let SegmentKey::Broken(reason) = &segment.key {
        return Err(unreadable(reason.clone(), &segment.uri));
    }
    let fetched = fetch_part(&segment.uri, segment.byte_range, MOST_SEGMENT_BYTES, store)?;
    let bytes = fetched.body.len() as u64;
    let (seconds, host) = (fetched.transfer_seconds, fetched.server_host);
    let payload = match &segment.key {
        SegmentKey::Aes128 { uri, iv } => {
            let key = key_at(uri, store)?;
            let iv = iv.unwrap_or_else(|| sequence_iv(segment.sequence));
            decrypt_aes128_cbc(&fetched.body, &key, iv).map_err(|reason| unreadable(reason, &segment.uri))?
        }
        _ => fetched.body,
    };
    let demuxed = if segment.init_map.is_some() {
        let start = start_of(segment, store)?;
        fmp4::parse_media_fragment(&start, &payload).map_err(|reason| unreadable(reason, &segment.uri))?
    } else if mpeg_ts::looks_like_mpeg_ts(&payload) {
        mpeg_ts::demux_mpeg_ts(&payload)
    } else if let Some(sound) = mpeg_ts::demux_packed_audio(&payload) {
        sound
    } else {
        let start = fmp4::parse_init_segment(&payload).map_err(|reason| unreadable(reason, &segment.uri))?;
        fmp4::parse_media_fragment(&start, &payload).map_err(|reason| unreadable(reason, &segment.uri))?
    };
    if demuxed.video_packets.is_empty() && demuxed.audio_packets.is_empty() {
        return Err(unreadable("The segment holds no video or sound", &segment.uri));
    }
    Ok(FetchedSegment {
        demuxed,
        bytes,
        seconds,
        host,
    })
}

fn unreadable(reason: impl Into<String>, uri: &str) -> HttpError {
    HttpError::av_error(UNREADABLE_ERROR, reason, uri)
}

/// A file or the `range` of it; a server that sends the whole file for a range is cut down to it.
fn fetch_part(uri: &str, range: Option<(u64, u64)>, most: u64, store: &SegmentStore) -> Result<HttpFetch, HttpError> {
    store.security.check(uri, false)?;
    let mut fetched = fetch_get(uri, range, most)?;
    if let Some((first, last)) = range {
        if fetched.status == 200 {
            if last >= fetched.body.len() as u64 {
                return Err(unreadable("The file ends before the part it was to hold", uri));
            }
            fetched.body = fetched.body[first as usize..=last as usize].to_vec();
        }
    }
    Ok(fetched)
}

fn key_at(uri: &str, store: &mut SegmentStore) -> Result<Vec<u8>, HttpError> {
    if let Some(key) = store.keys.get(uri) {
        return Ok(key.clone());
    }
    store.security.check(uri, true)?;
    let key = fetch_get(uri, None, MOST_KEY_BYTES)?.body;
    store.keys.insert(uri.to_string(), key.clone());
    Ok(key)
}

/// The `EXT-X-MAP` box of a fragmented MP4 segment, decrypted when only that makes it readable.
fn start_of(segment: &MediaSegment, store: &mut SegmentStore) -> Result<Fmp4Init, HttpError> {
    let Some(map) = &segment.init_map else {
        return Err(unreadable("The segment has no start-up box", &segment.uri));
    };
    let secret = match &map.key {
        SegmentKey::Aes128 { uri, iv } => Some((uri.clone(), *iv)),
        _ => None,
    };
    let place = (map.uri.clone(), map.byte_range, secret);
    if let Some(start) = store.starts.get(&place) {
        return Ok(start.clone());
    }
    let body = fetch_part(&map.uri, map.byte_range, MOST_SEGMENT_BYTES, store)?.body;
    let start = match (fmp4::parse_init_segment(&body), &map.key) {
        (Ok(start), _) => start,
        (Err(_), SegmentKey::Aes128 { uri, iv: Some(iv) }) => {
            let key = key_at(uri, store)?;
            let clear = decrypt_aes128_cbc(&body, &key, *iv).map_err(|reason| unreadable(reason, &map.uri))?;
            fmp4::parse_init_segment(&clear).map_err(|reason| unreadable(reason, &map.uri))?
        }
        (Err(reason), _) => return Err(unreadable(reason, &map.uri)),
    };
    store.starts.insert(place, start.clone());
    Ok(start)
}

/// Fetches one WebVTT file and gives its cues on the video's time line.
///
/// `time_of` turns an MPEG-TS time stamp, in seconds, into time line seconds, once that is known.
pub(super) fn fetch_cues(
    uri: &str,
    range: Option<(u64, u64)>,
    time_of: &dyn Fn(f64) -> Option<f64>,
    store: &SegmentStore,
) -> Result<Vec<SubtitleCue>, HttpError> {
    let fetched = fetch_part(uri, range, MOST_TEXT_BYTES, store)?;
    let text = String::from_utf8_lossy(&fetched.body);
    let mut cues = parse_webvtt(&text);
    let mapped =
        timestamp_map(&text).and_then(|(stamp, local)| Some(time_of(stamp as f64 / STAMPS_PER_SECOND)? - local));
    if let Some(shift) = mapped {
        for cue in &mut cues {
            cue.start_seconds += shift;
            cue.end_seconds += shift;
        }
    }
    Ok(cues)
}

/// `X-TIMESTAMP-MAP=MPEGTS:<stamp>,LOCAL:<cue time>` as `(stamp, seconds)`.
fn timestamp_map(text: &str) -> Option<(u64, f64)> {
    let line = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("X-TIMESTAMP-MAP="))?;
    let mut stamp = None;
    let mut local = None;
    for part in line.split(',') {
        if let Some(value) = part.trim().strip_prefix("MPEGTS:") {
            stamp = value.parse::<u64>().ok();
        } else if let Some(value) = part.trim().strip_prefix("LOCAL:") {
            local = value.split(':').try_fold(0.0, |total, field| {
                field.parse::<f64>().ok().map(|field| total * 60.0 + field)
            });
        }
    }
    Some((stamp?, local?))
}
