//! `CMSimpleQueue`: a short list of pointers with a fixed number of places.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{held, type_ids}`.
//!
//! Main parts, in order: status codes, the queue, `register`, and the C functions.

use std::collections::VecDeque;
use std::sync::Mutex;

use crate::apple::shared::held::Kind;
use crate::apple::shared::type_ids;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const PARAMETER_MISSING: i32 = -12771;
const QUEUE_IS_FULL: i32 = -12773;

struct Queue {
    places: usize,
    pointers: Mutex<VecDeque<usize>>,
}

static QUEUES: Kind<Queue> = Kind::new("CMSimpleQueue");

/// Registers the queue's functions.
pub(super) fn register(registry: &mut Registry) {
    QUEUES.define();
    registry.function("CMSimpleQueueCreate", create as usize);
    registry.function("CMSimpleQueueEnqueue", enqueue as usize);
    registry.function("CMSimpleQueueDequeue", dequeue as usize);
    registry.function("CMSimpleQueueGetHead", head as usize);
    registry.function("CMSimpleQueueGetCount", count as usize);
    registry.function("CMSimpleQueueGetCapacity", capacity as usize);
    registry.function("CMSimpleQueueReset", reset as usize);
    registry.function("CMSimpleQueueGetTypeID", type_id as usize);
}

fn with<Output>(queue: Id, work: impl FnOnce(&Queue, &mut VecDeque<usize>) -> Output) -> Option<Output> {
    let queue = QUEUES.value(queue)?;
    let mut pointers = queue.pointers.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(work(queue, &mut pointers))
}

extern "C" fn type_id() -> usize {
    type_ids::register(QUEUES.class())
}

extern "C" fn create(_allocator: usize, places: i32, out: *mut Id) -> i32 {
    if out.is_null() || places < 0 {
        return PARAMETER_MISSING;
    }
    let queue = Queue {
        places: places as usize,
        pointers: Mutex::new(VecDeque::new()),
    };
    unsafe { *out = QUEUES.make(queue) };
    0
}

extern "C" fn enqueue(queue: Id, pointer: usize) -> i32 {
    if pointer == 0 {
        return PARAMETER_MISSING;
    }
    with(queue, |queue, pointers| {
        if pointers.len() >= queue.places {
            return QUEUE_IS_FULL;
        }
        pointers.push_back(pointer);
        0
    })
    .unwrap_or(PARAMETER_MISSING)
}

extern "C" fn dequeue(queue: Id) -> usize {
    with(queue, |_, pointers| pointers.pop_front()).flatten().unwrap_or(0)
}

extern "C" fn head(queue: Id) -> usize {
    with(queue, |_, pointers| pointers.front().copied())
        .flatten()
        .unwrap_or(0)
}

extern "C" fn count(queue: Id) -> i32 {
    with(queue, |_, pointers| pointers.len() as i32).unwrap_or(0)
}

extern "C" fn capacity(queue: Id) -> i32 {
    with(queue, |queue, _| queue.places as i32).unwrap_or(0)
}

extern "C" fn reset(queue: Id) -> i32 {
    with(queue, |_, pointers| pointers.clear()).map_or(PARAMETER_MISSING, |()| 0)
}
