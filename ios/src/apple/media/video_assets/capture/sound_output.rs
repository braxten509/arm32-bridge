//! The microphone's sound for a capture session: `AVCaptureAudioDataOutput`, levels and film sound.
//!
//! Used by `super::session`, which tells when a session changes, `super::frames` for the clock the pictures
//! run on, and `super::movie_output`. Uses `audio::microphone` for the sound and `media::core_video` for
//! sample buffers.
//!
//! As an iPhone's, a sample buffer holds 1024 frames of 16-bit sound, here at 48 kHz and one channel.
//!
//! Main parts, in order: `register`, the output's answers, levels, when the microphone runs, and the sound
//! as it comes.

use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::frames::{delegate, has_listener, held_listener, queue_of, set_listener};
use super::movie_output;
use super::session::{self, held_session, outputs_of};
use crate::apple::audio::audio_file::pcm;
use crate::apple::audio::microphone::{self, levels, Ear, Heard, QUIETEST, RATE};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const FRAMES: usize = 1024;
const NANOSECONDS: i32 = 1_000_000_000;
/// Two clocks further apart than this are not the same one.
const OTHER_CLOCK: i64 = 2_000_000_000;

/// The session the microphone runs for, and its listener.
static HEARING: Mutex<Option<(u64, Ear)>> = Mutex::new(None);
/// How often what should be heard has changed.
static CHANGES: AtomicU64 = AtomicU64::new(0);
/// How far the camera's clock was ahead of the microphone's at the last picture.
static AHEAD: AtomicI64 = AtomicI64::new(0);
/// The levels of the last block, as bits: average and peak in decibels.
static LEVELS: Mutex<(f32, f32)> = Mutex::new((QUIETEST, QUIETEST));

pub(super) fn register() {
    let output = define_class("AVCaptureAudioDataOutput", "AVCaptureOutput", 8);
    methods(
        output,
        &[
            ("setSampleBufferDelegate:queue:", set_delegate as usize),
            ("sampleBufferDelegate", delegate as usize),
            ("sampleBufferCallbackQueue", queue_of as usize),
            ("audioSettings", no_settings as usize),
            (
                "recommendedAudioSettingsForAssetWriterWithOutputFileType:",
                recommended as usize,
            ),
        ],
    );
    let channel = define_class("AVCaptureAudioChannel", "NSObject", 8);
    methods(
        channel,
        &[
            ("averagePowerLevel", average as usize),
            ("peakHoldLevel", peak as usize),
            ("volume", full as usize),
            ("isEnabled", yes as usize),
        ],
    );
}

pub(super) fn is_sound_output(output: Id) -> bool {
    runtime::is_kind_of(output, runtime::class_named("AVCaptureAudioDataOutput"))
}

extern "C" fn set_delegate(this: Id, _: Sel, listener: Id, queue: Id) {
    set_listener(this, listener, queue);
    session::output_changed(this);
}

extern "C" fn no_settings(_: Id, _: Sel) -> Id {
    0
}

/// What an `AVAssetWriter` input would take; nil while the output isn't connected.
extern "C" fn recommended(this: Id, _: Sel, _file_type: Id) -> Id {
    if sound_connection_of(this) == 0 {
        return 0;
    }
    let pairs = [
        ("AVFormatIDKey", i64::from(u32::from_be_bytes(*b"aac "))),
        ("AVSampleRateKey", RATE as i64),
        ("AVNumberOfChannelsKey", 1),
        ("AVEncoderBitRateKey", 96_000),
    ]
    .map(|(key, value)| (string::hand_out(key), collections::number_int(value)));
    collections::dictionary_from(&pairs)
}

// ----- Levels -----

fn level() -> (f32, f32) {
    *LEVELS.lock().unwrap_or_else(PoisonError::into_inner)
}

extern "C" fn average(_: Id, _: Sel) -> f32 {
    level().0
}

extern "C" fn peak(_: Id, _: Sel) -> f32 {
    level().1
}

extern "C" fn full(_: Id, _: Sel) -> f32 {
    1.0
}

extern "C" fn yes(_: Id, _: Sel) -> bool {
    true
}

// ----- When the microphone runs -----

/// Runs the microphone exactly while somebody listens to the running session's sound.
///
/// Somebody is a data output with a delegate, or a film being recorded that is not paused. Called after
/// every change of that, on any thread; one that sees a later change looks again, so the newest wins.
pub(super) fn refresh(session: Id) {
    CHANGES.fetch_add(1, Ordering::SeqCst);
    loop {
        let seen = CHANGES.load(Ordering::SeqCst);
        let number = session::number_of(session);
        let wanted = session::is_running(session, 0)
            && session::sound_input_of(session).is_some()
            && outputs_of(session).into_iter().any(takes_sound);
        let already = hearing().as_ref().is_some_and(|&(of, _)| of == number);
        // Made and let go of outside the lock: both reach into the microphone's own.
        let ear = (wanted && !already).then(|| {
            let mut pending: Vec<f32> = Vec::with_capacity(FRAMES * 2);
            microphone::listen(false, move |block| heard(number, block, &mut pending))
        });
        let mut held = hearing();
        if CHANGES.load(Ordering::SeqCst) != seen {
            drop(held);
            drop(ear);
            continue;
        }
        let gone = match ear {
            Some(ear) => held.replace((number, ear)),
            None if !wanted => held.take_if(|&mut (of, _)| of == number),
            None => None,
        };
        drop(held);
        drop(gone);
        return;
    }
}

fn hearing() -> MutexGuard<'static, Option<(u64, Ear)>> {
    HEARING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn takes_sound(output: Id) -> bool {
    (is_sound_output(output) && has_listener(output)) || movie_output::hears(output)
}

/// Lets the microphone go if it runs for this session.
pub(super) fn stop(number: u64) {
    CHANGES.fetch_add(1, Ordering::SeqCst);
    let gone = hearing().take_if(|&mut (of, _)| of == number);
    drop(gone);
}

/// The player allowed the microphone: connections that waited for it can go on.
pub(super) fn allowed_now() {
    session::sound_allowed();
}

// ----- The sound as it comes -----

/// Remembers which clock the pictures are timed by.
pub(super) fn picture_came(time: i64) {
    AHEAD.store(time - crate::apple_system::mach::now_nanos() as i64, Ordering::Relaxed);
}

/// A time of the microphone's on the clock the pictures run on.
fn on_picture_clock(time: i64) -> i64 {
    let ahead = AHEAD.load(Ordering::Relaxed);
    match ahead.abs() > OTHER_CLOCK {
        true => time + ahead,
        false => time,
    }
}

fn heard(number: u64, block: &Heard, pending: &mut Vec<f32>) {
    *LEVELS.lock().unwrap_or_else(PoisonError::into_inner) = levels(block.samples);
    let Some(session) = held_session(number) else {
        return;
    };
    let outputs = outputs_of(session);
    for &output in outputs.iter().filter(|&&output| movie_output::is_movie_output(output)) {
        movie_output::sound(output, block.samples, block.host_time);
    }
    // The time of the first frame still waiting.
    let waiting = (pending.len() as f64 / RATE * 1e9) as i64;
    let mut time = block.host_time as i64 - waiting;
    pending.extend_from_slice(block.samples);
    while pending.len() >= FRAMES {
        for &output in outputs.iter().filter(|&&output| is_sound_output(output)) {
            let connection = sound_connection_of(output);
            if connection != 0 && session::is_enabled(connection, 0) {
                deliver(
                    output,
                    connection,
                    sample_of(&pending[..FRAMES], on_picture_clock(time)),
                );
            }
        }
        pending.drain(..FRAMES);
        time += (FRAMES as f64 / RATE * 1e9) as i64;
    }
    counted::release(session);
}

/// The connection of sound of an output that takes sound, once its session has the microphone.
pub(super) fn sound_connection_of(end: Id) -> Id {
    let session = property_get(end, "session").unwrap_or(0) as Id;
    let takes = is_sound_output(end) || movie_output::is_movie_output(end);
    if session == 0 || !takes || session::sound_input_of(session).is_none() {
        return 0;
    }
    session::kept_connection(end, session::SOUND_CONNECTION, true)
}

pub(super) fn is_sound_connection(connection: Id) -> bool {
    property_get(connection, session::OF_SOUND).unwrap_or(0) != 0
}

fn sample_of(samples: &[f32], time: i64) -> Id {
    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|&value| ((value.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    let format = pcm(RATE, 1, 16, false, false);
    core_video::make_audio_sample(
        bytes,
        format,
        samples.len(),
        samples.len(),
        CmTime::new(time, NANOSECONDS),
    )
}

/// Sends a sample buffer, which is given over, to the output's listener on its queue. Unlike pictures,
/// sound is never dropped because the game is still busy.
fn deliver(output: Id, connection: Id, sample: Id) {
    const MESSAGE: &str = "captureOutput:didOutputSampleBuffer:fromConnection:";
    let listener = held_listener(output);
    if listener == 0 {
        counted::release(sample);
        return;
    }
    counted::retain(output);
    counted::retain(connection);
    done_blocks::run(queue_of(output, 0) as usize, move || {
        if runtime::responds(listener, MESSAGE) {
            runtime::send(listener, MESSAGE, &[output, sample, connection]);
        }
        for object in [listener, sample, connection, output] {
            counted::release(object);
        }
    });
}

/// The connection's one channel, or nothing for a connection of pictures.
pub(super) extern "C" fn audio_channels(this: Id, _: Sel) -> Id {
    if !is_sound_connection(this) {
        return collections::array_autoreleased(&[]);
    }
    let channel = match property_get(this, "audioChannel") {
        Some(known) => known as Id,
        None => {
            let made = runtime::alloc_instance(runtime::class_named("AVCaptureAudioChannel"));
            property_set(this, "audioChannel", made as u64);
            made
        }
    };
    collections::array_autoreleased(&[channel])
}
