//! `AVAssetWriterInput`: encodes video/audio/text/metadata samples and writes them to a `Movie`.
//!
//! Used by `super::{adaptors, asset_writer, caption_adaptors, mod}`. Uses `super::{asset_writer,
//! movie}`, `crate::apple::audio::{audio_file, audio_queue}`, `crate::apple::media::{core_video,
//! video_toolbox}`, `crate::apple::graphics::geometry`, and `crate::apple::shared`.
//!
//! Main parts, in order: default encoding constants and `InputState`, `register`, module-internal
//! writer/adaptor hooks, sample encoding helpers, and `AVAssetWriterInput` Objective-C handlers.

use std::sync::Mutex;

use super::super::{AUDIO, ERROR_UNKNOWN, VIDEO};
use super::asset_writer::{self, STATUS_WRITING};
use super::encoding::{encode_and_write_picture, known_codec, parse_video_settings, settings_fault, update_video_atom};
use super::movie::{Media, Movie, Packet};
use super::sound_track::{Place, SoundTrack};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Size, Transform, IDENTITY};
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::media::video_toolbox::encoder::VideoEncoder;
use crate::apple::media::video_toolbox::format_description::codec_config_from_description;
use crate::apple::media::video_toolbox::sample_buffers::read_sample_packet;
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Text, Whole as Number};
use crate::apple::shared::described::{extend, Described, BARE};
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const DEFAULT_VIDEO_WIDTH: usize = 640;
pub(super) const DEFAULT_VIDEO_HEIGHT: usize = 480;

const INPUT_PROPERTIES: &[Described] = &[Described {
    name: "AVAssetWriterInput",
    properties: &[
        ("expectsMediaDataInRealTime", Flag(false)),
        ("languageCode", Copied),
        ("extendedLanguageTag", Copied),
        ("mediaTimeScale", Number(0)),
        ("marksOutputTrackAsEnabled", Flag(true)),
        ("preferredVolume", Single(1.0)),
        ("performsMultiPassEncodingIfSupported", Flag(false)),
        ("metadata", Copied),
        (
            "mediaDataLocation",
            Text("AVAssetWriterInputMediaDataLocationInterleavedWithMainMediaData"),
        ),
    ],
    ..BARE
}];

pub(super) struct InputState {
    media_type: Id,
    media_kind: String,
    pub(super) output_settings: Id,
    format_hint: Id,
    pub(super) writer: Id,
    pub(super) track_index: Option<usize>,
    pub(super) encoder: Option<VideoEncoder>,
    pub(super) hevc: bool,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) bit_rate: u32,
    pub(super) frame_rate: f32,
    pub(super) key_interval: u32,
    sound: SoundTrack,
    finished: bool,
    /// Why the movie can't go on, to be told once the input's lock is let go.
    pub(super) failure: Option<String>,
    transform: Transform,
    natural_size: Size,
    pending_pull: Option<(usize, DoneBlock)>,
}

impl Drop for InputState {
    fn drop(&mut self) {
        counted::release(self.media_type);
        counted::release(self.output_settings);
        core_video::released(self.format_hint);
        counted::release(self.format_hint);
    }
}

static INPUTS: Kind<Mutex<InputState>> = Kind::new("AVAssetWriterInput");

/// Registers `AVAssetWriterInput` initializers, properties, and sample-appending methods.
pub(super) fn register() {
    INPUTS.define();
    extend(INPUT_PROPERTIES);
    let input = INPUTS.class();
    class_methods(
        input,
        &[
            ("assetWriterInputWithMediaType:outputSettings:", input_make as usize),
            (
                "assetWriterInputWithMediaType:outputSettings:sourceFormatHint:",
                input_make_hint as usize,
            ),
        ],
    );
    methods(
        input,
        &[
            ("initWithMediaType:outputSettings:", input_init as usize),
            (
                "initWithMediaType:outputSettings:sourceFormatHint:",
                input_init_hint as usize,
            ),
            ("mediaType", input_media_type as usize),
            ("outputSettings", input_output_settings as usize),
            ("sourceFormatHint", input_format_hint as usize),
            ("isReadyForMoreMediaData", input_is_ready as usize),
            ("transform", input_transform as usize),
            ("setTransform:", input_set_transform as usize),
            ("naturalSize", input_natural_size as usize),
            ("setNaturalSize:", input_set_natural_size as usize),
            ("canPerformMultiplePasses", input_cannot_multi_pass as usize),
            ("currentPassDescription", input_no_pass_description as usize),
            ("appendSampleBuffer:", input_append_sample as usize),
            ("markAsFinished", input_mark_finished as usize),
            (
                "requestMediaDataWhenReadyOnQueue:usingBlock:",
                input_request_media_data as usize,
            ),
            (
                "respondToEachPassDescriptionOnQueue:usingBlock:",
                input_respond_pass as usize,
            ),
            (
                "canAddTrackAssociationWithTrackOfInput:type:",
                input_can_associate as usize,
            ),
            (
                "addTrackAssociationWithTrackOfInput:type:",
                input_add_association as usize,
            ),
        ],
    );
}

pub(super) fn owner_of(input: Id) -> Id {
    INPUTS.value(input).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).writer
    })
}

pub(super) fn attach_to_writer(input: Id, writer: Id) {
    if let Some(lock) = INPUTS.value(input) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).writer = writer;
    }
}

pub(super) fn detach_if_owned(input: Id) {
    if let Some(lock) = INPUTS.value(input) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).writer = 0;
    }
}

pub(super) fn dimensions_of(input: Id) -> (usize, usize) {
    INPUTS
        .value(input)
        .map(|lock| {
            let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            (state.width, state.height)
        })
        .unwrap_or((DEFAULT_VIDEO_WIDTH, DEFAULT_VIDEO_HEIGHT))
}

pub(super) fn mark_input_finished(input: Id) {
    if let Some(lock) = INPUTS.value(input) {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.finished = true;
        state.pending_pull = None;
    }
}

/// Adds the movie track for `input` when its `AVAssetWriter` starts writing.
pub(super) fn prepare_track(input: Id, movie: &mut Movie) {
    let Some(lock) = INPUTS.value(input) else {
        return;
    };
    let language = string::get(runtime::send(input, "languageCode", &[]));
    let media_time_scale = runtime::send(input, "mediaTimeScale", &[]) as i32;
    let explicit_scale = (media_time_scale > 0).then_some(media_time_scale as u32);
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let media = match state.media_kind.as_str() {
        VIDEO => Media::Video {
            codec: if state.hevc { *b"hvc1" } else { *b"avc1" },
            width: state.width as u32,
            height: state.height as u32,
            atom: Vec::new(),
        },
        AUDIO => state.sound.first_media(),
        "text" | "sbtl" | "clcp" => Media::Text,
        _ => Media::Metadata { keys: Vec::new() },
    };
    let transform = [
        state.transform.a,
        state.transform.b,
        state.transform.c,
        state.transform.d,
        state.transform.tx,
        state.transform.ty,
    ];
    state.track_index = Some(movie.add_track(media, transform, &language, explicit_scale));
}

/// Fires any stored `requestMediaDataWhenReadyOnQueue:usingBlock:` callback once ready.
pub(super) fn notify_ready_if_requested(input: Id) {
    let Some(lock) = INPUTS.value(input) else {
        return;
    };
    let pending = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.finished || asset_writer::status_of(state.writer) != STATUS_WRITING {
            return;
        }
        state.pending_pull.take()
    };
    if let Some((queue, block)) = pending {
        done_blocks::run(queue, move || block.give(&[]));
    }
}

/// Flushes any buffered video encoder frames and updates the track's configuration atom.
pub(super) fn finish_input(input: Id, movie: &mut Movie, session_start: Option<f64>) -> Result<(), String> {
    let Some(lock) = INPUTS.value(input) else {
        return Ok(());
    };
    let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    state.finished = true;
    state.pending_pull = None;
    let Some(track_index) = state.track_index else {
        return Ok(());
    };
    let frame_duration = 1.0 / f64::from(state.frame_rate.max(1.0));
    let start_offset = session_start.unwrap_or(0.0);
    if let Some(encoder) = state.encoder.as_mut() {
        let remaining = encoder.finish();
        let sets = encoder.parameter_sets().to_vec();
        let hevc = state.hevc;
        update_video_atom(movie, track_index, hevc, &sets);
        for frame in remaining {
            let seconds = (frame.time_us as f64 / 1_000_000.0 - start_offset).max(0.0);
            let packet = Packet {
                data: &frame.data,
                present: seconds,
                decode: seconds,
                duration: frame_duration,
                explicit_duration: false,
                key: frame.keyframe,
            };
            movie
                .append(track_index, &packet)
                .map_err(|error| format!("Cannot write video frame: {error}"))?;
        }
    }
    state.sound.finish(&mut Place {
        movie,
        track: track_index,
        session_start,
    })
}

/// Writes a sample buffer's sound; a sound that can't be written fails the whole movie, as Apple's does.
fn append_sound(state: &mut InputState, sample: Id) -> bool {
    let Some(track) = state.track_index else {
        return false;
    };
    let (writer, sound) = (state.writer, &mut state.sound);
    let written = asset_writer::with_movie(writer, |movie, session_start| {
        sound.append(
            sample,
            &mut Place {
                movie,
                track,
                session_start,
            },
        )
    });
    match written {
        Ok(()) => true,
        Err(reason) => {
            crate::log!("AVAssetWriter: {reason}");
            state.failure = Some(reason);
            false
        }
    }
}

/// Runs `work` on the input's state, then tells the writer of a failure with no lock held: its
/// observers may ask the input things.
fn locked_then_told(lock: &Mutex<InputState>, work: impl FnOnce(&mut InputState) -> bool) -> bool {
    let (done, writer, failure) = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let done = work(&mut state);
        (done, state.writer, state.failure.take())
    };
    if let Some(reason) = failure {
        asset_writer::fail_writer(writer, ERROR_UNKNOWN, &reason);
    }
    done
}

/// Appends a pixel buffer from `AVAssetWriterInputPixelBufferAdaptor`.
pub(super) fn append_pixel_buffer(input: Id, pixel_buffer: Id, presentation_time: CmTime) -> bool {
    let Some(lock) = INPUTS.value(input) else {
        return false;
    };
    locked_then_told(lock, |state| {
        !state.finished
            && asset_writer::status_of(state.writer) == STATUS_WRITING
            && encode_and_write_picture(state, pixel_buffer, presentation_time)
    })
}

/// Appends raw timed bytes (captions or metadata) directly to `input`'s track.
pub(super) fn append_raw_packet(input: Id, bytes: &[u8], start: CmTime, duration: CmTime) -> bool {
    let Some(lock) = INPUTS.value(input) else {
        return false;
    };
    let (writer, track_index) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.finished {
            return false;
        }
        let Some(track_index) = state.track_index else {
            return false;
        };
        (state.writer, track_index)
    };
    let present_seconds = if start.is_numeric() { start.seconds() } else { 0.0 };
    let duration_seconds = if duration.is_numeric() && duration.seconds() > 0.0 {
        duration.seconds()
    } else {
        1.0
    };
    asset_writer::with_movie(writer, |movie, session_start| {
        let relative = (present_seconds - session_start.unwrap_or(0.0)).max(0.0);
        let packet = Packet {
            data: bytes,
            present: relative,
            decode: relative,
            duration: duration_seconds,
            explicit_duration: true,
            key: true,
        };
        movie
            .append(track_index, &packet)
            .map_err(|error| format!("Cannot write sample: {error}"))
    })
    .is_ok()
}

/// Whether `canAddInput:` takes this input for a file of this kind: a video codec Apple knows, and sound or
/// pictures passed through unchanged only into QuickTime unless their format is told.
pub(super) fn fits_file(input: Id, quicktime: bool) -> bool {
    let Some(lock) = INPUTS.value(input) else {
        return true;
    };
    let (video, settings, hint) = {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.media_kind == VIDEO, state.output_settings, state.format_hint)
    };
    match settings {
        _ if !video => true,
        0 => quicktime || hint != 0,
        settings => known_codec(settings),
    }
}

/// Whether a WAVE file takes what the input gives: plain little-endian sound.
pub(super) fn fits_wave(input: Id) -> bool {
    INPUTS.value(input).is_some_and(|lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.media_kind == AUDIO && state.sound.is_plain_little_endian()
    })
}

extern "C-unwind" fn input_make(class: Class, _: Sel, media_type: Id, settings: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(input_init_hint(instance, 0, media_type, settings, 0))
}

extern "C-unwind" fn input_make_hint(class: Class, _: Sel, media_type: Id, settings: Id, hint: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(input_init_hint(instance, 0, media_type, settings, hint))
}

extern "C-unwind" fn input_init(this: Id, _: Sel, media_type: Id, settings: Id) -> Id {
    input_init_hint(this, 0, media_type, settings, 0)
}

extern "C-unwind" fn input_init_hint(this: Id, _: Sel, media_type: Id, settings: Id, hint: Id) -> Id {
    let media_kind = string::get(media_type);
    if media_kind == VIDEO && settings != 0 {
        if let Some(fault) = settings_fault(settings) {
            collections::raise_named(
                "NSInvalidArgumentException",
                format!("*** -[AVAssetWriterInput initWithMediaType:outputSettings:sourceFormatHint:] {fault}"),
            );
            return 0;
        }
        let codec_value = collections::dictionary_named(settings, "AVVideoCodecKey");
        let codec_text = if codec_value != 0 && string::is_string(codec_value) {
            string::get(codec_value)
        } else {
            String::new()
        };
        if codec_text == "hvc1" || codec_text == "hev1" {
            let compression = collections::dictionary_named(settings, "AVVideoCompressionPropertiesKey");
            if compression != 0 && collections::dictionary_named(compression, "MVHEVCViewIDs") != 0 {
                collections::raise_named(
                    "NSInvalidArgumentException",
                    format!(
                        "*** -[AVAssetWriterInput initWithMediaType:outputSettings:sourceFormatHint:] Compression property MVHEVCViewIDs is not supported for video codec type {codec_text}"
                    ),
                );
                return 0;
            }
        }
    }
    let (hevc, width, height, bit_rate, frame_rate, key_interval) = parse_video_settings(settings);
    let copied_settings = if settings != 0 {
        runtime::send(settings, "copy", &[])
    } else {
        0
    };
    if hint != 0 {
        core_video::retained(hint);
        counted::retain(hint);
    }
    let state = InputState {
        media_type: if media_type != 0 {
            runtime::send(media_type, "copy", &[])
        } else {
            string::make(VIDEO)
        },
        media_kind,
        output_settings: copied_settings,
        format_hint: hint,
        writer: 0,
        track_index: None,
        encoder: None,
        hevc,
        width,
        height,
        bit_rate,
        frame_rate,
        key_interval,
        sound: SoundTrack::new(settings, hint),
        finished: false,
        failure: None,
        transform: IDENTITY,
        natural_size: Size::default(),
        pending_pull: None,
    };
    INPUTS.adopt(this, Mutex::new(state))
}

extern "C" fn input_media_type(this: Id, _: Sel) -> Id {
    INPUTS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).media_type
    })
}

extern "C" fn input_output_settings(this: Id, _: Sel) -> Id {
    INPUTS.value(this).map_or(0, |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .output_settings
    })
}

extern "C" fn input_format_hint(this: Id, _: Sel) -> Id {
    INPUTS.value(this).map_or(0, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).format_hint
    })
}

extern "C" fn input_is_ready(this: Id, _: Sel) -> bool {
    INPUTS.value(this).is_some_and(|lock| {
        let state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        !state.finished && asset_writer::status_of(state.writer) == STATUS_WRITING
    })
}

extern "C" fn input_transform(this: Id, _: Sel) -> Transform {
    INPUTS.value(this).map_or(IDENTITY, |lock| {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).transform
    })
}

extern "C" fn input_set_transform(this: Id, _: Sel, transform: Transform) {
    if let Some(lock) = INPUTS.value(this) {
        lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).transform = transform;
    }
}

extern "C" fn input_natural_size(this: Id, _: Sel) -> Size {
    INPUTS.value(this).map_or(Size::default(), |lock| {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .natural_size
    })
}

extern "C" fn input_set_natural_size(this: Id, _: Sel, size: Size) {
    if let Some(lock) = INPUTS.value(this) {
        lock.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .natural_size = size;
    }
}

extern "C" fn input_cannot_multi_pass(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn input_no_pass_description(_this: Id, _: Sel) -> Id {
    0
}

extern "C-unwind" fn input_append_sample(this: Id, _: Sel, sample: Id) -> bool {
    if sample == 0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            "*** -[AVAssetWriterInput appendSampleBuffer:] invalid parameter not satisfying: sampleBuffer != NULL"
                .to_string(),
        );
        return false;
    }
    let Some(lock) = INPUTS.value(this) else {
        return false;
    };
    locked_then_told(lock, |state| append_to(state, sample))
}

fn append_to(state: &mut InputState, sample: Id) -> bool {
    if state.finished || asset_writer::status_of(state.writer) != STATUS_WRITING {
        return false;
    }
    let image = core_video::with_sample_ref(sample, |entry| (entry.image, entry.time));
    if let Some((pixel_buffer, time)) = image {
        if pixel_buffer != 0 {
            return encode_and_write_picture(state, pixel_buffer, time);
        }
    }
    if state.media_kind == AUDIO {
        return append_sound(state, sample);
    }
    let Some((bytes, presentation_time, duration, description)) = read_sample_packet(sample) else {
        return false;
    };
    let Some(track_index) = state.track_index else {
        return false;
    };
    let decode_time = core_video::with_sample_ref(sample, |entry| entry.decode_time).unwrap_or(presentation_time);
    let present_seconds = if presentation_time.is_numeric() {
        presentation_time.seconds()
    } else {
        0.0
    };
    let decode_seconds = if decode_time.is_numeric() {
        decode_time.seconds()
    } else {
        present_seconds
    };
    let explicit_duration = duration.is_numeric() && duration.seconds() > 0.0;
    let duration_seconds = if explicit_duration {
        duration.seconds()
    } else {
        1.0 / f64::from(state.frame_rate.max(1.0))
    };
    let config = (description != 0)
        .then(|| codec_config_from_description(description))
        .flatten();
    let hevc = state.hevc;
    asset_writer::with_movie(state.writer, |movie, session_start| {
        if presentation_time.is_numeric() {
            movie.maybe_adjust_video_scale(track_index, presentation_time.timescale);
        }
        if let Some(config) = config {
            update_video_atom(movie, track_index, hevc, &config.parameter_sets);
        }
        let base = session_start.unwrap_or(0.0);
        let packet = Packet {
            data: &bytes,
            present: (present_seconds - base).max(0.0),
            decode: (decode_seconds - base).max(0.0),
            duration: duration_seconds,
            explicit_duration,
            key: true,
        };
        movie
            .append(track_index, &packet)
            .map_err(|error| format!("Cannot write sample buffer: {error}"))
    })
    .is_ok()
}

extern "C" fn input_mark_finished(this: Id, _: Sel) {
    mark_input_finished(this);
}

extern "C" fn input_request_media_data(this: Id, _: Sel, queue: usize, block: usize) {
    let Some(lock) = INPUTS.value(this) else {
        return;
    };
    let Some(done) = DoneBlock::new(block, &[]) else {
        return;
    };
    let ready_now = {
        let mut state = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.finished {
            return;
        }
        if asset_writer::status_of(state.writer) == STATUS_WRITING {
            true
        } else {
            state.pending_pull = Some((queue, done));
            return;
        }
    };
    if ready_now {
        done_blocks::run(queue, move || done.give(&[]));
    }
}

extern "C" fn input_respond_pass(_this: Id, _: Sel, queue: usize, block: usize) {
    if let Some(done) = DoneBlock::new(block, &[]) {
        done_blocks::run(queue, move || done.give(&[]));
    }
}

extern "C" fn input_can_associate(_this: Id, _: Sel, other: Id, _association_type: Id) -> bool {
    other != 0
}

extern "C" fn input_add_association(_this: Id, _: Sel, _other: Id, _association_type: Id) {}
