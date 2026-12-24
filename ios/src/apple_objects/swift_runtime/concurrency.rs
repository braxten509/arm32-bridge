//! Swift Concurrency executors, job scheduling, and the job runner.
//!
//! Used by `super::register`, `super::tasks`, `super::continuations`, and `super::actors` to run
//! `libswift_Concurrency` jobs on Game Bridge's GCD queues and hop between executors.
//!
//! Uses `super::{actors, exclusivity, heap_object, tasks, trampolines}`,
//! `crate::apple_system::mach`, `crate::apple::core_data::run_loop`, and
//! `crate::loader::symbols::{lookup, Registry}`.
//!
//! Main parts, in order: executor constants and types, per-thread current task and executor,
//! registration, scheduling and running entry points, and private dispatch callbacks.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::apple::core_data::run_loop;
use crate::apple_system::mach;
use crate::loader::symbols::{lookup, Registry};

use super::actors::{default_actor_enqueue, DefaultActor};
use super::exclusivity::swap_active_accesses;
use super::heap_object::{release_single, retain_single};
use super::tasks::AsyncTaskObject;
use super::trampolines::{ios_swift_invoke_async, ios_swift_task_switch};
use super::HeapObject;

/// Sentinel identity and implementation words identifying the main actor executor.
const MAIN_EXECUTOR_IDENTITY: usize = 1;
const MAIN_EXECUTOR_IMPLEMENTATION: usize = 1;
/// `dispatch_get_global_queue` default priority constant.
const DISPATCH_PRIORITY_DEFAULT: i64 = 0;

/// Swift 5 `ExecutorRef` passed and returned in two registers `(identity: x0, implementation: x1)`.
///
/// Zero identity is the generic (global) executor; a zero implementation is a default actor.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ExecutorReference {
    pub identity: usize,
    pub implementation: usize,
}

pub(super) const GENERIC_EXECUTOR: ExecutorReference = ExecutorReference {
    identity: 0,
    implementation: 0,
};
const MAIN_EXECUTOR: ExecutorReference = ExecutorReference {
    identity: MAIN_EXECUTOR_IDENTITY,
    implementation: MAIN_EXECUTOR_IMPLEMENTATION,
};

static CUSTOM_EXECUTOR_SEEN: AtomicBool = AtomicBool::new(false);

thread_local! {
    static CURRENT_TASK: Cell<*mut AsyncTaskObject> = const { Cell::new(std::ptr::null_mut()) };
    static CURRENT_EXECUTOR: Cell<ExecutorReference> = const { Cell::new(GENERIC_EXECUTOR) };
}

/// Registers executor, scheduling, and job entry points.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_task_getCurrent", task_get_current as usize);
    registry.function("swift_task_switch", ios_swift_task_switch as usize);
    registry.function("swift_task_enqueue", task_enqueue_on as usize);
    registry.function("swift_task_enqueueGlobal", task_enqueue_global as usize);
    registry.function(
        "swift_task_enqueueGlobalWithDelay",
        task_enqueue_global_with_delay as usize,
    );
    registry.function("swift_task_enqueueMainExecutor", task_enqueue_main_executor as usize);
    registry.function("swift_task_getMainExecutor", task_get_main_executor as usize);
    registry.function("swift_task_getCurrentExecutor", task_get_current_executor as usize);
    registry.function("swift_job_run", job_run as usize);
}

/// Returns the `AsyncTask` currently running on this thread, or null.
pub(super) extern "C" fn task_get_current() -> *mut AsyncTaskObject {
    CURRENT_TASK.get()
}

/// Forgets the running task, once it has finished.
pub(super) fn clear_current_task() {
    CURRENT_TASK.set(std::ptr::null_mut());
}

/// Returns the `ExecutorReference` currently executing on this thread.
pub(super) extern "C" fn task_get_current_executor() -> ExecutorReference {
    let current = CURRENT_EXECUTOR.get();
    if current == GENERIC_EXECUTOR && run_loop::is_main_thread() {
        MAIN_EXECUTOR
    } else {
        current
    }
}

/// Schedules a Swift `Job` on `executor` (main, global, or default actor).
pub(super) fn task_enqueue(job: *mut AsyncTaskObject, executor: ExecutorReference) {
    if job.is_null() {
        return;
    }
    if executor == MAIN_EXECUTOR {
        task_enqueue_main_executor(job);
    } else if executor.identity == 0 {
        task_enqueue_global(job);
    } else {
        if executor.implementation != 0 && !CUSTOM_EXECUTOR_SEEN.swap(true, Ordering::Relaxed) {
            crate::log!("Swift custom executors are not supported; their jobs run on a shared queue");
        }
        default_actor_enqueue(job, executor.identity as *mut DefaultActor);
    }
}

/// Executes a Swift `Job` on the current thread with the current task and executor bound.
pub(super) extern "C" fn job_run(job: *mut AsyncTaskObject, identity: usize, implementation: usize) {
    if job.is_null() {
        return;
    }
    let previous_task = CURRENT_TASK.replace(job);
    let previous_executor = CURRENT_EXECUTOR.replace(ExecutorReference {
        identity,
        implementation,
    });
    let previous_accesses = swap_active_accesses(0);
    // Read before running: once it suspends, another thread may set these again.
    let (function, argument, context, self_value) = unsafe {
        let task = &mut *job;
        (
            task.resume_function,
            std::mem::take(&mut task.resume_argument),
            task.resume_context,
            std::mem::take(&mut task.resume_self),
        )
    };
    if function != 0 {
        unsafe { ios_swift_invoke_async(function, argument, context, self_value) };
    }
    swap_active_accesses(previous_accesses);
    CURRENT_TASK.set(previous_task);
    CURRENT_EXECUTOR.set(previous_executor);
}

// ----- Private C-ABI entry points and helpers -----

/// The body of `swift_task_switch`: returns the function to continue with now, or 0 once the
/// task has been handed to another executor.
#[no_mangle]
extern "C" fn ios_swift_task_switch_impl(
    resume_function: usize,
    identity: usize,
    implementation: usize,
    context: usize,
) -> usize {
    let target = ExecutorReference {
        identity,
        implementation,
    };
    let task = task_get_current();
    if task.is_null() || target == task_get_current_executor() {
        return resume_function;
    }
    unsafe {
        (*task).resume_function = resume_function;
        (*task).resume_context = context;
    }
    task_enqueue(task, target);
    0
}

extern "C" fn task_enqueue_on(job: *mut AsyncTaskObject, identity: usize, implementation: usize) {
    task_enqueue(
        job,
        ExecutorReference {
            identity,
            implementation,
        },
    );
}

extern "C" fn task_enqueue_global(job: *mut AsyncTaskObject) {
    if job.is_null() {
        return;
    }
    retain_single(job as *mut HeapObject);
    let queue = mach::dispatch_get_global_queue(DISPATCH_PRIORITY_DEFAULT, 0);
    let block = mach::function_block(job as usize, run_global_job_callback as usize);
    mach::send_copied(queue, block);
}

extern "C" fn task_enqueue_global_with_delay(delay_nanoseconds: u64, job: *mut AsyncTaskObject) {
    if job.is_null() {
        return;
    }
    let timers = (lookup("dispatch_time"), lookup("dispatch_after_f"));
    let (Some((time_address, _)), Some((after_address, _))) = timers else {
        return task_enqueue_global(job);
    };
    retain_single(job as *mut HeapObject);
    let queue = mach::dispatch_get_global_queue(DISPATCH_PRIORITY_DEFAULT, 0);
    let compute_time: extern "C" fn(u64, i64) -> u64 = unsafe { std::mem::transmute(time_address) };
    let schedule_after: extern "C" fn(u64, usize, usize, usize) = unsafe { std::mem::transmute(after_address) };
    let when = compute_time(0, i64::try_from(delay_nanoseconds).unwrap_or(i64::MAX));
    schedule_after(when, queue, job as usize, run_global_job_callback as usize);
}

extern "C" fn task_enqueue_main_executor(job: *mut AsyncTaskObject) {
    if job.is_null() {
        return;
    }
    retain_single(job as *mut HeapObject);
    let queue = main_dispatch_queue();
    let block = mach::function_block(job as usize, run_main_job_callback as usize);
    mach::send_copied(queue, block);
}

extern "C" fn task_get_main_executor() -> ExecutorReference {
    MAIN_EXECUTOR
}

extern "C" fn run_global_job_callback(job_address: usize) {
    let job = job_address as *mut AsyncTaskObject;
    job_run(job, 0, 0);
    release_single(job as *mut HeapObject);
}

extern "C" fn run_main_job_callback(job_address: usize) {
    let job = job_address as *mut AsyncTaskObject;
    job_run(job, MAIN_EXECUTOR_IDENTITY, MAIN_EXECUTOR_IMPLEMENTATION);
    release_single(job as *mut HeapObject);
}

fn main_dispatch_queue() -> usize {
    // Apple's `__dispatch_main_q`: the lookup drops the first underscore.
    lookup("__dispatch_main_q")
        .map(|(address, _)| address)
        .unwrap_or_else(|| mach::dispatch_get_global_queue(DISPATCH_PRIORITY_DEFAULT, 0))
}
