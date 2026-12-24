//! Swift continuations and waiting on a task's result.
//!
//! Used by `super::register` and `super::tasks` (to wake waiters when a task finishes).
//!
//! Uses `super::{concurrency, errors, tasks, trampolines}`, `super` ABI helpers,
//! `crate::loader::{report, symbols}`, and `rustc_hash`.
//!
//! Main parts, in order: state constants and types, the waiter table, registration,
//! continuation entry points, future waiting, and private helpers.
//!
//! A continuation's state lives in its own context, at the offsets compiled Swift code uses.
//! Resume and await race through one atomic word there.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard};

use rustc_hash::FxHashMap as HashMap;

use crate::loader::report;
use crate::loader::symbols::Registry;

use super::concurrency::{task_enqueue, task_get_current, task_get_current_executor, ExecutorReference};
use super::errors::error_retain;
use super::tasks::{AsyncContext, AsyncTaskObject};
use super::trampolines::{
    ios_swift_continuation_await, ios_swift_task_future_wait, ios_swift_task_future_wait_throwing,
};
use super::value_witness_table;

/// `ContinuationStatus`, in the low half of the state word.
const PENDING: usize = 0;
const AWAITED: usize = 1;
const RESUMED: usize = 2;
const STATUS_MASK: usize = 0xFFFF;
/// The context's own flag, above the status: switch executors even when already resumed.
const FORCE_SWITCH_BIT: usize = 1 << 16;
/// `AsyncContinuationFlags` passed to `swift_continuation_init`.
const HAS_EXECUTOR_OVERRIDE: usize = 1 << 1;
const IS_PREAWAITED: usize = 1 << 2;
const IS_EXECUTOR_SWITCH_FORCED: usize = 1 << 3;

/// Swift's `ContinuationAsyncContext`.
#[repr(C)]
struct ContinuationContext {
    header: AsyncContext,
    error_type: usize,
    state: AtomicUsize,
    error_result: usize,
    normal_result: usize,
    resume_to: ExecutorReference,
}

/// A task suspended in `swift_task_future_wait` or `swift_task_future_wait_throwing`.
struct FutureWaiter {
    task: usize,
    resume_function: usize,
    context: usize,
    result_buffer: usize,
    throwing: bool,
    executor: ExecutorReference,
}

/// What the wait trampoline continues with: a zero function means "suspended".
#[repr(C)]
struct Resumption {
    function: usize,
    error: usize,
}

/// Waiters by the task they wait on.
static FUTURE_WAITERS: Mutex<Option<HashMap<usize, Vec<FutureWaiter>>>> = Mutex::new(None);

/// Registers continuation and future-wait entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_continuation_init", continuation_init as usize);
    registry.function(
        "swift_continuation_await",
        ios_swift_continuation_await as *const () as usize,
    );
    registry.function("swift_continuation_resume", continuation_resume as usize);
    registry.function("swift_continuation_throwingResume", continuation_resume as usize);
    registry.function(
        "swift_continuation_throwingResumeWithError",
        continuation_resume_with_error as usize,
    );
    registry.function(
        "swift_task_future_wait",
        ios_swift_task_future_wait as *const () as usize,
    );
    registry.function(
        "swift_task_future_wait_throwing",
        ios_swift_task_future_wait_throwing as *const () as usize,
    );
}

/// Marks `task` finished and reschedules everything that was waiting for it.
pub(super) fn wake_future_waiters(task: *mut AsyncTaskObject) {
    let ready = {
        let mut guard = waiters();
        unsafe { (*task).future_completed.store(true, Ordering::Release) };
        guard
            .as_mut()
            .and_then(|table| table.remove(&(task as usize)))
            .unwrap_or_default()
    };
    for waiter in ready {
        let error = take_result(task, waiter.result_buffer as *mut u8, waiter.throwing);
        let waiting = waiter.task as *mut AsyncTaskObject;
        unsafe {
            (*waiting).resume_function = waiter.resume_function;
            (*waiting).resume_context = waiter.context;
            (*waiting).resume_self = error;
        }
        task_enqueue(waiting, waiter.executor);
    }
}

// ----- Continuations -----

/// Sets up the context of the continuation about to be awaited and returns the current task,
/// which is the handle Swift later resumes.
extern "C" fn continuation_init(context: *mut ContinuationContext, flags: usize) -> *mut AsyncTaskObject {
    let task = task_get_current();
    if context.is_null() || task.is_null() {
        crate::log!("STOP: a Swift continuation was made outside a task");
        report::finish(1);
    }
    let mut state = if flags & IS_PREAWAITED != 0 { AWAITED } else { PENDING };
    if flags & IS_EXECUTOR_SWITCH_FORCED != 0 {
        state |= FORCE_SWITCH_BIT;
    }
    unsafe {
        (*context).error_type = 0;
        (*context).error_result = 0;
        if flags & HAS_EXECUTOR_OVERRIDE == 0 {
            (*context).resume_to = task_get_current_executor();
        }
        (*context).state.store(state, Ordering::Release);
        (*task).resume_context = context as usize;
    }
    task
}

/// The body of `swift_continuation_await`: returns the function to continue with now, or 0 once
/// the task is suspended.
#[no_mangle]
extern "C" fn ios_swift_continuation_await_impl(context: *mut ContinuationContext) -> usize {
    let state = unsafe { &(*context).state };
    let current = state.load(Ordering::Acquire);
    if current & STATUS_MASK == PENDING {
        let awaited = (current & !STATUS_MASK) | AWAITED;
        if state
            .compare_exchange(current, awaited, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            return 0;
        }
    }
    // Resumed before we got here.
    let task = task_get_current();
    let target = unsafe { (*context).resume_to };
    if state.load(Ordering::Acquire) & FORCE_SWITCH_BIT != 0 && target != task_get_current_executor() {
        schedule_continuation(task, context);
        return 0;
    }
    unsafe { (*context).header.resume_parent }
}

extern "C" fn continuation_resume(task: *mut AsyncTaskObject) {
    resume_task(task, 0);
}

extern "C" fn continuation_resume_with_error(task: *mut AsyncTaskObject, error: usize) {
    resume_task(task, error);
}

// ----- Waiting on a task's result -----

/// The body of both future waits. `waiter_context` is the waiting function's own context,
/// which `resume_function` receives.
#[no_mangle]
extern "C" fn ios_swift_task_future_wait_impl(
    result_buffer: *mut u8,
    waiting_on: *mut AsyncTaskObject,
    resume_function: usize,
    waiter_context: usize,
    throwing: bool,
) -> Resumption {
    let suspended = Resumption { function: 0, error: 0 };
    if waiting_on.is_null() {
        crate::log!("STOP: waiting on a missing Swift task");
        report::finish(1);
    }
    {
        let mut guard = waiters();
        if !unsafe { (*waiting_on).future_completed.load(Ordering::Acquire) } {
            let task = task_get_current();
            if task.is_null() {
                crate::log!("STOP: a Swift future was awaited outside a task");
                report::finish(1);
            }
            guard
                .get_or_insert_with(HashMap::default)
                .entry(waiting_on as usize)
                .or_default()
                .push(FutureWaiter {
                    task: task as usize,
                    resume_function,
                    context: waiter_context,
                    result_buffer: result_buffer as usize,
                    throwing,
                    executor: task_get_current_executor(),
                });
            return suspended;
        }
    }
    Resumption {
        function: resume_function,
        error: take_result(waiting_on, result_buffer, throwing),
    }
}

// ----- Private helpers -----

fn resume_task(task: *mut AsyncTaskObject, error: usize) {
    if task.is_null() {
        return;
    }
    let context = unsafe { (*task).resume_context } as *mut ContinuationContext;
    if error != 0 {
        unsafe { (*context).error_result = error };
    }
    let state = unsafe { &(*context).state };
    loop {
        let current = state.load(Ordering::Acquire);
        let status = current & STATUS_MASK;
        if status == RESUMED {
            crate::log!("Swift continuation resumed twice; ignored");
            return;
        }
        let resumed = (current & !STATUS_MASK) | RESUMED;
        if state
            .compare_exchange(current, resumed, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            // Before the await, the awaiting side sees `RESUMED` and carries on by itself.
            if status == AWAITED {
                schedule_continuation(task, context);
            }
            return;
        }
    }
}

fn schedule_continuation(task: *mut AsyncTaskObject, context: *mut ContinuationContext) {
    let executor = unsafe {
        (*task).resume_function = (*context).header.resume_parent;
        (*task).resume_context = context as usize;
        (*context).resume_to
    };
    task_enqueue(task, executor);
}

/// Copies a finished task's value into `result_buffer`, or returns its error retained.
fn take_result(task: *mut AsyncTaskObject, result_buffer: *mut u8, throwing: bool) -> usize {
    let (error, storage, result_type) =
        unsafe { ((*task).future_error, (*task).future_storage, (*task).future_result_type) };
    if error != 0 {
        if !throwing {
            crate::log!("STOP: a Swift task threw where its waiter cannot take an error");
            report::finish(1);
        }
        return error_retain(error);
    }
    if !storage.is_null() && !result_buffer.is_null() {
        let witness = unsafe { value_witness_table(result_type) };
        if !witness.is_null() {
            unsafe { ((*witness).initialize_with_copy)(result_buffer, storage, result_type) };
        }
    }
    0
}

fn waiters() -> MutexGuard<'static, Option<HashMap<usize, Vec<FutureWaiter>>>> {
    FUTURE_WAITERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
