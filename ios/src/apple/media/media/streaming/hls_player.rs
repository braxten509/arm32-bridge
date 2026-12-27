//! The loader thread of one HLS video: playlists, segments, the chosen variant and renditions.
//!
//! Used by `super` (one thread per remote `.m3u8` item). Uses `super::{hls_following, hls_playlist,
//! hls_subtitles, segment_decode, session, transfer, http_source}`. It only fetches and takes apart;
//! `super::presenter` unpacks.
//!
//! Times: every segment is placed on one time line that keeps running across live reloads and
//! variant switches. Separate sound and subtitles are placed by dates, breaks and time stamps.
//!
//! Main parts, in order: `Loader`, `run` and opening, the loading turns, and segments. Playlist
//! fetching and choosing is in `super::hls_following`, subtitles in `super::hls_subtitles`.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::hls_following::{
    align, align_rendition, check_protection, default_rendition, fetch_playlist, fetch_rendition, pick_variant,
    same_in_group, unreadable, Rendition, StampClock,
};
use super::hls_playlist::{parse_playlist, MasterPlaylist, MediaSegment, ParsedPlaylist, PlaylistKind};
use super::hls_subtitles::{self, Subtitles};
use super::http_source::HttpError;
use super::mpeg_ts::DemuxedSegment;
use super::segment_decode::{fetch_segment, SegmentStore, PROTECTED_CONTENT_ERROR};
use super::session::{on_main, AudioUnit, Session, VideoUnit};
use super::transfer;
use crate::apple::graphics::geometry::Size;
use crate::apple::media::video_toolbox::decoder::CodecConfig;

/// Tries for one segment before the video fails.
const SEGMENT_TRIES: u32 = 3;
/// How long the loader sleeps when it has nothing to do.
const IDLE_REST: Duration = Duration::from_millis(250);
/// How long it waits before trying a failed segment again.
const RETRY_REST: Duration = Duration::from_millis(500);
/// A live stream starts this many segments before the newest one.
const LIVE_EDGE_SEGMENTS: usize = 3;

/// The loader's own state.
struct Loader {
    session: Arc<Session>,
    master: Option<MasterPlaylist>,
    /// Address of the first playlist, which relative picks are read against.
    base: String,
    variant: usize,
    video: Rendition,
    picks: u64,
    /// A separate sound rendition; `None` when sound comes with the pictures.
    audio: Option<Rendition>,
    /// Where the separate sound reaches, in seconds.
    audio_end: f64,
    subtitles: Option<Subtitles>,
    store: SegmentStore,
    serial: u64,
    failures: u32,
    /// Turns time stamps into time line seconds, for separate sound and the subtitle time map.
    clock: StampClock,
    /// Muxed sound before this time is left out once, where separate sound already reached it.
    sound_floor: Option<f64>,
    /// Log the next segment as a new access log entry.
    log_next: bool,
}

/// Loads the video of `session` until the session stops.
pub(super) fn run(session: Arc<Session>) {
    let began = Instant::now();
    match Loader::open(&session) {
        Ok(mut loader) => {
            session.lock().metrics.startup_time = began.elapsed().as_secs_f64();
            on_main(&session, super::item_ready);
            while !session.stopped() && loader.turn() {}
        }
        Err(error) => transfer::fail(&session, error),
    }
}

impl Loader {
    fn open(session: &Arc<Session>) -> Result<Loader, HttpError> {
        let (text, url) = fetch_playlist(session, &session.url)?;
        let base = url.clone();
        let (master, variant, video) = match parse_playlist(&text, &url).map_err(|reason| unreadable(reason, &url))? {
            ParsedPlaylist::Media(playlist) => (None, 0, Rendition::new(url, playlist)),
            ParsedPlaylist::Master(master) => {
                let variant =
                    pick_variant(session, &master).ok_or_else(|| unreadable("The playlist has no variants", &url))?;
                let address = master.variants[variant].uri.clone();
                let video = fetch_rendition(session, &address)?;
                (Some(master), variant, video)
            }
        };
        check_protection(&video.playlist, &video.url)?;
        let mut loader = Loader {
            session: Arc::clone(session),
            master,
            base,
            variant,
            video,
            picks: session.lock().picks,
            audio: None,
            audio_end: 0.0,
            subtitles: None,
            store: SegmentStore::allowing(Arc::clone(&session.security)),
            serial: 0,
            failures: 0,
            clock: StampClock::default(),
            sound_floor: None,
            log_next: true,
        };
        loader.publish_shape();
        let start = loader.start_time();
        {
            let mut shared = session.lock();
            // A jump the game asked for while the playlists loaded wins.
            if shared.seek_serial == 0 {
                shared.position = start;
                shared.seek_target = start;
                shared.buffered_start = start;
                shared.buffered_end = start;
            }
            shared.ready = true;
        }
        loader.choose_renditions()?;
        loader.seek_cursors(session.lock().seek_target);
        loader.serial = session.lock().seek_serial;
        Ok(loader)
    }

    /// One step of loading; `false` once the video failed.
    fn turn(&mut self) -> bool {
        self.follow_jumps();
        self.reload_live();
        if let Some(subtitles) = &mut self.subtitles {
            subtitles.load(&self.session, &self.video.playlist, &self.clock, &self.store);
        }
        let (wanted, video_end) = {
            let shared = self.session.lock();
            (shared.wants_more(), shared.buffered_end)
        };
        // A separate sound rendition is kept level with the pictures.
        if self.audio.is_some() && self.audio_end < video_end && self.load_audio_segment() {
            return !self.session.lock().failed;
        }
        if !wanted {
            self.session.rest(IDLE_REST);
            return true;
        }
        // A live window moves on; segments that left it are skipped.
        self.video.next = self.video.next.max(self.video.playlist.media_sequence);
        let Some(segment) = self.video.next_segment().cloned() else {
            if self.video.playlist.ended {
                self.finish_timeline();
            }
            self.session.rest(IDLE_REST);
            return true;
        };
        self.load_video_segment(&segment);
        !self.session.lock().failed
    }

    /// Starts over at the new place after a seek or a change of rendition.
    fn follow_jumps(&mut self) {
        let (serial, target, picks) = {
            let shared = self.session.lock();
            (shared.seek_serial, shared.seek_target, shared.picks)
        };
        if picks != self.picks {
            self.picks = picks;
            if let Err(error) = self.choose_renditions() {
                transfer::report_error(&self.session, &error);
            }
        }
        if serial == self.serial {
            return;
        }
        self.serial = serial;
        self.seek_cursors(target);
        self.log_next = true;
    }

    fn seek_cursors(&mut self, target: f64) {
        self.video.next = self.video.sequence_at(target);
        if let Some(audio) = &mut self.audio {
            audio.next = audio.sequence_at(target);
        }
        if let Some(subtitles) = &mut self.subtitles {
            subtitles.seek(target);
        }
        self.audio_end = target;
        self.sound_floor = None;
    }

    /// Opens or drops the sound and subtitle playlists as the variant and the game's picks say.
    fn choose_renditions(&mut self) -> Result<(), HttpError> {
        let (audio_choice, subtitle_choice) = {
            let shared = self.session.lock();
            (shared.audio_choice.clone(), shared.subtitle_choice.clone())
        };
        // The app's own pick holds in another variant's group too.
        let picked = |uri: &str, kind: &str| {
            let uri = self.absolute(uri);
            match &self.master {
                Some(master) => {
                    let variant = &master.variants[self.variant];
                    let group = if kind == "AUDIO" {
                        &variant.audio_group
                    } else {
                        &variant.subtitle_group
                    };
                    same_in_group(master, kind, group.as_deref(), uri)
                }
                None => uri,
            }
        };
        let audio_uri = match (&audio_choice, &self.master) {
            (Some(choice), _) if choice.off => None,
            (Some(choice), _) => choice.uri.as_deref().map(|uri| picked(uri, "AUDIO")),
            (None, Some(master)) => {
                default_rendition(master, "AUDIO", master.variants[self.variant].audio_group.as_deref())
            }
            (None, None) => None,
        };
        let subtitle_uri = match (&subtitle_choice, &self.master) {
            (Some(choice), _) if choice.off => None,
            (Some(choice), _) => choice.uri.as_deref().map(|uri| picked(uri, "SUBTITLES")),
            (None, Some(master)) => default_rendition(
                master,
                "SUBTITLES",
                master.variants[self.variant].subtitle_group.as_deref(),
            ),
            (None, None) => None,
        };
        match audio_uri {
            None => self.audio = None,
            Some(uri) if self.audio.as_ref().is_some_and(|audio| audio.url == uri) => {}
            Some(uri) => {
                let mut audio = fetch_rendition(&self.session, &uri)?;
                check_protection(&audio.playlist, &audio.url)?;
                align_rendition(&mut audio.playlist, &self.video.playlist);
                audio.next = audio.sequence_at(self.audio_end);
                self.audio = Some(audio);
            }
        }
        if self.subtitles.as_ref().map(|subtitles| &subtitles.url) != subtitle_uri.as_ref() {
            self.subtitles = subtitle_uri.map(Subtitles::new);
            self.session.lock().cues.clear();
            hls_subtitles::publish(&self.session);
        }
        Ok(())
    }

    fn absolute(&self, uri: &str) -> String {
        super::http_source::resolve_url(&self.base, uri)
    }

    fn start_time(&self) -> f64 {
        let segments = &self.video.playlist.segments;
        if self.video.playlist.kind != PlaylistKind::Live || self.video.playlist.ended {
            return segments.first().map_or(0.0, |segment| segment.start_time);
        }
        let index = segments.len().saturating_sub(LIVE_EDGE_SEGMENTS);
        segments.get(index).map_or(0.0, |segment| segment.start_time)
    }

    /// Tells the session the length, the part that can be jumped to, the size and the bit rates.
    fn publish_shape(&self) {
        let playlist = &self.video.playlist;
        let first = playlist.segments.first().map_or(0.0, |segment| segment.start_time);
        let variant = self.master.as_ref().map(|master| &master.variants[self.variant]);
        let mut shared = self.session.lock();
        shared.duration = playlist.ended.then_some(first + playlist.total_duration);
        shared.seekable = (first, playlist.total_duration);
        shared.metrics.playback_type = match playlist.kind {
            PlaylistKind::Vod => "VOD",
            PlaylistKind::Event => "EVENT",
            PlaylistKind::Live => "LIVE",
        };
        if let Some(variant) = variant {
            shared.metrics.indicated_bitrate = variant.bandwidth;
            shared.metrics.indicated_average_bitrate = variant.average_bandwidth;
            if variant.width > 0.0 && variant.height > 0.0 {
                shared.size = Size {
                    width: variant.width,
                    height: variant.height,
                };
            }
        }
    }

    /// Fetches live playlists again once their target duration passed.
    fn reload_live(&mut self) {
        let active = {
            let shared = self.session.lock();
            shared.playing || shared.preferences.live_while_paused || shared.buffered_end <= shared.position
        };
        if !active || self.video.playlist.ended || !self.video.due() {
            return;
        }
        match self.video.reload(&self.session) {
            Ok(()) => {
                if let Err(error) = check_protection(&self.video.playlist, &self.video.url) {
                    transfer::fail(&self.session, error);
                    return;
                }
                if let Some(audio) = &mut self.audio {
                    if let Err(error) = audio.reload(&self.session) {
                        transfer::report_error(&self.session, &error);
                    }
                }
                self.publish_shape();
                on_main(&self.session, super::progressed);
            }
            Err(error) => transfer::report_error(&self.session, &error),
        }
    }

    /// Changes to the variant the measured speed and the item's limits ask for.
    fn switch_variant(&mut self) {
        let Some(master) = &self.master else { return };
        let Some(wanted) = pick_variant(&self.session, master).filter(|&index| index != self.variant) else {
            return;
        };
        let address = master.variants[wanted].uri.clone();
        let bandwidth = master.variants[wanted].bandwidth;
        match fetch_rendition(&self.session, &address) {
            Ok(mut video) if check_protection(&video.playlist, &video.url).is_ok() => {
                align(&mut video.playlist, &self.video.playlist);
                video.next = self.video.next;
                self.video = video;
                self.variant = wanted;
                self.session.lock().metrics.switch_bitrate = bandwidth;
                self.publish_shape();
                self.log_next = true;
                // The new variant may name other sound and subtitle groups.
                let separate = self.audio.is_some();
                if let Err(error) = self.choose_renditions() {
                    transfer::report_error(&self.session, &error);
                }
                if separate && self.audio.is_none() {
                    self.sound_floor = Some(self.audio_end);
                }
            }
            Ok(_) => {}
            Err(error) => transfer::report_error(&self.session, &error),
        }
    }

    fn load_video_segment(&mut self, segment: &MediaSegment) {
        let Some(fetched) = self.fetch(segment) else { return };
        let demuxed = fetched.demuxed;
        let base = first_stamp(&demuxed);
        let offset = segment.start_time - base;
        self.clock.set(segment.discontinuity, base, segment.start_time);
        let separate_audio = self.audio.is_some();
        let audio_off = self
            .session
            .lock()
            .audio_choice
            .as_ref()
            .is_some_and(|choice| choice.off);
        let end = segment.start_time + segment.duration;
        {
            let mut shared = self.session.lock();
            shared
                .metrics
                .record(fetched.bytes, fetched.seconds, &fetched.host, Some(segment.duration));
            if shared.seek_serial != self.serial {
                return;
            }
            push_video(&mut shared, &demuxed, offset);
            if !separate_audio && !audio_off {
                push_audio(&mut shared, &demuxed, offset, self.sound_floor.take());
            }
            if shared.buffered_end <= shared.buffered_start {
                shared.buffered_start = segment.start_time.max(shared.seek_target.min(end));
            }
            shared.buffered_end = end;
        }
        if !separate_audio {
            self.audio_end = end;
        }
        self.video.next = segment.sequence + 1;
        self.segment_done();
        self.switch_variant();
    }

    /// Fetches the next separate sound segment; `false` when there is none to fetch.
    fn load_audio_segment(&mut self) -> bool {
        let Some(audio) = &mut self.audio else { return false };
        audio.next = audio.next.max(audio.playlist.media_sequence);
        // Nothing more yet: the sound stays where it is and is asked for again.
        let Some(segment) = audio.next_segment().cloned() else {
            return false;
        };
        let Some(fetched) = self.fetch(&segment) else {
            return true;
        };
        // The sound's stamps are on the pictures' clock; its playlist's times are only near.
        let first = first_stamp(&fetched.demuxed);
        let stamped = self
            .clock
            .time_of(segment.discontinuity, first)
            .filter(|time| (time - segment.start_time).abs() <= segment.duration.max(1.0));
        let offset = stamped.unwrap_or(segment.start_time) - first;
        {
            let mut shared = self.session.lock();
            shared
                .metrics
                .record(fetched.bytes, fetched.seconds, &fetched.host, Some(segment.duration));
            if shared.seek_serial != self.serial {
                return true;
            }
            push_audio(&mut shared, &fetched.demuxed, offset, None);
        }
        if let Some(audio) = &mut self.audio {
            audio.next = segment.sequence + 1;
        }
        self.audio_end = segment.start_time + segment.duration;
        on_main(&self.session, super::progressed);
        true
    }

    /// Fetches one segment, logging failures and giving up on the video after a few.
    fn fetch(&mut self, segment: &MediaSegment) -> Option<super::segment_decode::FetchedSegment> {
        match fetch_segment(segment, &mut self.store) {
            Ok(fetched) => {
                self.failures = 0;
                Some(fetched)
            }
            Err(error) => {
                self.failures += 1;
                let hopeless = error.code == PROTECTED_CONTENT_ERROR || self.failures >= SEGMENT_TRIES;
                if hopeless {
                    transfer::fail(&self.session, error);
                } else {
                    transfer::report_error(&self.session, &error);
                    self.session.rest(RETRY_REST);
                }
                None
            }
        }
    }

    fn segment_done(&mut self) {
        if self.log_next {
            self.log_next = false;
            transfer::log_access(&self.session);
        }
        on_main(&self.session, super::progressed);
    }

    fn finish_timeline(&mut self) {
        let mut shared = self.session.lock();
        if shared.seek_serial == self.serial && !shared.complete {
            shared.complete = true;
            drop(shared);
            on_main(&self.session, super::progressed);
        }
    }
}

/// The earliest time stamp in a segment.
fn first_stamp(demuxed: &DemuxedSegment) -> f64 {
    let video = demuxed.video_packets.iter().map(|packet| packet.pts_seconds);
    let audio = demuxed.audio_packets.iter().map(|packet| packet.pts_seconds);
    let first = video.chain(audio).fold(f64::INFINITY, f64::min);
    if first.is_finite() {
        first
    } else {
        0.0
    }
}

fn push_video(shared: &mut super::session::Shared, demuxed: &DemuxedSegment, offset: f64) {
    let Some(config) = &demuxed.video_config else { return };
    let config: Arc<CodecConfig> = Arc::new(config.clone());
    if shared.size.width <= 0.0 {
        shared.size = Size {
            width: f64::from(config.width),
            height: f64::from(config.height),
        };
    }
    for packet in &demuxed.video_packets {
        shared.push_video(VideoUnit {
            data: packet.data.clone(),
            time: packet.pts_seconds + offset,
            config: Arc::clone(&config),
        });
    }
}

fn push_audio(shared: &mut super::session::Shared, demuxed: &DemuxedSegment, offset: f64, floor: Option<f64>) {
    let Some(format) = &demuxed.audio_format else { return };
    let format = Arc::new(format.clone());
    let floor = floor.unwrap_or(f64::NEG_INFINITY);
    for packet in demuxed
        .audio_packets
        .iter()
        .filter(|packet| packet.pts_seconds + offset >= floor)
    {
        shared.push_audio(AudioUnit {
            data: packet.data.clone(),
            time: packet.pts_seconds + offset,
            format: Arc::clone(&format),
        });
    }
}
