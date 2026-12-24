//! Swift task cancellation and cancellation handlers.
//!
//! Used by `super::register` and `super::tasks` (to drop a destroyed task's handlers).
//!
//! Uses `super::{concurrency, tasks, trampolines}`, `crate::loader::symbols::Registry`,
//! and `rustc_hash`.
//!
//! Main parts, in order: handler records, registration, the cancel and handler entry points,
//! and the private record runner.

use std::cell::Cell;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use rustc_hash::FxHashMap as HashMap;

use crate::loader::symbols::Registry;

use super::concurrency::task_get_current;
use super::tasks::AsyncTaskObject;
use super::trampolines::ios_swift_call_with_self;

const ARMED: u32 = 0;
const RUNNING: u32 = 1;
const DONE: u32 = 2;

/// Cancellation handler record returned by `swift_task_addCancellationHandler`.
struct CancellationRecord {
    task: usize,
    handler: usize,
    context: usize,
    state: AtomicU32,
}

/// Handlers still waiting, by task.
static HANDLERS: Mutex<Option<HashMap<usize, Vec<usize>>>> = Mutex::new(None);

thread_local! {
    /// The record whose handler this thread is running.
    static RUNNING_HERE: Cell<usize> = const { Cell::new(0) };
}

/// Registers cancellation and cancellation handler entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_task_isCancelled", task_is_cancelled as usize);
    registry.function("swift_task_cancel", task_cancel as usize);
    registry.function("swift_task_addCancellationHandler", add_cancellation_handler as usize);
    registry.function(
        "swift_task_removeCancellationHandler",
        remove_cancellation_handler as usize,
    );
}

/// Drops the handler list of a task that is being destroyed.
pub(super) fn forget_task(task: usize) {
    if let Some(table) = handlers().as_mut() {
        table.remove(&task);
    }
}

extern "C" fn task_is_cancelled(task: *mut AsyncTaskObject) -> bool {
    let target = if task.is_null() { task_get_current() } else { task };
    !target.is_null() && unsafe { (*target).cancelled.load(Ordering::Acquire) }
}

extern "C" fn task_cancel(task: *mut AsyncTaskObject) {
    if task.is_null() {
        return;
    }
    let waiting = {
        let mut guard = handlers();
        if unsafe { (*task).cancelled.swap(true, Ordering::AcqRel) } {
            return;
        }
        let waiting = guard
            .as_mut()
            .and_then(|table| table.remove(&(task as usize)))
            .unwrap_or_default();
        // Marked under the lock, so removal waits for the handler instead of freeing its record.
        for &record in &waiting {
            unsafe {
                (*(record as *const CancellationRecord))
                    .state
                    .store(RUNNING, Ordering::Release)
            };
        }
        waiting
    };
    for record in waiting {
        run_handler(record as *const CancellationRecord);
    }
}

extern "C" fn add_cancellation_handler(handler: usize, context: usize) -> usize {
    let task = task_get_current();
    let record = Box::into_raw(Box::new(CancellationRecord {
        task: task as usize,
        handler,
        context,
        state: AtomicU32::new(ARMED),
    }));
    if task.is_null() {
        return record as usize;
    }
    {
        let mut guard = handlers();
        if !unsafe { (*task).cancelled.load(Ordering::Acquire) } {
            guard
                .get_or_insert_with(HashMap::default)
                .entry(task as usize)
                .or_default()
                .push(record as usize);
            return record as usize;
        }
        unsafe { (*record).state.store(RUNNING, Ordering::Release) };
    }
    run_handler(record);
    record as usize
}

extern "C" fn remove_cancellation_handler(record: *mut CancellationRecord) {
    if record.is_null() {
        return;
    }
    let task = unsafe { (*record).task };
    if let Some(list) = handlers().as_mut().and_then(|table| table.get_mut(&task)) {
        list.retain(|&address| address != record as usize);
    }
    if RUNNING_HERE.get() == record as usize {
        // Removed by its own handler: the runner still writes to it, so it is left allocated.
        return;
    }
    while unsafe { (*record).state.load(Ordering::Acquire) } == RUNNING {
        std::thread::yield_now();
    }
    unsafe { drop(Box::from_raw(record)) };
}

// ----- Private helpers -----

fn run_handler(record: *const CancellationRecord) {
    let record_ref = unsafe { &*record };
    let outer = RUNNING_HERE.replace(record as usize);
    // The handler is a Swift closure: its context is its `self`.
    unsafe { ios_swift_call_with_self(record_ref.handler, record_ref.context) };
    RUNNING_HERE.set(outer);
    record_ref.state.store(DONE, Ordering::Release);
}

fn handlers() -> MutexGuard<'static, Option<HashMap<usize, Vec<usize>>>> {
    HANDLERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
