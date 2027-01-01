//! Which queues a thread is running blocks for, and what depends on it.
//!
//! Each block run pushes a frame here; `dispatch_get_current_queue`, `dispatch_get_specific`,
//! `dispatch_assert_queue*` and `qos_class_self` read them. Used by `super::{queues, queue_functions,
//! queue_records, dispatch_blocks}`. Uses `super::{queues, queue_records}` and `crate::loader`.
//!
//! Main parts, in order: `Frame` and the per-thread stack, `register`, the entering functions,
//! the C entry points and the private checks.

use super::queue_records::{self, QOS_DEFAULT, QOS_UNSPECIFIED, QOS_USER_INTERACTIVE};
use super::queues;
use crate::apple::core_data::run_loop::is_main_thread;
use crate::apple_system::threads::lasting::Lasting;
use crate::loader::symbols::Registry;
use std::cell::{Cell, RefCell};

/// One block being run: the queue it was sent to and whether it runs as a barrier.
#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub queue: usize,
    pub barrier: bool,
}

/// The queues each thread is running work of, the innermost last.
static FRAMES: Lasting<RefCell<Vec<Frame>>> = Lasting::new();

thread_local! {
    /// The QoS class of the dispatch block running now, if it asked for one.
    static BLOCK_QOS: Cell<u32> = const { Cell::new(QOS_UNSPECIFIED) };
}

/// Registers the functions that ask about the current queue.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_get_specific", get_specific as usize);
    registry.function("dispatch_assert_queue$V2", assert_queue as usize);
    registry.function("dispatch_assert_queue_not$V2", assert_queue_not as usize);
    registry.function("dispatch_assert_queue_barrier", assert_queue_barrier as usize);
    registry.function("qos_class_self", qos_class_self as usize);
}

/// Runs `work` as a block of `frame`'s queue.
pub(super) fn within<R>(frame: Frame, work: impl FnOnce() -> R) -> R {
    FRAMES.with(|frames| frames.borrow_mut().push(frame));
    let result = work();
    FRAMES.with(|frames| frames.borrow_mut().pop());
    result
}

/// The frames of this thread, to hand to a thread that runs something on its behalf.
pub(super) fn frames() -> Vec<Frame> {
    FRAMES.with(|frames| frames.borrow().clone())
}

/// Runs `work` as if this thread also held the queues of `inherited`.
pub(super) fn with_frames<R>(inherited: Vec<Frame>, work: impl FnOnce() -> R) -> R {
    let own = FRAMES.with(|frames| frames.replace(inherited));
    let result = work();
    FRAMES.with(|frames| frames.replace(own));
    result
}

/// Runs `work` with the QoS class a dispatch block asked for (unspecified: unchanged).
pub(super) fn with_qos<R>(class: u32, work: impl FnOnce() -> R) -> R {
    if class == QOS_UNSPECIFIED {
        return work();
    }
    let before = BLOCK_QOS.with(|cell| cell.replace(class));
    let result = work();
    BLOCK_QOS.with(|cell| cell.set(before));
    result
}

/// The queue of the block running now; outside blocks, the main or the default global queue.
pub(super) fn current_queue() -> usize {
    match FRAMES.with(|frames| frames.borrow().last().map(|frame| frame.queue)) {
        Some(queue) => queue,
        None if is_main_thread() => queue_records::main_queue(),
        None => queue_records::dispatch_get_global_queue(0, 0),
    }
}

/// Whether the caller runs in `queue`'s own turn, so that waiting for work on that queue would never end.
pub fn is_in_turn_of(queue: usize) -> bool {
    queue != 0 && current_queue() == queue && queues::is_serial(queue)
}

/// The value for `key` on the current queue or the first of its targets that has one.
extern "C" fn get_specific(key: usize) -> usize {
    queues::target_chain(current_queue())
        .into_iter()
        .map(|queue| queue_records::queue_get_specific(queue, key))
        .find(|&context| context != 0)
        .unwrap_or(0)
}

/// Whether the running code counts as being on `queue`.
fn holds(queue: usize) -> bool {
    // The main thread always holds the main queue.
    (queue == queue_records::main_queue() && is_main_thread())
        || frames()
            .iter()
            .any(|frame| queues::target_chain(frame.queue).contains(&queue))
}

/// Stops the program, as libdispatch crashes it on a wrong assertion.
fn stop(queue: usize, expectation: &str) -> ! {
    crate::log!(
        "STOP: dispatch_assert_queue: the block was expected {expectation} queue \"{}\" ({queue:#x})",
        queue_records::label_text(queue)
    );
    crate::loader::report::finish(1);
}

extern "C" fn assert_queue(queue: usize) {
    if !holds(queue) {
        stop(queue, "to run on");
    }
}

extern "C" fn assert_queue_not(queue: usize) {
    if holds(queue) {
        stop(queue, "not to run on");
    }
}

/// A barrier is a serial queue's ordinary block, or a concurrent queue's barrier block.
extern "C" fn assert_queue_barrier(queue: usize) {
    let exclusive = if queues::is_concurrent(queue) {
        frames()
            .iter()
            .any(|frame| frame.barrier && queues::target_chain(frame.queue).contains(&queue))
    } else {
        !queue_records::is_global(queue) && holds(queue)
    };
    if !exclusive {
        stop(queue, "to run as a barrier on");
    }
}

/// The QoS class of what this thread is running.
extern "C" fn qos_class_self() -> u32 {
    let asked = BLOCK_QOS.with(Cell::get);
    if asked != QOS_UNSPECIFIED {
        return asked;
    }
    let of_queue = FRAMES
        .with(|frames| frames.borrow().last().map(|frame| frame.queue))
        .and_then(|queue| {
            queues::target_chain(queue)
                .into_iter()
                .filter_map(queue_records::record)
                .map(|record| record.qos)
                .find(|&class| class != QOS_UNSPECIFIED)
        });
    match of_queue {
        Some(class) => class,
        None if is_main_thread() => QOS_USER_INTERACTIVE,
        None => QOS_DEFAULT,
    }
}
