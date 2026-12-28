//! AudioQueue lifecycle, buffer management, background decode worker, and real-time mixing.
//!
//! Used by `audio_queue::register` for `AudioQueueNewOutput`, buffer allocation/enqueueing, and
//! transport calls, and by `sound::mix` to mix active queues into the output stream. Uses
//! `audio_queue` state, `audio_queue::decode`, `sound`, `fw::runloop`, and `loader::symbols`.
//!
//! Main parts, in order: layout constants, public `mix()` entry point, `AudioQueue*` C ABI
//! lifecycle/buffer functions, and private worker, callback delivery, and flush helpers.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use super::super::audio_file::{Asbd, LPCM};
use super::super::sound;
use super::decode::{remap, stride, Decoder};
use super::input;
use super::{
    callback_wait, clear, decode_pending, deliver, ensure_decoder, queue, OutputCallback, Pending, PropertyListener,
    Queue, State, BUFFER_EMPTY, CANNOT_START, ENQUEUE_DURING_RESET, INVALID_BUFFER, INVALID_RUN_STATE, IS_RUNNING,
    MAX_CHANNELS, MAX_SAMPLE_RATE, OUT_OF_MEMORY, PARAMETER, QUEUES, UNSUPPORTED_FORMAT,
};
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_release, BlockHeader};
use crate::loader::symbols::leak;

const BUFFER_HEADER_SIZE: usize = 0x38;
const PACKET_DESCRIPTION_SIZE: usize = 16;
const AUDIO_TIMESTAMP_SIZE: usize = 64;
const PLAYING_AHEAD_SECONDS: f64 = 0.4;
const LOW_STREAM_SECONDS: f64 = 0.2;
const WORKER_POLL_MILLIS: u64 = 200;

/// Mixes every playing audio queue into `out` (stereo, interleaved).
pub fn mix(out: &mut [f32], frames: usize, out_rate: f64) {
    // Waits for a call of the game that is under way: they are short, and skipping a queue is heard as a click.
    let guard = QUEUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(queues) = guard.as_ref() else { return };
    for queue_ref in queues.values() {
        let mut state = queue_ref.lock();
        if !state.running || state.is_input || state.offline.is_some() || state.stream_rate <= 0.0 {
            continue;
        }
        let step = state.stream_rate / out_rate;
        let (left, right) = sound::pan_gains(state.pan, state.volume, false);
        let draining = state.stopping && state.pending.is_empty() && !state.decoding;
        let played = if draining {
            state.stream.mix_final(out, frames, step, left, right)
        } else {
            state.stream.mix_into(out, frames, step, left, right)
        };
        // Counted in the queue format's frames (HE-AAC decodes at half rate).
        state.played += played * state.format.rate / state.stream_rate;
        let low = (state.stream.frames() as f64) < state.stream_rate * LOW_STREAM_SECONDS;
        if draining && state.stream.frames() == 0 {
            // Played out after AudioQueueStop(queue, false).
            state.running = false;
            state.stopping = false;
            state.tell_running = !state.listeners.is_empty();
            drop(state);
            queue_ref.wake.notify_all();
        } else if low {
            drop(state);
            queue_ref.wake.notify_all();
        }
    }
}

/// `AudioQueueNewOutput(format, callback, userData, runLoop, mode, flags, *queue)`.
pub(super) extern "C" fn new_output(
    format: *const u8,
    callback: usize,
    user: usize,
    run_loop: Id,
    _mode: Id,
    _flags: u32,
    out: *mut usize,
) -> i32 {
    if format.is_null() || out.is_null() {
        return PARAMETER;
    }
    let format = unsafe { Asbd::read(format) };
    if !Decoder::supported(&format)
        || format.channels > MAX_CHANNELS
        || !(format.rate > 0.0 && format.rate < MAX_SAMPLE_RATE)
    {
        crate::log!(
            "AudioQueue: format {} flags {:#x} {} bits isn't supported",
            sound::four_cc(format.format),
            format.flags,
            format.bits
        );
        return UNSUPPORTED_FORMAT;
    }
    let handle = leak([0usize; 4]);
    let state = State {
        format,
        callback,
        user,
        run_loop,
        volume: 1.0,
        stream_rate: format.rate,
        decoded_rate: format.rate,
        ..State::default()
    };
    let made = Arc::new(Queue::new(state));
    QUEUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(handle, made);
    crate::log!(
        "AudioQueue: new output queue for {} at {} Hz, {} channels",
        sound::four_cc(format.format),
        format.rate,
        format.channels
    );
    unsafe { *out = handle };
    0
}

/// `AudioQueueAllocateBuffer(queue, size, *buffer)`.
pub(super) extern "C" fn allocate_buffer(handle: usize, size: u32, out: *mut usize) -> i32 {
    allocate(handle, size, 0, out)
}

/// `AudioQueueAllocateBufferWithPacketDescriptions(queue, size, descriptions, *buffer)`.
pub(super) extern "C" fn allocate_buffer_with_descriptions(
    handle: usize,
    size: u32,
    descriptions: u32,
    out: *mut usize,
) -> i32 {
    allocate(handle, size, descriptions, out)
}

/// `AudioQueueFreeBuffer(queue, buffer)`.
pub(super) extern "C" fn free_buffer(handle: usize, buffer: usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let mut state = queue_ref.lock();
    let Some(at) = state.buffers.iter().position(|&item| item == buffer) else {
        return INVALID_BUFFER;
    };
    state.buffers.remove(at);
    state.pending.retain(|item| item.buffer != buffer);
    state.outstanding.retain(|entry| entry.0 != buffer);
    unsafe { libc::free(buffer as *mut libc::c_void) };
    0
}

/// `AudioQueueEnqueueBuffer(queue, buffer, descriptionCount, descriptions)`.
pub(super) extern "C" fn enqueue_buffer(handle: usize, buffer: usize, count: u32, descriptions: *const u8) -> i32 {
    enqueue(handle, buffer, count, descriptions, 0, 0)
}

/// `AudioQueueEnqueueBufferWithParameters(...)`.
pub(super) extern "C" fn enqueue_buffer_with_parameters(
    handle: usize,
    buffer: usize,
    count: u32,
    descriptions: *const u8,
    trim_start: u32,
    trim_end: u32,
    _parameter_count: u32,
    _parameters: usize,
    _start: usize,
    actual: *mut u8,
) -> i32 {
    if !actual.is_null() {
        unsafe { std::ptr::write_bytes(actual, 0, AUDIO_TIMESTAMP_SIZE) };
    }
    enqueue(handle, buffer, count, descriptions, trim_start, trim_end)
}

/// `AudioQueueStart(queue, startTime)`.
pub(super) extern "C" fn start(handle: usize, _time: usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let mut state = queue_ref.lock();
    if state.disposing || state.quit {
        return INVALID_RUN_STATE;
    }
    let was_running = state.running;
    state.running = true;
    state.stopping = false;
    let offline = state.offline.is_some();
    let is_input = state.is_input;
    if !was_running {
        state.tell_running = !state.listeners.is_empty();
    }
    drop(state);
    if !offline {
        if is_input {
            input::listen(handle, &queue_ref);
        } else {
            sound::start();
        }
        let mut worker = queue_ref.worker.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if !*worker {
            let worker_queue = queue_ref.clone();
            // A thread that can't be made is tried again at the next Start.
            if std::thread::Builder::new()
                .name("ios-audioqueue".into())
                .spawn(move || work(handle, worker_queue))
                .is_err()
            {
                drop(worker);
                queue_ref.lock().running = false;
                return CANNOT_START;
            }
            *worker = true;
        }
    }
    queue_ref.wake.notify_all();
    0
}

/// `AudioQueueStop(queue, immediate)`.
pub(super) extern "C" fn stop(handle: usize, immediate: u8) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let mut state = queue_ref.lock();
    // A recording queue has nothing left to play out.
    if immediate != 0 || state.offline.is_some() || !state.running || state.is_input {
        drop(state);
        return flush_all(&queue_ref, handle, true);
    }
    state.stopping = true;
    drop(state);
    queue_ref.wake.notify_all();
    0
}

/// `AudioQueuePause(queue)`.
pub(super) extern "C" fn pause(handle: usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    queue_ref.lock().running = false;
    input::unlisten(handle);
    0
}

/// `AudioQueueFlush(queue)`: everything enqueued will be decoded fully anyway.
pub(super) extern "C" fn flush(handle: usize) -> i32 {
    if queue(handle).is_some() {
        0
    } else {
        PARAMETER
    }
}

/// `AudioQueueReset(queue)`: drops enqueued audio, hands buffers back, and keeps running.
pub(super) extern "C" fn reset(handle: usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    flush_all(&queue_ref, handle, false)
}

/// `AudioQueuePrime(queue, frames, *prepared)`.
pub(super) extern "C" fn prime(handle: usize, _frames: u32, prepared: *mut u32) -> i32 {
    if !prepared.is_null() {
        unsafe { *prepared = 0 };
    }
    if queue(handle).is_some() {
        0
    } else {
        PARAMETER
    }
}

/// `AudioQueueDispose(queue, immediate)`: disposes a queue after any in-flight callback ends.
///
/// Acquires the queue's callback turn so a callback running on another thread finishes first;
/// if it times out, the queue remains alive and the call fails. Callbacks disposing from the
/// same thread re-enter the turn and observe `quit` upon returning.
pub(super) extern "C" fn dispose(handle: usize, immediate: u8) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if immediate == 0 {
        let mut state = queue_ref.lock();
        if state.running && state.offline.is_none() && !state.is_input {
            state.disposing = true;
            state.stopping = true;
            drop(state);
            queue_ref.wake.notify_all();
            return 0;
        }
    }
    dispose_now(handle, &queue_ref)
}

fn dispose_now(handle: usize, queue_ref: &Queue) -> i32 {
    let Some(turn) = queue_ref.take_turn(Some(callback_wait())) else {
        crate::log!("AudioQueueDispose: a buffer callback on another thread is still running; the queue stays");
        return INVALID_RUN_STATE;
    };
    if QUEUES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|queues| queues.remove(&handle))
        .is_none()
    {
        return PARAMETER;
    }
    let (buffers, copied_block) = {
        let mut state = queue_ref.lock();
        clear(&mut state);
        state.quit = true;
        let block = state.copied_block;
        state.copied_block = 0;
        (std::mem::take(&mut state.buffers), block)
    };
    drop(turn);
    input::unlisten(handle);
    queue_ref.wake.notify_all();
    if copied_block != 0 {
        block_release(copied_block as *mut BlockHeader);
    }
    for buffer in buffers {
        unsafe { libc::free(buffer as *mut libc::c_void) };
    }
    0
}

fn allocate(handle: usize, size: u32, descriptions: u32, out: *mut usize) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    if out.is_null() || size == 0 {
        return PARAMETER;
    }
    let total = BUFFER_HEADER_SIZE + size as usize + PACKET_DESCRIPTION_SIZE * descriptions as usize + 16;
    let block = unsafe { libc::calloc(1, total) } as usize;
    if block == 0 {
        return OUT_OF_MEMORY;
    }
    unsafe {
        *(block as *mut u32) = size;
        *((block + 8) as *mut usize) = block + BUFFER_HEADER_SIZE;
        *((block + 0x20) as *mut u32) = descriptions;
        let table = (block + BUFFER_HEADER_SIZE + size as usize + 7) & !7;
        *((block + 0x28) as *mut usize) = if descriptions > 0 { table } else { 0 };
        *out = block;
    }
    queue_ref.lock().buffers.push(block);
    0
}

fn enqueue(handle: usize, buffer: usize, count: u32, descriptions: *const u8, trim_start: u32, trim_end: u32) -> i32 {
    let Some(queue_ref) = queue(handle) else {
        return PARAMETER;
    };
    let mut state = queue_ref.lock();
    if !state.buffers.contains(&buffer) {
        return INVALID_BUFFER;
    }
    if state.disposing || state.quit {
        return INVALID_RUN_STATE;
    }
    if state.resetting > 0 {
        return ENQUEUE_DURING_RESET;
    }
    if state.is_input {
        input::take(&mut state, buffer);
        return 0;
    }
    let (capacity, data, size) = unsafe {
        (
            *(buffer as *const u32) as usize,
            *((buffer + 8) as *const usize),
            *((buffer + 0x10) as *const u32) as usize,
        )
    };
    if size == 0 || data == 0 {
        return BUFFER_EMPTY;
    }
    if size > capacity {
        return PARAMETER;
    }
    let (count, descriptions) = if count == 0 || descriptions.is_null() {
        // The buffer's own table holds at most the count it was made with.
        unsafe {
            (
                (*((buffer + 0x30) as *const u32)).min(*((buffer + 0x20) as *const u32)),
                *((buffer + 0x28) as *const usize) as *const u8,
            )
        }
    } else {
        (count, descriptions)
    };
    let bytes = unsafe { std::slice::from_raw_parts(data as *const u8, size) }.to_vec();
    let format = state.format;
    let mut packets = Vec::new();
    if count > 0 && !descriptions.is_null() && format.format != LPCM {
        for i in 0..count as usize {
            let entry = unsafe { descriptions.add(PACKET_DESCRIPTION_SIZE * i) };
            let (offset, frames, length) = unsafe {
                (
                    (entry as *const i64).read_unaligned(),
                    (entry.add(8) as *const u32).read_unaligned(),
                    (entry.add(12) as *const u32).read_unaligned(),
                )
            };
            let frames = if frames > 0 { frames } else { format.frames_per_packet };
            if offset >= 0 && (offset as u64).saturating_add(length as u64) <= size as u64 {
                packets.push((offset as usize, length as usize, frames));
            }
        }
    } else if format.bytes_per_packet > 0 {
        // Fixed-size packets: PCM, IMA4, u-law and A-law.
        let per = if format.format == LPCM {
            size / stride(&format) * stride(&format)
        } else {
            format.bytes_per_packet as usize
        };
        let mut at = 0;
        while per > 0 && at + per <= size {
            packets.push((
                at,
                per,
                format.frames_per_packet.max(1) * (per / format.bytes_per_packet as usize) as u32,
            ));
            at += per;
        }
    } else {
        crate::log!(
            "AudioQueue: a buffer of {} packets came without packet descriptions",
            sound::four_cc(format.format)
        );
        return PARAMETER;
    }
    state.pending.push_back(Pending {
        buffer,
        data: bytes,
        packets,
        trim_start,
        trim_end,
    });
    let epoch = state.epoch;
    state.outstanding.push((buffer, epoch));
    drop(state);
    queue_ref.wake.notify_all();
    0
}

/// Runs a playing queue: decodes ahead of the output and hands buffers back.
fn work(handle: usize, queue_ref: Arc<Queue>) {
    let mut scratch = Vec::new();
    loop {
        let mut state = queue_ref.lock();
        loop {
            if state.quit {
                return;
            }
            if state.disposing && !state.running && !state.tell_running {
                drop(state);
                // Callback ownership is already tracked by this queue. Wait here,
                // outside the audio thread, until destruction can finish.
                let _turn = queue_ref.turn();
                dispose_now(handle, &queue_ref);
                return;
            }
            let ahead = (state.stream.frames() as f64) < state.stream_rate.max(8000.0) * PLAYING_AHEAD_SECONDS;
            if state.tell_running || (state.running && state.offline.is_none() && ahead && !state.pending.is_empty()) {
                break;
            }
            state = queue_ref
                .wake
                .wait_timeout(state, Duration::from_millis(WORKER_POLL_MILLIS))
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        if state.tell_running {
            state.tell_running = false;
            let listeners: Vec<_> = state
                .listeners
                .iter()
                .filter(|entry| entry.0 == IS_RUNNING)
                .copied()
                .collect();
            drop(state);
            for (id, listener, data) in listeners {
                let listener: PropertyListener = unsafe { std::mem::transmute(listener) };
                deliver(&queue_ref, None, || listener(data, handle, id));
            }
            continue;
        }
        if !ensure_decoder(&mut state) {
            // Nothing can be played: hand the buffers back so the game isn't stuck.
            let gone: Vec<usize> = state.pending.drain(..).map(|item| item.buffer).collect();
            let (callback, user, is_input, run_loop, epoch) =
                (state.callback, state.user, state.is_input, state.run_loop, state.epoch);
            drop(state);
            for buffer in gone {
                call_back(&queue_ref, handle, callback, user, is_input, run_loop, epoch, buffer);
            }
            continue;
        }
        let Some(pending) = state.pending.pop_front() else {
            continue;
        };
        let Some(mut decoder) = state.decoder.take() else {
            continue;
        };
        state.decoding = true;
        let (epoch, channels) = (state.epoch, state.format.channels.max(1) as usize);
        drop(state);
        scratch.clear();
        decode_pending(&mut decoder, &pending, &mut scratch, channels);
        let mut state = queue_ref.lock();
        if state.epoch != epoch {
            // Stop or Reset came meanwhile and handed the buffer back.
            continue;
        }
        let rate = decoder.rate;
        state.decoder = Some(decoder);
        state.decoding = false;
        if (rate - state.stream_rate).abs() > 0.5 {
            state.stream_rate = rate;
        }
        let mut stereo = Vec::with_capacity(scratch.len() / channels * 2);
        remap(&scratch, channels, 2, &mut stereo);
        state.stream.pending.extend_from_slice(&stereo);
        let (callback, user, is_input, run_loop) = (state.callback, state.user, state.is_input, state.run_loop);
        drop(state);
        call_back(
            &queue_ref,
            handle,
            callback,
            user,
            is_input,
            run_loop,
            epoch,
            pending.buffer,
        );
    }
}

fn invoke_queue_callback(is_input: bool, callback: usize, user: usize, handle: usize, buffer: usize) {
    if is_input {
        input::invoke(callback, user, handle, buffer, input::Told::default());
    } else {
        let output: OutputCallback = unsafe { std::mem::transmute(callback) };
        output(user, handle, buffer);
    }
}

/// Hands a buffer back to the game on the queue's thread or its chosen run loop.
#[allow(clippy::too_many_arguments)]
fn call_back(
    queue_ref: &Arc<Queue>,
    handle: usize,
    callback: usize,
    user: usize,
    is_input: bool,
    run_loop: Id,
    epoch: u64,
    buffer: usize,
) {
    if callback == 0 {
        return;
    }
    if run_loop == 0 {
        deliver(queue_ref, Some((buffer, epoch)), || {
            invoke_queue_callback(is_input, callback, user, handle, buffer)
        });
        return;
    }
    let weak = Arc::downgrade(queue_ref);
    run_loop::post_to_object(
        run_loop,
        Work::Native(Box::new(move || {
            if let Some(live_queue) = weak.upgrade() {
                deliver(&live_queue, Some((buffer, epoch)), || {
                    invoke_queue_callback(is_input, callback, user, handle, buffer)
                });
            }
        })),
    );
}

/// Flushes queued buffers for immediate Stop or Reset inside the queue's callback turn.
///
/// Drops pending audio and hands every outstanding buffer back in order before returning while
/// rejecting re-enqueueing from those callbacks. If another thread's callback does not finish
/// in time, nothing changes and `INVALID_RUN_STATE` is returned.
fn flush_all(queue_ref: &Queue, handle: usize, stop_queue: bool) -> i32 {
    let Some(_turn) = queue_ref.take_turn(Some(callback_wait())) else {
        crate::log!(
            "AudioQueue{}: a buffer callback on another thread is still running; nothing was done",
            if stop_queue { "Stop" } else { "Reset" }
        );
        return INVALID_RUN_STATE;
    };
    if stop_queue {
        // Before the state is locked: the listening function takes that lock.
        input::unlisten(handle);
    }
    let (flushed, callback, user, is_input, told) = {
        let mut state = queue_ref.lock();
        if stop_queue {
            if state.running {
                state.tell_running = !state.listeners.is_empty();
            }
            state.running = false;
            state.stopping = false;
            state.played = 0.0;
        }
        state.resetting += 1;
        let told = input::hand_back(&mut state);
        (clear(&mut state), state.callback, state.user, state.is_input, told)
    };
    queue_ref.wake.notify_all();
    if callback != 0 {
        for buffer in flushed {
            let live = {
                let state = queue_ref.lock();
                !state.quit && state.buffers.contains(&buffer)
            };
            if live {
                match told.get(&buffer) {
                    Some(&told) => input::invoke(callback, user, handle, buffer, told),
                    None => invoke_queue_callback(is_input, callback, user, handle, buffer),
                }
            }
        }
    }
    queue_ref.lock().resetting -= 1;
    0
}
