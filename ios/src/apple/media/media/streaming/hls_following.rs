//! Following HLS playlists: fetching them, keeping their time line and choosing among them.
//!
//! Used by `super::hls_player`, the loader thread.
//!
//! Uses `super::{hls_playlist, http_source, segment_decode, session}`.
//!
//! Main parts, in order: a followed rendition, the stamps' clock, lining playlists up, fetching,
//! copy protection, then choosing the variant and the renditions.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use super::hls_playlist::{
    choose_variant_index, parse_playlist, MasterPlaylist, MediaPlaylist, MediaSegment, ParsedPlaylist, SegmentKey,
};
use super::http_source::{fetch_get, HttpError, MOST_TEXT_BYTES};
use super::mpeg_ts::near;
use super::segment_decode::{PROTECTED_CONTENT_ERROR, UNREADABLE_ERROR};
use super::session::Session;

/// The shortest and the longest wait between two looks at a live playlist.
const SHORTEST_RELOAD: f64 = 0.5;
const LONGEST_RELOAD: f64 = 30.0;

/// One media playlist being followed, and where loading stands in it.
pub(super) struct Rendition {
    pub(super) url: String,
    pub(super) playlist: MediaPlaylist,
    /// Sequence number of the next segment to fetch.
    pub(super) next: u64,
    pub(super) loaded: Instant,
    /// The last reload brought nothing new, so the next one comes sooner.
    pub(super) unchanged: bool,
}

impl Rendition {
    pub(super) fn new(url: String, playlist: MediaPlaylist) -> Rendition {
        Rendition {
            url,
            next: playlist.media_sequence,
            playlist,
            loaded: Instant::now(),
            unchanged: false,
        }
    }

    pub(super) fn next_segment(&self) -> Option<&MediaSegment> {
        self.playlist
            .segments
            .iter()
            .find(|segment| segment.sequence >= self.next)
    }

    /// The sequence number of the segment that covers `seconds`.
    pub(super) fn sequence_at(&self, seconds: f64) -> u64 {
        let segments = &self.playlist.segments;
        segments
            .iter()
            .find(|segment| seconds < segment.start_time + segment.duration)
            .or_else(|| segments.last())
            .map_or(self.playlist.media_sequence, |segment| segment.sequence)
    }

    pub(super) fn due(&self) -> bool {
        let target = if self.unchanged {
            self.playlist.target_duration * 0.5
        } else {
            self.playlist.target_duration
        };
        self.loaded.elapsed().as_secs_f64() >= target.clamp(SHORTEST_RELOAD, LONGEST_RELOAD)
    }

    pub(super) fn reload(&mut self, session: &Arc<Session>) -> Result<(), HttpError> {
        self.loaded = Instant::now();
        let mut fresh = fetch_rendition(session, &self.url)?.playlist;
        align(&mut fresh, &self.playlist);
        let newest = |playlist: &MediaPlaylist| playlist.segments.last().map(|segment| segment.sequence);
        self.unchanged = newest(&fresh) == newest(&self.playlist) && fresh.ended == self.playlist.ended;
        self.playlist = fresh;
        Ok(())
    }
}

/// Where the stamps of the pictures lie on the time line, between each two breaks in them.
#[derive(Default)]
pub(super) struct StampClock {
    /// For each discontinuity: a stamp and the time it stands for, from the newest segment.
    anchors: HashMap<u64, (f64, f64)>,
    newest: Option<(f64, f64)>,
}

impl StampClock {
    /// A segment's first stamp stands for the time `time`.
    pub(super) fn set(&mut self, discontinuity: u64, stamp: f64, time: f64) {
        self.anchors.insert(discontinuity, (stamp, time));
        self.newest = Some((stamp, time));
    }

    /// The time `stamp` stands for, once the pictures have told.
    pub(super) fn time_of(&self, discontinuity: u64, stamp: f64) -> Option<f64> {
        let &(known, time) = self.anchors.get(&discontinuity)?;
        Some(time + near(stamp, known) - known)
    }

    /// The same, or by the newest segment when this stretch was never loaded.
    pub(super) fn guess_time_of(&self, discontinuity: u64, stamp: f64) -> Option<f64> {
        self.time_of(discontinuity, stamp)
            .or_else(|| self.newest.map(|(known, time)| time + near(stamp, known) - known))
    }
}

/// Moves `playlist` onto the time line of `reference`, an earlier window of it or another variant
/// of it: program dates say where, else the same sequence number starts at the same time.
pub(super) fn align(playlist: &mut MediaPlaylist, reference: &MediaPlaylist) {
    let offset = by_date(playlist, reference)
        .or_else(|| by_number(playlist, reference))
        .unwrap_or_else(|| {
            // With no segment in common the new window follows the old one.
            let follows = playlist
                .segments
                .first()
                .zip(reference.segments.last())
                .is_some_and(|(first, last)| first.sequence > last.sequence);
            if follows {
                end_of(reference) - start_of(playlist)
            } else {
                0.0
            }
        });
    shift(playlist, offset);
}

/// Moves another rendition (sound, subtitles) onto the pictures' time line. Its sequence numbers
/// need not be related to theirs.
pub(super) fn align_rendition(playlist: &mut MediaPlaylist, video: &MediaPlaylist) {
    let offset = by_date(playlist, video)
        .or_else(|| by_break(playlist, video))
        .unwrap_or_else(|| {
            // Whole films begin together; live windows end together.
            if playlist.ended && video.ended {
                start_of(video) - start_of(playlist)
            } else {
                end_of(video) - end_of(playlist)
            }
        });
    shift(playlist, offset);
}

fn start_of(playlist: &MediaPlaylist) -> f64 {
    playlist.segments.first().map_or(0.0, |segment| segment.start_time)
}

fn end_of(playlist: &MediaPlaylist) -> f64 {
    playlist
        .segments
        .last()
        .map_or(0.0, |segment| segment.start_time + segment.duration)
}

fn shift(playlist: &mut MediaPlaylist, offset: f64) {
    for segment in &mut playlist.segments {
        segment.start_time += offset;
    }
}

fn by_date(playlist: &MediaPlaylist, reference: &MediaPlaylist) -> Option<f64> {
    let (date, start) = playlist
        .segments
        .iter()
        .find_map(|segment| Some((segment.date?, segment.start_time)))?;
    let (known, place) = reference
        .segments
        .iter()
        .find_map(|segment| Some((segment.date?, segment.start_time)))?;
    Some(place + (date - known) - start)
}

fn by_number(playlist: &MediaPlaylist, reference: &MediaPlaylist) -> Option<f64> {
    playlist.segments.iter().find_map(|segment| {
        reference
            .segments
            .iter()
            .find(|other| other.sequence == segment.sequence)
            .map(|other| other.start_time - segment.start_time)
    })
}

/// The first break both playlists show is at the same time in both.
fn by_break(playlist: &MediaPlaylist, reference: &MediaPlaylist) -> Option<f64> {
    let breaks = |list: &MediaPlaylist| -> Vec<(u64, f64)> {
        list.segments
            .windows(2)
            .filter(|pair| pair[0].discontinuity != pair[1].discontinuity)
            .map(|pair| (pair[1].discontinuity, pair[1].start_time))
            .collect()
    };
    let known = breaks(reference);
    breaks(playlist).into_iter().find_map(|(number, start)| {
        known
            .iter()
            .find(|(other, _)| *other == number)
            .map(|(_, place)| place - start)
    })
}

/// The error for a playlist that can't be read.
pub(super) fn unreadable(reason: impl Into<String>, uri: &str) -> HttpError {
    HttpError::av_error(UNREADABLE_ERROR, reason, uri)
}

/// Fetches playlist text, counting the request.
pub(super) fn fetch_playlist(session: &Arc<Session>, url: &str) -> Result<(String, String), HttpError> {
    session.security.check(url, false)?;
    let fetched = fetch_get(url, None, MOST_TEXT_BYTES)?;
    session.security.note(&fetched.url);
    session.lock().metrics.record(
        fetched.body.len() as u64,
        fetched.transfer_seconds,
        &fetched.server_host,
        None,
    );
    Ok((String::from_utf8_lossy(&fetched.body).into_owned(), fetched.url))
}

/// Fetches a media playlist and starts following it.
pub(super) fn fetch_rendition(session: &Arc<Session>, url: &str) -> Result<Rendition, HttpError> {
    let (text, final_url) = fetch_playlist(session, url)?;
    match parse_playlist(&text, &final_url).map_err(|reason| unreadable(reason, &final_url))? {
        ParsedPlaylist::Media(playlist) => Ok(Rendition::new(final_url, playlist)),
        ParsedPlaylist::Master(_) => Err(unreadable("A playlist of playlists inside another", &final_url)),
    }
}

/// Copy protection (FairPlay and the like) fails the video, as on a phone without the licence.
pub(super) fn check_protection(playlist: &MediaPlaylist, url: &str) -> Result<(), HttpError> {
    let protected = playlist.segments.iter().find_map(|segment| match &segment.key {
        SegmentKey::Protected(reason) => Some(reason.clone()),
        _ => None,
    });
    protected.map_or(Ok(()), |reason| {
        Err(HttpError::av_error(PROTECTED_CONTENT_ERROR, reason, url))
    })
}

/// The variant the measured speed and the program's limits allow.
pub(super) fn pick_variant(session: &Arc<Session>, master: &MasterPlaylist) -> Option<usize> {
    let (speed, preferences) = {
        let shared = session.lock();
        (shared.metrics.media_bitrate, shared.preferences)
    };
    choose_variant_index(
        &master.variants,
        (speed > 0.0).then_some(speed),
        preferences.peak_bitrate,
        preferences.max_resolution.width,
        preferences.max_resolution.height,
    )
}

/// The rendition of `group` that stands for the one at `uri`, which another group may hold: the
/// one of the same name, else of the same language, else `uri` itself.
pub(super) fn same_in_group(master: &MasterPlaylist, kind: &str, group: Option<&str>, uri: String) -> String {
    let of_kind = || master.renditions.iter().filter(move |rendition| rendition.kind == kind);
    let here = || of_kind().filter(move |rendition| Some(rendition.group_id.as_str()) == group);
    if here().any(|rendition| rendition.uri.as_deref() == Some(uri.as_str())) {
        return uri;
    }
    let Some(chosen) = of_kind().find(|rendition| rendition.uri.as_deref() == Some(uri.as_str())) else {
        return uri;
    };
    here()
        .find(|rendition| rendition.name == chosen.name)
        .or_else(|| here().find(|rendition| !chosen.language.is_empty() && rendition.language == chosen.language))
        .and_then(|rendition| rendition.uri.clone())
        .unwrap_or(uri)
}

/// The playlist of the default rendition of `kind` in `group`, else of the group's first one.
pub(super) fn default_rendition(master: &MasterPlaylist, kind: &str, group: Option<&str>) -> Option<String> {
    let group = group?;
    let in_group = || {
        master
            .renditions
            .iter()
            .filter(move |rendition| rendition.kind == kind && rendition.group_id == group)
    };
    in_group()
        .find(|rendition| rendition.is_default)
        .or_else(|| in_group().next())
        .and_then(|rendition| rendition.uri.clone())
}
