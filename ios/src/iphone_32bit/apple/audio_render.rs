//! Audio unit render callbacks and interruption trampolines for 32-bit iPhone games.
//!
//! Used by `apple/audio.rs` (which registers AudioToolbox callbacks and re-exports the render
//! helpers) and `apple/audio_tests.rs`. Runs 32-bit game audio callbacks safely from host sound
//! threads and cleans up per-thread guest memory when audio threads exit.
//!
//! Uses `arm32_bridge::engine::runtime`, `crate::apple::audio::sound::MAX_RENDER_BYTES`, and
//! `crate::iphone_32bit::{alloc, free}`.
//!
//! Main parts, in order: layout and timeout constants, `GuestRender` and `Retire` thread-local
//! state, render/interruption entry points (`guest_render_for`, `guest_interruption`,
//! `guest_render`, `host_callback`, `alloc_input_scratch`), and private scratch helpers.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use arm32_bridge::engine::runtime::{self, mem};

use crate::apple::audio::sound::MAX_RENDER_BYTES;

/// `kAudioUnitRenderAction_OutputIsSilence`.
const OUTPUT_IS_SILENCE: u32 = 1 << 4;
/// How long the sound device waits for the guest lock before emitting silence instead.
const RENDER_WAIT: Duration = Duration::from_millis(5);
/// Size of `AudioTimeStamp` in bytes (identical layout on 32-bit and 64-bit).
const STAMP_SIZE: u32 = 64;
/// Byte offset of action flags inside a thread's render scratch block.
const FLAGS_AT: u32 = 0;
/// Byte offset of `AudioTimeStamp` inside a thread's render scratch block (8-byte aligned).
const STAMP_AT: u32 = 8;
/// Byte offset of the 32-bit `AudioBufferList` inside a thread's render scratch block.
const LIST_AT: u32 = STAMP_AT + STAMP_SIZE;
/// `kAudio_MemFullError`.
const AUDIO_MEM_FULL_ERROR: i32 = -108;
/// `kAudio_ParamError`.
const AUDIO_PARAM_ERROR: i32 = -50;
const GUEST_BUFFER_STRIDE: u32 = 12;
const HOST_BUFFER_OFFSET: usize = 8;
const HOST_BUFFER_STRIDE: usize = 16;

/// A game render or interruption callback pair (`AURenderCallbackStruct`) held for host calls.
struct GuestRender {
    function: u32,
    refcon: u32,
}

/// Drops a sound thread's guest scratch blocks and engine when the thread exits.
///
/// AAudio opens each stream on a new OS thread after device changes or background transitions,
/// so releasing the thread's engine and buffers prevents leaking guest thread slots and heap.
struct Retire;

impl Drop for Retire {
    fn drop(&mut self) {
        // First touched after this thread's engine and lock state were made,
        // so this runs before those thread-locals end (they end in reverse).
        let _gil = runtime::hold_gil();
        for slot in [&RENDER_BLOCK, &INPUT_BLOCK] {
            let (block, _) = slot.with(|cell| cell.replace((0, 0)));
            if block != 0 {
                super::super::free(block);
            }
        }
        #[cfg(feature = "own_tests")]
        RETIRED
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(RENDER_THREAD.with(|thread| thread.get()));
        runtime::drop_engine();
    }
}

thread_local! {
    /// This sound thread's guest block for one render call (address, size).
    static RENDER_BLOCK: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    /// This thread's guest scratch for `AudioUnitRender`'s empty buffers.
    static INPUT_BLOCK: Cell<(u32, u32)> = const { Cell::new((0, 0)) };
    /// This sound thread's guest thread number, once it has an engine.
    static RENDER_THREAD: Cell<u32> = const { Cell::new(0) };
    /// Host copies of buffers the game supplied itself, for the host to read.
    static OWN_COPIES: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    /// Gives this thread's guest things back when it ends.
    static RETIRE: Retire = const { Retire };
}

#[cfg(feature = "own_tests")]
static RETIRED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Returns the guest thread numbers of sound threads that have ended.
#[cfg(feature = "own_tests")]
pub(crate) fn retired_render_threads() -> Vec<u32> {
    RETIRED.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

/// Allocates or reuses a permanent host `refCon` record for a game callback pair.
///
/// Entries are kept forever because a sound thread may still be calling an old callback when
/// the game installs a replacement.
pub(crate) fn guest_render_for(function: u32, refcon: u32) -> usize {
    static MADE: Mutex<Vec<(u32, u32, usize)>> = Mutex::new(Vec::new());
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(&(_, _, render)) = made.iter().find(|entry| entry.0 == function && entry.1 == refcon) {
        return render;
    }
    let render = Box::leak(Box::new(GuestRender { function, refcon })) as *const GuestRender as usize;
    made.push((function, refcon, render));
    render
}

/// Runs a game's `AudioSession` interruption listener from the host main loop.
///
/// `data` points to a `GuestRender` created by `guest_render_for`.
pub(crate) extern "C" fn guest_interruption(data: usize, state: u32) {
    let listener = unsafe { &*(data as *const GuestRender) };
    let _gil = runtime::hold_gil();
    let uc = runtime::engine();
    if let Err(error) = runtime::call_guest(uc, listener.function, &[listener.refcon, state]) {
        crate::log!(
            "32-bit audio: the game's interruption listener {:#x} failed: {error}",
            listener.function
        );
    }
}

/// Calls a 32-bit game audio render callback from a host sound thread.
///
/// Rebuilds the flags, timestamp, and `AudioBufferList` in guest memory, invokes the game
/// callback under the guest lock, and copies output samples back into host memory before
/// releasing the lock.
pub(crate) extern "C" fn guest_render(
    data: usize,
    flags: *mut u32,
    stamp: *const u8,
    bus: u32,
    frames: u32,
    list: *mut u8,
) -> i32 {
    let render = unsafe { &*(data as *const GuestRender) };
    let Some(_gil) = runtime::try_hold_gil(RENDER_WAIT) else {
        if !flags.is_null() {
            unsafe { *flags |= OUTPUT_IS_SILENCE };
        }
        return 0;
    };
    let count = if list.is_null() {
        0
    } else {
        unsafe { *(list as *const u32) as usize }
    };
    // Host AudioBufferList: count, then { channels, size, data (8 bytes) } from 8, 16 bytes apart.
    let entry = |index: usize| unsafe { list.add(HOST_BUFFER_OFFSET + HOST_BUFFER_STRIDE * index) };
    let host_buffers: Vec<(u32, u32, *mut u8)> = (0..count)
        .map(|index| unsafe {
            (
                *(entry(index) as *const u32),
                *(entry(index).add(4) as *const u32),
                *(entry(index).add(8) as *const *mut u8),
            )
        })
        .collect();
    let first_data = (LIST_AT + 4 + GUEST_BUFFER_STRIDE * count as u32 + 7) & !7;
    let total = first_data + host_buffers.iter().map(|buffer| (buffer.1 + 7) & !7).sum::<u32>();
    let block = reused_block(&RENDER_BLOCK, total);
    if block == 0 {
        return AUDIO_MEM_FULL_ERROR;
    }
    let memory = mem();
    memory.write_u32(block + FLAGS_AT, if flags.is_null() { 0 } else { unsafe { *flags } });
    match stamp.is_null() {
        true => memory.write_bytes(block + STAMP_AT, &[0; STAMP_SIZE as usize]),
        false => memory.write_bytes(block + STAMP_AT, unsafe {
            std::slice::from_raw_parts(stamp, STAMP_SIZE as usize)
        }),
    }
    memory.write_u32(block + LIST_AT, count as u32);
    let mut data_at = block + first_data;
    for (index, &(channels, size, host_data)) in host_buffers.iter().enumerate() {
        let at = block + LIST_AT + 4 + GUEST_BUFFER_STRIDE * index as u32;
        memory.write_u32(at, channels);
        memory.write_u32(at + 4, size);
        // No host buffer: the caller asks the game to supply its own.
        if host_data.is_null() {
            memory.write_u32(at + 8, 0);
            continue;
        }
        memory.write_bytes(data_at, unsafe { std::slice::from_raw_parts(host_data, size as usize) });
        memory.write_u32(at + 8, data_at);
        data_at += (size + 7) & !7;
    }
    let uc = runtime::engine();
    RENDER_THREAD.with(|thread| thread.set(uc.get_data().id));
    RETIRE.with(|_| ());
    let call_args = [
        render.refcon,
        block + FLAGS_AT,
        block + STAMP_AT,
        bus,
        frames,
        block + LIST_AT,
    ];
    let status = match runtime::call_guest(uc, render.function, &call_args) {
        Ok(status) => status as u32 as i32,
        Err(error) => {
            static TOLD: AtomicBool = AtomicBool::new(false);
            if !TOLD.swap(true, Ordering::Relaxed) {
                crate::log!(
                    "32-bit audio: the game's render callback {:#x} failed: {error}",
                    render.function
                );
            }
            return AUDIO_PARAM_ERROR;
        }
    };
    if !flags.is_null() {
        unsafe { *flags = memory.read_u32(block + FLAGS_AT) };
    }
    if list.is_null() {
        return status;
    }
    let returned = memory.read_u32(block + LIST_AT) as usize;
    unsafe { *(list as *mut u32) = returned as u32 };
    let guest_entry = |index: usize| block + LIST_AT + 4 + GUEST_BUFFER_STRIDE * index as u32;
    // The sizes here are the game's: clamp each to what the host asked for
    // (a frame per channel) and to the room it really has, so a bad value
    // can't grow this thread's copies without bound.
    let fitted = |index: usize| -> usize {
        let (channels, room, host_data) = host_buffers[index];
        let asked = (u64::from(frames) * u64::from(channels.max(1)) * 4).min(MAX_RENDER_BYTES);
        let available = if host_data.is_null() {
            guest_room(memory.read_u32(guest_entry(index) + 8))
        } else {
            u64::from(room)
        };
        u64::from(memory.read_u32(guest_entry(index) + 4))
            .min(asked)
            .min(available) as usize
    };
    // Room for copies of the game's own buffers, made all at once so growing
    // never moves a copy already handed to the host.
    let own_total: usize = (0..count.min(returned))
        .filter(|&index| host_buffers[index].2.is_null() && memory.read_u32(guest_entry(index) + 8) != 0)
        .map(fitted)
        .sum();
    let mut copy_at = OWN_COPIES.with(|copies| {
        let mut copies = copies.borrow_mut();
        if copies.len() < own_total {
            copies.resize(own_total, 0);
        }
        copies.as_mut_ptr()
    });
    for (index, &(_, _, host_data)) in host_buffers.iter().enumerate().take(returned) {
        let at = guest_entry(index);
        let (size, pointer) = (fitted(index), memory.read_u32(at + 8));
        unsafe {
            *(entry(index) as *mut u32) = memory.read_u32(at);
            if pointer == 0 {
                *(entry(index).add(8) as *mut usize) = 0;
                continue;
            }
            // Another game thread may reuse its buffer once the lock goes: the host reads a copy.
            let target = if host_data.is_null() { copy_at } else { host_data };
            std::ptr::copy_nonoverlapping(memory.bytes(pointer, size).as_ptr(), target, size);
            *(entry(index).add(4) as *mut u32) = size as u32;
            *(entry(index).add(8) as *mut *mut u8) = target;
            if host_data.is_null() {
                copy_at = copy_at.add(size);
            }
        }
    }
    status
}

/// Converts a guest `AURenderCallbackStruct { inputProc, refCon }` to host callback words.
pub(super) fn host_callback(guest: u32) -> [usize; 2] {
    let (procedure, refcon) = (mem().read_u32(guest), mem().read_u32(guest + 4));
    if procedure == 0 {
        [0, 0]
    } else {
        [guest_render as usize, guest_render_for(procedure, refcon)]
    }
}

/// Allocates or reuses this thread's guest scratch memory for `AudioUnitRender`.
pub(super) fn alloc_input_scratch(size: u32) -> u32 {
    reused_block(&INPUT_BLOCK, size)
}

/// Returns a guest block of at least `size` bytes kept in `slot`, reused across calls.
fn reused_block(slot: &'static std::thread::LocalKey<Cell<(u32, u32)>>, size: u32) -> u32 {
    slot.with(|block| {
        let (address, have) = block.get();
        if address != 0 && have >= size {
            return address;
        }
        if address != 0 {
            super::super::free(address);
        }
        let address = super::super::alloc(size);
        block.set((address, if address == 0 { 0 } else { size }));
        address
    })
}

/// Returns how many bytes lie between `pointer` and the end of the 32-bit guest address space.
fn guest_room(pointer: u32) -> u64 {
    if pointer == 0 {
        0
    } else {
        (1u64 << 32) - u64::from(pointer)
    }
}
