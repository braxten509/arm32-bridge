//! Apple `VideoToolbox` decompression sessions (`VTDecompressionSession*`).
//!
//! Used by `super::register` to give iOS games and engines real H.264 and HEVC decompression,
//! and by `super::session_properties` for the session table. Uses `super::{decoder,
//! format_description, sample_buffers, yuv}`, `crate::apple::media::core_video`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_system::mach`.
//!
//! A decoder may hold pictures back, so each submitted frame waits in a queue with its own
//! reference value, times and handler until its picture comes out. Game code is only ever
//! called, and blocks only released, with no session lock held.
//!
//! Main parts, in order: status and flag constants, callback record and session state,
//! `register`, the decode and delivery helpers, and the C entry points.

use super::decoder::{CodecConfig, VideoDecoder};
use super::format_description::codec_config_from_description;
use super::sample_buffers::read_sample_packet;
use super::session_properties;
use super::yuv::{pixel_buffer_from_frame, requested_pixel_format, DecodedFrame};
use crate::apple::media::core_video::{self, CmTime};
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

pub(super) const VT_PARAMETER_ERROR: i32 = -12902;
pub(super) const VT_INVALID_SESSION: i32 = -12903;
const VT_COULD_NOT_FIND_DECODER: i32 = -12906;
const VT_VIDEO_DECODER_BAD_DATA: i32 = -12909;
const VT_DECODER_NOT_AVAILABLE: i32 = -12913;
const DECODE_FLAG_DO_NOT_OUTPUT_FRAME: u32 = 1 << 1;
const DECODE_INFO_FRAME_DROPPED: u32 = 1 << 1;
const VT_DECOMPRESSION_SESSION_TYPE_ID: usize = 0x5654_4453;
/// More frames than a decoder ever holds back; older ones are reported dropped.
const MAX_PENDING_FRAMES: usize = 32;

static SESSIONS: Mutex<Option<HashMap<Id, Arc<Mutex<DecompressionSession>>>>> = Mutex::new(None);

/// `VTDecompressionOutputCallbackRecord` C ABI layout.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VtDecompressionOutputCallbackRecord {
    pub decompression_output_callback: usize,
    pub decompression_output_refcon: usize,
}

type DecompressionOutputCallback = extern "C" fn(usize, usize, i32, u32, Id, CmTime, CmTime);
type DecompressionOutputHandlerBlock = extern "C" fn(usize, i32, u32, Id, CmTime, CmTime);

/// A submitted frame whose picture the game has not been given yet.
pub(super) struct PendingFrame {
    time_us: i64,
    presentation_time: CmTime,
    duration: CmTime,
    source_frame_refcon: usize,
    /// The copied output block, or 0 to answer through the session's callback record.
    handler: usize,
    suppressed: bool,
}

impl Drop for PendingFrame {
    fn drop(&mut self) {
        if self.handler != 0 {
            block_release(self.handler as *mut BlockHeader);
        }
    }
}

/// A frame to answer now, with its picture or `None` when it was dropped.
type Answer = (Option<DecodedFrame>, PendingFrame);

pub(super) struct DecompressionSession {
    config: CodecConfig,
    pub(super) decoder: Option<VideoDecoder>,
    output_pixel_format: u32,
    callback: VtDecompressionOutputCallbackRecord,
    pub(super) properties: HashMap<String, Id>,
    pub(super) invalidated: bool,
    pending: VecDeque<PendingFrame>,
}

impl DecompressionSession {
    /// Pairs each decoded picture with the submitted frame of the same time, or the oldest.
    fn answer(&mut self, frames: Vec<DecodedFrame>, answers: &mut Vec<Answer>) {
        for frame in frames {
            let position = self
                .pending
                .iter()
                .position(|pending| pending.time_us == frame.presentation_time_us)
                .unwrap_or(0);
            if let Some(pending) = self.pending.remove(position) {
                answers.push((Some(frame), pending));
            }
        }
    }

    /// Switches decoders when a sample arrives with new parameter sets.
    fn follow_format(&mut self, sample_description: Id, answers: &mut Vec<Answer>) {
        if sample_description == 0 {
            return;
        }
        let Some(sample_config) = codec_config_from_description(sample_description) else {
            return;
        };
        if sample_config.codec != self.config.codec
            || sample_config.parameter_sets.is_empty()
            || (sample_config.parameter_sets == self.config.parameter_sets
                && sample_config.nal_length_size == self.config.nal_length_size)
        {
            return;
        }
        let Ok(rebuilt) = VideoDecoder::new(sample_config.clone()) else {
            return;
        };
        if let Some(old) = self.decoder.as_mut() {
            let frames = old.flush().unwrap_or_default();
            self.answer(frames, answers);
        }
        // Whatever the old decoder did not give up is lost with it.
        answers.extend(self.pending.drain(..).map(|pending| (None, pending)));
        self.config = sample_config;
        self.decoder = Some(rebuilt);
    }
}

/// Registers the `VTDecompressionSession*` calls and `VTIsHardwareDecodeSupported`.
pub(super) fn register(registry: &mut Registry) {
    let session_class = define_class("VTDecompressionSession", "NSObject", 8);
    counted::count_class(session_class);
    session_properties::register(registry);

    registry.function("VTDecompressionSessionCreate", session_create as usize);
    registry.function("VTDecompressionSessionDecodeFrame", session_decode_frame as usize);
    registry.function(
        "VTDecompressionSessionDecodeFrameWithOutputHandler",
        session_decode_frame_with_handler as usize,
    );
    registry.function(
        "VTDecompressionSessionWaitForAsynchronousFrames",
        session_wait_for_asynchronous_frames as usize,
    );
    registry.function(
        "VTDecompressionSessionFinishDelayedFrames",
        session_finish_delayed_frames as usize,
    );
    registry.function("VTDecompressionSessionInvalidate", session_invalidate as usize);
    registry.function(
        "VTDecompressionSessionCanAcceptFormatDescription",
        session_can_accept_format_description as usize,
    );
    registry.function("VTDecompressionSessionGetTypeID", session_get_type_id as usize);
    registry.function("VTIsHardwareDecodeSupported", is_hardware_decode_supported as usize);
}

pub(super) fn session_of(object: Id) -> Option<Arc<Mutex<DecompressionSession>>> {
    SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()?
        .get(&object)
        .cloned()
}

fn locked(session: &Mutex<DecompressionSession>) -> MutexGuard<'_, DecompressionSession> {
    session.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Frees the decoder and forgets unanswered frames; dropping them happens without the lock.
fn shut_down(session: &Mutex<DecompressionSession>) {
    let (decoder, pending) = {
        let mut guard = locked(session);
        guard.invalidated = true;
        (guard.decoder.take(), std::mem::take(&mut guard.pending))
    };
    drop(decoder);
    drop(pending);
}

fn clean_up_session(object: Id) {
    let removed = SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&object));
    if let Some(session) = removed {
        shut_down(&session);
        let properties = std::mem::take(&mut locked(&session).properties);
        for value in properties.into_values() {
            counted::release(value);
        }
    }
    runtime::object_finished(object);
}

fn presentation_microseconds(time: CmTime) -> i64 {
    if time.is_numeric() {
        (time.seconds() * 1_000_000.0).round() as i64
    } else {
        0
    }
}

/// Feeds one sample to the decoder and returns the status and the frames now ready to answer.
fn submit(
    session: &Mutex<DecompressionSession>,
    sample_buffer: Id,
    source_frame_refcon: usize,
    handler: usize,
    suppressed: bool,
) -> (i32, Vec<Answer>) {
    let handler = if handler != 0 {
        block_copy(handler as *mut BlockHeader) as usize
    } else {
        0
    };
    let mut pending = PendingFrame {
        time_us: 0,
        presentation_time: CmTime::INVALID,
        duration: CmTime::INVALID,
        source_frame_refcon,
        handler,
        suppressed,
    };
    let mut answers = Vec::new();
    let Some((packet, presentation_time, duration, description)) = read_sample_packet(sample_buffer) else {
        return (VT_PARAMETER_ERROR, answers);
    };
    pending.time_us = presentation_microseconds(presentation_time);
    pending.presentation_time = presentation_time;
    pending.duration = duration;

    let mut guard = locked(session);
    if guard.invalidated {
        drop(guard);
        return (VT_INVALID_SESSION, answers);
    }
    guard.follow_format(description, &mut answers);
    let time_us = pending.time_us;
    guard.pending.push_back(pending);
    let Some(decoder) = guard.decoder.as_mut() else {
        let unused = guard.pending.pop_back();
        drop(guard);
        drop(unused);
        return (VT_INVALID_SESSION, answers);
    };
    match decoder.decode_packet(&packet, time_us) {
        Ok(frames) => guard.answer(frames, &mut answers),
        Err(error) => {
            let failed = guard.pending.pop_back();
            drop(guard);
            drop(failed);
            crate::log!("VideoToolbox: decode frame failed: {error}");
            return (VT_VIDEO_DECODER_BAD_DATA, answers);
        }
    }
    while guard.pending.len() > MAX_PENDING_FRAMES {
        answers.extend(guard.pending.pop_front().map(|pending| (None, pending)));
    }
    (0, answers)
}

/// Calls the game once for each answered frame, unless it invalidates the session meanwhile.
fn deliver(session: &Mutex<DecompressionSession>, answers: Vec<Answer>) {
    for (frame, pending) in answers {
        let (invalidated, output_pixel_format, callback) = {
            let guard = locked(session);
            (guard.invalidated, guard.output_pixel_format, guard.callback)
        };
        if invalidated || pending.suppressed {
            continue;
        }
        let pixel_buffer = frame
            .and_then(|frame| pixel_buffer_from_frame(&frame, output_pixel_format))
            .unwrap_or(0);
        let info_flags = if pixel_buffer == 0 {
            DECODE_INFO_FRAME_DROPPED
        } else {
            0
        };
        if pending.handler != 0 {
            let invoke_address = unsafe { (*(pending.handler as *const BlockHeader)).invoke };
            let invoke: DecompressionOutputHandlerBlock = unsafe { std::mem::transmute(invoke_address) };
            invoke(
                pending.handler,
                0,
                info_flags,
                pixel_buffer,
                pending.presentation_time,
                pending.duration,
            );
        } else if callback.decompression_output_callback != 0 {
            let invoke: DecompressionOutputCallback =
                unsafe { std::mem::transmute(callback.decompression_output_callback) };
            invoke(
                callback.decompression_output_refcon,
                pending.source_frame_refcon,
                0,
                info_flags,
                pixel_buffer,
                pending.presentation_time,
                pending.duration,
            );
        }
        if pixel_buffer != 0 {
            core_video::released(pixel_buffer);
        }
    }
}

extern "C" fn session_create(
    _allocator: usize,
    video_format_description: Id,
    _video_decoder_specification: Id,
    destination_image_buffer_attributes: Id,
    output_callback: *const VtDecompressionOutputCallbackRecord,
    decompression_session_out: *mut Id,
) -> i32 {
    if decompression_session_out.is_null() || video_format_description == 0 {
        return VT_PARAMETER_ERROR;
    }
    unsafe { *decompression_session_out = 0 };
    let Some(config) = codec_config_from_description(video_format_description) else {
        return VT_COULD_NOT_FIND_DECODER;
    };
    let decoder = match VideoDecoder::new(config.clone()) {
        Ok(decoder) => decoder,
        Err(error) => {
            crate::log!("VideoToolbox: VTDecompressionSessionCreate failed: {error}");
            return VT_DECODER_NOT_AVAILABLE;
        }
    };
    let output_pixel_format = requested_pixel_format(destination_image_buffer_attributes);
    let callback = if output_callback.is_null() {
        VtDecompressionOutputCallbackRecord::default()
    } else {
        unsafe { *output_callback }
    };

    let object = runtime::alloc_instance(runtime::class_named("VTDecompressionSession"));
    counted::track(object, clean_up_session);
    let session = DecompressionSession {
        config,
        decoder: Some(decoder),
        output_pixel_format,
        callback,
        properties: HashMap::new(),
        invalidated: false,
        pending: VecDeque::new(),
    };
    SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, Arc::new(Mutex::new(session)));
    unsafe { *decompression_session_out = object };
    0
}

extern "C" fn session_decode_frame(
    session_id: Id,
    sample_buffer: Id,
    decode_flags: u32,
    source_frame_refcon: usize,
    info_flags_out: *mut u32,
) -> i32 {
    if !info_flags_out.is_null() {
        unsafe { *info_flags_out = 0 };
    }
    let Some(session) = session_of(session_id) else {
        return VT_INVALID_SESSION;
    };
    let suppressed = decode_flags & DECODE_FLAG_DO_NOT_OUTPUT_FRAME != 0;
    let (status, answers) = submit(&session, sample_buffer, source_frame_refcon, 0, suppressed);
    deliver(&session, answers);
    status
}

extern "C" fn session_decode_frame_with_handler(
    session_id: Id,
    sample_buffer: Id,
    decode_flags: u32,
    info_flags_out: *mut u32,
    output_handler: usize,
) -> i32 {
    if !info_flags_out.is_null() {
        unsafe { *info_flags_out = 0 };
    }
    if output_handler == 0 {
        return VT_PARAMETER_ERROR;
    }
    let Some(session) = session_of(session_id) else {
        return VT_INVALID_SESSION;
    };
    let suppressed = decode_flags & DECODE_FLAG_DO_NOT_OUTPUT_FRAME != 0;
    let (status, answers) = submit(&session, sample_buffer, 0, output_handler, suppressed);
    deliver(&session, answers);
    status
}

extern "C" fn session_wait_for_asynchronous_frames(session_id: Id) -> i32 {
    let Some(session) = session_of(session_id) else {
        return VT_INVALID_SESSION;
    };
    let mut answers = Vec::new();
    {
        let mut guard = locked(&session);
        if guard.invalidated {
            return VT_INVALID_SESSION;
        }
        if !guard.pending.is_empty() {
            // Not an end of stream: the frames that follow still depend on the earlier ones.
            let frames = guard.decoder.as_mut().and_then(|decoder| decoder.drain_delayed().ok());
            guard.answer(frames.unwrap_or_default(), &mut answers);
        }
    }
    deliver(&session, answers);
    0
}

extern "C" fn session_finish_delayed_frames(session_id: Id) -> i32 {
    let Some(session) = session_of(session_id) else {
        return VT_INVALID_SESSION;
    };
    let mut answers = Vec::new();
    {
        let mut guard = locked(&session);
        if guard.invalidated {
            return VT_INVALID_SESSION;
        }
        if !guard.pending.is_empty() {
            let frames = guard.decoder.as_mut().and_then(|decoder| decoder.drain_delayed().ok());
            guard.answer(frames.unwrap_or_default(), &mut answers);
        }
        // Only frames a plain drain can't reach are worth ending the stream for.
        if !guard.pending.is_empty() {
            let frames = guard.decoder.as_mut().and_then(|decoder| decoder.flush().ok());
            guard.answer(frames.unwrap_or_default(), &mut answers);
        }
        answers.extend(guard.pending.drain(..).map(|pending| (None, pending)));
    }
    deliver(&session, answers);
    0
}

extern "C" fn session_invalidate(session_id: Id) {
    if let Some(session) = session_of(session_id) {
        shut_down(&session);
    }
}

extern "C" fn session_can_accept_format_description(session_id: Id, new_format_description: Id) -> u8 {
    let Some(session) = session_of(session_id) else {
        return 0;
    };
    let Some(new_config) = codec_config_from_description(new_format_description) else {
        return 0;
    };
    let guard = locked(&session);
    u8::from(!guard.invalidated && guard.config.codec == new_config.codec)
}

extern "C" fn session_get_type_id() -> usize {
    VT_DECOMPRESSION_SESSION_TYPE_ID
}

extern "C" fn is_hardware_decode_supported(codec_type: u32) -> u8 {
    u8::from(VideoDecoder::is_hardware_supported(codec_type))
}
