//! The subtitles of one HLS video, fetched near the picture and kept within a bound.
//!
//! They are a playlist of WebVTT pieces, or one file for the whole video.
//!
//! Used by `super::hls_player`, the loader thread. Uses `super::{hls_following, hls_playlist,
//! segment_decode, session, transfer}`.
//!
//! Main parts, in order: `Subtitles`, loading a piece, and adding cues to what the session keeps.

use std::sync::Arc;

use super::hls_following::{align_rendition, fetch_playlist, Rendition, StampClock};
use super::hls_playlist::{parse_playlist, MediaPlaylist, ParsedPlaylist};
use super::segment_decode::{fetch_cues, SegmentStore};
use super::session::{on_main, Session};
use super::transfer;
use crate::apple::media::media::legible_parse::SubtitleCue;

/// The most cue text kept for one video.
const MOST_CUE_BYTES: usize = 8 << 20;
/// What a cue costs besides its text.
const CUE_BYTES: usize = 64;
/// How far ahead of the picture subtitle segments are fetched, in seconds.
const CUES_AHEAD_SECONDS: f64 = 60.0;
/// Cues starting this close together with the same words are one cue.
const SAME_START: f64 = 0.001;

/// Which jump and which pick something was fetched for.
pub(super) type Generation = (u64, u64);

enum State {
    /// The address has not been read yet.
    Unread,
    Pieces(Rendition),
    /// One file for the whole video, still to be fetched.
    Whole(String),
    /// Nothing more to fetch: the file is in, or it can't be had.
    Done,
}

/// The chosen subtitle rendition.
pub(super) struct Subtitles {
    pub(super) url: String,
    state: State,
}

impl Subtitles {
    pub(super) fn new(url: String) -> Subtitles {
        Subtitles {
            url,
            state: State::Unread,
        }
    }

    /// Fetches again from `target` after a jump: cues there may be gone or were never fetched.
    pub(super) fn seek(&mut self, target: f64) {
        if let State::Pieces(rendition) = &mut self.state {
            rendition.next = rendition.sequence_at(target);
        }
    }

    /// Reads the playlist, or fetches at most one piece that lies near the picture.
    pub(super) fn load(
        &mut self,
        session: &Arc<Session>,
        video: &MediaPlaylist,
        clock: &StampClock,
        store: &SegmentStore,
    ) {
        let (position, video_start, video_end, generation) = {
            let shared = session.lock();
            (
                shared.position,
                shared.buffered_start,
                shared.buffered_end,
                (shared.seek_serial, shared.picks),
            )
        };
        match &mut self.state {
            State::Done => {}
            State::Unread => self.state = read(session, &self.url, video, position),
            State::Whole(url) => {
                // The pictures say where the file's stamps lie.
                if video_end <= video_start {
                    return;
                }
                let stretch = video.segments.first().map_or(0, |segment| segment.discontinuity);
                match fetch_cues(url, None, &|stamp| clock.guess_time_of(stretch, stamp), store) {
                    Ok(cues) => add_cues(session, cues, generation),
                    Err(error) => transfer::report_error(session, &error),
                }
                self.state = State::Done;
            }
            State::Pieces(rendition) => {
                if !rendition.playlist.ended && rendition.due() {
                    if let Err(error) = rendition.reload(session) {
                        transfer::report_error(session, &error);
                    }
                }
                rendition.next = rendition.next.max(rendition.playlist.media_sequence);
                let Some(segment) = rendition
                    .next_segment()
                    .filter(|segment| segment.start_time < position + CUES_AHEAD_SECONDS)
                    .cloned()
                else {
                    return;
                };
                let stretch = segment.discontinuity;
                // Not until the pictures of this stretch, or past this place, have been loaded.
                if clock.time_of(stretch, 0.0).is_none() && segment.start_time >= video_end {
                    return;
                }
                rendition.next = segment.sequence + 1;
                let lies = |stamp| clock.guess_time_of(stretch, stamp);
                match fetch_cues(&segment.uri, segment.byte_range, &lies, store) {
                    Ok(cues) => add_cues(session, cues, generation),
                    Err(error) => transfer::report_error(session, &error),
                }
            }
        }
    }
}

fn read(session: &Arc<Session>, url: &str, video: &MediaPlaylist, position: f64) -> State {
    let (text, final_url) = match fetch_playlist(session, url) {
        Ok(fetched) => fetched,
        Err(error) => {
            transfer::report_error(session, &error);
            return State::Done;
        }
    };
    if !text.contains("#EXTINF") {
        // A single subtitle file instead of a playlist.
        return State::Whole(final_url);
    }
    match parse_playlist(&text, &final_url) {
        Ok(ParsedPlaylist::Media(mut playlist)) => {
            align_rendition(&mut playlist, video);
            let mut rendition = Rendition::new(final_url, playlist);
            rendition.next = rendition.sequence_at(position);
            State::Pieces(rendition)
        }
        _ => State::Done,
    }
}

/// Adds new cues in time order, drops what can't be shown again, and lets the outputs know.
///
/// Cues fetched before a jump or another pick are thrown away.
fn add_cues(session: &Arc<Session>, cues: Vec<SubtitleCue>, generation: Generation) {
    {
        let mut shared = session.lock();
        if (shared.seek_serial, shared.picks) != generation {
            return;
        }
        for cue in cues {
            // A cue that crosses a segment border comes in both segments.
            let from = shared
                .cues
                .partition_point(|old| old.start_seconds < cue.start_seconds - SAME_START);
            let near = shared.cues[from..]
                .iter()
                .take_while(|old| old.start_seconds < cue.start_seconds + SAME_START);
            let (count, known) = near.fold((0, false), |(count, known), old| {
                (count + 1, known || old.text == cue.text)
            });
            if !known {
                shared.cues.insert(from + count, cue);
            }
        }
        // A live window that moved on can't be jumped back into.
        let first = shared.seekable.0;
        shared.cues.retain(|cue| cue.end_seconds > first);
        let mut bytes: usize = shared.cues.iter().map(|cue| cue.text.len() + CUE_BYTES).sum();
        let mut dropped = 0;
        while bytes > MOST_CUE_BYTES {
            bytes -= shared.cues[dropped].text.len() + CUE_BYTES;
            dropped += 1;
        }
        shared.cues.drain(..dropped);
    }
    publish(session);
}

/// Tells the main thread the cues changed, once for all the changes it has not seen yet.
pub(super) fn publish(session: &Arc<Session>) {
    let waiting = std::mem::replace(&mut session.lock().cues_posted, true);
    if !waiting {
        on_main(session, super::cues_changed);
    }
}
