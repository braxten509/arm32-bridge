//! The loader thread of one remote MP4, MOV, M4A or MP3 file, read in byte ranges as it plays.
//!
//! Used by `super` (one thread per remote file item). Uses `super::{http_source, fmp4, session,
//! transfer}`, `video_toolbox::mp4_video` and `video_assets::aac_samples`. A server without ranges
//! sends the whole file at once, which `super::http_source::ProgressiveHttpCache` keeps.
//!
//! Main parts, in order: `Loader` and `Source`, `run` and opening, the loading turns, MP4 windows,
//! and MP3 frames.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::fmp4;
use super::http_source::{host_of_url, HttpError, ProgressiveHttpCache};
use super::segment_decode::UNREADABLE_ERROR;
use super::session::{on_main, AudioUnit, Session, VideoUnit};
use super::transfer;
use crate::apple::audio::audio_file::{self, Asbd};
use crate::apple::graphics::geometry::Size;
use crate::apple::media::video_assets::{aac_samples, SoundSample};
use crate::apple::media::video_toolbox::decoder::CodecConfig;
use crate::apple::media::video_toolbox::mp4_video::Mp4VideoTrack;

/// Seconds of the file fetched in one turn.
const WINDOW_SECONDS: f64 = 1.0;
/// Byte spans closer together than this are fetched in one request.
const JOINED_GAP: u64 = 64 * 1024;
/// The largest one picture or piece of sound may be.
const MOST_SAMPLE_BYTES: usize = 32 << 20;
/// The most samples read in one turn, however small.
const MOST_BATCH_SAMPLES: usize = 4096;
/// Bytes of an MP3 file looked at in one turn.
const MP3_WINDOW: u64 = 64 * 1024;
/// How long the loader sleeps when it has nothing to do.
const IDLE_REST: Duration = Duration::from_millis(250);
/// Tries for one window before the video fails.
const WINDOW_TRIES: u32 = 3;

enum Source {
    Movie {
        video: Option<(Mp4VideoTrack, Arc<CodecConfig>)>,
        sound: Vec<SoundSample>,
        format: Option<Arc<(Asbd, Vec<u8>)>>,
        next_picture: usize,
        next_sound: usize,
    },
    Mp3 {
        /// Where the first frame begins.
        first: u64,
        size: u64,
        format: Arc<(Asbd, Vec<u8>)>,
        at: u64,
    },
}

struct Loader {
    session: Arc<Session>,
    cache: ProgressiveHttpCache,
    file: File,
    source: Source,
    duration: f64,
    /// Seconds up to which the file has been taken apart.
    time: f64,
    serial: u64,
}

/// Loads the file of `session` until the session stops.
pub(super) fn run(session: Arc<Session>) {
    let began = Instant::now();
    let mut loader = match Loader::open(&session) {
        Ok(loader) => loader,
        Err(error) => return transfer::fail(&session, error),
    };
    session.lock().metrics.startup_time = began.elapsed().as_secs_f64();
    on_main(&session, super::item_ready);
    transfer::log_access(&session);
    let mut failures = 0;
    while !session.stopped() {
        match loader.turn() {
            Ok(()) => failures = 0,
            Err(error) => {
                failures += 1;
                if failures >= WINDOW_TRIES {
                    return transfer::fail(&session, error);
                }
                transfer::report_error(&session, &error);
                session.rest(IDLE_REST);
            }
        }
    }
}

fn extension_of(url: &str) -> &'static str {
    let path = url.split(['?', '#']).next().unwrap_or(url).to_ascii_lowercase();
    ["mov", "m4v", "m4a", "mp3"]
        .into_iter()
        .find(|extension| path.ends_with(&format!(".{extension}")))
        .unwrap_or("mp4")
}

impl Loader {
    fn open(session: &Arc<Session>) -> Result<Loader, HttpError> {
        let (cache, seconds, bytes, host) = ProgressiveHttpCache::open(&session.url, extension_of(&session.url))?;
        session.lock().metrics.record(bytes, seconds, &host, None);
        let unreadable = |reason: &str| HttpError::av_error(UNREADABLE_ERROR, reason, &session.url);
        let path = cache.local_path();
        let file = File::open(&path).map_err(|error| unreadable(&error.to_string()))?;
        let video = Mp4VideoTrack::open(&path, None).ok();
        let sound = aac_samples(&path);
        let mut loader = Loader {
            session: Arc::clone(session),
            cache,
            file,
            source: Source::Movie {
                video: None,
                sound: Vec::new(),
                format: None,
                next_picture: 0,
                next_sound: 0,
            },
            duration: 0.0,
            time: 0.0,
            serial: 0,
        };
        let mut size = Size::default();
        if video.is_some() || sound.is_some() {
            let mut duration = 0.0f64;
            let video = video.map(|track| {
                duration = track.duration as f64 / f64::from(track.timescale.max(1));
                size = Size {
                    width: f64::from(track.config.width),
                    height: f64::from(track.config.height),
                };
                let config = Arc::new(track.config.clone());
                (track, config)
            });
            let format = sound.as_ref().and_then(|(moov, _)| sound_format(moov));
            let samples = sound.map(|(_, samples)| samples).unwrap_or_default();
            duration = duration.max(samples.last().map_or(0.0, |sample| sample.time));
            loader.duration = duration;
            loader.source = Source::Movie {
                video,
                sound: samples,
                format,
                next_picture: 0,
                next_sound: 0,
            };
        } else {
            loader.open_mp3()?;
        }
        {
            let mut shared = session.lock();
            shared.duration = Some(loader.duration);
            shared.seekable = (0.0, loader.duration);
            shared.size = size;
            shared.metrics.playback_type = "FILE";
            if let Some(size) = loader.cache.stats().1.filter(|_| loader.duration > 0.0) {
                shared.metrics.indicated_bitrate = size as f64 * 8.0 / loader.duration;
            }
            loader.serial = shared.seek_serial;
            let target = shared.seek_target;
            shared.ready = true;
            drop(shared);
            loader.move_to(target);
        }
        Ok(loader)
    }

    fn turn(&mut self) -> Result<(), HttpError> {
        let (serial, target, wanted) = {
            let shared = self.session.lock();
            (shared.seek_serial, shared.seek_target, shared.wants_more())
        };
        if serial != self.serial {
            self.serial = serial;
            self.move_to(target);
            return Ok(());
        }
        if !wanted {
            self.session.rest(IDLE_REST);
            return Ok(());
        }
        let finished = match self.source {
            Source::Movie { .. } => self.load_movie_window()?,
            Source::Mp3 { .. } => self.load_mp3_window()?,
        };
        {
            let mut shared = self.session.lock();
            if shared.seek_serial != self.serial {
                return Ok(());
            }
            shared.buffered_end = if finished { self.duration } else { self.time };
            shared.complete = finished;
        }
        on_main(&self.session, super::progressed);
        Ok(())
    }

    /// Points the cursors at `target`: pictures at the key frame before it.
    fn move_to(&mut self, target: f64) {
        self.time = target;
        match &mut self.source {
            Source::Movie {
                video,
                sound,
                next_picture,
                next_sound,
                ..
            } => {
                if let Some((track, _)) = video {
                    let sample = track.sample_index_at_time(target).unwrap_or(0);
                    *next_picture = track.preceding_keyframe(sample);
                }
                *next_sound = sound.partition_point(|sample| sample.time < target);
            }
            Source::Mp3 { first, size, at, .. } => {
                let part = if self.duration > 0.0 {
                    (target / self.duration).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                *at = *first + (part * size.saturating_sub(*first) as f64) as u64;
            }
        }
    }

    /// Makes sure the bytes `first..end` are in the cache file, counting what it took.
    fn fetch(&self, first: u64, end: u64) -> Result<(), HttpError> {
        let (bytes, seconds) = self.cache.ensure_range(first, end)?;
        if bytes > 0 {
            let host = host_of_url(self.cache.url());
            self.session.lock().metrics.record(bytes, seconds, &host, None);
        }
        Ok(())
    }

    fn read(&mut self, offset: u64, size: usize) -> Result<Vec<u8>, HttpError> {
        let mut data = vec![0u8; size];
        self.file
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.file.read_exact(&mut data))
            .map_err(|error| HttpError::av_error(UNREADABLE_ERROR, error.to_string(), &self.session.url))?;
        Ok(data)
    }

    /// Fetches and queues the next second of a movie; `true` once all of it has been queued.
    fn load_movie_window(&mut self) -> Result<bool, HttpError> {
        let until = self.time + WINDOW_SECONDS;
        let Source::Movie {
            video,
            sound,
            format,
            next_picture,
            next_sound,
        } = &self.source
        else {
            return Ok(true);
        };
        let (room, length) = (self.session.lock().room(), self.cache.stats().1.unwrap_or(u64::MAX));
        // (offset, size, time, is picture), taken in the order they play, only what the queue takes.
        let mut wanted: Vec<(u64, usize, f64, bool)> = Vec::new();
        let (mut picture, mut piece) = (*next_picture, *next_sound);
        let mut taken = 0usize;
        let reached = loop {
            let pictured = video.as_ref().and_then(|(track, _)| {
                let scale = f64::from(track.timescale.max(1));
                let packet = track.packets.get(picture)?;
                let due = packet.decode_time as f64 / scale;
                let time = packet.presentation_time as f64 / scale;
                Some((due, (packet.file_offset, packet.byte_size, time, true)))
            });
            let sounded = sound.get(piece).map(|sample| {
                let part = (sample.offset, sample.size as usize, sample.time, false);
                (sample.time, part)
            });
            let next = match (pictured, sounded) {
                (Some(picture), Some(sound)) if sound.0 < picture.0 => Some(sound),
                (picture, sound) => picture.or(sound),
            };
            let Some((due, (offset, size, time, is_picture))) = next else {
                break until;
            };
            if due >= until {
                break until;
            }
            if size > MOST_SAMPLE_BYTES || offset.checked_add(size as u64).is_none_or(|end| end > length) {
                return Err(HttpError::av_error(
                    UNREADABLE_ERROR,
                    "A sample lies outside the file",
                    &self.session.url,
                ));
            }
            taken += size;
            if !wanted.is_empty() && (taken > room || wanted.len() >= MOST_BATCH_SAMPLES) {
                break due;
            }
            wanted.push((offset, size, time, is_picture));
            if is_picture {
                picture += 1;
            } else {
                piece += 1;
            }
        };
        let finished = video.as_ref().is_none_or(|(track, _)| picture >= track.packets.len()) && piece >= sound.len();
        let config = video.as_ref().map(|(_, config)| Arc::clone(config));
        let format = format.clone();
        for (first, end) in joined_spans(&wanted) {
            self.fetch(first, end)?;
        }
        let mut parts = Vec::with_capacity(wanted.len());
        for (offset, size, time, is_picture) in wanted {
            parts.push((self.read(offset, size)?, time, is_picture));
        }
        if let Source::Movie {
            next_picture,
            next_sound,
            ..
        } = &mut self.source
        {
            (*next_picture, *next_sound) = (picture, piece);
        }
        self.time = reached;
        let mut shared = self.session.lock();
        if shared.seek_serial != self.serial {
            return Ok(false);
        }
        for (data, time, is_picture) in parts {
            match (is_picture, &config, &format) {
                (true, Some(config), _) => shared.push_video(VideoUnit {
                    data,
                    time,
                    config: Arc::clone(config),
                }),
                (false, _, Some(format)) => shared.push_audio(AudioUnit {
                    data,
                    time,
                    format: Arc::clone(format),
                }),
                _ => {}
            }
        }
        Ok(finished)
    }

    /// Finds the first MP3 frame and estimates the length from its tag or bit rate.
    fn open_mp3(&mut self) -> Result<(), HttpError> {
        let unreadable = |url: &str| HttpError::av_error(UNREADABLE_ERROR, "The file cannot be played", url);
        let (_, total, ..) = self.cache.stats();
        let size = total.ok_or_else(|| unreadable(&self.session.url))?;
        let mut first = 0u64;
        while first + 10 <= size {
            self.fetch(first, (first + 10).min(size))?;
            let tag = self.read(first, 10)?;
            if !tag.starts_with(b"ID3") {
                break;
            }
            let length = tag[6..10]
                .iter()
                .fold(0u64, |sum, &byte| (sum << 7) | u64::from(byte & 0x7F));
            first += 10 + length;
        }
        let end = size.min(first + MP3_WINDOW);
        if first >= end {
            return Err(unreadable(&self.session.url));
        }
        self.fetch(first, end)?;
        let window = self.read(first, (end - first) as usize)?;
        let (skip, header) = (0..window.len())
            .find_map(|at| audio_file::mp3_frame_at(&window[at..]).map(|header| (at, header)))
            .ok_or_else(|| unreadable(&self.session.url))?;
        first += skip as u64;
        let frame_seconds = f64::from(header.frames) / f64::from(header.rate.max(1));
        let counted = xing_frames(&window[skip..]);
        self.duration = match counted {
            Some(frames) => f64::from(frames) * frame_seconds,
            None => (size - first) as f64 / header.length.max(1) as f64 * frame_seconds,
        };
        let format = Asbd {
            rate: f64::from(header.rate),
            format: audio_file::four(b".mp3"),
            frames_per_packet: header.frames,
            channels: header.channels,
            ..Asbd::default()
        };
        self.source = Source::Mp3 {
            first,
            size,
            format: Arc::new((format, Vec::new())),
            at: first,
        };
        Ok(())
    }

    /// Fetches and queues the next stretch of MP3 frames; `true` at the file's end.
    fn load_mp3_window(&mut self) -> Result<bool, HttpError> {
        let Source::Mp3 { size, format, at, .. } = &self.source else {
            return Ok(true);
        };
        let (size, format, mut at) = (*size, Arc::clone(format), *at);
        let end = size.min(at + MP3_WINDOW);
        if at >= end {
            return Ok(true);
        }
        self.fetch(at, end)?;
        let window = self.read(at, (end - at) as usize)?;
        let mut offset = 0usize;
        let mut frames = Vec::new();
        while offset + 4 <= window.len() {
            let Some(header) = audio_file::mp3_frame_at(&window[offset..]) else {
                offset += 1;
                continue;
            };
            let Some(data) = window.get(offset..offset + header.length) else {
                break;
            };
            frames.push((data.to_vec(), self.time));
            self.time += f64::from(header.frames) / f64::from(header.rate.max(1));
            offset += header.length;
        }
        let finished = end >= size;
        // A frame cut by the window's end is read again with the next one.
        at += if finished || offset == 0 { window.len() } else { offset } as u64;
        if let Source::Mp3 { at: cursor, .. } = &mut self.source {
            *cursor = at;
        }
        let mut shared = self.session.lock();
        if shared.seek_serial == self.serial {
            for (data, time) in frames {
                shared.push_audio(AudioUnit {
                    data,
                    time,
                    format: Arc::clone(&format),
                });
            }
        }
        Ok(finished)
    }
}

/// The AAC format and decoder settings from a `moov` payload.
fn sound_format(moov: &[u8]) -> Option<Arc<(Asbd, Vec<u8>)>> {
    let mut boxed = Vec::with_capacity(moov.len() + 8);
    boxed.extend_from_slice(&u32::try_from(moov.len() + 8).ok()?.to_be_bytes());
    boxed.extend_from_slice(b"moov");
    boxed.extend_from_slice(moov);
    fmp4::parse_init_segment(&boxed).ok()?.audio_format.map(Arc::new)
}

/// The byte spans that cover every wanted sample, near neighbours joined.
fn joined_spans(wanted: &[(u64, usize, f64, bool)]) -> Vec<(u64, u64)> {
    let mut spans: Vec<(u64, u64)> = wanted
        .iter()
        .map(|&(offset, size, ..)| (offset, offset.saturating_add(size as u64)))
        .collect();
    spans.sort_unstable();
    let mut joined: Vec<(u64, u64)> = Vec::new();
    for (first, end) in spans {
        match joined.last_mut() {
            Some(last) if first <= last.1.saturating_add(JOINED_GAP) => last.1 = last.1.max(end),
            _ => joined.push((first, end)),
        }
    }
    joined
}

/// The number of frames a `Xing` or `Info` tag in the first frame tells.
fn xing_frames(frame: &[u8]) -> Option<u32> {
    // The tag follows the side information, whose size depends on version and channels.
    let tag = [36usize, 21, 13].into_iter().find(|&at| {
        frame
            .get(at..at + 4)
            .is_some_and(|name| name == b"Xing" || name == b"Info")
    })?;
    let flags = u32::from_be_bytes(frame.get(tag + 4..tag + 8)?.try_into().ok()?);
    if flags & 1 == 0 {
        return None;
    }
    Some(u32::from_be_bytes(frame.get(tag + 8..tag + 12)?.try_into().ok()?))
}
