//! Dispatch worker pool, `dispatch_once`, `dispatch_after`, semaphores, and `dispatch_time`.
//!
//! Used by `super::{queues, mach_tests, register}` and `crate::apple_system::groups`. Uses
//! `super::blocks` to copy and invoke blocks, `super::kernel` for clocks and deadlines,
//! `super::queues` to submit due blocks, and `crate::apple::shared::counted` to drain worker autorelease pools.
//!
//! Main parts, in order: timeout and worker constants, `Workers` thread pool and `Semaphore`
//! types, `register`, public/super dispatch helpers, and private `dispatch_once` and timer loops.

use super::blocks::{block_copy, call_block, BlockHeader};
use super::kernel::{deadline_nanos, is_continuous, later_continuous, now_nanos, wall_time};
use super::queues::{next_order, send_copied};
use crate::apple::shared::counted;
use crate::loader::symbols::{leak, Registry};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, Once};
use std::time::Duration;

/// What a timed-out dispatch wait answers (Apple's `KERN_OPERATION_TIMED_OUT`).
pub(crate) const TIMED_OUT: i64 = 49;

/// How long an idle worker thread waits for another job before exiting.
const WORKER_IDLE: Duration = Duration::from_secs(10);
const ONCE_NOT_STARTED: i64 = 0;
const ONCE_RUNNING: i64 = 1;
const ONCE_DONE: i64 = !0;

/// Reusable background thread pool backing Grand Central Dispatch queues.
///
/// A submitted job goes to an idle worker thread when one is waiting; a new thread starts only
/// when all existing workers are busy, and idle threads exit after `WORKER_IDLE`.
pub(crate) struct Workers {
    state: Mutex<WorkerState>,
    wake: Condvar,
    started: AtomicUsize,
    /// Told each time a thread starts waiting for a job.
    #[cfg(feature = "own_tests")]
    went_idle: Condvar,
}

struct WorkerState {
    jobs: VecDeque<Box<dyn FnOnce() + Send>>,
    /// Threads currently waiting for a job.
    idle: usize,
}

struct Semaphore {
    /// Holds `(signals_available, threads_waiting)`.
    count: Mutex<(i64, i64)>,
    wake: Condvar,
}

/// The shared thread pool that dispatch queues run their jobs on.
pub(super) static WORKERS: Workers = Workers::new();

static ONCE_WAIT: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// `dispatch_after` entries ordered soonest first: `(deadline, order, queue, copied_block)`.
static AFTER: (Mutex<BinaryHeap<Reverse<(u64, u64, usize, usize)>>>, Condvar) =
    (Mutex::new(BinaryHeap::new()), Condvar::new());

impl Workers {
    pub(crate) const fn new() -> Self {
        Workers {
            state: Mutex::new(WorkerState {
                jobs: VecDeque::new(),
                idle: 0,
            }),
            wake: Condvar::new(),
            started: AtomicUsize::new(0),
            #[cfg(feature = "own_tests")]
            went_idle: Condvar::new(),
        }
    }

    /// Runs `work` on one of the pool's threads.
    pub(crate) fn run(&'static self, work: Box<dyn FnOnce() + Send>) {
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.jobs.push_back(work);
        if state.jobs.len() <= state.idle {
            self.wake.notify_one();
            return;
        }
        drop(state);
        self.started.fetch_add(1, Ordering::SeqCst);
        std::thread::Builder::new()
            .name("dispatch".into())
            .spawn(move || self.serve())
            .expect("a dispatch thread");
    }

    /// How many threads the pool has started so far.
    #[cfg(feature = "own_tests")]
    pub(crate) fn started(&self) -> usize {
        self.started.load(Ordering::SeqCst)
    }

    /// Waits until one thread waits for work, none is queued, and `done` is true.
    #[cfg(feature = "own_tests")]
    pub(crate) fn wait_until_idle(&self, done: impl Fn() -> bool) {
        let state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let (state, limit) = self
            .went_idle
            .wait_timeout_while(state, crate::apple::shared::test_gate::HANG_LIMIT, |state| {
                state.idle != 1 || !state.jobs.is_empty() || !done()
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        drop(state);
        assert!(!limit.timed_out(), "hung: no thread came back to wait for work");
    }

    /// Runs queued jobs inside one autorelease pool until dry, matching `_dispatch_root_queue_drain`.
    fn serve(&self) {
        let pool = crate::apple::shared::counted::pool_mark();
        let mut state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if let Some(work) = state.jobs.pop_front() {
                drop(state);
                work();
                state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                continue;
            }
            drop(state);
            crate::apple::shared::counted::pool_drain(pool);
            state = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if !state.jobs.is_empty() {
                continue;
            }
            state.idle += 1;
            #[cfg(feature = "own_tests")]
            self.went_idle.notify_all();
            let (returned, waited) = self
                .wake
                .wait_timeout(state, WORKER_IDLE)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            state = returned;
            state.idle -= 1;
            if waited.timed_out() && state.jobs.is_empty() {
                return;
            }
        }
    }
}

/// Registers `dispatch_once`, `dispatch_after`, semaphore, and `dispatch_time` symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_once", dispatch_once as usize);
    registry.function("dispatch_once_f", dispatch_once_function as usize);
    registry.function("dispatch_after", dispatch_after as usize);
    registry.function("dispatch_semaphore_create", dispatch_semaphore_create as usize);
    registry.function("dispatch_semaphore_signal", dispatch_semaphore_signal as usize);
    registry.function("dispatch_semaphore_wait", dispatch_semaphore_wait as usize);
    registry.function("dispatch_time", dispatch_time as usize);
}

/// Schedules a block for a future deadline, or submits it immediately if already due.
///
/// Matches `_dispatch_after_f`: a deadline already passed runs through `dispatch_async` right away
/// so later blocks stay behind it, and `DISPATCH_TIME_FOREVER` never runs.
pub(super) extern "C" fn dispatch_after(when: u64, queue: usize, block: usize) {
    let Some(target) = deadline_nanos(when) else { return };
    send_at(target, queue, block_copy(block as *mut BlockHeader) as usize);
}

/// Sends an already copied block to `queue` once the monotonic clock reaches `target`.
pub(super) fn send_at(target: u64, queue: usize, copy: usize) {
    if target <= now_nanos() {
        return send_copied(queue, copy);
    }
    // Held until the block is on the queue, which then holds it itself.
    counted::retain(queue);
    static THREAD: Once = Once::new();
    THREAD.call_once(|| {
        std::thread::Builder::new()
            .name("dispatch after".into())
            .spawn(send_when_due)
            .expect("the dispatch_after thread");
    });
    let order = next_order();
    AFTER.0.lock().unwrap().push(Reverse((target, order, queue, copy)));
    AFTER.1.notify_all();
}

/// Byte offset of the boxed `Semaphore` pointer inside an `OS_dispatch_semaphore` instance.
const SEMAPHORE_OFFSET: usize = 8;

fn semaphore_state(handle: usize) -> &'static Semaphore {
    unsafe { &*(*((handle + SEMAPHORE_OFFSET) as *const *const Semaphore)) }
}

fn clean_up_semaphore(object: usize) {
    let pointer = unsafe {
        let slot = (object + SEMAPHORE_OFFSET) as *mut *mut Semaphore;
        std::mem::replace(&mut *slot, std::ptr::null_mut())
    };
    if !pointer.is_null() {
        drop(unsafe { Box::from_raw(pointer) });
    }
}

pub(super) extern "C" fn dispatch_semaphore_create(value: i64) -> usize {
    if value < 0 {
        return 0;
    }
    let state = Box::into_raw(Box::new(Semaphore {
        count: Mutex::new((value, 0)),
        wake: Condvar::new(),
    }));
    let class = super::object_classes::class_of_kind(super::ObjectKind::Semaphore);
    if class == 0 {
        return leak([0usize, state as usize]);
    }
    let object = crate::apple_objects::runtime::alloc_instance(class);
    unsafe { *((object + SEMAPHORE_OFFSET) as *mut *mut Semaphore) = state };
    counted::track(object, clean_up_semaphore);
    object
}

/// Signals a semaphore and returns non-zero when a waiting thread was woken.
pub(super) extern "C" fn dispatch_semaphore_signal(semaphore: usize) -> i64 {
    let semaphore = semaphore_state(semaphore);
    let mut count = semaphore.count.lock().unwrap();
    let wakes = count.1 > count.0;
    count.0 += 1;
    drop(count);
    semaphore.wake.notify_one();
    i64::from(wakes)
}

pub(super) extern "C" fn dispatch_semaphore_wait(semaphore: usize, timeout: u64) -> i64 {
    let semaphore = semaphore_state(semaphore);
    let mut count = semaphore.count.lock().unwrap();
    let deadline = deadline_nanos(timeout);
    count.1 += 1;
    while count.0 <= 0 {
        #[cfg(feature = "own_tests")]
        crate::apple::shared::test_gate::about_to_block();
        match deadline {
            None => count = semaphore.wake.wait(count).unwrap(),
            Some(target) => {
                let now = now_nanos();
                if now >= target {
                    count.1 -= 1;
                    return TIMED_OUT;
                }
                count = semaphore
                    .wake
                    .wait_timeout(count, Duration::from_nanos(target - now))
                    .unwrap()
                    .0;
            }
        }
    }
    count.1 -= 1;
    count.0 -= 1;
    0
}

pub(super) extern "C" fn dispatch_time(when: u64, delta: i64) -> u64 {
    if when == !0 {
        return !0;
    }
    if is_continuous(when) {
        return later_continuous(when, delta);
    }
    if (when as i64) < 0 {
        // A wall-clock time (negated nanoseconds since 1970).
        return wall_time((when as i64).wrapping_neg() as u64, delta);
    }
    let base = if when == 0 { now_nanos() } else { when };
    // Past the end of the clock is "forever"; before its start is its first moment.
    match i128::from(base) + i128::from(delta) {
        time if time > i128::from(i64::MAX) => !0,
        time => time.max(1) as u64,
    }
}

/// Runs `work` once per Apple predicate (0 not started, 1 running, `~0` finished).
fn run_once(predicate: *mut i64, work: impl FnOnce()) {
    let state = unsafe { &*(predicate as *const AtomicI64) };
    if state.load(Ordering::Acquire) == ONCE_DONE {
        return;
    }
    if state
        .compare_exchange(ONCE_NOT_STARTED, ONCE_RUNNING, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        work();
        let _guard = ONCE_WAIT.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.store(ONCE_DONE, Ordering::Release);
        ONCE_WAIT.1.notify_all();
        return;
    }
    let mut guard = ONCE_WAIT.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while state.load(Ordering::Acquire) != ONCE_DONE {
        guard = ONCE_WAIT.1.wait(guard).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

extern "C" fn dispatch_once(predicate: *mut i64, block: usize) {
    run_once(predicate, || unsafe { call_block(block) });
}

extern "C" fn dispatch_once_function(predicate: *mut i64, context: usize, function: usize) {
    run_once(predicate, || {
        let callback: extern "C" fn(usize) = unsafe { std::mem::transmute(function) };
        callback(context);
    });
}

/// Sleeps until the soonest `dispatch_after` entry is due and forwards it to its queue.
fn send_when_due() {
    let mut waiting = AFTER.0.lock().unwrap();
    loop {
        let now = now_nanos();
        match waiting.peek().map(|next| next.0 .0) {
            Some(target) if target <= now => {
                let Reverse((_, _, queue, copy)) = waiting.pop().unwrap();
                drop(waiting);
                send_copied(queue, copy);
                counted::release(queue);
                waiting = AFTER.0.lock().unwrap();
            }
            Some(target) => {
                waiting = AFTER
                    .1
                    .wait_timeout(waiting, Duration::from_nanos(target - now))
                    .unwrap()
                    .0;
            }
            None => waiting = AFTER.1.wait(waiting).unwrap(),
        }
    }
}
