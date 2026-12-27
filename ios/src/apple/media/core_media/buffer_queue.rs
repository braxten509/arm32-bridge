//! `CMBufferQueue`: a line of buffers, in arrival order or sorted, that knows its times and size.
//!
//! Used by `super::register` and `super::queue_triggers`. Uses `super::queue_reading` to ask buffers
//! questions and `crate::apple::core_data::foundation` for the data-arrived notices.
//!
//! Main parts, in order: status codes, the queue, `register`, making one, adding and taking buffers,
//! the questions about its contents, and validation.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use super::queue_reading::{self, Callbacks, Handlers, Reader};
use super::queue_triggers::{self, Trigger};
use super::{release_any, retain_any};
use crate::apple::core_data::foundation::forget_notification_observer;
use crate::apple::media::core_video::{combine_times, compare_times, CmTime};
use crate::apple::shared::held::Kind;
use crate::apple::shared::object::methods;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

pub(super) const PARAMETER_MISSING: i32 = -12761;
pub(super) const INVALID_CALLBACKS: i32 = -12762;
const ENQUEUE_AFTER_END: i32 = -12763;
const QUEUE_IS_FULL: i32 = -12764;
pub(super) const CANNOT_MODIFY: i32 = -12766;
const INVALID_BUFFER: i32 = -12769;

/// The notice method a queue watches its not-yet-ready buffers with.
const BECAME_READY: &str = "gameBridgeBufferBecameReady:";

/// A game's check that runs before a buffer may join.
#[derive(Clone, Copy)]
enum Validator {
    Function(extern "C" fn(Id, Id, usize) -> i32, usize),
    Block(usize),
}

pub(super) struct State {
    pub(super) buffers: VecDeque<Id>,
    pub(super) ended: bool,
    validator: Option<Validator>,
    pub(super) triggers: Vec<Trigger>,
    /// Goes up with every change of the contents, so that a look at them can be told to be old.
    pub(super) version: u64,
}

/// The queue's contents at one moment, held so that game code can be asked about them unlocked.
pub(super) struct Look {
    pub(super) buffers: Vec<Id>,
    pub(super) ended: bool,
    pub(super) version: u64,
}

impl Drop for Look {
    fn drop(&mut self) {
        for &buffer in &self.buffers {
            release_any(buffer);
        }
    }
}

pub(super) struct Queue {
    pub(super) reader: Reader,
    /// Zero means no limit.
    capacity: usize,
    state: Mutex<State>,
    object: AtomicUsize,
}

impl Queue {
    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The contents now. The game's callbacks may call the queue again, so they are only run on this.
    pub(super) fn look(&self) -> Look {
        let state = self.state();
        Look {
            buffers: state.buffers.iter().map(|&buffer| retain_any(buffer)).collect(),
            ended: state.ended,
            version: state.version,
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        forget_notification_observer(self.object.load(Ordering::Relaxed));
        let state = self.state.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        for buffer in state.buffers.drain(..) {
            release_any(buffer);
        }
        if let Some(Validator::Block(block)) = state.validator.take() {
            block_release(block as *mut BlockHeader);
        }
        for trigger in state.triggers.drain(..) {
            trigger.release();
        }
    }
}

static QUEUES: Kind<Queue> = Kind::new("CMBufferQueue");

pub(super) fn queue_of(object: Id) -> Option<&'static Queue> {
    QUEUES.value(object)
}

/// Registers the queue's functions.
pub(super) fn register(registry: &mut Registry) {
    QUEUES.define();
    methods(QUEUES.class(), &[(BECAME_READY, became_ready as usize)]);
    for (name, function) in [
        ("CMBufferQueueGetTypeID", type_id as usize),
        ("CMBufferQueueCreate", create as usize),
        ("CMBufferQueueCreateWithHandlers", create_with_handlers as usize),
        (
            "CMBufferQueueGetCallbacksForUnsortedSampleBuffers",
            unsorted_callbacks as usize,
        ),
        (
            "CMBufferQueueGetCallbacksForSampleBuffersSortedByOutputPTS",
            sorted_callbacks as usize,
        ),
        ("CMBufferQueueEnqueue", enqueue as usize),
        ("CMBufferQueueDequeue", dequeue as usize),
        ("CMBufferQueueDequeueAndRetain", dequeue as usize),
        ("CMBufferQueueDequeueIfDataReady", dequeue_if_ready as usize),
        ("CMBufferQueueDequeueIfDataReadyAndRetain", dequeue_if_ready as usize),
        ("CMBufferQueueGetHead", head as usize),
        ("CMBufferQueueCopyHead", copy_head as usize),
        ("CMBufferQueueIsEmpty", is_empty as usize),
        ("CMBufferQueueMarkEndOfData", mark_end as usize),
        ("CMBufferQueueContainsEndOfData", contains_end as usize),
        ("CMBufferQueueIsAtEndOfData", is_at_end as usize),
        ("CMBufferQueueReset", reset as usize),
        ("CMBufferQueueResetWithCallback", reset_with_callback as usize),
        ("CMBufferQueueCallForEachBuffer", call_for_each as usize),
        ("CMBufferQueueGetBufferCount", buffer_count as usize),
        ("CMBufferQueueGetDuration", duration as usize),
        ("CMBufferQueueGetMinDecodeTimeStamp", min_decode as usize),
        ("CMBufferQueueGetFirstDecodeTimeStamp", first_decode as usize),
        ("CMBufferQueueGetMinPresentationTimeStamp", min_presentation as usize),
        (
            "CMBufferQueueGetFirstPresentationTimeStamp",
            first_presentation as usize,
        ),
        ("CMBufferQueueGetMaxPresentationTimeStamp", max_presentation as usize),
        ("CMBufferQueueGetEndPresentationTimeStamp", end_presentation as usize),
        ("CMBufferQueueGetTotalSize", total_size as usize),
        ("CMBufferQueueSetValidationCallback", set_validation_callback as usize),
        ("CMBufferQueueSetValidationHandler", set_validation_handler as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn type_id() -> usize {
    type_ids::register(QUEUES.class())
}

extern "C" fn unsorted_callbacks() -> usize {
    queue_reading::ready_made(false)
}

extern "C" fn sorted_callbacks() -> usize {
    queue_reading::ready_made(true)
}

unsafe fn make(reader: Option<Reader>, capacity: isize, out: *mut Id) -> i32 {
    let Some(reader) = reader else {
        return INVALID_CALLBACKS;
    };
    let object = QUEUES.make(Queue {
        reader,
        capacity: capacity.max(0) as usize,
        state: Mutex::new(State {
            buffers: VecDeque::new(),
            ended: false,
            validator: None,
            triggers: Vec::new(),
            version: 0,
        }),
        object: AtomicUsize::new(0),
    });
    if let Some(queue) = queue_of(object) {
        queue.object.store(object, Ordering::Relaxed);
    }
    *out = object;
    0
}

unsafe extern "C" fn create(_allocator: usize, capacity: isize, callbacks: *const Callbacks, out: *mut Id) -> i32 {
    if callbacks.is_null() || out.is_null() {
        return PARAMETER_MISSING;
    }
    make(Reader::functions(callbacks), capacity, out)
}

unsafe extern "C" fn create_with_handlers(
    _allocator: usize,
    capacity: isize,
    handlers: *const Handlers,
    out: *mut Id,
) -> i32 {
    if handlers.is_null() || out.is_null() {
        return PARAMETER_MISSING;
    }
    make(Reader::blocks(handlers), capacity, out)
}

/// Where `buffer` goes: at the back, or before the later ones when the queue is sorted.
fn place_for(queue: &Queue, buffers: &[Id], buffer: Id) -> usize {
    let mut place = buffers.len();
    while place > 0
        && queue
            .reader
            .compare(buffers[place - 1], buffer)
            .is_some_and(|order| order > 0)
    {
        place -= 1;
    }
    place
}

fn validate(queue: Id, this: &Queue, buffer: Id) -> i32 {
    let validator = {
        let state = this.state();
        if let Some(Validator::Block(block)) = state.validator {
            // Held over the call, during which the game may set another one.
            block_copy(block as *mut BlockHeader);
        }
        state.validator
    };
    match validator {
        None => 0,
        Some(Validator::Function(function, refcon)) => function(queue, buffer, refcon),
        Some(Validator::Block(block)) => {
            let header = block as *const BlockHeader;
            let run: extern "C" fn(usize, Id, Id) -> i32 = unsafe { std::mem::transmute((*header).invoke) };
            let status = run(block, queue, buffer);
            block_release(block as *mut BlockHeader);
            status
        }
    }
}

/// Puts `buffer` in its place, looking again when the queue changed while the game compared.
fn insert(this: &Queue, buffer: Id) -> i32 {
    loop {
        let look = this.reader.is_sorted().then(|| this.look());
        let place = look.as_ref().map(|look| place_for(this, &look.buffers, buffer));
        let mut state = this.state();
        if state.ended {
            return ENQUEUE_AFTER_END;
        }
        if this.capacity != 0 && state.buffers.len() >= this.capacity {
            return QUEUE_IS_FULL;
        }
        if look.is_some_and(|look| look.version != state.version) {
            continue;
        }
        let place = place.unwrap_or(state.buffers.len());
        state.buffers.insert(place, retain_any(buffer));
        state.version += 1;
        return 0;
    }
}

/// Listens for the buffer's data to arrive, so triggers that wait for it can fire.
fn watch_readiness(queue: Id, this: &Queue, buffer: Id) {
    let name = this.reader.ready_notification();
    if name == 0 || this.reader.is_ready(buffer) {
        return;
    }
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    let arguments = [queue, runtime::sel(BECAME_READY) as usize, name, buffer];
    runtime::send(center, "addObserver:selector:name:object:", &arguments);
}

extern "C" fn became_ready(queue: Id, _: Sel, _note: Id) {
    queue_triggers::changed(queue, false);
}

extern "C" fn enqueue(queue: Id, buffer: Id) -> i32 {
    let Some(this) = queue_of(queue) else {
        return PARAMETER_MISSING;
    };
    if buffer == 0 {
        return INVALID_BUFFER;
    }
    if queue_triggers::is_firing(queue) {
        return CANNOT_MODIFY;
    }
    let status = validate(queue, this, buffer);
    if status != 0 {
        return status;
    }
    let status = insert(this, buffer);
    if status != 0 {
        return status;
    }
    watch_readiness(queue, this, buffer);
    queue_triggers::changed(queue, false);
    0
}

/// Takes the head, handing the queue's reference to the caller.
fn take(queue: Id, only_if_ready: bool) -> Id {
    let Some(this) = queue_of(queue) else {
        return 0;
    };
    if queue_triggers::is_firing(queue) {
        return 0;
    }
    let taken = loop {
        let look = only_if_ready.then(|| this.look());
        if let Some(look) = &look {
            if !look.buffers.first().is_some_and(|&head| this.reader.is_ready(head)) {
                break None;
            }
        }
        let mut state = this.state();
        // The head that was asked about may be gone by now.
        if look.is_some_and(|look| look.version != state.version) {
            continue;
        }
        state.version += 1;
        break state.buffers.pop_front();
    };
    let Some(buffer) = taken else {
        return 0;
    };
    queue_triggers::changed(queue, false);
    buffer
}

extern "C" fn dequeue(queue: Id) -> Id {
    take(queue, false)
}

extern "C" fn dequeue_if_ready(queue: Id) -> Id {
    take(queue, true)
}

/// A copy of the line, so game code can be run without holding the queue.
fn snapshot(queue: Id) -> Option<(&'static Queue, Look)> {
    let this = queue_of(queue)?;
    Some((this, this.look()))
}

extern "C" fn head(queue: Id) -> Id {
    queue_of(queue)
        .and_then(|this| this.state().buffers.front().copied())
        .unwrap_or(0)
}

extern "C" fn copy_head(queue: Id) -> Id {
    queue_of(queue)
        .and_then(|this| this.state().buffers.front().map(|&head| retain_any(head)))
        .unwrap_or(0)
}

extern "C" fn is_empty(queue: Id) -> u8 {
    u8::from(queue_of(queue).is_none_or(|this| this.state().buffers.is_empty()))
}

extern "C" fn mark_end(queue: Id) -> i32 {
    let Some(this) = queue_of(queue) else {
        return PARAMETER_MISSING;
    };
    {
        let mut state = this.state();
        state.ended = true;
        state.version += 1;
    }
    queue_triggers::changed(queue, false);
    0
}

extern "C" fn contains_end(queue: Id) -> u8 {
    u8::from(queue_of(queue).is_some_and(|this| this.state().ended))
}

extern "C" fn is_at_end(queue: Id) -> u8 {
    u8::from(queue_of(queue).is_some_and(|this| {
        let state = this.state();
        state.ended && state.buffers.is_empty()
    }))
}

/// Empties the queue, showing each buffer to `each` first.
fn clear(queue: Id, each: impl Fn(Id)) -> i32 {
    let Some(this) = queue_of(queue) else {
        return PARAMETER_MISSING;
    };
    if queue_triggers::is_firing(queue) {
        return CANNOT_MODIFY;
    }
    let gone: Vec<Id> = {
        let mut state = this.state();
        state.ended = false;
        state.version += 1;
        state.buffers.drain(..).collect()
    };
    for buffer in gone {
        each(buffer);
        release_any(buffer);
    }
    queue_triggers::changed(queue, true);
    0
}

extern "C" fn reset(queue: Id) -> i32 {
    clear(queue, |_| ())
}

extern "C" fn reset_with_callback(queue: Id, callback: Option<extern "C" fn(Id, usize)>, refcon: usize) -> i32 {
    clear(queue, |buffer| {
        if let Some(callback) = callback {
            callback(buffer, refcon);
        }
    })
}

extern "C" fn call_for_each(queue: Id, callback: Option<extern "C" fn(Id, usize) -> i32>, refcon: usize) -> i32 {
    let (Some((_, look)), Some(callback)) = (snapshot(queue), callback) else {
        return PARAMETER_MISSING;
    };
    look.buffers
        .iter()
        .map(|&buffer| callback(buffer, refcon))
        .find(|&status| status != 0)
        .unwrap_or(0)
}

extern "C" fn buffer_count(queue: Id) -> isize {
    queue_of(queue).map_or(0, |this| this.state().buffers.len() as isize)
}

/// All durations added up.
pub(super) fn total_duration(this: &Queue, buffers: &[Id]) -> CmTime {
    buffers.iter().fold(CmTime::new(0, 1), |sum, &buffer| {
        let duration = this.reader.duration(buffer);
        if duration.is_numeric() {
            combine_times(&sum, &duration, false)
        } else {
            sum
        }
    })
}

/// The smallest (or with `latest` the largest) of the numeric times.
pub(super) fn extreme(times: impl Iterator<Item = CmTime>, latest: bool) -> CmTime {
    let wanted = if latest { 1 } else { -1 };
    times
        .filter(CmTime::is_numeric)
        .reduce(|best, time| {
            if compare_times(&time, &best) == wanted {
                time
            } else {
                best
            }
        })
        .unwrap_or(CmTime::INVALID)
}

extern "C" fn duration(queue: Id) -> CmTime {
    snapshot(queue).map_or(CmTime::INVALID, |(this, look)| total_duration(this, &look.buffers))
}

extern "C" fn min_decode(queue: Id) -> CmTime {
    snapshot(queue).map_or(CmTime::INVALID, |(this, look)| {
        extreme(
            look.buffers.iter().map(|&buffer| this.reader.decode_time(buffer)),
            false,
        )
    })
}

extern "C" fn first_decode(queue: Id) -> CmTime {
    snapshot(queue)
        .and_then(|(this, look)| look.buffers.first().map(|&buffer| this.reader.decode_time(buffer)))
        .unwrap_or(CmTime::INVALID)
}

extern "C" fn min_presentation(queue: Id) -> CmTime {
    snapshot(queue).map_or(CmTime::INVALID, |(this, look)| {
        extreme(
            look.buffers.iter().map(|&buffer| this.reader.presentation_time(buffer)),
            false,
        )
    })
}

extern "C" fn first_presentation(queue: Id) -> CmTime {
    snapshot(queue)
        .and_then(|(this, look)| {
            look.buffers
                .first()
                .map(|&buffer| this.reader.presentation_time(buffer))
        })
        .unwrap_or(CmTime::INVALID)
}

extern "C" fn max_presentation(queue: Id) -> CmTime {
    snapshot(queue).map_or(CmTime::INVALID, |(this, look)| {
        extreme(
            look.buffers.iter().map(|&buffer| this.reader.presentation_time(buffer)),
            true,
        )
    })
}

extern "C" fn end_presentation(queue: Id) -> CmTime {
    snapshot(queue).map_or(CmTime::INVALID, |(this, look)| {
        let ends = look.buffers.iter().map(|&buffer| {
            let start = this.reader.presentation_time(buffer);
            let duration = this.reader.duration(buffer);
            if duration.is_numeric() {
                combine_times(&start, &duration, false)
            } else {
                start
            }
        });
        extreme(ends, true)
    })
}

extern "C" fn total_size(queue: Id) -> usize {
    snapshot(queue).map_or(0, |(this, look)| {
        look.buffers.iter().map(|&buffer| this.reader.total_size(buffer)).sum()
    })
}

fn set_validator(queue: Id, validator: Option<Validator>) -> i32 {
    let Some(this) = queue_of(queue) else {
        return PARAMETER_MISSING;
    };
    let old = std::mem::replace(&mut this.state().validator, validator);
    if let Some(Validator::Block(block)) = old {
        block_release(block as *mut BlockHeader);
    }
    0
}

extern "C" fn set_validation_callback(
    queue: Id,
    callback: Option<extern "C" fn(Id, Id, usize) -> i32>,
    refcon: usize,
) -> i32 {
    set_validator(queue, callback.map(|callback| Validator::Function(callback, refcon)))
}

extern "C" fn set_validation_handler(queue: Id, handler: usize) -> i32 {
    if queue_of(queue).is_none() {
        return PARAMETER_MISSING;
    }
    let copied = block_copy(handler as *mut BlockHeader) as usize;
    set_validator(queue, (copied != 0).then_some(Validator::Block(copied)))
}
