//! `VTCompressionSession`: pictures in, compressed sample buffers out.
//!
//! Used by `super::register` and `super::session_properties` (properties of these sessions). Uses
//! `super::{encoder, pictures, sample_buffers, format_description}` and
//! `crate::apple::media::core_media` for tagged buffer groups.
//!
//! Main parts, in order: status codes, the session, `register`, making and ending, encoding,
//! handing out results, properties, and the list of encoders.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, MutexGuard};

use super::decoder::{CodecConfig, VideoCodec, CODEC_H264, CODEC_H264_AVC3, CODEC_HEVC, CODEC_HEVC_HEV1};
use super::encoder::{EncodedFrame, Settings, VideoEncoder};
use super::format_description::make_format_description_for_config;
use super::pictures;
use super::sample_buffers::make_compressed_video_sample;
use crate::apple::core_data::{collections, string};
use crate::apple::media::core_media::tagged_group_first_pixels;
use crate::apple::media::core_video::{released, CmTime};
use crate::apple::shared::held::Kind;
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{self, Registry};

const PROPERTY_NOT_SUPPORTED: i32 = -12900;
const PARAMETER_WRONG: i32 = -12902;
const INVALID_SESSION: i32 = -12903;
const NO_ENCODER: i32 = -12908;
const ENCODER_FAILED: i32 = -12912;
const FORCE_KEY_OPTION: &str = "EncoderForceKeyframe";
/// The bits a second asked for when a game states none, per pixel of a frame.
const USUAL_BITS_PER_PIXEL: f64 = 0.1;
const USUAL_FRAME_RATE: f64 = 30.0;
const USUAL_KEY_SECONDS: f64 = 2.0;

/// The `VTCompressionOutputCallback`: refcon, frame refcon, status, flags and the sample.
type OutputCallback = extern "C" fn(usize, usize, i32, u32, Id);

/// Who hears about one frame.
enum Listener {
    Session,
    Block(usize),
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Listener::Block(block) = *self {
            block_release(block as *mut BlockHeader);
        }
    }
}

/// A frame fed to the encoder whose bytes have not come out yet.
struct Pending {
    time_us: i64,
    shown_at: CmTime,
    duration: CmTime,
    frame_refcon: usize,
    listener: Listener,
}

#[derive(Default)]
struct State {
    encoder: Option<VideoEncoder>,
    properties: HashMap<String, Id>,
    pending: VecDeque<Pending>,
    description: Id,
    pool: Id,
    invalid: bool,
}

struct Session {
    width: usize,
    height: usize,
    codec: u32,
    callback: Option<OutputCallback>,
    refcon: usize,
    state: Mutex<State>,
}

impl Session {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn hevc(&self) -> bool {
        matches!(self.codec, CODEC_HEVC | CODEC_HEVC_HEV1)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        for (_, value) in state.properties.drain() {
            counted::release(value);
        }
        released(state.description);
        released(state.pool);
    }
}

static SESSIONS: Kind<Session> = Kind::new("VTCompressionSession");

/// Registers the compression functions.
pub(super) fn register(registry: &mut Registry) {
    SESSIONS.define();
    for (name, function) in [
        ("VTCompressionSessionGetTypeID", type_id as usize),
        ("VTCompressionSessionCreate", create as usize),
        ("VTCompressionSessionPrepareToEncodeFrames", prepare as usize),
        ("VTCompressionSessionEncodeFrame", encode_frame as usize),
        (
            "VTCompressionSessionEncodeFrameWithOutputHandler",
            encode_with_handler as usize,
        ),
        ("VTCompressionSessionEncodeMultiImageFrame", encode_group as usize),
        (
            "VTCompressionSessionEncodeMultiImageFrameWithOutputHandler",
            encode_group_with_handler as usize,
        ),
        ("VTCompressionSessionCompleteFrames", complete as usize),
        ("VTCompressionSessionBeginPass", begin_pass as usize),
        ("VTCompressionSessionEndPass", end_pass as usize),
        ("VTCompressionSessionInvalidate", invalidate as usize),
        ("VTCompressionSessionGetPixelBufferPool", pool as usize),
        ("VTCopyVideoEncoderList", encoder_list as usize),
        (
            "VTCopySupportedPropertyDictionaryForEncoder",
            supported_for_encoder as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn type_id() -> usize {
    type_ids::register(SESSIONS.class())
}

fn has_encoder(codec: u32) -> bool {
    matches!(codec, CODEC_H264 | CODEC_H264_AVC3)
        || (cfg!(target_os = "android") && matches!(codec, CODEC_HEVC | CODEC_HEVC_HEV1))
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn create(
    _allocator: usize,
    width: i32,
    height: i32,
    codec: u32,
    _specification: Id,
    _source_attributes: Id,
    _data_allocator: usize,
    callback: Option<OutputCallback>,
    refcon: usize,
    out: *mut Id,
) -> i32 {
    if out.is_null() || width <= 0 || height <= 0 {
        return PARAMETER_WRONG;
    }
    *out = 0;
    if !has_encoder(codec) {
        return NO_ENCODER;
    }
    *out = SESSIONS.make(Session {
        width: width as usize,
        height: height as usize,
        codec,
        callback,
        refcon,
        state: Mutex::new(State::default()),
    });
    0
}

fn number_property(state: &State, key: &str) -> Option<f64> {
    let value = *state.properties.get(key)?;
    collections::is_number(value).then(|| collections::number_as_f64(value))
}

/// The settings the game's properties ask for, with the usual ones for the rest.
fn settings_for(session: &Session, state: &State) -> Settings {
    let frame_rate = number_property(state, "ExpectedFrameRate")
        .filter(|&rate| rate > 0.0)
        .unwrap_or(USUAL_FRAME_RATE);
    let pixels = (session.width * session.height) as f64;
    let bit_rate = number_property(state, "AverageBitRate")
        .filter(|&bits| bits > 0.0)
        .unwrap_or(pixels * frame_rate * USUAL_BITS_PER_PIXEL);
    let by_frames = number_property(state, "MaxKeyFrameInterval").filter(|&frames| frames > 0.0);
    let by_time = number_property(state, "MaxKeyFrameIntervalDuration")
        .filter(|&seconds| seconds > 0.0)
        .map(|seconds| seconds * frame_rate);
    let interval = match (by_frames, by_time) {
        (Some(frames), Some(time)) => frames.min(time),
        (frames, time) => frames.or(time).unwrap_or(USUAL_KEY_SECONDS * frame_rate),
    };
    Settings {
        width: session.width,
        height: session.height,
        bit_rate: bit_rate.min(f64::from(u32::MAX)) as u32,
        frame_rate: frame_rate as f32,
        key_interval: interval.round().max(1.0) as u32,
        hevc: session.hevc(),
    }
}

fn ensure_encoder(session: &Session, state: &mut State) -> i32 {
    if state.encoder.is_some() {
        return 0;
    }
    match VideoEncoder::new(settings_for(session, state)) {
        Ok(encoder) => {
            state.encoder = Some(encoder);
            0
        }
        Err(reason) => {
            crate::log!("VideoToolbox: {reason}");
            NO_ENCODER
        }
    }
}

fn living(session: Id) -> Option<&'static Session> {
    SESSIONS.value(session).filter(|session| !session.state().invalid)
}

extern "C" fn prepare(session: Id) -> i32 {
    match living(session) {
        Some(session) => ensure_encoder(session, &mut session.state()),
        None => INVALID_SESSION,
    }
}

fn microseconds(time: CmTime) -> i64 {
    (time.seconds() * 1.0e6).round() as i64
}

/// The sample buffer of one encoded frame; the caller owns it.
fn sample_of(session: &Session, state: &mut State, frame: &EncodedFrame, pending: &Pending) -> Option<Id> {
    let encoder = state.encoder.as_ref()?;
    if frame.keyframe || state.description == 0 {
        let settings = encoder.settings();
        let config = CodecConfig {
            codec: if settings.hevc {
                VideoCodec::Hevc
            } else {
                VideoCodec::H264
            },
            width: settings.width as u32,
            height: settings.height as u32,
            nal_length_size: 4,
            parameter_sets: encoder.parameter_sets().to_vec(),
        };
        let description = make_format_description_for_config(session.codec, &config);
        released(std::mem::replace(&mut state.description, description));
    }
    Some(make_compressed_video_sample(
        frame.data.clone(),
        state.description,
        pending.shown_at,
        pending.shown_at,
        pending.duration,
        frame.keyframe,
    ))
}

/// Tells the right listener about each frame; no lock is held while the game is called.
fn deliver(session: &Session, frames: Vec<EncodedFrame>) {
    for frame in frames {
        let made = {
            let mut state = session.state();
            // Frames come out in the order they went in, as none are reordered.
            let place = state
                .pending
                .iter()
                .position(|pending| pending.time_us == frame.time_us);
            let pending = match place {
                Some(place) => state.pending.remove(place),
                None => state.pending.pop_front(),
            };
            pending.map(|pending| (sample_of(session, &mut state, &frame, &pending), pending))
        };
        if let Some((sample, pending)) = made {
            answer(session, &pending, 0, sample.unwrap_or(0));
            if let Some(sample) = sample {
                released(sample);
            }
        }
    }
}

fn answer(session: &Session, pending: &Pending, status: i32, sample: Id) {
    match pending.listener {
        Listener::Session => {
            if let Some(callback) = session.callback {
                callback(session.refcon, pending.frame_refcon, status, 0, sample);
            }
        }
        Listener::Block(block) => {
            let header = block as *const BlockHeader;
            let run: extern "C" fn(usize, i32, u32, Id) = unsafe { std::mem::transmute((*header).invoke) };
            run(block, status, 0, sample);
        }
    }
}

/// Encodes one picture on the calling thread and hands out what comes back.
#[allow(clippy::too_many_arguments)]
unsafe fn feed(
    session: Id,
    image: Id,
    shown_at: CmTime,
    duration: CmTime,
    properties: Id,
    frame_refcon: usize,
    listener: Listener,
    flags_out: *mut u32,
) -> i32 {
    if !flags_out.is_null() {
        *flags_out = 0;
    }
    let Some(session) = living(session) else {
        return INVALID_SESSION;
    };
    let Some(picture) = pictures::read(image) else {
        return PARAMETER_WRONG;
    };
    if !shown_at.is_numeric() {
        return PARAMETER_WRONG;
    }
    let force_key =
        properties != 0 && collections::number_as_i64(collections::dictionary_named(properties, FORCE_KEY_OPTION)) != 0;
    let outcome = {
        let mut state = session.state();
        let status = ensure_encoder(session, &mut state);
        if status != 0 {
            return status;
        }
        let time_us = microseconds(shown_at);
        state.pending.push_back(Pending {
            time_us,
            shown_at,
            duration,
            frame_refcon,
            listener,
        });
        let encoded = match state.encoder.as_mut() {
            Some(encoder) => encoder.encode(&picture, time_us, force_key),
            None => Err("no encoder".into()),
        };
        // The refused frame is still the last one: another thread adds its own after the lock is let go.
        encoded.map_err(|reason| (reason, state.pending.pop_back()))
    };
    match outcome {
        Ok(frames) => {
            deliver(session, frames);
            0
        }
        Err((reason, failed)) => {
            crate::log!("VideoToolbox: {reason}");
            if let Some(pending) = failed {
                answer(session, &pending, ENCODER_FAILED, 0);
            }
            ENCODER_FAILED
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn encode_frame(
    session: Id,
    image: Id,
    shown_at: CmTime,
    duration: CmTime,
    properties: Id,
    frame_refcon: usize,
    flags_out: *mut u32,
) -> i32 {
    let listener = Listener::Session;
    feed(
        session,
        image,
        shown_at,
        duration,
        properties,
        frame_refcon,
        listener,
        flags_out,
    )
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn encode_with_handler(
    session: Id,
    image: Id,
    shown_at: CmTime,
    duration: CmTime,
    properties: Id,
    flags_out: *mut u32,
    handler: usize,
) -> i32 {
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    if copied == 0 {
        return PARAMETER_WRONG;
    }
    let listener = Listener::Block(copied);
    feed(session, image, shown_at, duration, properties, 0, listener, flags_out)
}

/// Encodes a group's first picture: the other layers need a multiview encoder, which there is none.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn encode_group(
    session: Id,
    group: Id,
    shown_at: CmTime,
    duration: CmTime,
    properties: Id,
    frame_refcon: usize,
    flags_out: *mut u32,
) -> i32 {
    let image = tagged_group_first_pixels(group);
    encode_frame(session, image, shown_at, duration, properties, frame_refcon, flags_out)
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn encode_group_with_handler(
    session: Id,
    group: Id,
    shown_at: CmTime,
    duration: CmTime,
    properties: Id,
    flags_out: *mut u32,
    handler: usize,
) -> i32 {
    let image = tagged_group_first_pixels(group);
    encode_with_handler(session, image, shown_at, duration, properties, flags_out, handler)
}

fn finish(session: &Session) {
    let frames = session.state().encoder.as_mut().map(VideoEncoder::finish);
    if let Some(frames) = frames {
        deliver(session, frames);
    }
}

extern "C" fn complete(session: Id, _until: CmTime) -> i32 {
    let Some(session) = living(session) else {
        return INVALID_SESSION;
    };
    // Android's codec takes no more frames after its stream ends, so only a session with frames
    // still waiting is ended; the next frame then starts a new stream.
    if !session.state().pending.is_empty() {
        finish(session);
        session.state().encoder = None;
    }
    0
}

/// One pass is all these encoders need.
extern "C" fn begin_pass(session: Id, _flags: u32, _reserved: usize) -> i32 {
    living(session).map_or(INVALID_SESSION, |_| 0)
}

unsafe extern "C" fn end_pass(session: Id, further: *mut u8, _reserved: usize) -> i32 {
    if !further.is_null() {
        *further = 0;
    }
    living(session).map_or(INVALID_SESSION, |_| 0)
}

extern "C" fn invalidate(session: Id) {
    let Some(session) = SESSIONS.value(session) else {
        return;
    };
    let waiting = {
        let mut state = session.state();
        state.invalid = true;
        state.encoder = None;
        std::mem::take(&mut state.pending)
    };
    drop(waiting);
}

/// The pool of source pictures of the session's size.
extern "C" fn pool(session: Id) -> Id {
    let Some(session) = living(session) else {
        return 0;
    };
    let made = session.state().pool;
    if made != 0 {
        return made;
    }
    let Some((address, _)) = symbols::lookup("CVPixelBufferPoolCreate") else {
        return 0;
    };
    let create: extern "C" fn(usize, Id, Id, *mut Id) -> i32 = unsafe { std::mem::transmute(address) };
    let attributes = collections::dictionary_from(&[
        (string::hand_out("Width"), collections::number_int(session.width as i64)),
        (
            string::hand_out("Height"),
            collections::number_int(session.height as i64),
        ),
        (
            string::hand_out("PixelFormatType"),
            collections::number_int(i64::from(crate::apple::media::core_video::FORMAT_BGRA)),
        ),
    ]);
    let mut pool = 0;
    create(0, 0, attributes, &mut pool);
    counted::release(attributes);
    let mut state = session.state();
    state.pool = pool;
    pool
}

/// Sets a property of a compression session; `None` when `object` is not one.
pub(super) fn set_property(object: Id, key: &str, value: Id) -> Option<i32> {
    let session = SESSIONS.value(object)?;
    let mut state = session.state();
    if state.invalid {
        return Some(INVALID_SESSION);
    }
    counted::retain(value);
    let previous = if value != 0 {
        state.properties.insert(key.to_string(), value)
    } else {
        state.properties.remove(key)
    };
    drop(state);
    if let Some(previous) = previous {
        counted::release(previous);
    }
    Some(0)
}

/// The properties a compression session takes.
const PROPERTIES: &[&str] = &[
    "AverageBitRate",
    "DataRateLimits",
    "MaxKeyFrameInterval",
    "MaxKeyFrameIntervalDuration",
    "ExpectedFrameRate",
    "RealTime",
    "ProfileLevel",
    "AllowFrameReordering",
    "Quality",
];

/// A property's value with one reference for the caller; `None` when `object` is not such a session.
pub(super) fn copy_property(object: Id, key: &str) -> Option<Result<Id, i32>> {
    let session = SESSIONS.value(object)?;
    let state = session.state();
    if let Some(&value) = state.properties.get(key) {
        counted::retain(value);
        return Some(Ok(value));
    }
    let value = match key {
        "UsingHardwareAcceleratedVideoEncoder" => collections::number_bool(cfg!(target_os = "android")),
        "AllowFrameReordering" => collections::number_bool(false),
        "NumberOfPendingFrames" => collections::number_int(state.pending.len() as i64),
        _ => return Some(Err(PROPERTY_NOT_SUPPORTED)),
    };
    counted::retain(value);
    Some(Ok(value))
}

/// The dictionary that describes each settable property; the caller owns it.
pub(super) fn supported_properties() -> Id {
    let pairs: Vec<(Id, Id)> = PROPERTIES
        .iter()
        .map(|name| {
            let facts =
                collections::dictionary_from(&[(string::hand_out("ReadWriteStatus"), string::hand_out("ReadWrite"))]);
            (
                string::hand_out(name),
                crate::apple::shared::counted::autorelease(facts),
            )
        })
        .collect();
    collections::dictionary_from(&pairs)
}

/// The settable properties that hold a value; `None` when `object` is not such a session.
pub(super) fn serializable_properties(object: Id) -> Option<Id> {
    let session = SESSIONS.value(object)?;
    let state = session.state();
    let pairs: Vec<(Id, Id)> = state
        .properties
        .iter()
        .map(|(name, &value)| (string::hand_out(name), value))
        .collect();
    Some(collections::dictionary_from(&pairs))
}

unsafe extern "C" fn encoder_list(_options: Id, out: *mut Id) -> i32 {
    if out.is_null() {
        return PARAMETER_WRONG;
    }
    let mut listed = Vec::new();
    for (codec, identifier, name) in [
        (CODEC_H264, "com.apple.videotoolbox.videoencoder.h264", "H.264"),
        (CODEC_HEVC, "com.apple.videotoolbox.videoencoder.hevc", "HEVC"),
    ] {
        if !has_encoder(codec) {
            continue;
        }
        listed.push(collections::dictionary_from(&[
            (string::hand_out("CodecType"), collections::number_int(i64::from(codec))),
            (string::hand_out("EncoderID"), string::hand_out(identifier)),
            (string::hand_out("EncoderName"), string::hand_out(name)),
            (string::hand_out("DisplayName"), string::hand_out(name)),
            (string::hand_out("CodecName"), string::hand_out(name)),
        ]));
    }
    *out = collections::array_from(&listed);
    for entry in listed {
        counted::release(entry);
    }
    0
}

unsafe extern "C" fn supported_for_encoder(
    _width: i32,
    _height: i32,
    codec: u32,
    _specification: Id,
    identifier_out: *mut Id,
    properties_out: *mut Id,
) -> i32 {
    if !has_encoder(codec) {
        return NO_ENCODER;
    }
    if !identifier_out.is_null() {
        *identifier_out = string::make(if codec == CODEC_HEVC {
            "com.apple.videotoolbox.videoencoder.hevc"
        } else {
            "com.apple.videotoolbox.videoencoder.h264"
        });
    }
    if !properties_out.is_null() {
        *properties_out = supported_properties();
    }
    0
}
