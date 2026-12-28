//! Additional AudioQueue input, dispatch-queue, timeline, device-time, and processing-tap APIs.
//!
//! Used by `audio_queue::register` to expose `AudioQueueNewInput`, dispatch-queue queue builders,
//! `AudioQueue*Timeline`, `AudioQueueDevice*Time`, and `AudioQueueProcessingTap*`. Uses
//! `audio_queue` queue table, `audio_file`, `sound`, and `loader::symbols`.
//!
//! Main parts, in order: timestamp/tap constants and handle tables, `register()`, input and
//! dispatch-queue builders, timeline/device-time functions, and processing-tap C entry points.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::super::audio_file::{self, Asbd};
use super::super::microphone;
use super::super::sound;
use super::decode::Decoder;
use super::{queue, Queue, State, MAX_CHANNELS, MAX_SAMPLE_RATE, PARAMETER, QUEUES, UNSUPPORTED_FORMAT};
use crate::apple::audio::extended_audio_file::{BUFFER_LIST_FIRST, BUFFER_SIZE};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const AUDIO_TIMESTAMP_SIZE: usize = 64;
const TIMESTAMP_SAMPLE_TIME_VALID: u32 = 1 << 0;
const TIMESTAMP_HOST_TIME_VALID: u32 = 1 << 1;
const DEFAULT_TAP_MAX_FRAMES: u32 = 1024;
const NANOSECONDS_PER_SECOND: f64 = 1_000_000_000.0;

static TIMELINES: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);
static TAPS: Mutex<Option<HashMap<usize, ProcessingTap>>> = Mutex::new(None);

struct ProcessingTap {
    queue_handle: usize,
    format: Asbd,
    _callback: usize,
    _client_data: usize,
    _flags: u32,
}

/// Registers the additional `AudioQueue*` C functions in the symbol table.
pub(super) fn register(registry: &mut Registry) {
    registry.function("AudioQueueNewInput", new_input as usize);
    registry.function(
        "AudioQueueNewOutputWithDispatchQueue",
        new_output_with_dispatch_queue as usize,
    );
    registry.function(
        "AudioQueueNewInputWithDispatchQueue",
        new_input_with_dispatch_queue as usize,
    );
    registry.function("AudioQueueCreateTimeline", create_timeline as usize);
    registry.function("AudioQueueDisposeTimeline", dispose_timeline as usize);
    registry.function("AudioQueueDeviceGetCurrentTime", device_get_current_time as usize);
    registry.function("AudioQueueDeviceTranslateTime", device_translate_time as usize);
    registry.function(
        "AudioQueueDeviceGetNearestStartTime",
        device_get_nearest_start_time as usize,
    );
    registry.function("AudioQueueProcessingTapNew", processing_tap_new as usize);
    registry.function("AudioQueueProcessingTapDispose", processing_tap_dispose as usize);
    registry.function(
        "AudioQueueProcessingTapGetSourceAudio",
        processing_tap_get_source_audio as usize,
    );
    registry.function(
        "AudioQueueProcessingTapGetQueueTime",
        processing_tap_get_queue_time as usize,
    );
}

/// Whether this phone can record into `format`.
fn recordable(format: &Asbd) -> bool {
    let kinds = [b"lpcm", b"ulaw", b"alaw", b"ima4", b"aac ", b"alac"];
    !microphone::present() || kinds.iter().any(|kind| audio_file::four(kind) == format.format)
}

fn create_queue_handle(
    format_pointer: *const u8,
    callback: usize,
    user: usize,
    is_input: bool,
    copied_block: usize,
    run_loop: Id,
    out: *mut usize,
) -> i32 {
    if format_pointer.is_null() || out.is_null() {
        if copied_block != 0 {
            block_release(copied_block as *mut BlockHeader);
        }
        return PARAMETER;
    }
    let mut format = unsafe { Asbd::read(format_pointer) };
    if is_input {
        // As an iPhone: no channels is a wrong parameter, and no rate means the microphone's.
        if format.channels == 0 {
            if copied_block != 0 {
                block_release(copied_block as *mut BlockHeader);
            }
            return PARAMETER;
        }
        if format.rate == 0.0 {
            format.rate = microphone::RATE;
        }
    }
    if !Decoder::supported(&format)
        || (is_input && !recordable(&format))
        || format.channels > MAX_CHANNELS
        || !(format.rate > 0.0 && format.rate < MAX_SAMPLE_RATE)
    {
        if copied_block != 0 {
            block_release(copied_block as *mut BlockHeader);
        }
        return UNSUPPORTED_FORMAT;
    }
    let handle = leak([0usize; 4]);
    let state = State {
        format,
        callback,
        user,
        is_input,
        copied_block,
        run_loop,
        volume: 1.0,
        stream_rate: format.rate,
        decoded_rate: format.rate,
        ..State::default()
    };
    QUEUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, Arc::new(Queue::new(state)));
    unsafe { *out = handle };
    0
}

extern "C" fn new_input(
    format: *const u8,
    callback: usize,
    user: usize,
    run_loop: Id,
    _mode: Id,
    _flags: u32,
    out_queue: *mut usize,
) -> i32 {
    create_queue_handle(format, callback, user, true, 0, run_loop, out_queue)
}

extern "C" fn new_output_with_dispatch_queue(
    out_queue: *mut usize,
    format: *const u8,
    _flags: u32,
    _dispatch_queue: usize,
    callback_block: usize,
) -> i32 {
    let (invoke, user, copied) = copy_block_callback(callback_block);
    create_queue_handle(format, invoke, user, false, copied, 0, out_queue)
}

extern "C" fn new_input_with_dispatch_queue(
    out_queue: *mut usize,
    format: *const u8,
    _flags: u32,
    _dispatch_queue: usize,
    callback_block: usize,
) -> i32 {
    let (invoke, user, copied) = copy_block_callback(callback_block);
    create_queue_handle(format, invoke, user, true, copied, 0, out_queue)
}

/// Copies a stack/heap block via `_Block_copy` and returns `(invoke, block_pointer, owned_copy)`.
fn copy_block_callback(block: usize) -> (usize, usize, usize) {
    if block == 0 {
        return (0, 0, 0);
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    if copied == 0 {
        return (0, 0, 0);
    }
    let invoke = unsafe { *((copied + 16) as *const usize) };
    (invoke, copied, copied)
}

extern "C" fn create_timeline(handle: usize, out_timeline: *mut usize) -> i32 {
    if queue(handle).is_none() || out_timeline.is_null() {
        return PARAMETER;
    }
    let timeline = leak([0usize; 2]);
    TIMELINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(timeline, handle);
    unsafe { *out_timeline = timeline };
    0
}

extern "C" fn dispose_timeline(handle: usize, timeline: usize) -> i32 {
    if queue(handle).is_none() {
        return PARAMETER;
    }
    let removed = TIMELINES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&timeline));
    if removed.is_some() {
        0
    } else {
        PARAMETER
    }
}

extern "C" fn device_get_current_time(handle: usize, out_stamp: *mut u8) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if out_stamp.is_null() {
        return PARAMETER;
    }
    let played = queue_ref.lock().played;
    let host_time = monotonic_nanoseconds();
    write_timestamp(
        out_stamp,
        played,
        host_time,
        TIMESTAMP_SAMPLE_TIME_VALID | TIMESTAMP_HOST_TIME_VALID,
    );
    0
}

extern "C" fn device_translate_time(handle: usize, in_stamp: *const u8, out_stamp: *mut u8) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if in_stamp.is_null() || out_stamp.is_null() {
        return PARAMETER;
    }
    let (played, rate) = {
        let state = queue_ref.lock();
        (state.played, state.format.rate.max(1.0))
    };
    let now_host = monotonic_nanoseconds();
    let in_sample = unsafe { (in_stamp as *const f64).read_unaligned() };
    let in_host = unsafe { (in_stamp.add(8) as *const u64).read_unaligned() };
    let in_flags = unsafe { (in_stamp.add(56) as *const u32).read_unaligned() };
    let (sample_time, host_time) = if in_flags & TIMESTAMP_SAMPLE_TIME_VALID != 0 {
        let delta_seconds = (in_sample - played) / rate;
        let host = ((now_host as f64) + delta_seconds * NANOSECONDS_PER_SECOND).max(0.0) as u64;
        (in_sample, host)
    } else if in_flags & TIMESTAMP_HOST_TIME_VALID != 0 {
        let delta_seconds = (in_host as f64 - now_host as f64) / NANOSECONDS_PER_SECOND;
        let sample = (played + delta_seconds * rate).max(0.0);
        (sample, in_host)
    } else {
        (played, now_host)
    };
    write_timestamp(
        out_stamp,
        sample_time,
        host_time,
        TIMESTAMP_SAMPLE_TIME_VALID | TIMESTAMP_HOST_TIME_VALID,
    );
    0
}

extern "C" fn device_get_nearest_start_time(handle: usize, io_requested: *mut u8, _flags: u32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if io_requested.is_null() {
        return PARAMETER;
    }
    let in_flags = unsafe { (io_requested.add(56) as *const u32).read_unaligned() };
    if in_flags == 0 {
        let played = queue_ref.lock().played;
        write_timestamp(
            io_requested,
            played,
            monotonic_nanoseconds(),
            TIMESTAMP_SAMPLE_TIME_VALID | TIMESTAMP_HOST_TIME_VALID,
        );
    }
    0
}

extern "C" fn processing_tap_new(
    handle: usize,
    callback: usize,
    client_data: usize,
    flags: u32,
    out_max_frames: *mut u32,
    out_format: *mut u8,
    out_tap: *mut usize,
) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if out_tap.is_null() {
        return PARAMETER;
    }
    let rate = queue_ref.lock().format.rate.max(sound::output_rate() as f64);
    let channels = queue_ref.lock().format.channels.clamp(1, MAX_CHANNELS);
    let processing_format = audio_file::pcm(rate, channels, 32, true, false);
    if !out_max_frames.is_null() {
        unsafe { *out_max_frames = DEFAULT_TAP_MAX_FRAMES };
    }
    if !out_format.is_null() {
        let bytes: [u8; 40] = unsafe { std::mem::transmute(processing_format) };
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), out_format, bytes.len()) };
    }
    let tap = leak([0usize; 2]);
    TAPS.lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            tap,
            ProcessingTap {
                queue_handle: handle,
                format: processing_format,
                _callback: callback,
                _client_data: client_data,
                _flags: flags,
            },
        );
    unsafe { *out_tap = tap };
    0
}

extern "C" fn processing_tap_dispose(tap: usize) -> i32 {
    let removed = TAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&tap));
    if removed.is_some() {
        0
    } else {
        PARAMETER
    }
}

extern "C" fn processing_tap_get_source_audio(
    tap: usize,
    frame_count: u32,
    io_stamp: *mut u8,
    out_flags: *mut u32,
    out_frames: *mut u32,
    io_data: *mut u8,
) -> i32 {
    let Some((queue_handle, format)) = TAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&tap).map(|entry| (entry.queue_handle, entry.format)))
    else {
        return PARAMETER;
    };
    let played = queue(queue_handle).map_or(0.0, |entry| entry.lock().played);
    if !io_stamp.is_null() {
        write_timestamp(
            io_stamp,
            played,
            monotonic_nanoseconds(),
            TIMESTAMP_SAMPLE_TIME_VALID | TIMESTAMP_HOST_TIME_VALID,
        );
    }
    if !out_flags.is_null() {
        unsafe { *out_flags = 0 };
    }
    if !out_frames.is_null() {
        unsafe { *out_frames = frame_count };
    }
    if !io_data.is_null() {
        let count = unsafe { *(io_data as *const u32) } as usize;
        let bytes_needed = frame_count as usize * format.bytes_per_frame as usize;
        for index in 0..count {
            let entry = unsafe { io_data.add(BUFFER_LIST_FIRST + index * BUFFER_SIZE) };
            let room = unsafe { *(entry.add(4) as *const u32) } as usize;
            let data = unsafe { *(entry.add(8) as *const *mut u8) };
            let clear = bytes_needed.min(room);
            if !data.is_null() && clear > 0 {
                unsafe {
                    std::ptr::write_bytes(data, 0, clear);
                    *(entry.add(4) as *mut u32) = clear as u32;
                }
            }
        }
    }
    0
}

extern "C" fn processing_tap_get_queue_time(tap: usize, out_sample_time: *mut f64, out_frame_count: *mut u32) -> i32 {
    let Some(queue_handle) = TAPS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|table| table.get(&tap).map(|entry| entry.queue_handle))
    else {
        return PARAMETER;
    };
    let Some(queue_ref) = queue(queue_handle) else {
        return PARAMETER;
    };
    let played = queue_ref.lock().played;
    if !out_sample_time.is_null() {
        unsafe { *out_sample_time = played };
    }
    if !out_frame_count.is_null() {
        unsafe { *out_frame_count = played.max(0.0) as u32 };
    }
    0
}

fn write_timestamp(out_stamp: *mut u8, sample_time: f64, host_time: u64, flags: u32) {
    unsafe {
        std::ptr::write_bytes(out_stamp, 0, AUDIO_TIMESTAMP_SIZE);
        (out_stamp as *mut f64).write_unaligned(sample_time);
        (out_stamp.add(8) as *mut u64).write_unaligned(host_time);
        (out_stamp.add(56) as *mut u32).write_unaligned(flags);
    }
}

fn monotonic_nanoseconds() -> u64 {
    let mut spec = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut spec) };
    (spec.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(spec.tv_nsec as u64)
}
