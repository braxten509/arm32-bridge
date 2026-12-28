//! `AVCaptureMovieFileOutput`: the camera's pictures and the microphone's sound recorded as a film.
//!
//! Used by `super::session` (which connections it has, and when a session ends or stops), `super::frames`
//! for its pictures and `super::sound_output` for its sound. Uses `writer::FilmFile` for the file.
//!
//! As on an iPhone the pictures are stored as the camera lies and the file says how to turn them. The file is
//! made when the first picture comes. The delegate hears on a thread that isn't the main one.
//!
//! Main parts, in order: what is kept for a recording, `register`, the settings, starting and ending, and the
//! pictures and sound as they come.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::super::writer::{turned, FilmFile, FilmShape};
use super::super::ERROR_DOMAIN;
use super::session::{self, connection_of};
use super::sound_output;
use super::sound_output::sound_connection_of;
use crate::apple::audio::microphone::{Converter, RATE};
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::CmTime;
use crate::apple::media::video_toolbox::pictures::Picture;
use crate::apple::services::extras;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const MOVIE: &str = "AVCaptureMovieFileOutput";
const STARTED: &str = "captureOutput:didStartRecordingToOutputFileAtURL:fromConnections:";
const FINISHED: &str = "captureOutput:didFinishRecordingToOutputFileAtURL:fromConnections:error:";
const SESSION_NOT_RUNNING: isize = -11803;
const NO_DATA: isize = -11805;
const DISK_FULL: isize = -11807;
const MOST_DURATION: isize = -11810;
const MOST_SIZE: isize = -11811;
const FILE_EXISTS: isize = -11823;
const UNKNOWN: isize = -11800;

/// One recording, from the game's start to its end.
struct Recording {
    path: String,
    url: Id,
    delegate: Id,
    hevc: bool,
    /// The turn the game asked for when it started, in degrees.
    angle: i32,
    frame_rate: f32,
    file: Option<FilmFile>,
    /// The phone's time the pictures are counted from, moved along by the pauses.
    paused_for: f64,
    paused_at: Option<f64>,
    most_duration: f64,
    most_size: u64,
    sound: Converter,
}

/// What an output shows of a recording, going on or past.
#[derive(Default)]
struct Past {
    duration: f64,
    size: u64,
}

type Shared = Arc<Mutex<Option<Recording>>>;

static RECORDINGS: Mutex<Option<HashMap<Id, (Shared, Past)>>> = Mutex::new(None);

fn outputs() -> MutexGuard<'static, Option<HashMap<Id, (Shared, Past)>>> {
    RECORDINGS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn recording_of(output: Id) -> Option<Shared> {
    outputs().as_ref()?.get(&output).map(|(shared, _)| shared.clone())
}

fn locked(shared: &Shared) -> MutexGuard<'_, Option<Recording>> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> f64 {
    crate::apple_system::mach::now_nanos() as f64 / 1e9
}

pub(super) fn register() {
    // The class is there already, described for a phone without a camera.
    if runtime::class_named(MOVIE) == 0 {
        define_class(MOVIE, "AVCaptureOutput", 8);
    }
    methods(
        runtime::class_named(MOVIE),
        &[
            ("startRecordingToOutputFileURL:recordingDelegate:", start as usize),
            ("stopRecording", stop as usize),
            ("pauseRecording", pause as usize),
            ("resumeRecording", resume as usize),
            ("isRecording", recording_now as usize),
            ("isRecordingPaused", is_paused as usize),
            ("outputFileURL", output_url as usize),
            ("recordingDelegate", recording_delegate as usize),
            ("recordedDuration", recorded_duration as usize),
            ("recordedFileSize", recorded_size as usize),
            ("maxRecordedDuration", most_duration as usize),
            ("setMaxRecordedDuration:", set_most_duration as usize),
            ("maxRecordedFileSize", most_size as usize),
            ("setMaxRecordedFileSize:", set_most_size as usize),
            ("minFreeDiskSpaceLimit", least_space as usize),
            ("setMinFreeDiskSpaceLimit:", set_least_space as usize),
            ("movieFragmentInterval", fragment_interval as usize),
            ("setMovieFragmentInterval:", set_fragment_interval as usize),
            ("availableVideoCodecTypes", codecs as usize),
            ("setOutputSettings:forConnection:", set_settings as usize),
            ("outputSettingsForConnection:", settings_of as usize),
            ("metadata", metadata as usize),
            ("setMetadata:", set_metadata as usize),
        ],
    );
}

pub(super) fn is_movie_output(output: Id) -> bool {
    runtime::is_kind_of(output, runtime::class_named(MOVIE))
}

// ----- Settings -----

fn time_property(object: Id, key: &'static str, usual: CmTime) -> CmTime {
    property_get(object, key).map_or(usual, |held| {
        // SAFETY: only `set_time_property` writes these keys, with a leaked time.
        unsafe { *(held as *const CmTime) }
    })
}

fn set_time_property(object: Id, key: &'static str, time: CmTime) {
    match property_get(object, key) {
        // SAFETY: as above; the place is this object's own.
        Some(held) => unsafe { *(held as *mut CmTime) = time },
        None => property_set(object, key, Box::into_raw(Box::new(time)) as u64),
    }
}

extern "C" fn most_duration(this: Id, _: Sel) -> CmTime {
    time_property(this, "maxRecordedDuration", CmTime::INVALID)
}

extern "C" fn set_most_duration(this: Id, _: Sel, duration: CmTime) {
    set_time_property(this, "maxRecordedDuration", duration);
}

extern "C" fn fragment_interval(this: Id, _: Sel) -> CmTime {
    time_property(this, "movieFragmentInterval", CmTime::new(10, 1))
}

extern "C" fn set_fragment_interval(this: Id, _: Sel, interval: CmTime) {
    set_time_property(this, "movieFragmentInterval", interval);
}

extern "C" fn most_size(this: Id, _: Sel) -> i64 {
    property_get(this, "maxRecordedFileSize").unwrap_or(0) as i64
}

extern "C" fn set_most_size(this: Id, _: Sel, size: i64) {
    property_set(this, "maxRecordedFileSize", size.max(0) as u64);
}

extern "C" fn least_space(this: Id, _: Sel) -> i64 {
    property_get(this, "minFreeDiskSpaceLimit").unwrap_or(0) as i64
}

extern "C" fn set_least_space(this: Id, _: Sel, size: i64) {
    property_set(this, "minFreeDiskSpaceLimit", size.max(0) as u64);
}

extern "C" fn codecs(this: Id, _: Sel) -> Id {
    let names: &[&str] = match connection_of(this) {
        0 => &[],
        _ => &["avc1", "hvc1"],
    };
    let names: Vec<Id> = names.iter().map(|&name| string::hand_out(name)).collect();
    collections::array_autoreleased(&names)
}

extern "C" fn set_settings(this: Id, _: Sel, settings: Id, _connection: Id) {
    property_set_object(this, "movieSettings", settings);
}

extern "C" fn settings_of(this: Id, _: Sel, _connection: Id) -> Id {
    property_get(this, "movieSettings").unwrap_or(0) as Id
}

extern "C" fn metadata(this: Id, _: Sel) -> Id {
    property_get(this, "metadata").unwrap_or(0) as Id
}

extern "C" fn set_metadata(this: Id, _: Sel, items: Id) {
    property_set_object(this, "metadata", items);
}

fn wants_hevc(output: Id) -> bool {
    let settings = property_get(output, "movieSettings").unwrap_or(0) as Id;
    if settings == 0 {
        return false;
    }
    let codec = collections::dictionary_named(settings, "AVVideoCodecKey");
    codec != 0 && matches!(string::get(codec).as_str(), "hvc1" | "hev1")
}

// ----- Starting and ending -----

extern "C-unwind" fn start(this: Id, _: Sel, url: Id, delegate: Id) {
    let connection = connection_of(this);
    if connection == 0 && sound_connection_of(this) == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[AVCaptureMovieFileOutput startRecordingToOutputFileURL:recordingDelegate:] \
             No active/enabled connections"
                .to_string(),
        );
        return;
    }
    if url == 0 || is_recording(this) {
        return;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    counted::retain(url);
    counted::retain(delegate);
    let duration = most_duration(this, 0);
    let device = session::device_of(property_get(this, "session").unwrap_or(0) as Id);
    let recording = Recording {
        hevc: wants_hevc(this),
        angle: if connection == 0 { 0 } else { session::angle(connection) },
        frame_rate: device.map_or(30.0, |device| super::devices::frames_for(device) as f32),
        file: None,
        paused_for: 0.0,
        paused_at: None,
        most_duration: if duration.is_numeric() { duration.seconds() } else { 0.0 },
        most_size: most_size(this, 0) as u64,
        sound: Converter::new(RATE, 1),
        path,
        url,
        delegate,
    };
    let exists = std::path::Path::new(&recording.path).exists();
    let shared = {
        let mut all = outputs();
        let entry = all.get_or_insert_with(HashMap::new).entry(this).or_default();
        entry.1 = Past::default();
        entry.0.clone()
    };
    if exists {
        finished(this, recording, Some((FILE_EXISTS, "Cannot Save", false)));
        return;
    }
    *locked(&shared) = Some(recording);
    sound_follows(this);
}

/// The microphone runs for a recording only while it goes on; called with no lock held.
fn sound_follows(output: Id) {
    let session = property_get(output, "session").unwrap_or(0) as Id;
    if session != 0 {
        sound_output::refresh(session);
    }
}

/// Takes the recording out of the output; whoever does this finishes it.
fn take(output: Id) -> Option<Recording> {
    let shared = recording_of(output)?;
    let mut recording = locked(&shared);
    recording.take()
}

/// Closes the file and tells the delegate, away from the caller's thread.
fn finished(output: Id, mut recording: Recording, problem: Option<(isize, &'static str, bool)>) {
    // Every end of a recording comes through here.
    sound_follows(output);
    counted::retain(output);
    done_blocks::run(0, move || {
        let mut problem = problem;
        if let Some(file) = recording.file.take() {
            if let Err(reason) = file.finish() {
                crate::log!("AVCaptureMovieFileOutput: {reason}");
                problem.get_or_insert((UNKNOWN, "The operation could not be completed", false));
            }
        } else {
            problem.get_or_insert((NO_DATA, "Cannot Record", false));
        }
        let error = problem.map_or(0, |(code, text, whole)| error_of(code, text, whole));
        let connections = connections_of(output);
        if runtime::responds(recording.delegate, FINISHED) {
            runtime::send(
                recording.delegate,
                FINISHED,
                &[output, recording.url, connections, error],
            );
        }
        for object in [recording.url, recording.delegate, output] {
            counted::release(object);
        }
    });
}

/// The error a recording ends with; `whole` says the file is nevertheless complete.
fn error_of(code: isize, text: &str, whole: bool) -> Id {
    if !whole {
        return extras::error_autoreleased(ERROR_DOMAIN, code, text);
    }
    let info = collections::dictionary_from(&[
        (
            string::hand_out("AVErrorRecordingSuccessfullyFinishedKey"),
            collections::number_bool(true),
        ),
        (string::hand_out("NSLocalizedDescription"), string::hand_out(text)),
    ]);
    runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[string::hand_out(ERROR_DOMAIN), code as usize, info],
    )
}

fn connections_of(output: Id) -> Id {
    let all: Vec<Id> = [connection_of(output), sound_connection_of(output)]
        .into_iter()
        .filter(|&connection| connection != 0)
        .collect();
    collections::array_autoreleased(&all)
}

extern "C" fn stop(this: Id, _: Sel) {
    if let Some(recording) = take(this) {
        finished(this, recording, None);
    }
}

/// The session stopped or the output left it: a recording ends, complete.
pub(super) fn interrupted(output: Id) {
    if let Some(recording) = take(output) {
        finished(output, recording, Some((SESSION_NOT_RUNNING, "Cannot Record", true)));
    }
}

/// The output is let go of.
pub(super) fn gone(output: Id) {
    let entry = outputs().as_mut().and_then(|all| all.remove(&output));
    let Some((shared, _)) = entry else {
        return;
    };
    let recording = locked(&shared).take();
    if let Some(mut recording) = recording {
        if let Some(file) = recording.file.take() {
            if let Err(reason) = file.finish() {
                crate::log!("AVCaptureMovieFileOutput: {reason}");
            }
        }
        for object in [recording.url, recording.delegate] {
            counted::release(object);
        }
    }
}

extern "C" fn pause(this: Id, _: Sel) {
    if let Some(shared) = recording_of(this) {
        if let Some(recording) = locked(&shared).as_mut() {
            recording.paused_at.get_or_insert_with(now);
        }
    }
    sound_follows(this);
}

extern "C" fn resume(this: Id, _: Sel) {
    if let Some(shared) = recording_of(this) {
        if let Some(recording) = locked(&shared).as_mut() {
            if let Some(since) = recording.paused_at.take() {
                recording.paused_for += now() - since;
            }
        }
    }
    sound_follows(this);
}

pub(super) fn is_recording(output: Id) -> bool {
    recording_of(output).is_some_and(|shared| locked(&shared).is_some())
}

/// Whether a recording goes on that takes sound now.
pub(super) fn hears(output: Id) -> bool {
    recording_of(output).is_some_and(|shared| {
        locked(&shared)
            .as_ref()
            .is_some_and(|recording| recording.paused_at.is_none())
    })
}

extern "C" fn recording_now(this: Id, _: Sel) -> bool {
    is_recording(this)
}

extern "C" fn is_paused(this: Id, _: Sel) -> bool {
    recording_of(this).is_some_and(|shared| {
        locked(&shared)
            .as_ref()
            .is_some_and(|recording| recording.paused_at.is_some())
    })
}

fn of_recording(output: Id, pick: fn(&Recording) -> Id) -> Id {
    recording_of(output).map_or(0, |shared| locked(&shared).as_ref().map_or(0, pick))
}

extern "C" fn output_url(this: Id, _: Sel) -> Id {
    of_recording(this, |recording| recording.url)
}

extern "C" fn recording_delegate(this: Id, _: Sel) -> Id {
    of_recording(this, |recording| recording.delegate)
}

extern "C" fn recorded_duration(this: Id, _: Sel) -> CmTime {
    let seconds = outputs()
        .as_ref()
        .and_then(|all| all.get(&this))
        .map_or(0.0, |(_, past)| past.duration);
    CmTime::new((seconds * 600.0) as i64, 600)
}

extern "C" fn recorded_size(this: Id, _: Sel) -> i64 {
    outputs()
        .as_ref()
        .and_then(|all| all.get(&this))
        .map_or(0, |(_, past)| past.size as i64)
}

// ----- Pictures and sound -----

fn shape<'a>(recording: &'a Recording, picture: &Picture) -> FilmShape<'a> {
    let (width, height) = (picture.width & !1, picture.height & !1);
    FilmShape {
        path: &recording.path,
        quicktime: !recording.path.to_ascii_lowercase().ends_with(".mp4"),
        hevc: recording.hevc,
        width,
        height,
        transform: turned(recording.angle, width, height),
        frame_rate: recording.frame_rate,
        sound: Some((RATE as u32, 1)),
    }
}

/// A picture of the camera as it lies.
pub(super) fn picture(output: Id, picture: &Picture) {
    let Some(shared) = recording_of(output) else {
        return;
    };
    let mut guard = locked(&shared);
    let Some(recording) = guard.as_mut() else {
        return;
    };
    if recording.paused_at.is_some() {
        return;
    }
    let first = recording.file.is_none();
    if first {
        match FilmFile::create(&shape(recording, picture)) {
            Ok(file) => recording.file = Some(file),
            Err(reason) => {
                crate::log!("AVCaptureMovieFileOutput: {reason}");
                let recording = guard.take();
                drop(guard);
                if let Some(recording) = recording {
                    finished(output, recording, Some((UNKNOWN, "Cannot Record", false)));
                }
                return;
            }
        }
    }
    let time = now() - recording.paused_for;
    let Some(file) = recording.file.as_mut() else {
        return;
    };
    let written = file.picture(picture, time);
    let past = Past {
        duration: file.duration(),
        size: file.size(),
    };
    let full = if written.is_err() {
        Some((DISK_FULL, "Cannot Record", false))
    } else if recording.most_duration > 0.0 && past.duration >= recording.most_duration {
        Some((MOST_DURATION, "Recording Stopped", true))
    } else if recording.most_size > 0 && past.size >= recording.most_size {
        Some((MOST_SIZE, "Recording Stopped", true))
    } else {
        None
    };
    let started = first.then_some((recording.delegate, recording.url));
    let done = if full.is_some() { guard.take() } else { None };
    drop(guard);
    if let Some(entry) = outputs().as_mut().and_then(|all| all.get_mut(&output)) {
        entry.1 = past;
    }
    if let Some((delegate, url)) = started {
        tell_started(output, delegate, url);
    }
    if let Some(recording) = done {
        finished(output, recording, full);
    }
}

fn tell_started(output: Id, delegate: Id, url: Id) {
    for object in [output, delegate, url] {
        counted::retain(object);
    }
    done_blocks::run(0, move || {
        if runtime::responds(delegate, STARTED) {
            runtime::send(delegate, STARTED, &[output, url, connections_of(output)]);
        }
        for object in [output, delegate, url] {
            counted::release(object);
        }
    });
}

/// Sound of the microphone's, one channel at its own rate, first heard at `host_time` nanoseconds.
pub(super) fn sound(output: Id, samples: &[f32], host_time: u64) {
    let Some(shared) = recording_of(output) else {
        return;
    };
    let mut guard = locked(&shared);
    let Some(recording) = guard.as_mut() else {
        return;
    };
    if recording.paused_at.is_some() {
        return;
    }
    let time = host_time as f64 / 1e9 - recording.paused_for;
    let samples = recording.sound.convert(samples);
    let Some(file) = recording.file.as_mut() else {
        return;
    };
    if let Err(reason) = file.sound(&samples, time) {
        crate::log!("AVCaptureMovieFileOutput: {reason}");
    }
}
