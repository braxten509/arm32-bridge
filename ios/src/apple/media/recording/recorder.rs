//! `AVAudioRecorder`: the microphone written to a sound file, with pause, time limits and meters.
//!
//! Used by `super::register`, which puts these methods in place of the answers a phone without a microphone
//! gives (`services::newer::absent_media`). Uses `audio::microphone` for the sound and the player's permission,
//! `audio::engine::formats` for settings and `AVAudioFormat`, and `sound_file` for the file.
//!
//! The sound goes to the file on the microphone's own thread; the delegate hears on the main thread.
//!
//! Main parts, in order: what is kept for each recorder, making one, preparing, recording and ending, the sound
//! as it comes, times and meters, and `register`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::sound_file::{container_for, fit, Container, SoundFile};
use crate::apple::audio::audio_file::{four, Asbd, FLAG_NON_INTERLEAVED, LPCM};
use crate::apple::audio::engine::formats;
use crate::apple::audio::microphone::encode::{Encoded, Encoder};
use crate::apple::audio::microphone::{self, levels, Converter, Ear, Heard, QUIETEST};
use crate::apple::core_data::run_loop;
use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::now_nanos;

/// Apple's answers to settings it won't take: `kAudioFormatUnsupportedDataFormatError` for a format or a
/// file it can't write, `paramErr` for a number given as something else.
const BAD_FORMAT: isize = 1_718_449_215;
const BAD_PARAMETER: isize = -50;
/// The settings that have to be numbers.
const NUMBERS: [&str; 3] = ["AVFormatIDKey", "AVSampleRateKey", "AVNumberOfChannelsKey"];
const MOST_CHANNELS: u32 = 2;
/// AAC's bits per second for each channel at `AVAudioQuality`'s steps, from lowest to highest.
const QUALITY_BITS: [(u32, u32); 5] = [(0, 24_000), (32, 48_000), (64, 64_000), (96, 96_000), (127, 128_000)];

#[derive(Clone, Copy, PartialEq, Default)]
enum Phase {
    #[default]
    Idle,
    /// The file is there and nothing is in it.
    Prepared,
    Recording,
    Paused,
}

/// The open file and what makes its bytes.
struct Open {
    file: SoundFile,
    /// None where the file makes its own bytes (AAC in MPEG-4).
    encoder: Option<Encoder>,
    converter: Converter,
}

#[derive(Default)]
struct Take {
    phase: Phase,
    open: Option<Open>,
    /// Frames of the file's rate in it.
    frames: u64,
    /// Recording ends at this many frames.
    limit: Option<u64>,
    /// Sound heard before this time (the phone's nanoseconds) is not for the file.
    start_at: u64,
    /// The levels of the last block, and those `updateMeters` last showed; decibels per channel.
    heard: Vec<(f32, f32)>,
    shown: Vec<(f32, f32)>,
    metering: bool,
    prepared_once: bool,
}

struct Recorder {
    path: String,
    format: Asbd,
    bit_rate: u32,
    take: Mutex<Take>,
    /// Kept apart from `take`: letting it go waits for the block in hand, which needs `take`.
    ear: Mutex<Option<Ear>>,
}

static RECORDERS: Mutex<Option<HashMap<Id, Arc<Recorder>>>> = Mutex::new(None);

pub(super) fn lock<Held>(held: &Mutex<Held>) -> MutexGuard<'_, Held> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

fn recorder_of(this: Id) -> Option<Arc<Recorder>> {
    lock(&RECORDERS).as_ref()?.get(&this).cloned()
}

// ----- Making -----

/// The bit rate the settings ask of a compressed format; 0 when they don't say.
fn bit_rate_of(settings: Id, channels: u32) -> u32 {
    let number = |name: &str| {
        let found = match settings {
            0 => 0,
            _ => runtime::send(settings, "objectForKey:", &[string::make(name)]),
        };
        (found != 0).then(|| collections::number_as_f64(found) as u32)
    };
    if let Some(rate) = number("AVEncoderBitRateKey") {
        return rate;
    }
    if let Some(rate) = number("AVEncoderBitRatePerChannelKey") {
        return rate.saturating_mul(channels);
    }
    number("AVEncoderAudioQualityKey").map_or(0, |quality| {
        let step = QUALITY_BITS.iter().find(|&&(most, _)| quality <= most);
        step.unwrap_or(&QUALITY_BITS[QUALITY_BITS.len() - 1]).1 * channels
    })
}

/// Lets `this` go and puts Apple's error where `error` points.
fn refuse(this: Id, code: isize, error: *mut Id) -> Id {
    if !error.is_null() {
        let text = format!("The operation couldn’t be completed. (OSStatus error {code}.)");
        // SAFETY: the game passes room for one object.
        unsafe { *error = extras::error_autoreleased("NSOSStatusErrorDomain", code, &text) };
    }
    counted::release(this);
    0
}

/// Makes the recorder. As an iPhone does, only a format it can't name or a file that can't hold it is
/// refused here; numbers that make no sound are found out when it prepares.
fn make(this: Id, url: Id, mut format: Asbd, bit_rate: u32, error: *mut Id) -> Id {
    let path = match url {
        0 => String::new(),
        _ => string::get(runtime::send(url, "path", &[])),
    };
    let known = [
        LPCM,
        four(b"ulaw"),
        four(b"alaw"),
        four(b"ima4"),
        four(b"aac "),
        four(b"alac"),
        four(b"opus"),
    ];
    let container = container_for(&path, format.format);
    if path.is_empty() || !known.contains(&format.format) || (format.format != LPCM && container.is_none()) {
        return refuse(this, BAD_FORMAT, error);
    }
    // No rate of its own: the microphone's.
    if format.rate == 0.0 {
        format.rate = microphone::RATE;
    }
    // A file holds its channels together.
    if format.format == LPCM && format.flags & FLAG_NON_INTERLEAVED != 0 {
        format.flags &= !FLAG_NON_INTERLEAVED;
        format.bytes_per_frame = format.bytes_per_frame.saturating_mul(format.channels);
        format.bytes_per_packet = format.bytes_per_frame;
    }
    if let Some(container) = container {
        fit(container, &mut format);
    }
    let recorder = Arc::new(Recorder {
        path,
        format,
        bit_rate,
        take: Mutex::new(Take::default()),
        ear: Mutex::new(None),
    });
    lock(&RECORDERS).get_or_insert_with(HashMap::new).insert(this, recorder);
    property_set_object(this, "url", url);
    if !error.is_null() {
        // SAFETY: as above.
        unsafe { *error = 0 };
    }
    this
}

extern "C" fn init_with_settings(this: Id, _: Sel, url: Id, settings: Id, error: *mut Id) -> Id {
    let wrong = settings != 0
        && NUMBERS.iter().any(|&name| {
            let value = runtime::send(settings, "objectForKey:", &[string::make(name)]);
            value != 0 && !collections::is_number(value)
        });
    if wrong {
        return refuse(this, BAD_PARAMETER, error);
    }
    let format = formats::from_settings(settings);
    let bit_rate = bit_rate_of(settings, format.channels);
    make(this, url, format, bit_rate, error)
}

extern "C" fn init_with_format(this: Id, _: Sel, url: Id, format: Id, error: *mut Id) -> Id {
    match formats::format_of(format) {
        Some(format) => make(this, url, format, 0, error),
        None => refuse(this, BAD_FORMAT, error),
    }
}

/// What the recorder records in, once it has prepared.
extern "C" fn settings(this: Id, _: Sel) -> Id {
    match recorder_of(this) {
        Some(recorder) if lock(&recorder.take).prepared_once => formats::settings_of(&recorder.format),
        _ => 0,
    }
}

// ----- Preparing, recording and ending -----

fn open(recorder: &Recorder) -> Result<Open, String> {
    let format = &recorder.format;
    let sound = formats::is_usable_rate(format.rate)
        && (1..=MOST_CHANNELS).contains(&format.channels)
        && (format.format != LPCM || matches!(format.bits, 8 | 16 | 24 | 32));
    if !sound {
        return Err("these settings make no sound".into());
    }
    let container = container_for(&recorder.path, format.format).ok_or("this kind of file doesn't hold this format")?;
    let encoder = match container {
        Container::Mpeg4 if format.format == four(b"aac ") => None,
        _ => Some(Encoder::new(format, recorder.bit_rate).ok_or("this phone can't make this format")?),
    };
    let (made, cookie) = match &encoder {
        Some(encoder) => (encoder.format(), encoder.cookie()),
        None => (*format, Vec::new()),
    };
    let file = SoundFile::create(&recorder.path, container, made, &cookie, recorder.bit_rate)?;
    Ok(Open {
        file,
        encoder,
        converter: Converter::new(format.rate, format.channels as usize),
    })
}

/// Makes the file anew unless a recording is in it.
fn prepare(recorder: &Recorder) -> bool {
    let mut take = lock(&recorder.take);
    if matches!(take.phase, Phase::Recording | Phase::Paused) {
        return true;
    }
    // The last one goes first: it must not take the new file away when it does.
    take.open = None;
    match open(recorder) {
        Ok(made) => {
            take.open = Some(made);
            take.phase = Phase::Prepared;
            take.frames = 0;
            take.limit = None;
            take.prepared_once = true;
            true
        }
        Err(reason) => {
            take.phase = Phase::Idle;
            crate::log!("recording: {reason}");
            false
        }
    }
}

/// Prepares, and from then on the recorder says its format.
fn prepare_and_show(this: Id, recorder: &Recorder) -> bool {
    let ready = prepare(recorder);
    if ready && property_get(this, "format").unwrap_or(0) == 0 {
        property_set_object(this, "format", formats::make_format(recorder.format));
    }
    ready
}

extern "C" fn prepare_to_record(this: Id, _: Sel) -> bool {
    recorder_of(this).is_some_and(|recorder| prepare_and_show(this, &recorder))
}

/// Starts or goes on, from `start_at` on and for `duration` seconds (0: until stopped).
fn record(this: Id, start_at: u64, duration: f64) -> bool {
    let Some(recorder) = recorder_of(this) else {
        return false;
    };
    let ready = lock(&recorder.take).phase != Phase::Idle;
    if !ready && !prepare_and_show(this, &recorder) {
        return false;
    }
    {
        let metering = property_get(this, "meteringEnabled").unwrap_or(0) != 0;
        let mut take = lock(&recorder.take);
        take.metering = metering;
        take.start_at = start_at;
        take.limit = (duration > 0.0).then(|| take.frames + (duration * recorder.format.rate) as u64);
        if take.phase == Phase::Recording {
            return true;
        }
        take.phase = Phase::Recording;
    }
    let hearing = recorder.clone();
    let ear = microphone::listen(false, move |block| heard(this, &hearing, block));
    let old = lock(&recorder.ear).replace(ear);
    drop(old);
    true
}

extern "C" fn record_now(this: Id, _: Sel) -> bool {
    record(this, 0, 0.0)
}

extern "C" fn record_at(this: Id, _: Sel, time: f64) -> bool {
    record(this, (time.max(0.0) * 1e9) as u64, 0.0)
}

extern "C" fn record_for(this: Id, _: Sel, duration: f64) -> bool {
    record(this, 0, duration)
}

extern "C" fn record_at_for(this: Id, _: Sel, time: f64, duration: f64) -> bool {
    record(this, (time.max(0.0) * 1e9) as u64, duration)
}

fn let_ear_go(recorder: &Recorder) {
    let ear = lock(&recorder.ear).take();
    drop(ear);
}

extern "C" fn pause(this: Id, _: Sel) {
    let Some(recorder) = recorder_of(this) else {
        return;
    };
    {
        let mut take = lock(&recorder.take);
        if take.phase != Phase::Recording {
            return;
        }
        take.phase = Phase::Paused;
    }
    let_ear_go(&recorder);
}

/// What the delegate is told besides the recorder.
enum Said {
    Ended(bool),
    Trouble(Id),
}

/// Posts the delegate's message on the main thread, holding what it names until it is heard.
fn tell(this: Id, said: Said) {
    counted::retain(this);
    if let Said::Trouble(error) = said {
        counted::retain(error);
    }
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let (selector, argument) = match said {
            Said::Ended(whole) => ("audioRecorderDidFinishRecording:successfully:", Id::from(whole)),
            Said::Trouble(error) => ("audioRecorderEncodeErrorDidOccur:error:", error),
        };
        let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, selector) {
            runtime::send(delegate, selector, &[this, argument]);
        }
        if let Said::Trouble(error) = said {
            counted::release(error);
        }
        counted::release(this);
    })));
}

/// Closes the file. A recording that was under way or paused is told to the delegate, unless `quiet`.
fn end(this: Id, recorder: &Recorder, quiet: bool) {
    let (open, was_recording) = {
        let mut take = lock(&recorder.take);
        let was = matches!(take.phase, Phase::Recording | Phase::Paused);
        take.phase = Phase::Idle;
        take.frames = 0;
        take.heard.clear();
        take.shown.clear();
        (take.open.take(), was)
    };
    let_ear_go(recorder);
    let Some(mut open) = open else {
        return;
    };
    let last = open.encoder.as_mut().map(Encoder::finish).unwrap_or_default();
    let written = open.file.finish(last);
    if let Err(reason) = &written {
        crate::log!("recording: {reason}");
    }
    if was_recording && !quiet {
        tell(this, Said::Ended(written.is_ok()));
    }
}

extern "C" fn stop(this: Id, _: Sel) {
    if let Some(recorder) = recorder_of(this) {
        end(this, &recorder, false);
    }
}

extern "C" fn delete_recording(this: Id, _: Sel) -> bool {
    let Some(recorder) = recorder_of(this) else {
        return false;
    };
    if lock(&recorder.take).phase == Phase::Recording {
        return false;
    }
    end(this, &recorder, true);
    std::fs::remove_file(&recorder.path).is_ok()
}

/// The app let the recorder go: what it recorded stays a whole file.
fn cleaned_up(this: Id) {
    let gone = lock(&RECORDERS).as_mut().and_then(|all| all.remove(&this));
    if let Some(recorder) = gone {
        end(this, &recorder, true);
    }
}

// ----- The sound as it comes -----

fn heard(this: Id, recorder: &Recorder, block: &Heard) {
    let channels = recorder.format.channels as usize;
    let mut take = lock(&recorder.take);
    let take_now = &mut *take;
    if take_now.phase != Phase::Recording || block.host_time < take_now.start_at {
        return;
    }
    let Some(open) = take_now.open.as_mut() else {
        return;
    };
    let mut samples = open.converter.convert(block.samples);
    let mut frames = (samples.len() / channels) as u64;
    if let Some(limit) = take_now.limit {
        frames = frames.min(limit.saturating_sub(take_now.frames));
        samples.truncate(frames as usize * channels);
    }
    if take_now.metering {
        take_now.heard = (0..channels)
            .map(|channel| {
                let one: Vec<f32> = samples.iter().skip(channel).step_by(channels).copied().collect();
                levels(&one)
            })
            .collect();
    }
    let made: Encoded = open
        .encoder
        .as_mut()
        .map(|encoder| encoder.encode(&samples))
        .unwrap_or_default();
    let written = open.file.write(samples, made, frames);
    take_now.frames += frames;
    let full = take_now.limit.is_some_and(|limit| take_now.frames >= limit);
    drop(take);
    match written {
        Err(reason) => {
            let error = extras::error_autoreleased("NSOSStatusErrorDomain", -1, &reason);
            tell(this, Said::Trouble(error));
            end(this, recorder, false);
        }
        Ok(()) if full => end(this, recorder, false),
        Ok(()) => {}
    }
}

// ----- Times and meters -----

extern "C" fn is_recording(this: Id, _: Sel) -> bool {
    recorder_of(this).is_some_and(|recorder| lock(&recorder.take).phase == Phase::Recording)
}

extern "C" fn current_time(this: Id, _: Sel) -> f64 {
    recorder_of(this).map_or(0.0, |recorder| {
        lock(&recorder.take).frames as f64 / recorder.format.rate
    })
}

extern "C" fn device_current_time(_: Id, _: Sel) -> f64 {
    now_nanos() as f64 / 1e9
}

extern "C" fn update_meters(this: Id, _: Sel) {
    if let Some(recorder) = recorder_of(this) {
        let metering = property_get(this, "meteringEnabled").unwrap_or(0) != 0;
        let mut take = lock(&recorder.take);
        take.metering = metering;
        take.shown = match metering && take.phase == Phase::Recording {
            true => take.heard.clone(),
            false => Vec::new(),
        };
    }
}

fn meter(this: Id, channel: usize, pick: fn((f32, f32)) -> f32) -> f32 {
    recorder_of(this)
        .and_then(|recorder| lock(&recorder.take).shown.get(channel).copied())
        .map_or(QUIETEST, pick)
}

extern "C" fn average_power(this: Id, _: Sel, channel: usize) -> f32 {
    meter(this, channel, |(average, _)| average)
}

extern "C" fn peak_power(this: Id, _: Sel, channel: usize) -> f32 {
    meter(this, channel, |(_, peak)| peak)
}

pub(super) fn register() {
    let class = runtime::class_named("AVAudioRecorder");
    methods(
        class,
        &[
            ("initWithURL:settings:error:", init_with_settings as usize),
            ("initWithURL:format:error:", init_with_format as usize),
            ("settings", settings as usize),
            ("prepareToRecord", prepare_to_record as usize),
            ("record", record_now as usize),
            ("recordAtTime:", record_at as usize),
            ("recordForDuration:", record_for as usize),
            ("recordAtTime:forDuration:", record_at_for as usize),
            ("pause", pause as usize),
            ("stop", stop as usize),
            ("deleteRecording", delete_recording as usize),
            ("isRecording", is_recording as usize),
            ("currentTime", current_time as usize),
            ("deviceCurrentTime", device_current_time as usize),
            ("updateMeters", update_meters as usize),
            ("averagePowerForChannel:", average_power as usize),
            ("peakPowerForChannel:", peak_power as usize),
        ],
    );
    sweeper::sweep_releasing_class(class, cleaned_up);
}
