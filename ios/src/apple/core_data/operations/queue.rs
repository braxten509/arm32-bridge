//! `NSOperationQueue` scheduling, concurrency limiting, suspension, and main-queue dispatch.
//!
//! Used by `super::register`, `super::operation` when operations finish or become ready, and
//! `super::operations_tests`. Uses `crate::apple::shared::{counted, object}`,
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
use crate::apple::shared::counted;
use crate::apple::shared::object::{changing, class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::translator_link::waiting;

const QUEUE_WAIT_TIMEOUT: Duration = Duration::from_millis(50);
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
}

/// Registers the `NSOperationQueue` class and its methods.
pub(super) fn register() {
    let queue_class = define_class("NSOperationQueue", "NSObject", INSTANCE_SIZE);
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

pub(super) fn all_queues() -> Vec<Id> {
    QUEUES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
}

pub(super) fn remove_running(queue_object: Id, target: Id) {
    counting(queue_object, || {
        with_queue(queue_object, |state| state.running.retain(|&item| item != target))
    });
    QUEUE_CHANGED.notify_all();
}

/// Starts every ready operation `queue_object` can run now, highest priority then insertion order.
pub(super) fn schedule(queue_object: Id) {
    loop {
        let candidates = with_queue(queue_object, |state| {
            if has_room(state) {
                state.waiting.iter().copied().collect()
            } else {
                Vec::new()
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
            match state.waiting.iter().position(|&item| item == chosen) {
                Some(index) if has_room(state) => {
                    state.waiting.remove(index);
                    state.running.push(chosen);
                    Some(state.main)
                }
                _ => None,
            }
        });
        let Some(main) = claimed else { continue };
        let run = move || {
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
    with_queue(this, |state| state.running.len() + state.waiting.len())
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
        loop {
            let state = queue(this);
            if state.running.is_empty() && state.waiting.is_empty() {
                return;
            }
            // Timeout covers operations whose dependencies finish on a different queue.
            guard = QUEUE_CHANGED
                .wait_timeout(guard, QUEUE_WAIT_TIMEOUT)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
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
    // The queue retains each operation until it finishes, matching Apple.
    counted::retain(target);
    counting(this, || with_queue(this, |state| state.waiting.push_back(target)));
    true
}

extern "C" fn queue_init(this: Id, _: Sel) -> Id {
    with_queue(this, |_| ());
    this
}

extern "C" fn queue_main(class: Class, _: Sel) -> Id {
    static MAIN: OnceLock<usize> = OnceLock::new();
    *MAIN.get_or_init(|| make_main_queue(class))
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
        state.running.iter().chain(state.waiting.iter()).copied().collect()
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
    with_queue(this, |state| state.name = name);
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

extern "C" fn queue_add_barrier_block(this: Id, _: Sel, block: usize) {
    if block == 0 {
        return;
    }
    let existing: Vec<Id> = with_queue(this, |state| {
        state.running.iter().chain(state.waiting.iter()).copied().collect()
    });
    let target = block_operation(runtime::class_named("NSBlockOperation"), block);
    for previous in existing {
        runtime::send(target, "addDependency:", &[previous]);
    }
    queue_add_operation(this, 0, target);
    counted::release(target);
}
