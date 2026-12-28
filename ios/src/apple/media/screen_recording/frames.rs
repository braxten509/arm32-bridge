//! A screen recording's pictures and sound as they come in: a film, the clips, or the game's handler.
//!
//! Used by `super::recorder`. Uses `audio::sound::recording_tap` for the game's sound, `audio::microphone`
//! for the player's, `video_assets`'s writer for films and `core_video` for the buffers of a capture.
//!
//! The phone sends one picture at a time and waits for it to be taken, so a slow encoder lowers the rate and
//! nothing queues up. A stretch without pictures, as while the player is elsewhere, is left out of the time.
//! The game's handler is called with no lock held.
//!
//! Main parts, in order: what records, starting and ending each, taking a picture, the buffers of a capture,
//! and `register`.

use std::collections::VecDeque;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};

use super::{recorder, SERVICE};
use crate::apple::audio::audio_file::pcm;
use crate::apple::audio::microphone::{self, Converter, Ear, Heard};
use crate::apple::audio::sound::{output_rate, recording_tap};
use crate::apple::core_data::{foundation, run_loop, string};
use crate::apple::media::core_video::{self, CmTime, PixelBuffer};
use crate::apple::media::video_assets::writer::{turned, ClipRing, FilmFile, FilmShape};
use crate::apple::media::video_toolbox::pictures::Picture;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, now_nanos, BlockHeader};

/// The longer side of a recording's pictures at most, and how many come in a second.
const LONGEST_SIDE: usize = 1920;
const PICTURE_RATE: usize = 30;
/// Without a picture for this long, the time between is not part of the recording.
const PAUSE_NANOS: u64 = 1_000_000_000;
const NANOSECONDS: i32 = 1_000_000_000;
/// `RPSampleBufferType`.
const VIDEO: isize = 1;
const GAME_SOUND: isize = 2;
const VOICE: isize = 3;

/// A copy of the game's capture handler, let go of with its capture and never under a lock.
pub(super) struct Handler(usize);

impl Handler {
    pub(super) fn new(block: usize) -> Option<Handler> {
        let copy = block_copy(block as *mut BlockHeader) as usize;
        (copy != 0).then_some(Handler(copy))
    }
}

impl Drop for Handler {
    fn drop(&mut self) {
        block_release(self.0 as *mut BlockHeader);
    }
}

pub(super) struct Film {
    path: String,
    /// Made by the first picture, which gives the size.
    file: Option<FilmFile>,
    microphone: bool,
}

pub(super) struct Capture {
    handler: Arc<Handler>,
    microphone: bool,
}

/// The microphone while something records it, with what it heard and nobody took.
struct Voice {
    _ear: Ear,
    heard: Arc<Mutex<VecDeque<f32>>>,
}

#[derive(Default)]
struct Sinks {
    film: Option<Film>,
    capture: Option<Capture>,
    /// The ring of clips, made by the first picture.
    clips: Option<Option<ClipRing>>,
    voice: Option<Voice>,
    /// Whether the phone sends pictures.
    running: bool,
    /// The clock of the last picture and the time left out so far.
    last: u64,
    left_out: u64,
    /// The film a preview or `discard` speaks of.
    finished: Option<String>,
}

static SINKS: Mutex<Option<Sinks>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Sinks>> {
    SINKS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn with<R>(work: impl FnOnce(&mut Sinks) -> R) -> R {
    work(lock().get_or_insert_with(Sinks::default))
}

// ----- Starting and ending -----
//
// `recorder` puts in and takes out under its own lock, so these send no messages. `bring_up_to_date`
// then, with no lock held, has the phone follow.

fn listen() -> Voice {
    let heard = Arc::new(Mutex::new(VecDeque::new()));
    let rate = output_rate();
    let mut converter = Converter::new(f64::from(rate), 2);
    let into = heard.clone();
    let ear = microphone::listen(false, move |block: &Heard| {
        let samples = converter.convert(block.samples);
        let mut held: MutexGuard<VecDeque<f32>> = into.lock().unwrap_or_else(PoisonError::into_inner);
        held.extend(samples);
        // At most a second waits.
        let extra = held.len().saturating_sub(rate as usize * 2);
        held.drain(..extra);
    });
    Voice { _ear: ear, heard }
}

fn wants_voice(sinks: &Sinks) -> bool {
    sinks.film.as_ref().is_some_and(|film| film.microphone)
        || sinks.capture.as_ref().is_some_and(|capture| capture.microphone)
}

/// Has the pictures and the sound come exactly while something records them.
pub(super) fn bring_up_to_date() {
    let (voice_wanted, has_voice) = with(|sinks| {
        let wanted = sinks.film.is_some() || sinks.capture.is_some() || sinks.clips.is_some();
        if std::mem::replace(&mut sinks.running, wanted) != wanted {
            // The time an earlier recording left out is not this one's.
            (sinks.last, sinks.left_out) = (0, 0);
            // Told under the lock, so that a stop can't overtake an older start.
            if wanted {
                recording_tap::start();
                let (longest, rate) = (LONGEST_SIDE.to_string(), PICTURE_RATE.to_string());
                phone_services::ask(SERVICE, "start", &[&longest, &rate]);
            } else {
                phone_services::ask(SERVICE, "stop", &[]);
                recording_tap::stop();
            }
        }
        (wants_voice(sinks), sinks.voice.is_some())
    });
    // Made and let go of outside the lock: that waits for the microphone's thread.
    if voice_wanted && !has_voice {
        let voice = listen();
        let left = with(|sinks| {
            if wants_voice(sinks) && sinks.voice.is_none() {
                sinks.voice = Some(voice);
                None
            } else {
                Some(voice)
            }
        });
        drop(left);
    } else if !voice_wanted && has_voice {
        let voice = with(|sinks| {
            let wanted = wants_voice(sinks);
            sinks.voice.take_if(|_| !wanted)
        });
        drop(voice);
    }
}

fn temporary_film() -> String {
    format!("{}/tmp/ReplayKit_{}.mp4", foundation::bundle::home(), now_nanos())
}

pub(super) fn new_film(microphone: bool) -> Film {
    Film {
        path: temporary_film(),
        file: None,
        microphone,
    }
}

pub(super) fn put_film(film: Film) {
    with(|sinks| sinks.film = Some(film));
}

pub(super) fn take_film() -> Option<Film> {
    with(|sinks| sinks.film.take())
}

pub(super) fn has_film() -> bool {
    with(|sinks| sinks.film.is_some())
}

/// Finishes a film taken out; its path, or nothing where no film came of it.
pub(super) fn finish_film(film: Film) -> Option<String> {
    match film.file?.finish() {
        Ok(()) => {
            with(|sinks| sinks.finished = Some(film.path.clone()));
            Some(film.path)
        }
        Err(reason) => {
            crate::log!("recording: the film is lost: {reason}");
            None
        }
    }
}

pub(super) fn discard() {
    if let Some(path) = with(|sinks| sinks.finished.take()) {
        let _ = std::fs::remove_file(path);
    }
}

pub(super) fn put_capture(handler: Handler, microphone: bool) {
    let handler = Arc::new(handler);
    with(|sinks| sinks.capture = Some(Capture { handler, microphone }));
}

pub(super) fn take_capture() -> Option<Capture> {
    with(|sinks| sinks.capture.take())
}

pub(super) fn put_clips() {
    with(|sinks| sinks.clips = Some(None));
}

pub(super) fn take_clips() -> Option<Option<ClipRing>> {
    with(|sinks| sinks.clips.take())
}

pub(super) fn has_clips() -> bool {
    with(|sinks| sinks.clips.is_some())
}

pub(super) fn write_clip(path: &str, seconds: f64) -> Result<(), String> {
    with(|sinks| match sinks.clips.as_ref() {
        Some(Some(ring)) => ring.write(path, seconds),
        _ => Err("nothing was recorded".into()),
    })
}

// ----- Taking a picture -----

/// Adds what the microphone heard to the game's stereo sound, or stands alone where the game is silent.
fn mixed(game: &[f32], voice: &[f32]) -> Vec<f32> {
    let length = if game.is_empty() { voice.len() } else { game.len() };
    (0..length)
        .map(|place| game.get(place).copied().unwrap_or(0.0) + voice.get(place).copied().unwrap_or(0.0))
        .collect()
}

fn into_film(film: &mut Film, picture: &Picture, sound: &[f32], time: f64, sound_time: f64) -> Result<(), String> {
    let file = match film.file.as_mut() {
        Some(file) => file,
        None => {
            let made = FilmFile::create(&FilmShape {
                path: &film.path,
                quicktime: false,
                hevc: false,
                width: picture.width,
                height: picture.height,
                transform: turned(0, picture.width, picture.height),
                frame_rate: PICTURE_RATE as f32,
                sound: Some((output_rate(), 2)),
            })?;
            film.file.insert(made)
        }
    };
    file.picture(picture, time)?;
    file.sound(sound, sound_time)
}

fn into_ring(ring: &mut Option<ClipRing>, picture: &Picture, sound: &[f32], times: (f64, f64)) -> Result<(), String> {
    let ring = match ring.as_mut() {
        Some(ring) => ring,
        None => ring.insert(ClipRing::new(
            picture.width,
            picture.height,
            PICTURE_RATE as f32,
            output_rate(),
        )?),
    };
    ring.picture(picture, times.0)?;
    ring.sound(sound, times.1)
}

fn frame(news: &News) {
    if news.event != "frame" {
        return;
    }
    let number = |place: usize| news.words.get(place).and_then(|word| word.parse::<usize>().ok());
    let (Some(width), Some(height)) = (number(0), number(1)) else {
        return;
    };
    if news.bytes.len() != width * height * 4 {
        return;
    }
    let picture = Picture {
        width,
        height,
        rgba: news.bytes.clone(),
    };
    let (game, rate) = recording_tap::take();
    let taken = with(|sinks| {
        if !sinks.running {
            return None;
        }
        let now = now_nanos();
        if sinks.last != 0 && now - sinks.last > PAUSE_NANOS {
            sinks.left_out += now - sinks.last - (PAUSE_NANOS / PICTURE_RATE as u64);
        }
        sinks.last = now;
        let nanos = now - sinks.left_out;
        let time = nanos as f64 / 1e9;
        let heard: Vec<f32> = match &sinks.voice {
            Some(voice) => {
                let mut held = voice.heard.lock().unwrap_or_else(PoisonError::into_inner);
                let count = if game.is_empty() {
                    held.len()
                } else {
                    held.len().min(game.len())
                };
                held.drain(..count).collect()
            }
            None => Vec::new(),
        };
        let all = mixed(&game, &heard);
        let rate = if rate == 0 { output_rate() } else { rate };
        // The sound that came with this picture ended now.
        let sound_time = time - (all.len() / 2) as f64 / f64::from(rate);
        let mut broken = None;
        if let Some(film) = sinks.film.as_mut() {
            let voice = if film.microphone { &all } else { &game };
            if let Err(reason) = into_film(film, &picture, voice, time, sound_time) {
                crate::log!("recording: broke off: {reason}");
                broken = sinks.film.take();
            }
        }
        let mut ring_broke = false;
        if let Some(ring) = sinks.clips.as_mut() {
            if let Err(reason) = into_ring(ring, &picture, &game, (time, sound_time)) {
                crate::log!("recording: no clips: {reason}");
                ring_broke = true;
            }
        }
        if ring_broke {
            sinks.clips = None;
        }
        let capture = sinks
            .capture
            .as_ref()
            .map(|capture| (capture.handler.clone(), capture.microphone));
        Some((capture, broken, ring_broke, nanos, heard, rate))
    });
    let Some((capture, broken, ring_broke, nanos, heard, rate)) = taken else {
        return;
    };
    if broken.is_some() || ring_broke {
        recorder::broke();
        bring_up_to_date();
    }
    if broken.is_some() {
        tell_of_trouble();
    }
    if let Some((handler, microphone)) = capture {
        let voice = if microphone { heard } else { Vec::new() };
        hand_over(handler, picture, [game, voice], rate, nanos as i64);
    }
}

/// Runs the capture handler on a background thread of the game's kind, and waits, so that none queue up.
fn hand_over(handler: Arc<Handler>, picture: Picture, [game, voice]: [Vec<f32>; 2], rate: u32, time: i64) {
    let (done, wait) = mpsc::channel::<()>();
    done_blocks::run(0, move || {
        let before = |samples: &[f32]| time - ((samples.len() / 2) as i64 * 1_000_000_000) / i64::from(rate);
        let pool = counted::pool_mark();
        give(&handler, picture_sample(&picture, time), VIDEO);
        if !game.is_empty() {
            give(&handler, sound_sample(&game, rate, before(&game)), GAME_SOUND);
        }
        if !voice.is_empty() {
            give(&handler, sound_sample(&voice, rate, before(&voice)), VOICE);
        }
        counted::pool_drain(pool);
        drop(done);
    });
    // Ends when the sender goes.
    let _ = wait.recv();
}

/// Tells the recorder's delegate, on the main thread, that a recording broke off.
fn tell_of_trouble() {
    run_loop::post(run_loop::Work::Native(Box::new(|| {
        let recorder = runtime::send(runtime::class_named("RPScreenRecorder"), "sharedRecorder", &[]);
        let delegate = runtime::send(recorder, "delegate", &[]);
        if delegate == 0 {
            return;
        }
        let problem = recorder::error(recorder::FAILED);
        const NEW: &str = "screenRecorder:didStopRecordingWithPreviewViewController:error:";
        const OLD: &str = "screenRecorder:didStopRecordingWithError:previewViewController:";
        if runtime::responds(delegate, NEW) {
            runtime::send(delegate, NEW, &[recorder, 0, problem]);
        } else if runtime::responds(delegate, OLD) {
            runtime::send(delegate, OLD, &[recorder, problem, 0]);
        }
    })));
}

// ----- The buffers of a capture -----

/// A picture as `420f`, the full-range two-plane kind `ReplayKit` gives.
fn picture_sample(picture: &Picture, time: i64) -> Id {
    let (width, height) = (picture.width, picture.height);
    let Some(mut buffer) = PixelBuffer::new(core_video::FORMAT_420F, width, height) else {
        return 0;
    };
    let rows = [buffer.planes[0].stride, buffer.planes[1].stride];
    let colors = |x: usize, y: usize| {
        let at = (y * width + x) * 4;
        let pixel = &picture.rgba[at..at + 3];
        (i32::from(pixel[0]), i32::from(pixel[1]), i32::from(pixel[2]))
    };
    if let Some(bytes) = buffer.plane_bytes_mut(0) {
        for (y, row) in bytes.chunks_mut(rows[0]).take(height).enumerate() {
            for (x, value) in row[..width].iter_mut().enumerate() {
                let (red, green, blue) = colors(x, y);
                *value = ((77 * red + 150 * green + 29 * blue) >> 8) as u8;
            }
        }
    }
    if let Some(bytes) = buffer.plane_bytes_mut(1) {
        for (y, row) in bytes.chunks_mut(rows[1]).take(height / 2).enumerate() {
            for (x, pair) in row[..width].chunks_exact_mut(2).enumerate() {
                let (red, green, blue) = colors(x * 2, y * 2);
                pair[0] = (((-43 * red - 85 * green + 128 * blue) >> 8) + 128).clamp(0, 255) as u8;
                pair[1] = (((128 * red - 107 * green - 21 * blue) >> 8) + 128).clamp(0, 255) as u8;
            }
        }
    }
    let image = core_video::make_buffer(buffer);
    let matrix = string::hand_out("ITU_R_601_4");
    core_video::attach_named(image, "CVImageBufferYCbCrMatrix", matrix, 1);
    let duration = CmTime::new(1, PICTURE_RATE as i32);
    let sample = core_video::make_image_sample(image, CmTime::new(time, NANOSECONDS), duration);
    core_video::released(image);
    sample
}

/// Sound as 16-bit interleaved stereo.
fn sound_sample(samples: &[f32], rate: u32, time: i64) -> Id {
    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|&value| ((value.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let format = pcm(f64::from(rate), 2, 16, false, false);
    let frames = samples.len() / 2;
    core_video::make_audio_sample(bytes, format, frames, frames, CmTime::new(time, NANOSECONDS))
}

/// Hands the game's handler a sample buffer, which is given over.
fn give(handler: &Handler, sample: Id, kind: isize) {
    if sample == 0 {
        return;
    }
    // SAFETY: the game's capture handler takes a sample buffer, its kind and an error.
    let call: extern "C" fn(usize, Id, isize, Id) =
        unsafe { std::mem::transmute((*(handler.0 as *const BlockHeader)).invoke) };
    call(handler.0, sample, kind, 0);
    core_video::released(sample);
}

pub(super) fn register() {
    phone_services::listen(SERVICE, frame);
}
