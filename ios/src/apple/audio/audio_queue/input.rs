//! Recording audio queues (`AudioQueueNewInput`): filling the game's buffers from the microphone.
//!
//! Used by `playback` (start, pause, stop, enqueue, dispose) and by `properties` (level meters). Uses
//! `audio::microphone` for the sound and its encoder, and `super` for the queues and their callbacks.
//! Where there is no microphone a recording queue keeps its buffers and never fills one.
//!
//! Main parts, in order: `Capture`, the buffers coming and going, listening, filling, the callback, and
//! the meters.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use super::{deliver, queue, InputCallback, Queue, State};
use crate::apple::audio::microphone::encode::{Encoded, Encoder};
use crate::apple::audio::microphone::{self, levels, Converter, Ear, Heard, QUIETEST};
use crate::apple::core_data::run_loop::{self, Work};

const TIMESTAMP_SIZE: usize = 64;
/// `kAudioTimeStampSampleTimeValid | kAudioTimeStampHostTimeValid`.
const TIMES_VALID: u32 = 3;
const DESCRIPTION_SIZE: usize = 16;

/// What a recording queue holds of the game's buffers.
#[derive(Default)]
pub(in crate::apple::audio) struct Capture {
    /// Empty buffers in the order they were enqueued, with their epochs; the first is being filled.
    waiting: VecDeque<(usize, u64)>,
    /// Bytes in the first buffer, and the size and frames of each packet there.
    filled: usize,
    packets: Vec<(usize, u32)>,
    /// Frames recorded before the first buffer's sound, and in all.
    first_frame: u64,
    frames: u64,
    /// Average and loudest level of the last block, in decibels.
    level: Option<(f32, f32)>,
}

/// A buffer that is ready for the game.
#[derive(Clone, Copy, Default)]
pub(super) struct Told {
    packets: u32,
    first_frame: u64,
    host_time: u64,
    /// The packets are described in the buffer's own table.
    described: bool,
}

/// The listening of each running recording queue; kept apart from the queue's state, whose lock the
/// listening function takes.
static EARS: Mutex<Option<HashMap<usize, Ear>>> = Mutex::new(None);

fn ears() -> MutexGuard<'static, Option<HashMap<usize, Ear>>> {
    EARS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

// ----- Buffers -----

/// Writes how much of a buffer holds sound, and the descriptions of its packets.
///
/// # Safety
/// `buffer` is an `AudioQueueBuffer` made by `AudioQueueAllocateBuffer`.
unsafe fn seal(buffer: usize, filled: usize, packets: &[(usize, u32)], varying: bool) -> bool {
    *((buffer + 0x10) as *mut u32) = filled as u32;
    let room = *((buffer + 0x20) as *const u32) as usize;
    let table = *((buffer + 0x28) as *const usize) as *mut u8;
    if !varying || table.is_null() {
        *((buffer + 0x30) as *mut u32) = 0;
        return false;
    }
    let mut offset = 0i64;
    for (place, &(size, _)) in packets.iter().take(room).enumerate() {
        let entry = table.add(place * DESCRIPTION_SIZE);
        (entry as *mut i64).write_unaligned(offset);
        (entry.add(8) as *mut u32).write_unaligned(0);
        (entry.add(12) as *mut u32).write_unaligned(size as u32);
        offset += size as i64;
    }
    *((buffer + 0x30) as *mut u32) = packets.len().min(room) as u32;
    true
}

/// `AudioQueueEnqueueBuffer` of a recording queue: the buffer waits to be filled.
pub(super) fn take(state: &mut State, buffer: usize) {
    // SAFETY: the caller checked that the buffer is one of this queue's.
    unsafe { seal(buffer, 0, &[], false) };
    let epoch = state.epoch;
    state.input.waiting.push_back((buffer, epoch));
    state.outstanding.push((buffer, epoch));
}

/// Forgets the buffers that wait, as a stop or reset hands them back.
pub(super) fn clear(state: &mut State) {
    state.input.waiting.clear();
    state.input.packets.clear();
    state.input.filled = 0;
    state.input.first_frame = state.input.frames;
}

/// What a stop or reset tells of each buffer: the first with what it holds already, the others empty.
pub(super) fn hand_back(state: &mut State) -> HashMap<usize, Told> {
    let mut told = HashMap::new();
    let varying = state.format.bytes_per_packet == 0;
    if let Some(&(buffer, _)) = state.input.waiting.front() {
        if state.input.filled > 0 {
            let packets = std::mem::take(&mut state.input.packets);
            // SAFETY: a waiting buffer is one of this queue's.
            let described = unsafe { seal(buffer, state.input.filled, &packets, varying) };
            told.insert(
                buffer,
                Told {
                    packets: packets.len() as u32,
                    first_frame: state.input.first_frame,
                    host_time: crate::apple_system::mach::now_nanos(),
                    described,
                },
            );
        }
    }
    told
}

// ----- Listening -----

/// Starts filling the queue's buffers with what the microphone hears.
pub(super) fn listen(handle: usize, queue_ref: &Arc<Queue>) {
    if !microphone::present() || ears().as_ref().is_some_and(|ears| ears.contains_key(&handle)) {
        return;
    }
    let format = queue_ref.lock().format;
    let Some(mut encoder) = Encoder::new(&format, 0) else {
        crate::log!("AudioQueue: this phone can't record the queue's format");
        return;
    };
    queue_ref.lock().cookie = encoder.cookie();
    let mut converter = Converter::new(format.rate, format.channels as usize);
    let ear = microphone::listen(false, move |heard| {
        if let Some(queue_ref) = queue(handle) {
            fill(handle, &queue_ref, &mut converter, &mut encoder, heard);
        }
    });
    ears().get_or_insert_with(HashMap::new).insert(handle, ear);
}

/// Stops the listening; never called with the queue's state locked.
pub(super) fn unlisten(handle: usize) {
    let ear = ears().as_mut().and_then(|ears| ears.remove(&handle));
    drop(ear);
}

// ----- Filling -----

fn fill(handle: usize, queue_ref: &Arc<Queue>, converter: &mut Converter, encoder: &mut Encoder, heard: &Heard) {
    let mut state = queue_ref.lock();
    if !state.running || state.quit {
        return;
    }
    let samples = converter.convert(heard.samples);
    state.input.level = Some(levels(&samples));
    let made = encoder.encode(&samples);
    let varying = encoder.fixed().is_none();
    let mut ready = Vec::new();
    pour(&mut state, &made, encoder.fixed(), heard.host_time, &mut ready);
    // A buffer without room for the next packet is full.
    let next = encoder.largest_packet();
    let full = state.input.waiting.front().is_some_and(|&(buffer, _)| {
        // SAFETY: a waiting buffer is one of this queue's.
        let room = unsafe { *(buffer as *const u32) } as usize;
        state.input.filled > 0 && !varying && state.input.filled + next > room
    });
    if full {
        ready.extend(finish_first(&mut state, varying, heard.host_time));
    }
    let (callback, user, run_loop) = (state.callback, state.user, state.run_loop);
    state.played = state.input.frames as f64;
    drop(state);
    for (buffer, epoch, told) in ready {
        if callback == 0 {
            continue;
        }
        if run_loop == 0 {
            deliver(queue_ref, Some((buffer, epoch)), || {
                invoke(callback, user, handle, buffer, told)
            });
            continue;
        }
        let weak = Arc::downgrade(queue_ref);
        run_loop::post_to_object(
            run_loop,
            Work::Native(Box::new(move || {
                if let Some(live) = weak.upgrade() {
                    deliver(&live, Some((buffer, epoch)), || {
                        invoke(callback, user, handle, buffer, told)
                    });
                }
            })),
        );
    }
}

/// Puts the packets into the waiting buffers; what finds no buffer is lost, as on an iPhone.
fn pour(
    state: &mut State,
    made: &Encoded,
    fixed: Option<(usize, u32)>,
    host_time: u64,
    ready: &mut Vec<(usize, u64, Told)>,
) {
    let packets: Vec<(usize, u32)> = match fixed {
        Some((size, frames)) if size > 0 => vec![(size, frames); made.bytes.len() / size],
        _ => made.packets.clone(),
    };
    let mut offset = 0;
    for (size, frames) in packets {
        let bytes = &made.bytes[offset..offset + size];
        offset += size;
        loop {
            let Some(&(buffer, _)) = state.input.waiting.front() else {
                break;
            };
            // SAFETY: a waiting buffer is one of this queue's, with its data pointer and capacity.
            let (room, data, table) = unsafe {
                (
                    *(buffer as *const u32) as usize,
                    *((buffer + 8) as *const usize) as *mut u8,
                    *((buffer + 0x20) as *const u32) as usize,
                )
            };
            let table_full = fixed.is_none() && table > 0 && state.input.packets.len() >= table;
            if state.input.filled + size > room || table_full {
                if state.input.filled == 0 {
                    break;
                }
                ready.extend(finish_first(state, fixed.is_none(), host_time));
                continue;
            }
            // SAFETY: there is room for `size` bytes after the filled ones.
            unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.add(state.input.filled), size) };
            state.input.filled += size;
            state.input.packets.push((size, frames));
            break;
        }
        state.input.frames += u64::from(frames);
    }
}

fn finish_first(state: &mut State, varying: bool, host_time: u64) -> Option<(usize, u64, Told)> {
    let (buffer, epoch) = state.input.waiting.pop_front()?;
    let packets = std::mem::take(&mut state.input.packets);
    // SAFETY: a waiting buffer is one of this queue's.
    let described = unsafe { seal(buffer, state.input.filled, &packets, varying) };
    let told = Told {
        packets: packets.len() as u32,
        first_frame: state.input.first_frame,
        host_time,
        described,
    };
    state.input.filled = 0;
    state.input.first_frame = state.input.frames;
    Some((buffer, epoch, told))
}

/// Calls the game's `AudioQueueInputCallback`.
pub(super) fn invoke(callback: usize, user: usize, handle: usize, buffer: usize, told: Told) {
    let mut stamp = [0u8; TIMESTAMP_SIZE];
    stamp[0..8].copy_from_slice(&(told.first_frame as f64).to_ne_bytes());
    stamp[8..16].copy_from_slice(&told.host_time.to_ne_bytes());
    stamp[56..60].copy_from_slice(&TIMES_VALID.to_ne_bytes());
    // SAFETY: the game gave this function for this queue.
    let input: InputCallback = unsafe { std::mem::transmute(callback) };
    let table = if told.described {
        // SAFETY: the buffer is one of this queue's.
        unsafe { *((buffer + 0x28) as *const usize) as *const u8 }
    } else {
        std::ptr::null()
    };
    input(user, handle, buffer, stamp.as_ptr(), told.packets, table);
}

// ----- Meters -----

/// `AudioQueueLevelMeterState` for each channel: linear for the current meter, decibels for the other.
pub(super) fn meters(state: &State, decibels: bool) -> Vec<u8> {
    let (average, peak) = state.input.level.unwrap_or((QUIETEST, QUIETEST));
    let shown = |level: f32| {
        if decibels {
            level.max(-120.0)
        } else if level <= QUIETEST {
            0.0
        } else {
            10f32.powf(level / 20.0)
        }
    };
    let pair = [shown(average).to_ne_bytes(), shown(peak).to_ne_bytes()].concat();
    pair.repeat(state.format.channels.clamp(1, super::MAX_CHANNELS) as usize)
}
