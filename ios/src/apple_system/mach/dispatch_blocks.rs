//! Dispatch blocks: `dispatch_block_create`, cancel, wait, notify and testcancel.
//!
//! A created block is a real heap block that wraps a copy of the game's block and keeps private
//! state, so it can be sent to queues, groups and sources like any other. Used by `super::queues`
//! (barrier blocks) and games. Uses `super::{blocks, kernel, queues, queue_context, queue_records}`.
//!
//! Main parts, in order: flag constants, `Work` and `Wrapper`, `register`, `is_barrier`, the C
//! entry points, then the block's own invoke and dispose functions.

use super::blocks::{block_copy, block_release, call_block, BlockHeader, BLOCK_HAS_COPY_DISPOSE, MALLOC_BLOCK_CLASS};
use super::dispatch::TIMED_OUT;
use super::kernel::{deadline_nanos, now_nanos};
use super::{queue_context, queue_records, queues};
use crate::apple::shared::counted;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const DISPATCH_BLOCK_BARRIER: u64 = 0x1;
const DISPATCH_BLOCK_NO_QOS_CLASS: u64 = 0x8;
/// Every flag `dispatch_block_create` knows (`DISPATCH_BLOCK_API_MASK`).
const DISPATCH_BLOCK_FLAGS_MASK: u64 = 0x3f;
/// Block flags: on the heap, holding one reference, with a dispose helper.
const WRAPPER_FLAGS: i32 = (1 << 24) | 2 | BLOCK_HAS_COPY_DISPOSE;

/// The private data of a dispatch block.
struct Work {
    flags: u64,
    qos: u32,
    cancelled: AtomicBool,
    state: Mutex<State>,
    finished: Condvar,
}

#[derive(Default)]
struct State {
    /// The block ran (or was passed over because it was cancelled) at least once.
    done: bool,
    /// (queue, copied block) to send when it has.
    notifications: Vec<(usize, usize)>,
}

#[repr(C)]
struct Wrapper {
    header: BlockHeader,
    /// The copy of the game's block.
    inner: usize,
    work: *const Work,
}

/// Registers the `dispatch_block_*` functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_block_create", block_create as usize);
    registry.function(
        "dispatch_block_create_with_qos_class",
        block_create_with_qos_class as usize,
    );
    registry.function("dispatch_block_cancel", block_cancel as usize);
    registry.function("dispatch_block_testcancel", block_test_cancel as usize);
    registry.function("dispatch_block_wait", block_wait as usize);
    registry.function("dispatch_block_notify", block_notify as usize);
}

/// Whether `block` is a dispatch block made with `DISPATCH_BLOCK_BARRIER`.
pub(super) fn is_barrier(block: usize) -> bool {
    work_of(block).is_some_and(|work| work.flags & DISPATCH_BLOCK_BARRIER != 0)
}

extern "C" fn block_create(flags: u64, block: usize) -> usize {
    create(flags, queue_records::QOS_UNSPECIFIED, block)
}

extern "C" fn block_create_with_qos_class(flags: u64, class: u32, relative_priority: i32, block: usize) -> usize {
    if !queue_records::valid_qos(class, relative_priority) {
        return 0;
    }
    create(flags, class, block)
}

extern "C" fn block_cancel(block: usize) {
    expect_work(block, "dispatch_block_cancel")
        .cancelled
        .store(true, Ordering::SeqCst);
}

extern "C" fn block_test_cancel(block: usize) -> isize {
    isize::from(
        expect_work(block, "dispatch_block_testcancel")
            .cancelled
            .load(Ordering::SeqCst),
    )
}

/// 0 once the block has finished, or `KERN_OPERATION_TIMED_OUT` if `timeout` passed first.
extern "C" fn block_wait(block: usize, timeout: u64) -> isize {
    let work = expect_work(block, "dispatch_block_wait");
    let deadline = deadline_nanos(timeout);
    let mut state = work.state.lock().unwrap();
    while !state.done {
        match deadline {
            None => state = work.finished.wait(state).unwrap(),
            Some(target) => {
                let now = now_nanos();
                if now >= target {
                    return TIMED_OUT as isize;
                }
                state = work
                    .finished
                    .wait_timeout(state, Duration::from_nanos(target - now))
                    .unwrap()
                    .0;
            }
        }
    }
    0
}

/// Sends `notification` to `queue` when `block` has finished (at once if it already has).
extern "C" fn block_notify(block: usize, queue: usize, notification: usize) {
    let work = expect_work(block, "dispatch_block_notify");
    let copy = block_copy(notification as *mut BlockHeader) as usize;
    let mut state = work.state.lock().unwrap();
    if state.done {
        drop(state);
        queues::send_copied(queue, copy);
    } else {
        counted::retain(queue);
        state.notifications.push((queue, copy));
    }
}

fn create(flags: u64, qos: u32, block: usize) -> usize {
    static DESCRIPTOR: std::sync::OnceLock<[usize; 4]> = std::sync::OnceLock::new();
    if block == 0 || flags & !DISPATCH_BLOCK_FLAGS_MASK != 0 {
        return 0;
    }
    let descriptor = DESCRIPTOR.get_or_init(|| {
        [
            0,
            std::mem::size_of::<Wrapper>(),
            keep_wrapper as usize,
            dispose_wrapper as usize,
        ]
    });
    let work = Arc::new(Work {
        flags,
        qos: if flags & DISPATCH_BLOCK_NO_QOS_CLASS != 0 {
            queue_records::QOS_UNSPECIFIED
        } else {
            qos
        },
        cancelled: AtomicBool::new(false),
        state: Mutex::new(State::default()),
        finished: Condvar::new(),
    });
    let wrapper = Wrapper {
        header: BlockHeader {
            isa: MALLOC_BLOCK_CLASS.load(Ordering::Relaxed),
            flags: WRAPPER_FLAGS,
            reserved: 0,
            invoke: run_wrapper as usize,
            descriptor,
        },
        inner: block_copy(block as *mut BlockHeader) as usize,
        work: Arc::into_raw(work),
    };
    unsafe {
        let memory = libc::malloc(std::mem::size_of::<Wrapper>()) as *mut Wrapper;
        assert!(!memory.is_null(), "out of memory for a block");
        memory.write(wrapper);
        memory as usize
    }
}

/// The private data of `block`, if `dispatch_block_create` made it.
fn work_of<'a>(block: usize) -> Option<&'a Work> {
    if block == 0 || unsafe { (*(block as *const BlockHeader)).invoke } != run_wrapper as usize {
        return None;
    }
    unsafe { (*(block as *const Wrapper)).work.as_ref() }
}

/// Like `work_of`, stopping the program for another block, as libdispatch does.
fn expect_work<'a>(block: usize, caller: &str) -> &'a Work {
    let Some(work) = work_of(block) else {
        crate::log!("STOP: {caller} was given a block that dispatch_block_create didn't make");
        crate::loader::report::finish(1);
    };
    work
}

extern "C" fn run_wrapper(block: usize) {
    let wrapper = unsafe { &*(block as *const Wrapper) };
    let work = unsafe { &*wrapper.work };
    if !work.cancelled.load(Ordering::SeqCst) {
        queue_context::with_qos(work.qos, || unsafe { call_block(wrapper.inner) });
    }
    let notifications = {
        let mut state = work.state.lock().unwrap();
        state.done = true;
        std::mem::take(&mut state.notifications)
    };
    work.finished.notify_all();
    for (queue, copy) in notifications {
        queues::send_copied(queue, copy);
        counted::release(queue);
    }
}

/// Never called: the wrapper is born on the heap, so copying it only counts a reference.
extern "C" fn keep_wrapper(_destination: usize, _source: usize) {}

/// The last reference is gone: the game's block and unsent notifications go with it.
extern "C" fn dispose_wrapper(block: usize) {
    let wrapper = unsafe { &*(block as *const Wrapper) };
    block_release(wrapper.inner as *mut BlockHeader);
    let work = unsafe { Arc::from_raw(wrapper.work) };
    let notifications = std::mem::take(&mut work.state.lock().unwrap().notifications);
    for (queue, copy) in notifications {
        block_release(copy as *mut BlockHeader);
        counted::release(queue);
    }
}
