//! A sample buffer's life: waiting for data, ready, failed or invalid, and what hangs on it.
//!
//! Used by `super::register`, `super::sample_makers`, `super::tagged_groups` and the sample buffer
//! makers in `core_video` and `video_toolbox`. Uses `crate::apple_system::mach` for blocks and
//! `crate::apple::core_data::foundation` for the notices.
//!
//! Main parts, in order: what is remembered per buffer, the calls other parts make, `register`,
//! readiness, failure, invalidation, and packet descriptions.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::{release_any, retain_any};
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::media::core_video::{with_sample_mut, with_sample_ref};
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const PARAMETER_MISSING: i32 = -12731;
const ALREADY_SET: i32 = -12732;
const NOT_READY: i32 = -12733;
const ARRAY_TOO_SMALL: i32 = -12737;
const INVALIDATED: i32 = -12744;

/// `AudioStreamPacketDescription`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Packet {
    pub(super) start: i64,
    pub(super) frames: u32,
    pub(super) size: u32,
}

/// Who fills in a buffer's data when it is first needed.
#[derive(Clone, Copy)]
enum Maker {
    Function(extern "C" fn(Id, usize) -> i32, usize),
    Block(usize),
}

/// Who is told when a buffer is invalidated.
#[derive(Clone, Copy)]
enum Farewell {
    Function(extern "C" fn(Id, u64), u64),
    Block(usize),
}

#[derive(Default)]
struct State {
    maker: Option<Maker>,
    farewell: Option<Farewell>,
    invalid: bool,
    failure: i32,
    packets: Arc<Vec<Packet>>,
    /// Buffers that become ready when this one does.
    followers: Vec<Id>,
    group: Id,
}

static STATES: Mutex<Option<HashMap<Id, State>>> = Mutex::new(None);

fn states() -> MutexGuard<'static, Option<HashMap<Id, State>>> {
    STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with<Output>(sample: Id, work: impl FnOnce(&mut State) -> Output) -> Output {
    let mut table = states();
    work(table.get_or_insert_with(HashMap::new).entry(sample).or_default())
}

fn peek<Output: Default>(sample: Id, work: impl FnOnce(&State) -> Output) -> Output {
    states()
        .as_ref()
        .and_then(|table| table.get(&sample))
        .map(work)
        .unwrap_or_default()
}

fn is_sample(sample: Id) -> bool {
    with_sample_ref(sample, |_| ()).is_some()
}

/// Remembers a game's make-data-ready function for a new buffer.
pub(in crate::apple::media) fn note_callbacks(sample: Id, make_ready: usize, refcon: usize) {
    if make_ready == 0 || sample == 0 {
        return;
    }
    let function: extern "C" fn(Id, usize) -> i32 = unsafe { std::mem::transmute(make_ready) };
    with(sample, |state| state.maker = Some(Maker::Function(function, refcon)));
}

/// Keeps a copy of a make-data-ready block for a new buffer.
pub(super) fn set_maker_block(sample: Id, block: usize) {
    let copied = block_copy(block as *mut BlockHeader) as usize;
    if copied != 0 {
        with(sample, |state| state.maker = Some(Maker::Block(copied)));
    }
}

/// Attaches a tagged buffer group whose reference the caller hands over.
pub(super) fn set_group(sample: Id, group: Id) {
    with(sample, |state| state.group = group);
}

pub(super) fn group_of(sample: Id) -> Id {
    peek(sample, |state| state.group)
}

pub(super) fn set_packets(sample: Id, packets: Vec<Packet>) {
    if !packets.is_empty() {
        with(sample, |state| state.packets = Arc::new(packets));
    }
}

pub(super) fn packets_of(sample: Id) -> Arc<Vec<Packet>> {
    peek(sample, |state| state.packets.clone())
}

pub(super) fn forget(object: Id) {
    let Some(state) = states().as_mut().and_then(|table| table.remove(&object)) else {
        return;
    };
    if let Some(Maker::Block(block)) = state.maker {
        block_release(block as *mut BlockHeader);
    }
    if let Some(Farewell::Block(block)) = state.farewell {
        block_release(block as *mut BlockHeader);
    }
    for follower in state.followers {
        release_any(follower);
    }
    release_any(state.group);
}

/// Registers the sample buffer state functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMSampleBufferIsValid", is_valid as usize),
        ("CMSampleBufferSetDataReady", set_ready as usize),
        ("CMSampleBufferMakeDataReady", make_ready as usize),
        ("CMSampleBufferTrackDataReadiness", track as usize),
        ("CMSampleBufferSetDataFailed", set_failed as usize),
        ("CMSampleBufferHasDataFailed", has_failed as usize),
        ("CMSampleBufferInvalidate", invalidate as usize),
        ("CMSampleBufferSetInvalidateCallback", set_invalidate_callback as usize),
        ("CMSampleBufferSetInvalidateHandler", set_invalidate_handler as usize),
        ("CMSampleBufferGetAudioStreamPacketDescriptions", copy_packets as usize),
        (
            "CMSampleBufferGetAudioStreamPacketDescriptionsPtr",
            packet_pointer as usize,
        ),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn is_valid(sample: Id) -> u8 {
    u8::from(is_sample(sample) && !peek(sample, |state| state.invalid))
}

extern "C" fn set_ready(sample: Id) -> i32 {
    if with_sample_mut(sample, |entry| entry.data_ready = true).is_none() {
        return PARAMETER_MISSING;
    }
    let followers = with(sample, |state| std::mem::take(&mut state.followers));
    foundation::post("FigSampleBufferDataBecameReady", sample, 0);
    for follower in followers {
        set_ready(follower);
        release_any(follower);
    }
    0
}

extern "C" fn set_failed(sample: Id, status: i32) -> i32 {
    if !is_sample(sample) {
        return PARAMETER_MISSING;
    }
    let followers = with(sample, |state| {
        state.failure = status;
        std::mem::take(&mut state.followers)
    });
    let code = collections::number_int(i64::from(status));
    let info = collections::dictionary_from(&[(string::hand_out("OSStatus"), code)]);
    foundation::post("CMSampleBufferDataFailed", sample, info);
    for follower in followers {
        set_failed(follower, status);
        release_any(follower);
    }
    0
}

unsafe extern "C" fn has_failed(sample: Id, status: *mut i32) -> u8 {
    let failure = peek(sample, |state| state.failure);
    if !status.is_null() {
        *status = failure;
    }
    u8::from(failure != 0)
}

extern "C" fn make_ready(sample: Id) -> i32 {
    let Some(ready) = with_sample_ref(sample, |entry| entry.data_ready) else {
        return PARAMETER_MISSING;
    };
    let (invalid, failure, maker) = peek(sample, |state| (state.invalid, state.failure, state.maker));
    if invalid {
        return INVALIDATED;
    }
    if failure != 0 {
        return failure;
    }
    if ready {
        return 0;
    }
    let status = match maker {
        None => return NOT_READY,
        Some(Maker::Function(function, refcon)) => function(sample, refcon),
        Some(Maker::Block(block)) => {
            let header = block as *const BlockHeader;
            let run: extern "C" fn(usize, Id) -> i32 = unsafe { std::mem::transmute((*header).invoke) };
            run(block, sample)
        }
    };
    if status == 0 {
        set_ready(sample);
    } else {
        set_failed(sample, status);
    }
    status
}

extern "C" fn track(sample: Id, watched: Id) -> i32 {
    let Some(ready) = with_sample_ref(watched, |entry| entry.data_ready) else {
        return PARAMETER_MISSING;
    };
    if !is_sample(sample) {
        return PARAMETER_MISSING;
    }
    if ready {
        set_ready(sample)
    } else {
        retain_any(sample);
        with(watched, |state| state.followers.push(sample));
        0
    }
}

extern "C" fn invalidate(sample: Id) -> i32 {
    if !is_sample(sample) {
        return PARAMETER_MISSING;
    }
    let first = with(sample, |state| {
        let first = !state.invalid;
        state.invalid = true;
        first.then_some(state.farewell)
    });
    match first.flatten() {
        Some(Farewell::Function(function, refcon)) => function(sample, refcon),
        Some(Farewell::Block(block)) => {
            let header = block as *const BlockHeader;
            let run: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
            run(block, sample);
        }
        None => (),
    }
    0
}

fn set_farewell(sample: Id, farewell: Farewell) -> i32 {
    with(sample, |state| {
        if state.invalid {
            INVALIDATED
        } else if state.farewell.is_some() {
            ALREADY_SET
        } else {
            state.farewell = Some(farewell);
            0
        }
    })
}

extern "C" fn set_invalidate_callback(sample: Id, callback: Option<extern "C" fn(Id, u64)>, refcon: u64) -> i32 {
    match callback {
        Some(callback) if is_sample(sample) => set_farewell(sample, Farewell::Function(callback, refcon)),
        _ => PARAMETER_MISSING,
    }
}

extern "C" fn set_invalidate_handler(sample: Id, handler: usize) -> i32 {
    if !is_sample(sample) || handler == 0 {
        return PARAMETER_MISSING;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    let status = set_farewell(sample, Farewell::Block(copied));
    if status != 0 {
        block_release(copied as *mut BlockHeader);
    }
    status
}

unsafe extern "C" fn packet_pointer(sample: Id, pointer: *mut *const Packet, size: *mut usize) -> i32 {
    if !is_sample(sample) {
        return PARAMETER_MISSING;
    }
    let packets = packets_of(sample);
    if !pointer.is_null() {
        // The list lives as long as the buffer, which holds the other reference.
        *pointer = if packets.is_empty() {
            std::ptr::null()
        } else {
            packets.as_ptr()
        };
    }
    if !size.is_null() {
        *size = std::mem::size_of_val(&packets[..]);
    }
    0
}

unsafe extern "C" fn copy_packets(sample: Id, room: usize, out: *mut Packet, needed: *mut usize) -> i32 {
    if !is_sample(sample) {
        return PARAMETER_MISSING;
    }
    let packets = packets_of(sample);
    let size = std::mem::size_of_val(&packets[..]);
    if !needed.is_null() {
        *needed = size;
    }
    if out.is_null() {
        return 0;
    }
    if room < size {
        return ARRAY_TOO_SMALL;
    }
    std::ptr::copy_nonoverlapping(packets.as_ptr(), out, packets.len());
    0
}
