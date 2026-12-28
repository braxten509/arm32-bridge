//! `AVAssetWriter`: creates QuickTime/MP4 files, manages writing sessions, and finalizes tracks.
//!
//! Used by `super::{inputs, mod}` to coordinate track inputs, session timing, and movie header
//! serialization. Uses `super::{inputs, metadata, movie}`, `crate::apple::media::core_video`,
//! `crate::apple::services::extras`, and `crate::apple::shared`.
//!
//! Main parts, in order: status/file-type constants and `WriterState`, `register`, module-internal
//! writer helpers, and `AVAssetWriter` Objective-C methods.

use std::sync::Mutex;

use super::super::{AUDIO, ERROR_DOMAIN, ERROR_UNKNOWN, VIDEO};
use super::inputs;
use super::metadata;
use super::movie::Movie;
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_video::CmTime;
use crate::apple::services::extras;
use crate::apple::shared::described::Kind::{Copied, Flag, Weak, Whole as Number};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, did_change, methods, will_change};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::leak;

/// `AVAssetWriterStatus` values matching Apple's public enum.
pub(super) const STATUS_UNKNOWN: isize = 0;
pub(super) const STATUS_WRITING: isize = 1;
pub(super) const STATUS_COMPLETED: isize = 2;
pub(super) const STATUS_FAILED: isize = 3;
pub(super) const STATUS_CANCELLED: isize = 4;

/// `AVErrorFileAlreadyExists`.
const ERROR_FILE_ALREADY_EXISTS: isize = -11823;

const FILE_TYPE_QUICKTIME: &str = "com.apple.quicktime-movie";
const FILE_TYPE_MP4: &str = "public.mpeg-4";
const FILE_TYPE_APPLE_VIDEO: &str = "com.apple.m4v-video";
const FILE_TYPE_APPLE_AUDIO: &str = "com.apple.m4a-audio";
const FILE_TYPE_WAVE: &str = "com.microsoft.waveform-audio";
/// The other kinds Apple's writer takes, which this one doesn't write.
const OTHER_APPLE_TYPES: [&str; 10] = [
    "com.scenarist.closed-caption",
    "org.w3.webvtt",
    "public.aiff-audio",
    "org.3gpp.adaptive-multi-rate-audio",
    "com.apple.coreaudio-format",
    "com.apple.immersive-video",
    "public.3gpp",
    "com.apple.itunes-timed-text",
    "public.aifc-audio",
    "com.apple.avfoundation.fragmented-mpeg-4",
];
/// What Apple's exception for another kind of file names.
const FILE_TYPES_SAID: &str = "com.scenarist.closed-caption, org.w3.webvtt, public.aiff-audio, \
    com.apple.m4v-video, org.3gpp.adaptive-multi-rate-audio, com.apple.m4a-audio, com.microsoft.waveform-audio, \
    com.apple.coreaudio-format, com.apple.immersive-video, public.3gpp, public.mpeg-4, \
    com.apple.itunes-timed-text, com.apple.quicktime-movie, public.aifc-audio";
const URL_ERROR_DOMAIN: &str = "NSURLErrorDomain";
/// `NSURLErrorCannotCreateFile`.
const CANNOT_CREATE_FILE: isize = -3000;

const WRITER_PROPERTIES: &[Described] = &[Described {
    name: "AVAssetWriter",
    properties: &[
        ("metadata", Copied),
        ("shouldOptimizeForNetworkUse", Flag(false)),
        ("directoryForTemporaryFiles", Copied),
        ("movieTimeScale", Number(0)),
        ("outputFileTypeProfile", Copied),
        ("delegate", Weak),
    ],
    ..BARE
}];

struct WriterState {
    url: Id,
    path: String,
    file_type: Id,
    quicktime: bool,
    /// A WAVE file, which takes one track of plain sound.
    wave: bool,
    status: isize,
    error: Id,
    inputs: Vec<Id>,
    input_groups: Vec<Id>,
    movie: Option<Movie>,
    session_start: Option<f64>,
    session_end: Option<f64>,
}

impl Drop for WriterState {
    fn drop(&mut self) {
        counted::release(self.url);
        counted::release(self.file_type);
        counted::release(self.error);
        for input in self.inputs.drain(..) {
            inputs::detach_if_owned(input);
            counted::release(input);
        }
        for group in self.input_groups.drain(..) {
            counted::release(group);
        }
    }
}

static WRITERS: Kind<Mutex<WriterState>> = Kind::new("AVAssetWriter");

/// Registers `AVAssetWriter` and all its initializers, properties, and session lifecycle methods.
pub(super) fn register() {
    WRITERS.define();
    extend(WRITER_PROPERTIES);
    let class = WRITERS.class();
    class_methods(
        class,
        &[("assetWriterWithURL:fileType:error:", writer_with_url as usize)],
    );
    methods(
        class,
        &[
            ("initWithURL:fileType:error:", writer_init_url as usize),
            ("initWithContentType:", writer_init_content_type as usize),
            ("outputURL", writer_output_url as usize),
            ("outputFileType", writer_output_file_type as usize),
            ("availableMediaTypes", writer_available_media_types as usize),
            ("status", writer_status_method as usize),
            ("error", writer_error as usize),
            ("movieFragmentInterval", writer_fragment_interval as usize),
            ("setMovieFragmentInterval:", writer_set_fragment_interval as usize),
            ("overallDurationHint", writer_duration_hint as usize),
            ("setOverallDurationHint:", writer_set_duration_hint as usize),
            ("initialSegmentStartTime", writer_initial_segment_start as usize),
            ("setInitialSegmentStartTime:", writer_set_initial_segment_start as usize),
            ("preferredOutputSegmentInterval", writer_segment_interval as usize),
            (
                "setPreferredOutputSegmentInterval:",
                writer_set_segment_interval as usize,
            ),
            ("inputs", writer_inputs as usize),
            ("inputGroups", writer_input_groups as usize),
            (
                "canApplyOutputSettings:forMediaType:",
                writer_can_apply_settings as usize,
            ),
            ("canAddInput:", writer_can_add_input as usize),
            ("addInput:", writer_add_input as usize),
            ("canAddInputGroup:", writer_can_add_input_group as usize),
            ("addInputGroup:", writer_add_input_group as usize),
            ("startWriting", writer_start_writing as usize),
            ("startSessionAtSourceTime:", writer_start_session as usize),
            ("endSessionAtSourceTime:", writer_end_session as usize),
            ("cancelWriting", writer_cancel_writing as usize),
            ("finishWriting", writer_finish_writing as usize),
            (
                "finishWritingWithCompletionHandler:",
                writer_finish_with_handler as usize,
            ),
        ],
    );
}

/// Returns the current `AVAssetWriterStatus` of `writer`.
pub(super) fn status_of(writer: Id) -> isize {
    let Some(lock) = WRITERS.value(writer) else {
        return STATUS_FAILED;
    };
    lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).status
}

/// Runs `work` on the writer's active `Movie` and session start time, if writing is underway.
pub(super) fn with_movie<Output>(
    writer: Id,
    work: impl FnOnce(&mut Movie, Option<f64>) -> Result<Output, String>,
) -> Result<Output, String> {
    let Some(lock) = WRITERS.value(writer) else {
        return Err("the asset writer is gone".into());
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if state.status != STATUS_WRITING {
        return Err("the asset writer is not writing".into());
    }
    let session_start = state.session_start;
    let Some(movie) = state.movie.as_mut() else {
        return Err("the movie file is not open".into());
    };
    work(movie, session_start)
}

/// Transitions `writer` into `STATUS_FAILED` with an `AVFoundationErrorDomain` error, and throws
/// its unfinished file away. A writer that ended already stays as it ended.
pub(super) fn fail_writer(writer: Id, code: isize, message: &str) {
    fail_in(writer, ERROR_DOMAIN, code, message);
}

fn fail_in(writer: Id, domain: &str, code: isize, message: &str) {
    let Some(lock) = WRITERS.value(writer) else {
        return;
    };
    will_change(writer, "status");
    will_change(writer, "error");
    let (old_error, movie) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(state.status, STATUS_UNKNOWN | STATUS_WRITING) {
            state.status = STATUS_FAILED;
            let new_error = extras::error(domain, code, message);
            (std::mem::replace(&mut state.error, new_error), state.movie.take())
        } else {
            (0, None)
        }
    };
    drop(movie);
    counted::release(old_error);
    did_change(writer, "error");
    did_change(writer, "status");
}

fn is_supported_file_type(kind: &str) -> bool {
    matches!(
        kind,
        FILE_TYPE_QUICKTIME | FILE_TYPE_MP4 | FILE_TYPE_APPLE_VIDEO | FILE_TYPE_APPLE_AUDIO | FILE_TYPE_WAVE
    )
}

/// Apple's exception for a method called in the wrong state.
fn raise_wrong_status(method: &str, status: isize) {
    collections::raise_named(
        "NSInternalInconsistencyException",
        format!("*** -[AVAssetWriter {method}] Cannot call method when status is {status}"),
    );
}

fn set_out_error(error: *mut Id, message: &str) {
    if !error.is_null() {
        let created = extras::error(ERROR_DOMAIN, ERROR_UNKNOWN, message);
        unsafe { *error = counted::autorelease(created) };
    }
}

fn url_file_path(url: Id) -> Option<String> {
    if url == 0 || !runtime::responds(url, "path") {
        return None;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    (!path.is_empty()).then_some(path)
}

fn read_time_property(object: Id, key: &'static str) -> CmTime {
    property_get(object, key)
        .map(|pointer| unsafe { *(pointer as *const CmTime) })
        .unwrap_or(CmTime::INVALID)
}

fn store_time_property(object: Id, key: &'static str, value: CmTime) {
    property_set(object, key, leak(value) as u64);
}

extern "C-unwind" fn writer_with_url(class: Class, _: Sel, url: Id, file_type: Id, error: *mut Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let initialized = writer_init_url(instance, 0, url, file_type, error);
    if initialized == 0 {
        0
    } else {
        counted::autorelease(initialized)
    }
}

extern "C-unwind" fn writer_init_url(this: Id, _: Sel, url: Id, file_type: Id, error: *mut Id) -> Id {
    if url == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[AVAssetWriter initWithURL:fileType:error:] invalid parameter not satisfying: outputURL != nil"
                .to_string(),
        );
        return 0;
    }
    let Some(path) = url_file_path(url) else {
        set_out_error(error, "The output URL is not a local file path");
        return 0;
    };
    let kind_text = string::get(file_type);
    if !is_supported_file_type(&kind_text) {
        if !OTHER_APPLE_TYPES.contains(&kind_text.as_str()) {
            collections::raise_named(
                "NSInvalidArgumentException",
                format!(
                    "*** -[AVAssetWriter initWithURL:fileType:error:] Invalid file type UTI.  Available file \
                     types are: {FILE_TYPES_SAID}"
                ),
            );
            return 0;
        }
        set_out_error(error, "This output file type is not supported");
        return 0;
    }
    let state = WriterState {
        url: counted::retain(url),
        path,
        file_type: if file_type != 0 {
            runtime::send(file_type, "copy", &[])
        } else {
            string::make(FILE_TYPE_MP4)
        },
        quicktime: kind_text == FILE_TYPE_QUICKTIME,
        wave: kind_text == FILE_TYPE_WAVE,
        status: STATUS_UNKNOWN,
        error: 0,
        inputs: Vec::new(),
        input_groups: Vec::new(),
        movie: None,
        session_start: None,
        session_end: None,
    };
    WRITERS.adopt(this, Mutex::new(state))
}

extern "C" fn writer_init_content_type(this: Id, _: Sel, content_type: Id) -> Id {
    let identifier = if content_type != 0 && runtime::responds(content_type, "identifier") {
        string::get(runtime::send(content_type, "identifier", &[]))
    } else {
        FILE_TYPE_MP4.to_string()
    };
    let state = WriterState {
        url: 0,
        path: String::new(),
        file_type: string::make(&identifier),
        quicktime: identifier == FILE_TYPE_QUICKTIME,
        wave: identifier == FILE_TYPE_WAVE,
        status: STATUS_UNKNOWN,
        error: 0,
        inputs: Vec::new(),
        input_groups: Vec::new(),
        movie: None,
        session_start: None,
        session_end: None,
    };
    WRITERS.adopt(this, Mutex::new(state))
}

extern "C" fn writer_output_url(this: Id, _: Sel) -> Id {
    WRITERS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).url
    })
}

extern "C" fn writer_output_file_type(this: Id, _: Sel) -> Id {
    WRITERS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).file_type
    })
}

extern "C" fn writer_available_media_types(_this: Id, _: Sel) -> Id {
    let items = [
        string::make(VIDEO),
        string::make(AUDIO),
        string::make("text"),
        string::make("sbtl"),
        string::make("meta"),
    ];
    let array = collections::array_autoreleased(&items);
    for item in items {
        counted::release(item);
    }
    array
}

extern "C" fn writer_status_method(this: Id, _: Sel) -> isize {
    status_of(this)
}

extern "C" fn writer_error(this: Id, _: Sel) -> Id {
    WRITERS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).error
    })
}

extern "C" fn writer_fragment_interval(this: Id, _: Sel) -> CmTime {
    read_time_property(this, "movieFragmentInterval")
}

extern "C" fn writer_set_fragment_interval(this: Id, _: Sel, value: CmTime) {
    store_time_property(this, "movieFragmentInterval", value);
}

extern "C" fn writer_duration_hint(this: Id, _: Sel) -> CmTime {
    read_time_property(this, "overallDurationHint")
}

extern "C" fn writer_set_duration_hint(this: Id, _: Sel, value: CmTime) {
    store_time_property(this, "overallDurationHint", value);
}

extern "C" fn writer_initial_segment_start(this: Id, _: Sel) -> CmTime {
    read_time_property(this, "initialSegmentStartTime")
}

extern "C" fn writer_set_initial_segment_start(this: Id, _: Sel, value: CmTime) {
    store_time_property(this, "initialSegmentStartTime", value);
}

extern "C" fn writer_segment_interval(this: Id, _: Sel) -> CmTime {
    read_time_property(this, "preferredOutputSegmentInterval")
}

extern "C" fn writer_set_segment_interval(this: Id, _: Sel, value: CmTime) {
    store_time_property(this, "preferredOutputSegmentInterval", value);
}

extern "C" fn writer_inputs(this: Id, _: Sel) -> Id {
    let Some(lock) = WRITERS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let list = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .inputs
        .clone();
    collections::array_autoreleased(&list)
}

extern "C" fn writer_input_groups(this: Id, _: Sel) -> Id {
    let Some(lock) = WRITERS.value(this) else {
        return collections::array_autoreleased(&[]);
    };
    let list = lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .input_groups
        .clone();
    collections::array_autoreleased(&list)
}

extern "C" fn writer_can_apply_settings(_this: Id, _: Sel, settings: Id, media_type: Id) -> bool {
    let media = string::get(media_type);
    let known = matches!(media.as_str(), VIDEO | AUDIO | "text" | "sbtl" | "clcp" | "meta");
    known && (media != VIDEO || settings == 0 || super::encoding::known_codec(settings))
}

extern "C" fn writer_can_add_input(this: Id, _: Sel, input: Id) -> bool {
    if input == 0 {
        return false;
    }
    let Some(lock) = WRITERS.value(this) else {
        return false;
    };
    let (quicktime, wave, taken) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !is_new_to(&state, input) {
            return false;
        }
        (state.quicktime, state.wave, !state.inputs.is_empty())
    };
    match wave {
        true => !taken && inputs::fits_wave(input),
        false => inputs::fits_file(input, quicktime),
    }
}

fn is_new_to(state: &WriterState, input: Id) -> bool {
    state.status == STATUS_UNKNOWN && !state.inputs.contains(&input) && inputs::owner_of(input) == 0
}

extern "C-unwind" fn writer_add_input(this: Id, _: Sel, input: Id) {
    let Some(lock) = WRITERS.value(this).filter(|_| input != 0) else {
        return;
    };
    let (status, new) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.status, is_new_to(&state, input))
    };
    if status != STATUS_UNKNOWN {
        return raise_wrong_status("addInput:", status);
    }
    if !new {
        return;
    }
    lock.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .inputs
        .push(counted::retain(input));
    inputs::attach_to_writer(input, this);
}

extern "C" fn writer_can_add_input_group(this: Id, _: Sel, group: Id) -> bool {
    if group == 0 {
        return false;
    }
    let Some(lock) = WRITERS.value(this) else {
        return false;
    };
    let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.status == STATUS_UNKNOWN && !state.input_groups.contains(&group)
}

extern "C-unwind" fn writer_add_input_group(this: Id, selector: Sel, group: Id) {
    if !writer_can_add_input_group(this, selector, group) {
        return;
    }
    for input in collections::array_items(runtime::send(group, "inputs", &[])) {
        if writer_can_add_input(this, selector, input) {
            writer_add_input(this, selector, input);
        }
    }
    if let Some(lock) = WRITERS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .input_groups
            .push(counted::retain(group));
    }
}

extern "C-unwind" fn writer_start_writing(this: Id, _: Sel) -> bool {
    let Some(lock) = WRITERS.value(this) else {
        return false;
    };
    let (status, path, quicktime, wave, input_list) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let kind = (state.quicktime, state.wave);
        (state.status, state.path.clone(), kind.0, kind.1, state.inputs.clone())
    };
    if status != STATUS_UNKNOWN {
        raise_wrong_status("startWriting", status);
        return false;
    }
    if path.is_empty() {
        return false;
    }
    let metadata_list = runtime::send(this, "metadata", &[]);
    let made = match wave {
        true => Movie::create_wave(&path),
        false => Movie::create(&path, quicktime),
    };
    let mut movie = match made {
        Ok(movie) => movie,
        Err(error) => {
            match error.kind() {
                std::io::ErrorKind::AlreadyExists => fail_writer(this, ERROR_FILE_ALREADY_EXISTS, "Cannot Save"),
                std::io::ErrorKind::NotFound => {
                    fail_in(this, URL_ERROR_DOMAIN, CANNOT_CREATE_FILE, "Cannot create file");
                }
                _ => fail_writer(this, ERROR_UNKNOWN, &format!("Cannot create movie file: {error}")),
            }
            return false;
        }
    };
    movie.facts = metadata::extract_pairs(metadata_list);
    for input in &input_list {
        inputs::prepare_track(*input, &mut movie);
    }
    will_change(this, "status");
    {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.movie = Some(movie);
        state.status = STATUS_WRITING;
    }
    did_change(this, "status");
    true
}

extern "C-unwind" fn writer_start_session(this: Id, _: Sel, start_time: CmTime) {
    let Some(lock) = WRITERS.value(this) else {
        return;
    };
    let status = status_of(this);
    if status != STATUS_WRITING {
        return raise_wrong_status("startSessionAtSourceTime:", status);
    }
    let inputs_to_wake = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.session_start = Some(if start_time.is_numeric() {
            start_time.seconds()
        } else {
            0.0
        });
        state.inputs.clone()
    };
    for input in inputs_to_wake {
        inputs::notify_ready_if_requested(input);
    }
}

extern "C" fn writer_end_session(this: Id, _: Sel, end_time: CmTime) {
    if let Some(lock) = WRITERS.value(this) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.status == STATUS_WRITING && end_time.is_numeric() {
            state.session_end = Some(end_time.seconds());
        }
    }
}

extern "C" fn writer_cancel_writing(this: Id, _: Sel) {
    let Some(lock) = WRITERS.value(this) else {
        return;
    };
    will_change(this, "status");
    // A finish under way sees this and throws its file away.
    let (movie, input_list) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if matches!(state.status, STATUS_UNKNOWN | STATUS_WRITING) {
            state.status = STATUS_CANCELLED;
            (state.movie.take(), state.inputs.clone())
        } else {
            (None, Vec::new())
        }
    };
    for input in input_list {
        inputs::mark_input_finished(input);
    }
    drop(movie);
    did_change(this, "status");
}

fn finish_sync(writer: Id) -> bool {
    let Some(lock) = WRITERS.value(writer) else {
        return false;
    };
    let optimize = (runtime::send(writer, "shouldOptimizeForNetworkUse", &[]) & 0xFF) != 0;
    let (mut movie, input_list, session_start, session_end) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.status != STATUS_WRITING {
            return state.status == STATUS_COMPLETED;
        }
        let Some(movie) = state.movie.take() else {
            return false;
        };
        (movie, state.inputs.clone(), state.session_start, state.session_end)
    };
    for input in input_list {
        if let Err(error) = inputs::finish_input(input, &mut movie, session_start) {
            fail_writer(writer, ERROR_UNKNOWN, &error);
            return false;
        }
    }
    movie.finalize_timings(session_start, session_end);
    if let Err(error) = movie.finish(optimize) {
        fail_writer(writer, ERROR_UNKNOWN, &format!("Cannot finish movie file: {error}"));
        return false;
    }
    will_change(writer, "status");
    let completed = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let completed = state.status == STATUS_WRITING;
        if completed {
            state.status = STATUS_COMPLETED;
            movie.keep();
        }
        completed
    };
    did_change(writer, "status");
    completed
}

/// Whether finishing is called where Apple raises: before the writing began, or after it was done.
fn finish_is_wrong(writer: Id, method: &str) -> bool {
    let status = status_of(writer);
    let wrong = WRITERS.value(writer).is_some() && matches!(status, STATUS_UNKNOWN | STATUS_COMPLETED);
    if wrong {
        raise_wrong_status(method, status);
    }
    wrong
}

extern "C-unwind" fn writer_finish_writing(this: Id, _: Sel) -> bool {
    !finish_is_wrong(this, "finishWriting") && finish_sync(this)
}

extern "C-unwind" fn writer_finish_with_handler(this: Id, _: Sel, handler: usize) {
    if finish_is_wrong(this, "finishWritingWithCompletionHandler:") {
        return;
    }
    finish_sync(this);
    done_blocks::tell(handler, &[]);
}
