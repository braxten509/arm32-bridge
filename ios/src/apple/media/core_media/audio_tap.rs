//! `MTAudioProcessingTap`: creation, storage, source-audio pull, and callback execution.
//!
//! Used by `super::register`, `crate::apple::media::video_assets::{audio_mix, reader}`, and
//! `crate::apple::media::media::audio_mix_player` to run real audio processing taps during both
//! `AVAssetReaderAudioMixOutput` reading and `AVPlayer` playback.
//!
//! Uses `crate::apple::audio::audio_file::Asbd`, `crate::apple::media::core_video`,
//! `crate::apple::shared::{held, type_ids}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: tap constants and C ABI structs, thread-local active source guard,
//! `register`, internal prepare/process/unprepare helpers, and C API entry points.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::audio::audio_file::Asbd;
use crate::apple::media::core_video::{time_from_seconds, CmTime, CmTimeRange};
use crate::apple::shared::held::Kind;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const TAP_CALLBACKS_VERSION_0: i32 = 0;
const CREATION_FLAG_PRE_EFFECTS: u32 = 1 << 0;
const CREATION_FLAG_POST_EFFECTS: u32 = 1 << 1;
const VALID_CREATION_FLAGS: u32 = CREATION_FLAG_PRE_EFFECTS | CREATION_FLAG_POST_EFFECTS;
const TAP_FLAG_START_OF_STREAM: u32 = 1 << 8;
const TAP_FLAG_END_OF_STREAM: u32 = 1 << 9;
const TAP_INVALID_ARGUMENT: i32 = -12780;
const AUDIO_BUFFER_LIST_HEADER_BYTES: usize = 8;
const MAX_STACK_CHANNELS: usize = 8;
const STACK_LIST_BYTES: usize =
    AUDIO_BUFFER_LIST_HEADER_BYTES + MAX_STACK_CHANNELS * std::mem::size_of::<RawAudioBuffer>();

/// `MTAudioProcessingTapCallbacks` as MediaToolbox packs it: no gap after the version (52 bytes on 64-bit).
#[repr(C, packed(4))]
#[derive(Clone, Copy)]
struct TapCallbacks {
    version: i32,
    client_info: usize,
    init: usize,
    finalize: usize,
    prepare: usize,
    unprepare: usize,
    process: usize,
}

/// `AudioBuffer` matching CoreAudio's 16-byte C layout on 64-bit.
#[repr(C)]
#[derive(Clone, Copy)]
struct RawAudioBuffer {
    channels: u32,
    byte_count: u32,
    data: usize,
}

struct TapState {
    object: Id,
    callbacks: TapCallbacks,
    storage: usize,
    prepared: bool,
}

struct TapHandle {
    state: Mutex<TapState>,
    process_address: AtomicUsize,
    post_effects: AtomicBool,
}

impl Drop for TapHandle {
    fn drop(&mut self) {
        let (object, unprepare_address, finalize_address, was_prepared) = {
            let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let was_prepared = std::mem::replace(&mut state.prepared, false);
            let unprepare_address = state.callbacks.unprepare;
            let finalize_address = state.callbacks.finalize;
            (state.object, unprepare_address, finalize_address, was_prepared)
        };
        if was_prepared && unprepare_address != 0 {
            let unprepare: extern "C" fn(Id) = unsafe { std::mem::transmute(unprepare_address) };
            unprepare(object);
        }
        if finalize_address != 0 {
            let finalize: extern "C" fn(Id) = unsafe { std::mem::transmute(finalize_address) };
            finalize(object);
        }
    }
}

struct ActiveSource {
    tap: Id,
    channel_pointers: [*mut f32; MAX_STACK_CHANNELS],
    channel_count: usize,
    total_frames: usize,
    owned_planar: Vec<Vec<f32>>,
    interleaved_pointer: *mut f32,
    interleaved_capacity: usize,
    owned_interleaved: Vec<f32>,
    cursor: usize,
    sample_rate: f64,
    start_frame: i64,
    flags: u32,
}

struct ActiveSourceGuard;

impl Drop for ActiveSourceGuard {
    fn drop(&mut self) {
        ACTIVE_SOURCE.with(|slot| {
            *slot.borrow_mut() = None;
        });
    }
}

thread_local! {
    static ACTIVE_SOURCE: RefCell<Option<ActiveSource>> = const { RefCell::new(None) };
}

static TAPS: Kind<TapHandle> = Kind::new("MTAudioProcessingTap");

/// Registers `MTAudioProcessingTapGetTypeID`, `MTAudioProcessingTapCreate`,
/// `MTAudioProcessingTapGetStorage`, and `MTAudioProcessingTapGetSourceAudio`.
pub(super) fn register(registry: &mut Registry) {
    TAPS.define();
    for (name, function) in [
        ("MTAudioProcessingTapGetTypeID", tap_type_id as usize),
        ("MTAudioProcessingTapCreate", tap_create as usize),
        ("MTAudioProcessingTapGetStorage", tap_get_storage as usize),
        ("MTAudioProcessingTapGetSourceAudio", tap_get_source_audio as usize),
    ] {
        registry.function(name, function);
    }
}

/// Reports whether `tap` was created with `kMTAudioProcessingTapCreationFlag_PostEffects` without locking.
pub(in crate::apple::media) fn tap_is_post_effects(tap: Id) -> bool {
    TAPS.value(tap)
        .is_some_and(|handle| handle.post_effects.load(Ordering::Relaxed))
}

/// Calls the tap's `prepare` callback (if present and not yet prepared) outside any lock.
pub(in crate::apple::media) fn prepare_tap(tap: Id, max_frames: isize, processing_format: &Asbd) {
    let Some(handle) = TAPS.value(tap) else {
        return;
    };
    let callback = {
        let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if state.prepared {
            return;
        }
        state.prepared = true;
        state.callbacks.prepare
    };
    if callback != 0 {
        let prepare: extern "C" fn(Id, isize, *const Asbd) = unsafe { std::mem::transmute(callback) };
        prepare(tap, max_frames, processing_format as *const Asbd);
    }
}

/// Calls the tap's `unprepare` callback (if currently prepared) outside any lock.
pub(in crate::apple::media) fn unprepare_tap(tap: Id) {
    let Some(handle) = TAPS.value(tap) else {
        return;
    };
    let callback = {
        let mut state = handle.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !state.prepared {
            return;
        }
        state.prepared = false;
        state.callbacks.unprepare
    };
    if callback != 0 {
        let unprepare: extern "C" fn(Id) = unsafe { std::mem::transmute(callback) };
        unprepare(tap);
    }
}

/// Runs `tap`'s `process` callback over preallocated planar slices with zero locks and zero heap allocations.
#[allow(clippy::too_many_arguments)]
pub(in crate::apple::media) fn process_tap_realtime(
    tap: Id,
    output_slices: &mut [&mut [f32]],
    source_slices: &mut [&mut [f32]],
    interleaved_scratch: &mut [f32],
    sample_rate: f64,
    start_frame: i64,
    start_of_stream: bool,
    end_of_stream: bool,
) -> usize {
    let channel_count = output_slices.len().min(source_slices.len()).min(MAX_STACK_CHANNELS);
    let frame_count = output_slices.first().map_or(0, |slice| slice.len());
    if channel_count == 0 || frame_count == 0 {
        return 0;
    }
    let Some(handle) = TAPS.value(tap) else {
        return frame_count;
    };
    let process_address = handle.process_address.load(Ordering::Relaxed);
    if process_address == 0 {
        return frame_count;
    }
    let mut flags = 0u32;
    if start_of_stream {
        flags |= TAP_FLAG_START_OF_STREAM;
    }
    if end_of_stream {
        flags |= TAP_FLAG_END_OF_STREAM;
    }
    let mut channel_pointers = [std::ptr::null_mut(); MAX_STACK_CHANNELS];
    for index in 0..channel_count {
        let len = frame_count.min(source_slices[index].len());
        source_slices[index][..len].copy_from_slice(&output_slices[index][..len]);
        channel_pointers[index] = source_slices[index].as_mut_ptr();
    }
    ACTIVE_SOURCE.with(|slot| {
        *slot.borrow_mut() = Some(ActiveSource {
            tap,
            channel_pointers,
            channel_count,
            total_frames: frame_count,
            owned_planar: Vec::new(),
            interleaved_pointer: interleaved_scratch.as_mut_ptr(),
            interleaved_capacity: interleaved_scratch.len(),
            owned_interleaved: Vec::new(),
            cursor: 0,
            sample_rate: sample_rate.max(1.0),
            start_frame,
            flags,
        });
    });
    let _guard = ActiveSourceGuard;

    let mut raw_list = [0u8; STACK_LIST_BYTES];
    unsafe {
        raw_list
            .as_mut_ptr()
            .cast::<u32>()
            .write_unaligned(channel_count as u32);
        let buffers_pointer = raw_list
            .as_mut_ptr()
            .add(AUDIO_BUFFER_LIST_HEADER_BYTES)
            .cast::<RawAudioBuffer>();
        for (index, channel_buffer) in output_slices.iter_mut().take(channel_count).enumerate() {
            buffers_pointer.add(index).write_unaligned(RawAudioBuffer {
                channels: 1,
                byte_count: (frame_count * std::mem::size_of::<f32>()) as u32,
                data: channel_buffer.as_mut_ptr() as usize,
            });
        }
    }

    let mut frames_out: isize = 0;
    let mut flags_out: u32 = 0;
    let process: extern "C" fn(Id, isize, u32, *mut u8, *mut isize, *mut u32) =
        unsafe { std::mem::transmute(process_address) };
    process(
        tap,
        frame_count as isize,
        flags,
        raw_list.as_mut_ptr(),
        &mut frames_out,
        &mut flags_out,
    );
    frames_out.clamp(0, frame_count as isize) as usize
}

/// Runs `tap`'s `process` callback over non-interleaved float32 `channels`, returning frames output.
pub(in crate::apple::media) fn process_tap(
    tap: Id,
    channels: &mut [Vec<f32>],
    sample_rate: f64,
    start_frame: i64,
    start_of_stream: bool,
    end_of_stream: bool,
) -> usize {
    let frame_count = channels.first().map_or(0, Vec::len);
    if frame_count == 0 {
        return 0;
    }
    let Some(handle) = TAPS.value(tap) else {
        return frame_count;
    };
    let process_address = handle.process_address.load(Ordering::Relaxed);
    if process_address == 0 {
        return frame_count;
    }

    let mut flags = 0u32;
    if start_of_stream {
        flags |= TAP_FLAG_START_OF_STREAM;
    }
    if end_of_stream {
        flags |= TAP_FLAG_END_OF_STREAM;
    }

    let mut owned_planar: Vec<Vec<f32>> = channels.to_vec();
    let mut owned_interleaved = vec![0.0f32; frame_count * channels.len().max(1)];
    let mut channel_pointers = [std::ptr::null_mut(); MAX_STACK_CHANNELS];
    for (index, buffer) in owned_planar.iter_mut().take(MAX_STACK_CHANNELS).enumerate() {
        channel_pointers[index] = buffer.as_mut_ptr();
    }
    let interleaved_pointer = owned_interleaved.as_mut_ptr();
    let interleaved_capacity = owned_interleaved.len();
    let channel_count = owned_planar.len();
    ACTIVE_SOURCE.with(|slot| {
        *slot.borrow_mut() = Some(ActiveSource {
            tap,
            channel_pointers,
            channel_count,
            total_frames: frame_count,
            owned_planar,
            interleaved_pointer,
            interleaved_capacity,
            owned_interleaved,
            cursor: 0,
            sample_rate: sample_rate.max(1.0),
            start_frame,
            flags,
        });
    });
    let _guard = ActiveSourceGuard;

    let list_bytes = AUDIO_BUFFER_LIST_HEADER_BYTES + channel_count * std::mem::size_of::<RawAudioBuffer>();
    let mut raw_list = vec![0u8; list_bytes];
    unsafe {
        raw_list
            .as_mut_ptr()
            .cast::<u32>()
            .write_unaligned(channel_count as u32);
        let buffers_pointer = raw_list
            .as_mut_ptr()
            .add(AUDIO_BUFFER_LIST_HEADER_BYTES)
            .cast::<RawAudioBuffer>();
        for (index, channel_buffer) in channels.iter_mut().enumerate() {
            buffers_pointer.add(index).write_unaligned(RawAudioBuffer {
                channels: 1,
                byte_count: (frame_count * std::mem::size_of::<f32>()) as u32,
                data: channel_buffer.as_mut_ptr() as usize,
            });
        }
    }

    let mut frames_out: isize = 0;
    let mut flags_out: u32 = 0;
    let process: extern "C" fn(Id, isize, u32, *mut u8, *mut isize, *mut u32) =
        unsafe { std::mem::transmute(process_address) };
    process(
        tap,
        frame_count as isize,
        flags,
        raw_list.as_mut_ptr(),
        &mut frames_out,
        &mut flags_out,
    );

    let produced = frames_out.clamp(0, frame_count as isize) as usize;
    for channel_buffer in channels.iter_mut() {
        channel_buffer.truncate(produced);
    }
    produced
}

extern "C" fn tap_type_id() -> usize {
    type_ids::register(TAPS.class())
}

unsafe extern "C" fn tap_create(
    _allocator: usize,
    callbacks_pointer: *const TapCallbacks,
    flags: u32,
    tap_out: *mut Id,
) -> i32 {
    if callbacks_pointer.is_null() || tap_out.is_null() {
        return TAP_INVALID_ARGUMENT;
    }
    let callbacks = callbacks_pointer.read_unaligned();
    let version = callbacks.version;
    let process_address = callbacks.process;
    let init_address = callbacks.init;
    let client_info = callbacks.client_info;
    if version != TAP_CALLBACKS_VERSION_0 || process_address == 0 {
        return TAP_INVALID_ARGUMENT;
    }
    if flags & !VALID_CREATION_FLAGS != 0 {
        return TAP_INVALID_ARGUMENT;
    }
    let tap = TAPS.make(TapHandle {
        state: Mutex::new(TapState {
            object: 0,
            callbacks,
            storage: 0,
            prepared: false,
        }),
        process_address: AtomicUsize::new(process_address),
        post_effects: AtomicBool::new(flags & CREATION_FLAG_POST_EFFECTS != 0),
    });
    if let Some(handle) = TAPS.value(tap) {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .object = tap;
    }
    if init_address != 0 {
        let mut storage: usize = 0;
        let init: extern "C" fn(Id, usize, *mut usize) = std::mem::transmute(init_address);
        init(tap, client_info, &mut storage);
        if let Some(handle) = TAPS.value(tap) {
            handle
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .storage = storage;
        }
    }
    *tap_out = tap;
    0
}

extern "C" fn tap_get_storage(tap: Id) -> usize {
    TAPS.value(tap).map_or(0, |handle| {
        handle
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .storage
    })
}

unsafe extern "C" fn tap_get_source_audio(
    tap: Id,
    number_frames: isize,
    buffer_list: *mut u8,
    flags_out: *mut u32,
    time_range_out: *mut CmTimeRange,
    frames_out: *mut isize,
) -> i32 {
    if tap == 0 || number_frames < 0 || buffer_list.is_null() {
        return TAP_INVALID_ARGUMENT;
    }
    ACTIVE_SOURCE.with(|slot| {
        let mut guard = slot.borrow_mut();
        let Some(source) = guard.as_mut().filter(|active| active.tap == tap) else {
            return TAP_INVALID_ARGUMENT;
        };
        let available = source.total_frames.saturating_sub(source.cursor);
        let count = (number_frames as usize).min(available);
        let buffer_count = buffer_list.cast::<u32>().read_unaligned() as usize;
        let buffers_pointer = buffer_list.add(AUDIO_BUFFER_LIST_HEADER_BYTES).cast::<RawAudioBuffer>();
        let source_channels = source.channel_count.max(1);
        let channel_slice = |source: &mut ActiveSource, channel: usize| -> *mut f32 {
            if !source.owned_planar.is_empty() {
                source.owned_planar[channel].as_mut_ptr()
            } else {
                source.channel_pointers[channel]
            }
        };
        if buffer_count == 1 && source_channels > 1 {
            // Interleaved destination buffer.
            let target = buffers_pointer.read_unaligned();
            let needed_samples = count * source_channels;
            let needed_bytes = needed_samples * std::mem::size_of::<f32>();
            let destination_pointer = if target.data == 0 {
                let offset = source.cursor * source_channels;
                let (base_pointer, capacity) = if !source.owned_interleaved.is_empty() {
                    (source.owned_interleaved.as_mut_ptr(), source.owned_interleaved.len())
                } else {
                    (source.interleaved_pointer, source.interleaved_capacity)
                };
                if base_pointer.is_null() || offset + needed_samples > capacity {
                    return TAP_INVALID_ARGUMENT;
                }
                let pointer = base_pointer.add(offset);
                (*buffers_pointer).data = pointer as usize;
                pointer
            } else {
                if (target.byte_count as usize) < needed_bytes {
                    return TAP_INVALID_ARGUMENT;
                }
                target.data as *mut f32
            };
            let out_slice = std::slice::from_raw_parts_mut(destination_pointer, needed_samples);
            for frame in 0..count {
                for channel in 0..source_channels {
                    let source_pointer = channel_slice(source, channel);
                    out_slice[frame * source_channels + channel] = *source_pointer.add(source.cursor + frame);
                }
            }
            (*buffers_pointer).channels = source_channels as u32;
            (*buffers_pointer).byte_count = needed_bytes as u32;
        } else {
            // Non-interleaved destination buffers (standard AudioProcessingTap format).
            let needed_bytes = count * std::mem::size_of::<f32>();
            for index in 0..buffer_count {
                let slot_pointer = buffers_pointer.add(index);
                let target = slot_pointer.read_unaligned();
                let source_channel = index.min(source_channels - 1);
                let source_pointer = channel_slice(source, source_channel).add(source.cursor);
                if target.data == 0 {
                    (*slot_pointer).data = source_pointer as usize;
                    (*slot_pointer).channels = 1;
                    (*slot_pointer).byte_count = needed_bytes as u32;
                } else {
                    if (target.byte_count as usize) < needed_bytes {
                        return TAP_INVALID_ARGUMENT;
                    }
                    let out_slice = std::slice::from_raw_parts_mut(target.data as *mut f32, count);
                    let source_slice = std::slice::from_raw_parts(source_pointer, count);
                    out_slice.copy_from_slice(source_slice);
                    (*slot_pointer).byte_count = needed_bytes as u32;
                }
            }
        }
        let chunk_start = source.start_frame + source.cursor as i64;
        source.cursor += count;
        if !frames_out.is_null() {
            *frames_out = count as isize;
        }
        if !flags_out.is_null() {
            *flags_out = source.flags;
        }
        if !time_range_out.is_null() {
            let scale = source.sample_rate.round().clamp(1.0, i32::MAX as f64) as i32;
            *time_range_out = CmTimeRange {
                start: CmTime::new(chunk_start, scale),
                duration: time_from_seconds(count as f64 / source.sample_rate, scale),
            };
        }
        0
    })
}
