//! `NSOperation` and `NSBlockOperation` state, KVO lifecycle, completion dispatch, and polling.
//!
//! Used by `super::register`, `super::queue` for scheduling and finishing operations, and
//! `super::operations_tests`. Uses `crate::apple::shared::{counted, object, stubs}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`, and `crate::loader::translator_link`.
//!
//! Main parts, in order: poller and state globals, `Operation` struct, `register` and queue-facing
//! lifecycle helpers, and `NSOperation` / `NSBlockOperation` Objective-C method handlers.

use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use super::{queue, INSTANCE_SIZE, POLL, STATE_OFFSET};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{self, changing, class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, call_block, BlockHeader};
use crate::loader::translator_link::waiting;

const SLOWEST_POLL: Duration = Duration::from_secs(1);
const DEFAULT_RETAIN_COUNT: usize = 1;
const QUALITY_OF_SERVICE_DEFAULT: isize = -1;
const EXECUTING_KEYS: [&str; 2] = ["executing", "isExecuting"];
const FINISHED_KEYS: [&str; 2] = ["finished", "isFinished"];
const DEFAULT_THREAD_PRIORITY: f64 = 0.5;

static BLOCK_OPERATION_CLASS: OnceLock<Class> = OnceLock::new();

/// Every operation's state sits behind this lock (lock order: `QUEUE_LOCK`, then `STATE`).
static STATE: Mutex<()> = Mutex::new(());

/// Signalled with `STATE` whenever an operation's finish is handled.
static FINISHED: Condvar = Condvar::new();

/// Started operations whose `isFinished` has not returned `YES` yet.
///
/// Operations sending the `isFinished` KVO notice are handled immediately; subclasses that do not
/// send it are polled on a backoff schedule from 20 ms up to once per second.
pub(super) static PENDING: Mutex<Vec<(Id, Instant, Duration)>> = Mutex::new(Vec::new());
/// Opened each time an operation joins `PENDING`, so a test can wait for that.
#[cfg(test)]
pub(super) static WATCHED: crate::apple::shared::test_gate::Gate = crate::apple::shared::test_gate::Gate::new();

// ----- NSOperation: { isa, *mut Operation } -----

pub(super) struct Operation {
    cancelled: bool,
    /// Whether `-start` was already called (a second `-start` is ignored).
    started: bool,
    executing: bool,
    finished: bool,
    /// Whether finishing has freed its queue slot, woken waiters, and dispatched completion.
    done: bool,
    /// Owning `NSOperationQueue` (`0` when not queued).
    pub(super) queue: Id,
    completion: usize,
    dependencies: Vec<Id>,
    priority: isize,
    quality_of_service: isize,
    thread_priority: f64,
    /// Execution blocks owned by `NSBlockOperation`.
    blocks: Vec<usize>,
    name: Id,
}

impl Default for Operation {
    fn default() -> Self {
        Self {
            cancelled: false,
            started: false,
            executing: false,
            finished: false,
            done: false,
            queue: 0,
            completion: 0,
            dependencies: Vec::new(),
            priority: 0,
            quality_of_service: QUALITY_OF_SERVICE_DEFAULT,
            thread_priority: DEFAULT_THREAD_PRIORITY,
            blocks: Vec::new(),
            name: 0,
        }
    }
}

/// Registers `NSOperation` and `NSBlockOperation`.
pub(super) fn register() {
    let operation_class = define_class("NSOperation", "NSObject", INSTANCE_SIZE);
    methods(
        operation_class,
        &[
            ("init", operation_init as usize),
            ("start", operation_start as usize),
            ("main", stubs::return_nothing as usize),
            ("cancel", operation_cancel as usize),
            ("isCancelled", operation_is_cancelled as usize),
            ("isExecuting", operation_is_executing as usize),
            ("isFinished", operation_is_finished as usize),
            ("isReady", operation_is_ready as usize),
            ("isConcurrent", stubs::return_false as usize),
            ("isAsynchronous", stubs::return_false as usize),
            ("addDependency:", operation_add_dependency as usize),
            ("removeDependency:", operation_remove_dependency as usize),
            ("dependencies", operation_dependencies as usize),
            ("completionBlock", operation_completion_block as usize),
            ("setCompletionBlock:", operation_set_completion_block as usize),
            ("queuePriority", operation_priority as usize),
            ("setQueuePriority:", operation_set_priority as usize),
            ("qualityOfService", operation_quality_of_service as usize),
            ("setQualityOfService:", operation_set_quality_of_service as usize),
            ("threadPriority", operation_thread_priority as usize),
            ("setThreadPriority:", operation_set_thread_priority as usize),
            ("name", operation_name as usize),
            ("setName:", operation_set_name as usize),
            ("waitUntilFinished", operation_wait as usize),
            ("didChangeValueForKey:", operation_did_change as usize),
        ],
    );
    let block_operation_class = define_class("NSBlockOperation", "NSOperation", INSTANCE_SIZE);
    counted::count_class(block_operation_class);
    let _ = BLOCK_OPERATION_CLASS.set(block_operation_class);
    class_methods(
        block_operation_class,
        &[
            ("alloc", block_operation_alloc as usize),
            ("allocWithZone:", block_operation_alloc_with_zone as usize),
            ("blockOperationWithBlock:", block_operation_with_block as usize),
        ],
    );
    methods(
        block_operation_class,
        &[
            ("retain", block_operation_retain as usize),
            ("release", block_operation_release as usize),
            ("autorelease", block_operation_autorelease as usize),
            ("retainCount", block_operation_retain_count as usize),
            ("dealloc", block_operation_dealloc as usize),
            ("addExecutionBlock:", block_operation_add as usize),
            ("executionBlocks", block_operation_blocks as usize),
            ("main", block_operation_main as usize),
        ],
    );
}

pub(super) fn operation(object: Id) -> &'static mut Operation {
    unsafe {
        let slot = (object + STATE_OFFSET) as *mut *mut Operation;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        &mut **slot
    }
}

pub(super) fn with_state<R>(work: impl FnOnce() -> R) -> R {
    let _guard = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work()
}

/// Calls an overridable boolean query method on an `NSOperation`.
pub(super) fn ask(target: Id, selector: &str) -> bool {
    runtime::send(target, selector, &[]) & 0xFF != 0
}

/// Handles an operation that may have finished, freeing its queue slot and running completion.
///
/// Once `isFinished` returns `YES`, this clears its running slot, wakes waiters, schedules newly
/// ready work across queues, runs any `completionBlock` on a worker thread, and releases the queue's
/// reference.
pub(super) fn finished_now(target: Id) -> bool {
    if !ask(target, "isFinished") {
        return false;
    }
    let first = with_state(|| {
        let state = operation(target);
        let first = !state.done;
        state.done = true;
        // Copy while locked so a concurrent setter cannot dispose the block before it runs.
        let completion = if first && state.completion != 0 {
            block_copy(state.completion as *mut BlockHeader) as usize
        } else {
            0
        };
        first.then_some((state.queue, completion))
    });
    let Some((queue_object, completion)) = first else {
        return true;
    };
    if queue_object != 0 {
        queue::remove_running(queue_object, target);
    }
    drop(STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
    FINISHED.notify_all();
    // Operations waiting on this one as a dependency may be ready now.
    for queue_object in queue::all_queues() {
        queue::schedule(queue_object);
    }
    if completion != 0 {
        // Retain the operation across completion, matching Apple's completion dispatch.
        counted::retain(target);
        std::thread::spawn(move || {
            unsafe { call_block(completion) };
            block_release(completion as *mut BlockHeader);
            counted::release(target);
            counted::dealloc_pending();
        });
    }
    // Release the queue's ownership; callers still inside `-start` or the poller keep their own retain.
    if queue_object != 0 {
        counted::release(target);
    }
    true
}

/// Watches a started operation until its `isFinished` becomes `YES`, retaining it while watched.
pub(super) fn watch(target: Id) {
    counted::retain(target);
    let mut pending = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let start_poller = pending.is_empty();
    pending.push((target, Instant::now() + POLL, POLL));
    drop(pending);
    #[cfg(test)]
    WATCHED.open();
    if start_poller {
        std::thread::spawn(|| loop {
            let next = PENDING
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .map(|(_, at, _)| *at)
                .min();
            let Some(next) = next else { return };
            std::thread::sleep(next.saturating_duration_since(Instant::now()).max(POLL));
            let now = Instant::now();
            let due: Vec<Id> = PENDING
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .iter()
                .filter(|(_, at, _)| *at <= now)
                .map(|(item, _, _)| *item)
                .collect();
            let done: Vec<Id> = due.iter().copied().filter(|&item| finished_now(item)).collect();
            let mut pending = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            pending.retain(|(item, _, _)| !done.contains(item));
            for (item, at, wait) in pending.iter_mut() {
                if due.contains(item) {
                    *wait = (*wait * 2).min(SLOWEST_POLL);
                    *at = now + *wait;
                }
            }
            let empty = pending.is_empty();
            drop(pending);
            done.iter().for_each(|&item| counted::release(item));
            counted::dealloc_pending();
            if empty {
                return;
            }
        });
    }
}

pub(super) fn block_operation(class: Class, block: usize) -> Id {
    let object = alloc_block_operation(class);
    if block != 0 {
        let block = block_copy(block as *mut BlockHeader) as usize;
        with_state(|| operation(object).blocks.push(block));
    }
    object
}

/// `-waitUntilFinished`: blocks until the operation's `isFinished` returns `YES`.
pub(super) extern "C" fn operation_wait(this: Id, _: Sel) {
    loop {
        if ask(this, "isFinished") {
            finished_now(this);
            return;
        }
        let guard = STATE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if operation(this).done {
            return;
        }
        // Release the 32-bit guest lock while waiting so queue threads can run guest code.
        let waited = waiting(|| {
            #[cfg(test)]
            crate::apple::shared::test_gate::about_to_block();
            FINISHED
                .wait_timeout(guard, POLL)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        });
        drop(waited);
    }
}

/// Returns the completion block retained and autoreleased so concurrent replacement stays safe.
pub(super) extern "C" fn operation_completion_block(this: Id, _: Sel) -> usize {
    let block = with_state(|| block_copy(operation(this).completion as *mut BlockHeader) as usize);
    counted::autorelease_block(block)
}

pub(super) extern "C" fn operation_set_completion_block(this: Id, _: Sel, block: usize) {
    let block = if block == 0 {
        0
    } else {
        block_copy(block as *mut BlockHeader) as usize
    };
    let old = with_state(|| std::mem::replace(&mut operation(this).completion, block));
    // Release the replaced block outside the lock because its dispose helper may run game code.
    if old != 0 {
        block_release(old as *mut BlockHeader);
    }
}

/// Changes what the operation is doing; Apple tells of both names, `executing` and `isExecuting`.
fn stepping<R>(target: Id, [plain, asked]: [&str; 2], change: impl FnOnce() -> R) -> R {
    changing(target, plain, || changing(target, asked, change))
}

extern "C" fn operation_init(this: Id, _: Sel) -> Id {
    operation(this);
    this
}

/// Runs `-main` unless cancelled, then transitions `isExecuting`/`isFinished` with KVO notices.
extern "C" fn operation_start(this: Id, _: Sel) {
    let cancelled = with_state(|| {
        let state = operation(this);
        if state.started || state.finished || state.executing {
            return None;
        }
        state.started = true;
        Some(state.cancelled)
    });
    let finish = || {
        with_state(|| {
            let state = operation(this);
            state.executing = false;
            state.finished = true;
        })
    };
    match cancelled {
        None => {
            crate::log!("NSOperation started twice (NSInvalidArgumentException on iOS); ignored");
            return;
        }
        Some(false) => {
            stepping(this, EXECUTING_KEYS, || with_state(|| operation(this).executing = true));
            runtime::send(this, "main", &[]);
            stepping(this, FINISHED_KEYS, || stepping(this, EXECUTING_KEYS, finish));
        }
        Some(true) => stepping(this, FINISHED_KEYS, finish),
    }
    finished_now(this);
}

/// Forwards KVO notifications to observers and reacts to subclass `isFinished`/`isReady` updates.
extern "C" fn operation_did_change(this: Id, _: Sel, key: Id) {
    let key = string::get(key);
    object::did_change(this, &key);
    match key.as_str() {
        "isFinished" => {
            finished_now(this);
        }
        "isReady" => {
            for queue_object in queue::all_queues() {
                queue::schedule(queue_object);
            }
        }
        _ => {}
    }
}

extern "C" fn operation_cancel(this: Id, _: Sel) {
    if with_state(|| operation(this).cancelled) {
        return;
    }
    // A cancelled waiting operation becomes ready immediately so its queue can finish it.
    let first = changing(this, "isReady", || {
        changing(this, "isCancelled", || {
            with_state(|| !std::mem::replace(&mut operation(this).cancelled, true))
        })
    });
    if first {
        for queue_object in queue::all_queues() {
            queue::schedule(queue_object);
        }
    }
}

extern "C" fn operation_is_cancelled(this: Id, _: Sel) -> bool {
    with_state(|| operation(this).cancelled)
}

extern "C" fn operation_is_executing(this: Id, _: Sel) -> bool {
    with_state(|| operation(this).executing)
}

extern "C" fn operation_is_finished(this: Id, _: Sel) -> bool {
    with_state(|| operation(this).finished)
}

/// Reports ready once cancelled or when every dependency's `isFinished` returns `YES`.
/// Remembers which classes of operations say whether they are ready, and how urgent they are, the usual way.
#[derive(Default)]
pub(super) struct PlainClasses(Vec<(Class, bool)>);

impl PlainClasses {
    pub(super) fn has(&mut self, target: Id) -> bool {
        // SAFETY: an operation, as any object, starts with its class.
        let class = unsafe { *(target as *const Class) };
        if let Some(&(_, plain)) = self.0.iter().find(|(known, _)| *known == class) {
            return plain;
        }
        let uses = |name: &str, ours: usize| runtime::imp_for(target, runtime::sel(name)) == Some(ours);
        let plain = uses("isReady", operation_is_ready as usize) && uses("queuePriority", operation_priority as usize);
        self.0.push((class, plain));
        plain
    }
}

/// What a plain operation answers without being asked: its priority if it is ready. The outer `None`: that
/// depends on other operations, so it has to be asked.
pub(super) fn ready_priority(target: Id) -> Option<Option<isize>> {
    with_state(|| {
        let state = operation(target);
        (state.cancelled || state.dependencies.is_empty()).then_some(Some(state.priority))
    })
}

extern "C" fn operation_is_ready(this: Id, _: Sel) -> bool {
    let (cancelled, dependencies) = with_state(|| (operation(this).cancelled, operation(this).dependencies.clone()));
    cancelled || dependencies.iter().all(|&dependency| ask(dependency, "isFinished"))
}

/// Retains `other` and adds it to this operation's dependencies.
extern "C" fn operation_add_dependency(this: Id, _: Sel, other: Id) {
    if other != 0 {
        counted::retain(other);
        with_state(|| operation(this).dependencies.push(other));
    }
}

extern "C" fn operation_remove_dependency(this: Id, _: Sel, other: Id) {
    let removed = with_state(|| {
        let list = &mut operation(this).dependencies;
        let before = list.len();
        list.retain(|&dependency| dependency != other);
        before - list.len()
    });
    (0..removed).for_each(|_| counted::release(other));
    for queue_object in queue::all_queues() {
        queue::schedule(queue_object);
    }
}

extern "C" fn operation_dependencies(this: Id, _: Sel) -> Id {
    let list = with_state(|| operation(this).dependencies.clone());
    collections::array_autoreleased(&list)
}

extern "C" fn operation_priority(this: Id, _: Sel) -> isize {
    with_state(|| operation(this).priority)
}

extern "C" fn operation_set_priority(this: Id, _: Sel, priority: isize) {
    with_state(|| operation(this).priority = priority);
}

extern "C" fn operation_name(this: Id, _: Sel) -> Id {
    with_state(|| operation(this).name)
}

extern "C" fn operation_set_name(this: Id, _: Sel, name: Id) {
    let name = if name == 0 { 0 } else { runtime::send(name, "copy", &[]) };
    with_state(|| operation(this).name = name);
}

fn alloc_block_operation(class: Class) -> Id {
    let object = runtime::alloc_instance(class);
    if BLOCK_OPERATION_CLASS.get().copied() == Some(class) {
        counted::track(object, clean_up_block_operation);
    }
    object
}

fn clean_up_block_operation(object: Id) {
    let owned = with_state(|| {
        let slot = (object + STATE_OFFSET) as *mut *mut Operation;
        let pointer = unsafe { std::mem::replace(&mut *slot, std::ptr::null_mut()) };
        (!pointer.is_null()).then(|| unsafe { Box::from_raw(pointer) })
    });
    if let Some(state) = owned {
        for block in state.blocks {
            block_release(block as *mut BlockHeader);
        }
        if state.completion != 0 {
            block_release(state.completion as *mut BlockHeader);
        }
        for dependency in state.dependencies {
            counted::release(dependency);
        }
    }
    runtime::object_finished(object);
}

extern "C" fn block_operation_alloc(class: Class, _: Sel) -> Id {
    alloc_block_operation(class)
}

extern "C" fn block_operation_alloc_with_zone(class: Class, _: Sel, _zone: usize) -> Id {
    alloc_block_operation(class)
}

extern "C" fn block_operation_retain(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

extern "C" fn block_operation_release(this: Id, _: Sel) {
    counted::root_release(this);
}

extern "C" fn block_operation_autorelease(this: Id, _: Sel) -> Id {
    counted::autorelease(this)
}

extern "C" fn block_operation_retain_count(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(DEFAULT_RETAIN_COUNT)
}

extern "C" fn block_operation_dealloc(this: Id, _: Sel) {
    if !counted::is_tracked(this) {
        clean_up_block_operation(this);
    }
}

extern "C" fn block_operation_with_block(class: Class, _: Sel, block: usize) -> Id {
    counted::autorelease(block_operation(class, block))
}

extern "C" fn block_operation_add(this: Id, _: Sel, block: usize) {
    if block != 0 {
        let block = block_copy(block as *mut BlockHeader) as usize;
        with_state(|| operation(this).blocks.push(block));
    }
}

extern "C" fn block_operation_blocks(this: Id, _: Sel) -> Id {
    let blocks: Vec<Id> = with_state(|| {
        operation(this)
            .blocks
            .iter()
            .map(|&block| counted::autorelease_block(block_copy(block as *mut BlockHeader) as usize))
            .collect()
    });
    collections::array_from(&blocks)
}

/// Runs the block operation's blocks sequentially on the operation's thread.
extern "C" fn block_operation_main(this: Id, _: Sel) {
    let blocks = with_state(|| operation(this).blocks.clone());
    for block in blocks {
        unsafe { call_block(block) };
    }
}

extern "C" fn operation_quality_of_service(this: Id, _: Sel) -> isize {
    with_state(|| operation(this).quality_of_service)
}

extern "C" fn operation_set_quality_of_service(this: Id, _: Sel, quality: isize) {
    with_state(|| operation(this).quality_of_service = quality);
}

extern "C" fn operation_thread_priority(this: Id, _: Sel) -> f64 {
    with_state(|| operation(this).thread_priority)
}

extern "C" fn operation_set_thread_priority(this: Id, _: Sel, priority: f64) {
    with_state(|| operation(this).thread_priority = priority.clamp(0.0, 1.0));
}
