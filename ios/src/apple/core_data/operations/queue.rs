//! `NSOperationQueue` scheduling, concurrency limiting, suspension, and main-queue dispatch.
//!
//! Used by `super::register`, `super::operation` when operations finish or become ready, and
//! `super::operations_tests`. Uses `crate::apple::shared::{counted, object, sweeper}`,
//! `crate::apple::core_data::{collections, run_loop, string}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: queue globals and thread-local current queue, `Queue` struct, `register`
//! and internal scheduling helpers, and `NSOperationQueue` Objective-C method handlers.

use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use super::operation::{
    self, ask, block_operation, finished_now, operation_wait, ready_priority, watch, with_state, PlainClasses,
};
use super::{INSTANCE_SIZE, NO_LIMIT, STATE_OFFSET};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::shared::object::{changing, class_methods, define_class, methods};
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::waiting::waiting;

const QUEUE_WAIT_TIMEOUT: Duration = Duration::from_millis(50);
/// The longest a finished wait stays for workers to let go of what they ran.
const WORKER_CLEANUP_GRACE: Duration = Duration::from_millis(100);
const QUALITY_OF_SERVICE_DEFAULT: isize = -1;

static QUEUES: Mutex<Vec<usize>> = Mutex::new(Vec::new());

/// Every queue's state sits behind this lock.
static QUEUE_LOCK: Mutex<()> = Mutex::new(());

/// Signalled with `QUEUE_LOCK` whenever a queue's running operation finishes.
static QUEUE_CHANGED: Condvar = Condvar::new();

thread_local! {
    static CURRENT: Cell<Id> = const { Cell::new(0) };
}

// ----- NSOperationQueue: { isa, *mut Queue } -----

struct Queue {
    main: bool,
    name: Id,
    limit: isize,
    suspended: bool,
    quality_of_service: isize,
    underlying_queue: usize,
    /// Added and not yet started, in insertion order.
    waiting: VecDeque<Id>,
    /// Started and not yet finished.
    running: Vec<Id>,
    /// Queued or running barrier operations (`addBarrierBlock:`).
    barriers: Vec<Id>,
    /// Workers still running `-start`, draining their pool, or releasing the finished operation.
    active_workers: usize,
}

struct WorkerGuard(Id);

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        with_queue(self.0, |state| {
            state.active_workers = state.active_workers.saturating_sub(1);
        });
        QUEUE_CHANGED.notify_all();
        // The worker's hold, taken when it claimed an operation.
        counted::release(self.0);
    }
}

/// Runs `work` with no current queue, as a URL session's callbacks on its own queue see it.
pub fn without_current_queue(work: impl FnOnce()) {
    let before = CURRENT.with(|cell| cell.replace(0));
    work();
    CURRENT.with(|cell| cell.set(before));
}

/// Registers the `NSOperationQueue` class and its methods.
pub(super) fn register() {
    let queue_class = define_class("NSOperationQueue", "NSObject", INSTANCE_SIZE);
    // Held by its owners, by each operation until it is over and by each worker; freed after.
    sweeper::sweep_releasing_class(queue_class, clean_up_queue);
    class_methods(
        queue_class,
        &[
            ("mainQueue", queue_main as usize),
            ("currentQueue", queue_current as usize),
        ],
    );
    methods(
        queue_class,
        &[
            ("init", queue_init as usize),
            // For the app's own subclasses; a plain queue is cleaned up by the class's registration.
            ("dealloc", queue_dealloc as usize),
            ("addOperation:", queue_add_operation as usize),
            ("addOperationWithBlock:", queue_add_block as usize),
            ("addBarrierBlock:", queue_add_barrier_block as usize),
            ("addOperations:waitUntilFinished:", queue_add_operations as usize),
            ("operations", queue_operations as usize),
            ("operationCount", queue_operation_count as usize),
            ("cancelAllOperations", queue_cancel_all as usize),
            ("waitUntilAllOperationsAreFinished", queue_wait_all as usize),
            ("maxConcurrentOperationCount", queue_limit as usize),
            ("setMaxConcurrentOperationCount:", queue_set_limit as usize),
            ("isSuspended", queue_is_suspended as usize),
            ("setSuspended:", queue_set_suspended as usize),
            ("name", queue_name as usize),
            ("setName:", queue_set_name as usize),
            ("qualityOfService", queue_quality_of_service as usize),
            ("setQualityOfService:", queue_set_quality_of_service as usize),
            ("underlyingQueue", queue_underlying_queue as usize),
            ("setUnderlyingQueue:", queue_set_underlying_queue as usize),
        ],
    );
}

/// Starts what can run now on every queue with work waiting.
pub(super) fn schedule_all() {
    let waiting_queues: Vec<Id> = {
        let _guard = QUEUE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let listed = QUEUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
        // Waiting operations hold their queue, so these are alive; held on while they are started.
        // `NSObject`'s own count, so that no code of the app runs while the lock is held.
        listed
            .into_iter()
            .filter(|&object| !queue(object).waiting.is_empty())
            .map(counted::root_retain)
            .collect()
    };
    for queue_object in waiting_queues {
        schedule(queue_object);
        counted::root_release(queue_object);
    }
}

pub(super) fn remove_running(queue_object: Id, target: Id) {
    let was_barrier = with_queue(queue_object, |state| is_barrier(state, target));
    let mut removed = 0;
    let mut update = || {
        removed = with_queue(queue_object, |state| {
            let before = state.running.len();
            state.running.retain(|&item| item != target);
            state.barriers.retain(|&item| item != target);
            before - state.running.len()
        });
    };
    if was_barrier {
        update();
    } else {
        counting(queue_object, update);
    }
    QUEUE_CHANGED.notify_all();
    // The operation's hold on its queue.
    for _ in 0..removed {
        counted::release(queue_object);
    }
}

/// Lets go of a queue's state and its place in the list. Queued and running operations and the
/// workers hold the queue, so none are left when this runs. The main queue keeps its state.
fn clean_up_queue(object: Id) {
    let state = {
        let _guard = QUEUE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // SAFETY: the word is the queue's own, only used with `QUEUE_LOCK` held.
        let slot = unsafe { &mut *((object + STATE_OFFSET) as *mut *mut Queue) };
        if slot.is_null() || unsafe { (**slot).main } {
            return;
        }
        QUEUES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|&item| item != object);
        // SAFETY: made by `Box::into_raw` and taken out of the queue here.
        unsafe { Box::from_raw(std::mem::replace(slot, std::ptr::null_mut())) }
    };
    counted::release(state.name);
}

extern "C" fn queue_dealloc(this: Id, _: Sel) {
    clean_up_queue(this);
}

/// Starts every ready operation `queue_object` can run now, highest priority then insertion order.
///
/// Operations added after a barrier wait until the barrier finishes, and a barrier waits until
/// every operation added before it has finished and then runs alone.
pub(super) fn schedule(queue_object: Id) {
    loop {
        let candidates = with_queue(queue_object, |state| {
            if !has_room(state) || has_running_barrier(state) {
                return Vec::new();
            }
            match first_waiting_barrier(state) {
                None => state.waiting.iter().copied().collect(),
                Some(0) => {
                    if state.running.is_empty() {
                        vec![state.waiting[0]]
                    } else {
                        Vec::new()
                    }
                }
                Some(barrier_index) => state.waiting.iter().take(barrier_index).copied().collect(),
            }
        });
        // Query overridable operation methods with no queue lock held.
        let mut best: Option<(Id, isize)> = None;
        let mut plain = PlainClasses::default();
        for candidate in candidates {
            let quick = plain.has(candidate).then(|| ready_priority(candidate)).flatten();
            let asked = || {
                let is_ready = ask(candidate, "isReady");
                is_ready.then(|| runtime::send(candidate, "queuePriority", &[]) as isize)
            };
            let Some(priority) = quick.unwrap_or_else(asked) else {
                continue;
            };
            if best.map(|(_, best_priority)| priority > best_priority).unwrap_or(true) {
                best = Some((candidate, priority));
            }
        }
        let Some((chosen, _)) = best else { return };
        let claimed = with_queue(queue_object, |state| {
            if !has_room(state) || has_running_barrier(state) {
                return None;
            }
            let index = state.waiting.iter().position(|&item| item == chosen)?;
            if is_barrier(state, chosen) {
                if index != 0 || !state.running.is_empty() {
                    return None;
                }
            } else if first_waiting_barrier(state).is_some_and(|barrier_index| index >= barrier_index) {
                return None;
            }
            state.waiting.remove(index);
            state.running.push(chosen);
            state.active_workers += 1;
            Some(state.main)
        });
        let Some(main) = claimed else { continue };
        // Held for the worker, which may still be at it after the operation is over.
        counted::retain(queue_object);
        let run = move || {
            let _worker = WorkerGuard(queue_object);
            // Retain across `-start` because finishing inside `-start` releases the queue's retain.
            counted::retain(chosen);
            let before = CURRENT.with(|cell| cell.replace(queue_object));
            // Every operation has a pool of its own, as Apple's do.
            let pool = counted::pool_push();
            runtime::send(chosen, "start", &[]);
            counted::pool_pop(pool);
            CURRENT.with(|cell| cell.set(before));
            if !finished_now(chosen) {
                watch(chosen);
            }
            counted::release(chosen);
            counted::dealloc_pending();
        };
        if main {
            run_loop::post(run_loop::Work::Native(Box::new(run)));
        } else {
            std::thread::spawn(run);
        }
    }
}

pub(super) extern "C" fn queue_add_operation(this: Id, _: Sel, target: Id) {
    if add_operation(this, target) {
        schedule(this);
    }
}

pub(super) extern "C" fn queue_add_operations(this: Id, selector: Sel, list: Id, wait: u8) {
    let items = collections::array_items(list);
    for &item in &items {
        add_operation(this, item);
    }
    schedule(this);
    if wait != 0 {
        for item in items {
            operation_wait(item, selector);
        }
    }
}

pub(super) extern "C" fn queue_operation_count(this: Id, _: Sel) -> usize {
    with_queue(this, |state| {
        state
            .running
            .iter()
            .chain(state.waiting.iter())
            .filter(|&&item| !is_barrier(state, item))
            .count()
    })
}

/// Waits until every operation in the queue has finished (returns immediately on main queue from main).
pub(super) extern "C" fn queue_wait_all(this: Id, _: Sel) {
    if with_queue(this, |state| state.main) && run_loop::is_main_thread() {
        crate::log!("NSOperationQueue waitUntilAllOperationsAreFinished on the main queue from the main thread; returned at once");
        return;
    }
    // Acquire and drop `QUEUE_LOCK` inside `waiting` so the 32-bit guest lock is never reacquired
    // while `QUEUE_LOCK` is held (preventing AB-BA deadlock with workers calling `operationCount`).
    waiting(|| {
        let mut guard = QUEUE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        // Finished operations end the wait, whatever their workers still do.
        while !(queue(this).running.is_empty() && queue(this).waiting.is_empty()) {
            // Timeout covers operations whose dependencies finish on a different queue.
            guard = QUEUE_CHANGED
                .wait_timeout(guard, QUEUE_WAIT_TIMEOUT)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        // Workers then get a moment, so that what they ran is gone on return as on an iPhone. The
        // caller's own worker cannot end meanwhile, and another may be waiting for the caller.
        let own = usize::from(CURRENT.with(Cell::get) == this);
        drop(QUEUE_CHANGED.wait_timeout_while(guard, WORKER_CLEANUP_GRACE, |_| queue(this).active_workers > own));
    });
}

pub(super) extern "C" fn queue_set_limit(this: Id, _: Sel, limit: isize) {
    let main = with_queue(this, |state| {
        if !state.main {
            state.limit = if limit < 0 { NO_LIMIT } else { limit };
        }
        state.main
    });
    if !main {
        schedule(this);
    }
}

pub(super) extern "C" fn queue_set_suspended(this: Id, _: Sel, suspended: u8) {
    with_queue(this, |state| state.suspended = suspended != 0);
    if suspended == 0 {
        schedule(this);
    }
}

/// Returns a queue's state (must be called with `QUEUE_LOCK` held), initializing on first use.
fn queue(object: Id) -> &'static mut Queue {
    unsafe {
        let slot = (object + STATE_OFFSET) as *mut *mut Queue;
        if (*slot).is_null() {
            let state = Queue {
                main: false,
                name: 0,
                limit: NO_LIMIT,
                suspended: false,
                quality_of_service: QUALITY_OF_SERVICE_DEFAULT,
                underlying_queue: 0,
                waiting: VecDeque::new(),
                running: Vec::new(),
                barriers: Vec::new(),
                active_workers: 0,
            };
            *slot = Box::into_raw(Box::new(state));
            QUEUES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(object);
        }
        &mut **slot
    }
}

fn with_queue<R>(object: Id, work: impl FnOnce(&mut Queue) -> R) -> R {
    let _guard = QUEUE_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(queue(object))
}

fn has_room(state: &Queue) -> bool {
    !state.suspended && (state.limit < 0 || state.running.len() < state.limit as usize)
}

fn is_barrier(state: &Queue, target: Id) -> bool {
    !state.barriers.is_empty() && state.barriers.contains(&target)
}

fn has_running_barrier(state: &Queue) -> bool {
    !state.barriers.is_empty() && state.running.iter().any(|item| state.barriers.contains(item))
}

fn first_waiting_barrier(state: &Queue) -> Option<usize> {
    if state.barriers.is_empty() {
        return None;
    }
    state.waiting.iter().position(|item| state.barriers.contains(item))
}

fn make_main_queue(class: Class) -> Id {
    let object = runtime::alloc_instance(class);
    with_queue(object, |state| {
        state.main = true;
        state.limit = 1;
        state.name = string::make("NSOperationQueue Main Queue");
    });
    object
}

/// Runs `change`, telling whoever watches how many operations the queue has.
fn counting(this: Id, change: impl FnOnce()) {
    changing(this, "operations", || changing(this, "operationCount", change));
}

fn add_operation(this: Id, target: Id) -> bool {
    add_operation_as(this, target, false)
}

fn add_operation_as(this: Id, target: Id, barrier: bool) -> bool {
    if target == 0 {
        return false;
    }
    let (finished, executing) = (ask(target, "isFinished"), ask(target, "isExecuting"));
    let already_queued = with_state(|| operation::operation(target).queue != 0);
    if finished || executing || already_queued {
        crate::log!("NSOperationQueue: operation already queued, running or finished (NSInvalidArgumentException on iOS); not added");
        return false;
    }
    with_state(|| operation::operation(target).queue = this);
    // The queue retains each operation until it finishes, matching Apple, and the operation the queue.
    counted::retain(target);
    counted::retain(this);
    let insert = || {
        with_queue(this, |state| {
            state.waiting.push_back(target);
            if barrier {
                state.barriers.push(target);
            }
        });
    };
    if barrier {
        insert();
    } else {
        counting(this, insert);
    }
    true
}

extern "C" fn queue_init(this: Id, _: Sel) -> Id {
    with_queue(this, |_| ());
    this
}

extern "C" fn queue_main(class: Class, _: Sel) -> Id {
    static MAIN: OnceLock<usize> = OnceLock::new();
    // Never dies: one hold more than any app can give back.
    *MAIN.get_or_init(|| counted::retain(make_main_queue(class)))
}

extern "C" fn queue_current(class: Class, selector: Sel) -> Id {
    let current = CURRENT.with(|cell| cell.get());
    if current != 0 {
        current
    } else if run_loop::is_main_thread() {
        queue_main(class, selector)
    } else {
        0
    }
}

extern "C" fn queue_add_block(this: Id, _: Sel, block: usize) {
    let target = block_operation(runtime::class_named("NSBlockOperation"), block);
    queue_add_operation(this, 0, target);
    counted::release(target);
}

extern "C" fn queue_operations(this: Id, _: Sel) -> Id {
    let list: Vec<Id> = with_queue(this, |state| {
        state
            .running
            .iter()
            .chain(state.waiting.iter())
            .copied()
            .filter(|&item| !is_barrier(state, item))
            .collect()
    });
    collections::array_autoreleased(&list)
}

extern "C" fn queue_cancel_all(this: Id, _: Sel) {
    let list: Vec<Id> = with_queue(this, |state| {
        state.running.iter().chain(state.waiting.iter()).copied().collect()
    });
    for target in list {
        runtime::send(target, "cancel", &[]);
    }
    schedule(this);
}

extern "C" fn queue_limit(this: Id, _: Sel) -> isize {
    with_queue(this, |state| state.limit)
}

extern "C" fn queue_is_suspended(this: Id, _: Sel) -> bool {
    with_queue(this, |state| state.suspended)
}

extern "C" fn queue_name(this: Id, _: Sel) -> Id {
    with_queue(this, |state| state.name)
}

extern "C" fn queue_set_name(this: Id, _: Sel, name: Id) {
    let name = if name == 0 { 0 } else { runtime::send(name, "copy", &[]) };
    let old = with_queue(this, |state| std::mem::replace(&mut state.name, name));
    counted::release(old);
}

extern "C" fn queue_quality_of_service(this: Id, _: Sel) -> isize {
    with_queue(this, |state| state.quality_of_service)
}

extern "C" fn queue_set_quality_of_service(this: Id, _: Sel, quality: isize) {
    with_queue(this, |state| state.quality_of_service = quality);
}

extern "C" fn queue_underlying_queue(this: Id, _: Sel) -> usize {
    with_queue(this, |state| state.underlying_queue)
}

extern "C" fn queue_set_underlying_queue(this: Id, _: Sel, dispatch_queue: usize) {
    with_queue(this, |state| {
        if !state.main {
            state.underlying_queue = dispatch_queue;
        }
    });
}

pub(super) extern "C" fn queue_add_barrier_block(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let target = block_operation(runtime::class_named("NSBlockOperation"), block);
    if add_operation_as(this, target, true) {
        schedule(this);
    }
    counted::release(target);
}
