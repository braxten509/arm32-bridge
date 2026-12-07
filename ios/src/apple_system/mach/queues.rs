//! Grand Central Dispatch queues: main, global, serial, concurrent, targeting, and suspension.
//!
//! Used by `super::{dispatch, mach_tests, register}`, `crate::apple_system::{groups, timers}`,
//! and `crate::fw/unavailable`. Uses `super::blocks` for copying and running blocks,
//! `super::dispatch::WORKERS` for background execution, `crate::apple::core_data::run_loop` for main-queue work,
//! and `crate::apple_system::timers` when retargeting timer sources.
//!
//! Main parts, in order: queue constants and state types, global queue and suspension registries,
//! `register`, public/crate dispatch queue entry points, and private scheduling and holding helpers.

use super::blocks::{block_copy, block_release, call_block, BlockHeader};
use super::dispatch::WORKERS;
use crate::apple_system::timers;
use crate::loader::symbols::{leak, Registry};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

const QUEUE_OBJECT_WORDS: usize = 16;
const GLOBAL_QUEUE_COUNT: usize = 8;
const DISPATCH_QUEUE_OVERCOMMIT: u64 = 2;
const PRIORITY_HIGH: i64 = 2;
const PRIORITY_DEFAULT: i64 = 0;
const PRIORITY_LOW: i64 = -2;
const PRIORITY_BACKGROUND: i64 = -32768;
const MAX_TARGET_CHAIN_DEPTH: usize = 32;

type DoneSignal = Arc<(Mutex<bool>, Condvar)>;

/// A block to run, the queue it was sent to, who waits for it, and its place in sending order.
struct Job {
    block: usize,
    sent_to: usize,
    done: Option<DoneSignal>,
    order: u64,
    barrier: bool,
}

struct SerialQueue {
    jobs: Mutex<Jobs>,
}

struct ConcurrentQueue {
    state: Mutex<ConcurrentState>,
}

#[derive(Default)]
struct ConcurrentState {
    active: usize,
    barrier_running: bool,
    /// `dispatch_suspend` count: no queued block or barrier starts while above 0.
    suspended: u32,
    /// Sequence numbers of barriers temporarily parked in `SUSPENSIONS` due to a suspended target.
    parked_barriers: Vec<u64>,
    /// Sequence numbers of ordinary blocks popped or parked so barriers cannot overtake them.
    parked_readers: Vec<u64>,
    waiting: VecDeque<Job>,
}

#[repr(C)]
struct ApplyBlock {
    header: BlockHeader,
    iterations: usize,
    inner_block: usize,
}

#[derive(Default)]
struct Jobs {
    waiting: VecDeque<Job>,
    /// A worker thread is running the queue's blocks.
    running: bool,
    /// `dispatch_suspend` count: no new block starts while above 0.
    suspended: u32,
}

#[derive(Default)]
struct Suspensions {
    /// Concurrent queues the game made and their suspension counts.
    concurrent: HashMap<usize, u32>,
    /// Blocks held back, keyed by the suspended queue holding them, in sending order.
    held: HashMap<usize, VecDeque<Job>>,
}

static MAIN_QUEUE_OBJECT: OnceLock<usize> = OnceLock::new();
/// The global queues: HIGH, DEFAULT, LOW, BACKGROUND, each plain and overcommit.
static GLOBAL_QUEUE_OBJECTS: OnceLock<[usize; GLOBAL_QUEUE_COUNT]> = OnceLock::new();
static NEXT_ORDER: AtomicU64 = AtomicU64::new(0);
static SERIAL_QUEUES: Mutex<Option<HashMap<usize, &'static SerialQueue>>> = Mutex::new(None);
static CONCURRENT_QUEUES: Mutex<Option<HashMap<usize, &'static ConcurrentQueue>>> = Mutex::new(None);
/// Taken around every suspension change, holding, and release.
static SUSPENSIONS: Mutex<Option<Suspensions>> = Mutex::new(None);
/// How many queues are suspended now: zero lets blocks skip the suspension lock.
static ANY_SUSPENDED: AtomicUsize = AtomicUsize::new(0);
/// Maps each queue to its target queue.
static TARGETS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

thread_local! {
    static CURRENT_QUEUE: Cell<usize> = const { Cell::new(0) };
    /// The serial queue whose worker this thread is (0 means none).
    static CURRENT_RUNNER: Cell<usize> = const { Cell::new(0) };
}

/// Registers dispatch queue functions and `_dispatch_main_q`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_get_global_queue", dispatch_get_global_queue as usize);
    registry.function("dispatch_get_current_queue", dispatch_get_current_queue as usize);
    registry.function("dispatch_queue_create", dispatch_queue_create as usize);
    registry.function("dispatch_async", dispatch_async as usize);
    registry.function("dispatch_sync", dispatch_sync as usize);
    registry.function("dispatch_barrier_async", dispatch_barrier_async as usize);
    registry.function("dispatch_barrier_sync", dispatch_barrier_sync as usize);
    registry.function("dispatch_apply", dispatch_apply as usize);
    registry.function("dispatch_release", dispatch_noop as usize);
    registry.function("dispatch_retain", dispatch_noop as usize);
    registry.function("dispatch_set_target_queue", dispatch_set_target_queue as usize);
    registry.data("_dispatch_main_q", main_queue());
}

/// Returns the global queue for a priority and `DISPATCH_QUEUE_OVERCOMMIT`, or NULL if unknown.
pub(crate) extern "C" fn dispatch_get_global_queue(priority: i64, flags: u64) -> usize {
    let index = match priority {
        PRIORITY_HIGH => 0,
        PRIORITY_DEFAULT => 1,
        PRIORITY_LOW => 2,
        PRIORITY_BACKGROUND => 3,
        _ => return 0,
    };
    if flags & !DISPATCH_QUEUE_OVERCOMMIT != 0 {
        return 0;
    }
    let queues = GLOBAL_QUEUE_OBJECTS.get_or_init(|| std::array::from_fn(|_| leak([0usize; QUEUE_OBJECT_WORDS])));
    queues[index * 2 + usize::from(flags & DISPATCH_QUEUE_OVERCOMMIT != 0)]
}

/// Creates a serial queue when `attributes` is 0, or a concurrent queue otherwise.
pub(crate) extern "C" fn dispatch_queue_create(_label: usize, attributes: usize) -> usize {
    let queue = leak([0usize; QUEUE_OBJECT_WORDS]);
    if attributes == 0 {
        let state: &'static SerialQueue = Box::leak(Box::new(SerialQueue {
            jobs: Mutex::new(Jobs::default()),
        }));
        SERIAL_QUEUES
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .insert(queue, state);
    } else {
        let state: &'static ConcurrentQueue = Box::leak(Box::new(ConcurrentQueue {
            state: Mutex::new(ConcurrentState::default()),
        }));
        CONCURRENT_QUEUES
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .insert(queue, state);
    }
    queue
}

/// Copies `block` and enqueues it on `queue`; the queue releases its copy after running it.
pub(crate) extern "C" fn dispatch_async(queue: usize, block: usize) {
    send_copied(queue, block_copy(block as *mut BlockHeader) as usize);
}

/// Runs `block` asynchronously as a barrier on private concurrent queues (else like `dispatch_async`).
pub(crate) extern "C" fn dispatch_barrier_async(queue: usize, block: usize) {
    let copy = block_copy(block as *mut BlockHeader) as usize;
    submit(make_job(copy, queue, None, true));
}

/// Runs `block` synchronously as a barrier on private concurrent queues (else like `dispatch_sync`).
pub(crate) extern "C" fn dispatch_barrier_sync(queue: usize, block: usize) {
    let runner = runs_on(queue);
    if concurrent_queue(runner).is_some() {
        let done: DoneSignal = Arc::new((Mutex::new(false), Condvar::new()));
        submit(make_job(block, queue, Some(done.clone()), true));
        wait_for(&done);
    } else {
        dispatch_sync(queue, block);
    }
}

/// Invokes `block(index)` for `index` in `0..iterations` via `queue`'s scheduler and waits.
pub(crate) extern "C" fn dispatch_apply(iterations: usize, queue: usize, block: usize) {
    if iterations == 0 || block == 0 {
        return;
    }
    extern "C" fn invoke_apply(wrapper: *const ApplyBlock) {
        let (iterations, inner) = unsafe { ((*wrapper).iterations, (*wrapper).inner_block) };
        let invoke: extern "C" fn(usize, usize) =
            unsafe { std::mem::transmute((*(inner as *const BlockHeader)).invoke) };
        for index in 0..iterations {
            invoke(inner, index);
        }
    }
    static DESCRIPTOR: [usize; 4] = [0, std::mem::size_of::<ApplyBlock>(), 0, 0];
    let wrapper = ApplyBlock {
        header: BlockHeader {
            isa: 0,
            flags: 0,
            reserved: 0,
            invoke: invoke_apply as usize,
            descriptor: &DESCRIPTOR,
        },
        iterations,
        inner_block: block,
    };
    dispatch_sync(queue, &wrapper as *const ApplyBlock as usize);
}

/// Enqueues a block already copied for the queue; the queue releases it once it has run.
pub(crate) fn send_copied(queue: usize, copy: usize) {
    submit(make_job(copy, queue, None, false));
}

/// Suspends a queue created by the game, returning `false` for main, global, or unknown queues.
pub(crate) fn suspend_queue(queue: usize) -> bool {
    let mut suspensions = SUSPENSIONS.lock().unwrap();
    let suspensions = suspensions.get_or_insert_with(Default::default);
    let count = if let Some(state) = serial_queue(queue) {
        let mut jobs = state.jobs.lock().unwrap();
        jobs.suspended += 1;
        jobs.suspended
    } else if let Some(state) = concurrent_queue(queue) {
        let mut inner = state.state.lock().unwrap();
        inner.suspended += 1;
        inner.suspended
    } else {
        match suspensions.concurrent.get_mut(&queue) {
            Some(count) => {
                *count += 1;
                *count
            }
            None => return false,
        }
    };
    if count == 1 {
        ANY_SUSPENDED.fetch_add(1, Ordering::SeqCst);
    }
    true
}

/// Resumes a suspended game queue, sending held blocks on before releasing the lock.
pub(crate) fn resume_queue(queue: usize) -> bool {
    let mut suspensions = SUSPENSIONS.lock().unwrap();
    let suspensions = suspensions.get_or_insert_with(Default::default);
    let still_suspended = if let Some(state) = serial_queue(queue) {
        let mut jobs = state.jobs.lock().unwrap();
        if jobs.suspended == 0 {
            crate::log!("dispatch_resume on a queue that wasn't suspended; ignored");
            return true;
        }
        jobs.suspended -= 1;
        jobs.suspended > 0
    } else if let Some(state) = concurrent_queue(queue) {
        let mut inner = state.state.lock().unwrap();
        if inner.suspended == 0 {
            crate::log!("dispatch_resume on a queue that wasn't suspended; ignored");
            return true;
        }
        inner.suspended -= 1;
        inner.suspended > 0
    } else {
        match suspensions.concurrent.get_mut(&queue) {
            None => return false,
            Some(0) => {
                crate::log!("dispatch_resume on a queue that wasn't suspended; ignored");
                return true;
            }
            Some(count) => {
                *count -= 1;
                *count > 0
            }
        }
    };
    if still_suspended {
        return true;
    }
    for held_job in suspensions.held.remove(&queue).unwrap_or_default() {
        submit_with(Some(&mut *suspensions), held_job);
    }
    if let Some(state) = serial_queue(queue) {
        start_worker(queue, state, state.jobs.lock().unwrap());
    } else if let Some(state) = concurrent_queue(queue) {
        drain_concurrent(queue, state, state.state.lock().unwrap());
    }
    ANY_SUSPENDED.fetch_sub(1, Ordering::SeqCst);
    true
}

/// Returns the next monotonic sequence number shared across queue jobs and `dispatch_after`.
pub(super) fn next_order() -> u64 {
    NEXT_ORDER.fetch_add(1, Ordering::Relaxed)
}

pub(super) extern "C" fn dispatch_get_current_queue() -> usize {
    let current = CURRENT_QUEUE.with(|cell| cell.get());
    if current != 0 {
        current
    } else if crate::apple::core_data::run_loop::is_main_thread() {
        main_queue()
    } else {
        dispatch_get_global_queue(PRIORITY_DEFAULT, 0)
    }
}

/// Runs `block` on `queue`'s turn and waits until it finishes.
pub(super) extern "C" fn dispatch_sync(queue: usize, block: usize) {
    let inline = || run_as(queue, block);
    let runner = runs_on(queue);
    let done: DoneSignal = Arc::new((Mutex::new(false), Condvar::new()));
    if runner == main_queue() {
        if crate::apple::core_data::run_loop::is_main_thread() {
            return inline();
        }
        submit(make_job(block, queue, Some(done.clone()), false));
        wait_for(&done);
    } else if let Some(state) = serial_queue(runner) {
        if CURRENT_RUNNER.with(|cell| cell.get()) == runner {
            // On Apple this waits forever; running it here keeps the game going.
            crate::log!("dispatch_sync onto the queue already running; ran it directly");
            return inline();
        }
        // An idle queue runs on the caller's thread, holding the queue so later blocks wait.
        // Checked under SUSPENSIONS so no queue along the target chain suspends in between.
        let suspensions = SUSPENSIONS.lock().unwrap();
        if ANY_SUSPENDED.load(Ordering::SeqCst) == 0 {
            let mut jobs = state.jobs.lock().unwrap();
            if !jobs.running && jobs.suspended == 0 && jobs.waiting.is_empty() {
                jobs.running = true;
                drop(jobs);
                drop(suspensions);
                let before = CURRENT_RUNNER.with(|cell| cell.replace(runner));
                inline();
                CURRENT_RUNNER.with(|cell| cell.set(before));
                let mut jobs = state.jobs.lock().unwrap();
                jobs.running = false;
                return start_worker(runner, state, jobs);
            }
        }
        drop(suspensions);
        submit(make_job(block, queue, Some(done.clone()), false));
        wait_for(&done);
    } else if concurrent_queue(runner).is_some() {
        submit(make_job(block, queue, Some(done.clone()), false));
        wait_for(&done);
    } else {
        match try_hold(make_job(block, queue, Some(done.clone()), false), runner) {
            None => wait_for(&done),
            Some(_) => inline(),
        }
    }
}

/// Retargets a dispatch queue or timer source; a null target restores the default global queue.
pub(super) extern "C" fn dispatch_set_target_queue(object: usize, queue: usize) {
    if object == 0 || object == main_queue() || object == queue {
        return;
    }
    if timers::retarget(object, queue) {
        return;
    }
    let mut targets = TARGETS.lock().unwrap();
    let targets = targets.get_or_insert_with(Default::default);
    if queue == 0 {
        targets.remove(&object);
    } else {
        targets.insert(object, queue);
    }
}

#[cfg(test)]
pub(super) fn waiting_job_count(queue: usize) -> usize {
    serial_queue(queue).unwrap().jobs.lock().unwrap().waiting.len()
}

#[cfg(test)]
pub(super) fn suspended_queue_count() -> usize {
    ANY_SUSPENDED.load(Ordering::SeqCst)
}

fn main_queue() -> usize {
    *MAIN_QUEUE_OBJECT.get_or_init(|| leak([0usize; QUEUE_OBJECT_WORDS]))
}

fn make_job(block: usize, sent_to: usize, done: Option<DoneSignal>, barrier: bool) -> Job {
    Job {
        block,
        sent_to,
        done,
        order: next_order(),
        barrier,
    }
}

/// Runs a job; sync blocks belong to the caller, while async blocks are released once done.
fn run_job(work: Job) {
    run_as(work.sent_to, work.block);
    match work.done {
        Some(done) => mark_done(&done),
        None => block_release(work.block as *mut BlockHeader),
    }
}

fn serial_queue(queue: usize) -> Option<&'static SerialQueue> {
    SERIAL_QUEUES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|queues| queues.get(&queue).copied())
}

fn concurrent_queue(queue: usize) -> Option<&'static ConcurrentQueue> {
    CONCURRENT_QUEUES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|queues| queues.get(&queue).copied())
}

fn enqueue_concurrent(runner: usize, queue: &'static ConcurrentQueue, work: Job) {
    let mut state = queue.state.lock().unwrap();
    if work.barrier {
        if let Some(position) = state.parked_barriers.iter().position(|&order| order == work.order) {
            state.parked_barriers.swap_remove(position);
        }
    } else if let Some(position) = state.parked_readers.iter().position(|&order| order == work.order) {
        state.parked_readers.swap_remove(position);
    }
    let place = state.waiting.partition_point(|other| other.order <= work.order);
    state.waiting.insert(place, work);
    drain_concurrent(runner, queue, state);
}

fn drain_concurrent(runner: usize, queue: &'static ConcurrentQueue, mut state: MutexGuard<'_, ConcurrentState>) {
    if state.suspended > 0 {
        return;
    }
    let mut ready = Vec::new();
    while let Some(front) = state.waiting.front() {
        if state.parked_barriers.iter().any(|&order| order < front.order) {
            break;
        }
        if front.barrier {
            if state.active > 0
                || state.barrier_running
                || state.parked_readers.iter().any(|&order| order < front.order)
            {
                break;
            }
            let job = state.waiting.pop_front().unwrap();
            state.barrier_running = true;
            state.parked_barriers.push(job.order);
            ready.push(job);
            break;
        }
        if state.barrier_running {
            break;
        }
        let job = state.waiting.pop_front().unwrap();
        state.active += 1;
        state.parked_readers.push(job.order);
        ready.push(job);
    }
    drop(state);
    for work in ready {
        let is_barrier = work.barrier;
        let work_order = work.order;
        WORKERS.run(Box::new(move || {
            let ran = if let Some(work) = try_hold(work, runner) {
                run_job(work);
                true
            } else {
                false
            };
            let mut state = queue.state.lock().unwrap();
            if is_barrier {
                if ran {
                    if let Some(position) = state.parked_barriers.iter().position(|&order| order == work_order) {
                        state.parked_barriers.swap_remove(position);
                    }
                }
                state.barrier_running = false;
            } else {
                if ran {
                    if let Some(position) = state.parked_readers.iter().position(|&order| order == work_order) {
                        state.parked_readers.swap_remove(position);
                    }
                }
                state.active = state.active.saturating_sub(1);
            }
            drain_concurrent(runner, queue, state);
        }));
    }
}

/// Returns the last serial or main queue along `queue`'s target chain, or `queue` itself.
fn runs_on(queue: usize) -> usize {
    let targets = TARGETS.lock().unwrap();
    let mut current = queue;
    for _ in 0..MAX_TARGET_CHAIN_DEPTH {
        match targets.as_ref().and_then(|table| table.get(&current)).copied() {
            Some(target) if target == main_queue() || serial_queue(target).is_some() => current = target,
            _ => break,
        }
    }
    current
}

/// Runs `block` while reporting `queue` from `dispatch_get_current_queue`.
fn run_as(queue: usize, block: usize) {
    let before = CURRENT_QUEUE.with(|cell| cell.replace(queue));
    unsafe { call_block(block) };
    CURRENT_QUEUE.with(|cell| cell.set(before));
}

fn mark_done(done: &(Mutex<bool>, Condvar)) {
    *done.0.lock().unwrap() = true;
    done.1.notify_all();
}

fn wait_for(done: &(Mutex<bool>, Condvar)) {
    let mut finished = done.0.lock().unwrap();
    while !*finished {
        finished = done.1.wait(finished).unwrap();
    }
}

fn enqueue(queue: usize, state: &'static SerialQueue, work: Job) {
    let mut jobs = state.jobs.lock().unwrap();
    jobs.waiting.push_back(work);
    start_worker(queue, state, jobs);
}

/// Starts a serial queue's worker unless one is already running, suspended, or out of work.
fn start_worker(queue: usize, state: &'static SerialQueue, mut jobs: MutexGuard<'_, Jobs>) {
    if jobs.running || jobs.suspended > 0 || jobs.waiting.is_empty() {
        return;
    }
    jobs.running = true;
    drop(jobs);
    WORKERS.run(Box::new(move || {
        CURRENT_RUNNER.with(|cell| cell.set(queue));
        loop {
            let work = {
                let mut jobs = state.jobs.lock().unwrap();
                let next = if jobs.suspended == 0 {
                    jobs.waiting.pop_front()
                } else {
                    None
                };
                match next {
                    Some(work) => work,
                    None => {
                        jobs.running = false;
                        break;
                    }
                }
            };
            if let Some(work) = try_hold(work, queue) {
                run_job(work);
            }
        }
        // The pool thread may serve another queue next.
        CURRENT_RUNNER.with(|cell| cell.set(0));
    }));
}

fn is_suspended(suspensions: &Suspensions, queue: usize) -> bool {
    if let Some(state) = serial_queue(queue) {
        state.jobs.lock().unwrap().suspended > 0
    } else if let Some(state) = concurrent_queue(queue) {
        state.state.lock().unwrap().suspended > 0
    } else {
        suspensions.concurrent.get(&queue).is_some_and(|&count| count > 0)
    }
}

/// Holds a job if any queue along its target chain is suspended; returns `Some` if it may run.
///
/// A serial runner's own suspension is handled by its worker loop, so only other queues in the
/// target chain park jobs in `SUSPENSIONS`.
fn try_hold(work: Job, runner: usize) -> Option<Job> {
    if ANY_SUSPENDED.load(Ordering::SeqCst) == 0 {
        return Some(work);
    }
    let mut suspensions = SUSPENSIONS.lock().unwrap();
    try_hold_locked(suspensions.get_or_insert_with(Default::default), work, runner)
}

fn try_hold_locked(suspensions: &mut Suspensions, work: Job, runner: usize) -> Option<Job> {
    let mut current = work.sent_to;
    for _ in 0..MAX_TARGET_CHAIN_DEPTH {
        let own_worker_keeps_it =
            current == runner && (serial_queue(current).is_some() || concurrent_queue(current).is_some());
        if !own_worker_keeps_it && is_suspended(suspensions, current) {
            let held = suspensions.held.entry(current).or_default();
            let place = held.partition_point(|other| other.order <= work.order);
            held.insert(place, work);
            return None;
        }
        match TARGETS
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|table| table.get(&current))
            .copied()
        {
            Some(target) => current = target,
            None => break,
        }
    }
    Some(work)
}

fn submit(work: Job) {
    submit_with(None, work);
}

fn submit_with(locked: Option<&mut Suspensions>, work: Job) {
    let queue = work.sent_to;
    let runner = runs_on(queue);
    let work = match locked {
        Some(suspensions) => try_hold_locked(suspensions, work, runner),
        None => try_hold(work, runner),
    };
    let Some(work) = work else { return };
    if runner == main_queue() {
        crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Queue(Box::new(move || {
            if let Some(work) = try_hold(work, runner) {
                run_job(work);
            }
        })));
    } else if let Some(state) = serial_queue(runner) {
        enqueue(runner, state, work);
    } else if let Some(state) = concurrent_queue(runner) {
        enqueue_concurrent(runner, state, work);
    } else {
        WORKERS.run(Box::new(move || {
            if let Some(work) = try_hold(work, runner) {
                run_job(work);
            }
        }));
    }
}

extern "C" fn dispatch_noop(_object: usize) {}
