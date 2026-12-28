//! Dispatch queue scheduling: serial and concurrent order, barriers, targets, and suspension.
//!
//! Used by `super::{dispatch, queue_records, queue_context, queue_functions, mach_tests, register}`,
//! `crate::apple_system::{groups, timers, sources}`, and the unavailable services. Uses `super::blocks`
//! for blocks, `super::dispatch::WORKERS` for threads, `super::queue_records` for what each queue is,
//! `super::queue_context` for the running frame, `super::sync_turns` for waiting callers, and the run loop for main-queue work.
//!
//! Main parts, in order: job and queue state types, suspension and target registries, `register`,
//! public/crate dispatch queue entry points, and private scheduling and holding helpers.

use super::blocks::{block_copy, block_release, call_block, BlockHeader};
use super::dispatch::WORKERS;
use super::queue_context::{self, Frame};
use super::queue_records::{self, main_queue};
use super::sync_turns::Turn;
use super::{dispatch_blocks, queue_functions};
use crate::apple::shared::counted;
use crate::apple_system::sources;
use crate::loader::symbols::Registry;
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

const MAX_TARGET_CHAIN_DEPTH: usize = 32;

/// A block to run, the queue it was sent to, who waits for it, and its place in sending order.
struct Job {
    block: usize,
    sent_to: usize,
    /// Set when the sender waits and runs the block itself.
    turn: Option<Arc<Turn>>,
    order: u64,
    barrier: bool,
    /// The sender's frames when it waits for the block: it still holds those queues.
    inherited: Vec<Frame>,
    /// Keeps the queue alive until the block ran.
    _queue: QueueHold,
}

/// One reference to a queue, given back when dropped.
struct QueueHold(usize);

impl Drop for QueueHold {
    fn drop(&mut self) {
        counted::release(self.0);
    }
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
    /// `dispatch_queue_set_width`: most ordinary blocks at once (0: no limit).
    width: usize,
    /// Sequence numbers of barriers temporarily parked in `SUSPENSIONS` due to a suspended target.
    parked_barriers: Vec<u64>,
    /// Sequence numbers of ordinary blocks popped or parked so barriers cannot overtake them.
    parked_readers: Vec<u64>,
    waiting: VecDeque<Job>,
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
    /// The serial queue whose worker this thread is (0 means none).
    static CURRENT_RUNNER: Cell<usize> = const { Cell::new(0) };
}

/// Registers the functions that put blocks on queues and change their targets.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_get_current_queue", dispatch_get_current_queue as usize);
    registry.function("dispatch_async", dispatch_async as usize);
    registry.function("dispatch_sync", dispatch_sync as usize);
    registry.function("dispatch_async_and_wait", dispatch_sync as usize);
    registry.function("dispatch_barrier_async", dispatch_barrier_async as usize);
    registry.function("dispatch_barrier_sync", dispatch_barrier_sync as usize);
    registry.function("dispatch_barrier_async_and_wait", dispatch_barrier_sync as usize);
    registry.function("dispatch_apply", queue_functions::dispatch_apply as usize);
    registry.function("dispatch_set_target_queue", dispatch_set_target_queue as usize);
}

/// Gives a new queue object its serial or concurrent scheduling state.
pub(super) fn add_queue(queue: usize, concurrent: bool) {
    if concurrent {
        let state: &'static ConcurrentQueue = Box::leak(Box::new(ConcurrentQueue {
            state: Mutex::new(ConcurrentState::default()),
        }));
        CONCURRENT_QUEUES
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .insert(queue, state);
    } else {
        let state: &'static SerialQueue = Box::leak(Box::new(SerialQueue {
            jobs: Mutex::new(Jobs::default()),
        }));
        SERIAL_QUEUES
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .insert(queue, state);
    }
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
        submit_and_wait(queue, runner, block, true);
    } else {
        dispatch_sync(queue, block);
    }
}

/// Enqueues a block already copied for the queue; the queue releases it once it has run.
pub(crate) fn send_copied(queue: usize, copy: usize) {
    submit(make_job(copy, queue, None, dispatch_blocks::is_barrier(copy)));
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
    queue_context::current_queue()
}

/// Runs `block` on `queue`'s turn and waits until it finishes.
pub(super) extern "C" fn dispatch_sync(queue: usize, block: usize) {
    let barrier = dispatch_blocks::is_barrier(block);
    let inline = || run_as(queue, block, barrier);
    let runner = runs_on(queue);
    if runner == main_queue() {
        if crate::apple::core_data::run_loop::is_main_thread() {
            return inline();
        }
        submit_and_wait(queue, runner, block, barrier);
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
        submit_and_wait(queue, runner, block, barrier);
    } else if concurrent_queue(runner).is_some() {
        submit_and_wait(queue, runner, block, barrier);
    } else {
        let turn = Arc::new(Turn::new());
        match try_hold(make_job(block, queue, Some(turn.clone()), barrier), runner) {
            None => turn.wait(inline),
            Some(_) => inline(),
        }
    }
}

/// Queues `block` and runs it on this thread when its turn comes (the main queue runs it itself).
fn submit_and_wait(queue: usize, runner: usize, block: usize, barrier: bool) {
    let turn = Arc::new(Turn::new());
    submit(make_job(block, queue, Some(turn.clone()), barrier));
    turn.wait(|| {
        let before = CURRENT_RUNNER.with(Cell::get);
        if serial_queue(runner).is_some() {
            CURRENT_RUNNER.with(|cell| cell.set(runner));
        }
        run_as(queue, block, barrier);
        CURRENT_RUNNER.with(|cell| cell.set(before));
    });
}

/// Retargets a dispatch queue or source; a null target restores the default global queue.
pub(super) extern "C" fn dispatch_set_target_queue(object: usize, queue: usize) {
    if object == 0 || object == main_queue() || object == queue || queue_records::is_global(object) {
        return;
    }
    if sources::retarget(object, queue) {
        return;
    }
    counted::retain(queue);
    let old = {
        let mut targets = TARGETS.lock().unwrap();
        let targets = targets.get_or_insert_with(Default::default);
        if queue == 0 {
            targets.remove(&object)
        } else {
            targets.insert(object, queue)
        }
    };
    counted::release(old.unwrap_or(0));
}

/// Gives back the reference a queue that is going away holds on its target.
pub(super) fn release_target(queue: usize) {
    counted::release(target_of(queue).unwrap_or(0));
}

/// `queue` followed by its targets.
pub(super) fn target_chain(queue: usize) -> Vec<usize> {
    let mut chain = vec![queue];
    while chain.len() < MAX_TARGET_CHAIN_DEPTH {
        match target_of(chain[chain.len() - 1]) {
            Some(target) => chain.push(target),
            None => break,
        }
    }
    chain
}

/// Whether blocks sent to `queue` run one at a time.
pub(super) fn is_serial(queue: usize) -> bool {
    let runner = runs_on(queue);
    runner == main_queue() || serial_queue(runner).is_some()
}

/// Whether `queue` is a concurrent queue the game made.
pub(super) fn is_concurrent(queue: usize) -> bool {
    concurrent_queue(queue).is_some()
}

/// The width of a concurrent queue the game made (`None` when it has no limit or is no such queue).
pub(super) fn width_of(queue: usize) -> Option<usize> {
    let width = concurrent_queue(queue)?.state.lock().unwrap().width;
    (width > 0).then_some(width)
}

/// Sets the width of a concurrent queue the game made; false for any other object.
pub(super) fn set_width(queue: usize, width: usize) -> bool {
    let Some(state) = concurrent_queue(queue) else {
        return false;
    };
    let mut inner = state.state.lock().unwrap();
    inner.width = width;
    drain_concurrent(queue, state, inner);
    true
}

#[cfg(feature = "own_tests")]
pub(super) fn waiting_job_count(queue: usize) -> usize {
    serial_queue(queue).unwrap().jobs.lock().unwrap().waiting.len()
}

#[cfg(feature = "own_tests")]
pub(super) fn suspended_queue_count() -> usize {
    ANY_SUSPENDED.load(Ordering::SeqCst)
}

#[cfg(feature = "own_tests")]
pub(super) fn held_job_count(queue: usize) -> usize {
    let suspensions = SUSPENSIONS.lock().unwrap();
    suspensions
        .as_ref()
        .and_then(|suspensions| suspensions.held.get(&queue))
        .map_or(0, VecDeque::len)
}

pub(super) fn target_of(queue: usize) -> Option<usize> {
    TARGETS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|table| table.get(&queue))
        .copied()
}

fn make_job(block: usize, sent_to: usize, turn: Option<Arc<Turn>>, barrier: bool) -> Job {
    counted::retain(sent_to);
    let inherited = if turn.is_some() {
        queue_context::frames()
    } else {
        Vec::new()
    };
    Job {
        block,
        sent_to,
        turn,
        order: next_order(),
        barrier,
        inherited,
        _queue: QueueHold(sent_to),
    }
}

/// Runs a job; sync blocks belong to the caller, while async blocks are released once done.
///
/// A waiting caller runs its block on its own thread; only the main queue runs one for it.
fn run_job(work: Job, on_main_queue: bool) {
    if let Some(turn) = &work.turn {
        if !on_main_queue {
            return turn.call();
        }
    }
    let pool = queue_records::record(work.sent_to)
        .is_some_and(|record| record.pool_per_block)
        .then(counted::pool_mark);
    queue_context::with_frames(work.inherited, || run_as(work.sent_to, work.block, work.barrier));
    if let Some(mark) = pool {
        counted::pool_drain(mark);
    }
    match work.turn {
        Some(turn) => turn.finish(),
        None => block_release(work.block as *mut BlockHeader),
    }
    counted::end_now();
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
        if state.barrier_running || (state.width > 0 && state.active >= state.width) {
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
                run_job(work, false);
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

/// Runs `block` while this thread counts as running `queue`.
fn run_as(queue: usize, block: usize, barrier: bool) {
    queue_context::within(Frame { queue, barrier }, || unsafe { call_block(block) });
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
                run_job(work, false);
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
                run_job(work, true);
            }
        })));
    } else if let Some(state) = serial_queue(runner) {
        enqueue(runner, state, work);
    } else if let Some(state) = concurrent_queue(runner) {
        enqueue_concurrent(runner, state, work);
    } else {
        WORKERS.run(Box::new(move || {
            if let Some(work) = try_hold(work, runner) {
                run_job(work, false);
            }
        }));
    }
}
