//! Guest lock (GIL) for single-threaded modes plus futex-style bridge wait/wake queues.
//!
//! Re-exported from `crate::engine::runtime`. Used by `engines`, `parallel`, `stubs`, `call_guest`,
//! `elf`, and `crate::android::system_calls::{threads, signals}`.
//!
//! In Unicorn or checker modes, only one host thread executes guest code at a time under `GIL`,
//! handing it over after `TIME_SLICE_MS` or whenever blocking. In all modes, `wait_until`/`wake_on`
//! coordinate guest mutexes, condition variables, futexes, and signal interruptions.
//!
//! Main parts, in order: thread-local slots and `EngineReturn`, preemption ticker and GIL helpers
//! (`hold_gil`, `try_hold_gil`, `without_gil`, `share_gil`), and the waiter queue (`wait_until`, `wake_on`).

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use super::engines::{engine, release_engine};
use super::parallel::{enter_guest, leave_guest, parallel, park_registers, Runner, WAITING};
use super::suspension;
use super::{assert_no_bridge_locks, ticks, ticks_per_ms, Uc};

const TIME_SLICE_MS: u64 = 2;
const UNCLAIMED: u8 = 0;
const WOKEN: u8 = 1;
const TIMED_OUT: u8 = 2;
const INTERRUPTED: u8 = 3;

static GIL: Mutex<()> = Mutex::new(());
static LOCKS_TAKEN: AtomicU64 = AtomicU64::new(0);
static WANTING: AtomicU32 = AtomicU32::new(0);
/// Timestamp (`ticks`) when the current holder acquired the guest lock.
static HELD_SINCE_ANY: AtomicU64 = AtomicU64::new(0);
/// Set after a waiting thread has waited a full time slice so translated loops yield.
static PREEMPT: AtomicU32 = AtomicU32::new(0);
static GIL_HOLDER: Mutex<Option<std::thread::ThreadId>> = Mutex::new(None);
/// Active Unicorn engine handles per thread so the ticker can call `uc_emu_stop` on spin loops.
static UNICORN_RUNS: Mutex<Vec<(std::thread::ThreadId, usize)>> = Mutex::new(Vec::new());
/// Threads currently asleep in a bridge wait, oldest first.
static WAITERS: Mutex<Vec<Waiter>> = Mutex::new(Vec::new());

extern "C" {
    fn uc_emu_stop(engine: *mut std::ffi::c_void) -> i32;
}

thread_local! {
    static GIL_GUARD: RefCell<Option<MutexGuard<'static, ()>>> = const { RefCell::new(None) };
    pub(super) static ENGINE: Cell<*mut Uc> = const { Cell::new(std::ptr::null_mut()) };
    /// Signal-helper number (`signals.rs`), set before this thread creates its engine.
    pub(super) static HELPER: Cell<u32> = const { Cell::new(0) };
    /// This host thread's runner once it has an engine.
    pub(super) static CURRENT_RUNNER: RefCell<Option<Arc<Runner>>> = const { RefCell::new(None) };
    static HELD_SINCE: Cell<u64> = const { Cell::new(0) };
    static LOCK_WAIT_TICKS: Cell<u64> = const { Cell::new(0) };
    /// Returns this thread's engine, id, and guest stack when a host-created thread exits.
    pub(super) static ENGINE_RETURN: EngineReturn = const { EngineReturn(Cell::new(std::ptr::null_mut())) };
    static PARKER: Arc<Parker> = Arc::new(Parker { lock: Mutex::new(()), ready: Condvar::new() });
}

/// Releases a host-created thread's engine and stack if it finishes without calling `drop_engine`.
///
/// Keeps its own pointer copy because Android may clear sibling thread-local slots before this drops.
pub(super) struct EngineReturn(pub(super) Cell<*mut Uc>);

impl Drop for EngineReturn {
    fn drop(&mut self) {
        let mine = self.0.replace(std::ptr::null_mut());
        let slot = ENGINE
            .try_with(|cell| cell.replace(std::ptr::null_mut()))
            .unwrap_or(std::ptr::null_mut());
        release_engine(if mine.is_null() { slot } else { mine });
    }
}

/// Holds the guest lock until dropped (no-op if already held or running in parallel mode).
pub struct GilToken(bool);

impl Drop for GilToken {
    fn drop(&mut self) {
        if self.0 {
            GIL_GUARD.with(|guard| guard.borrow_mut().take());
        }
    }
}

/// How a bridge wait ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wait {
    /// `wake_on` / `wake_on_count` picked this waiter.
    Woken,
    TimedOut,
    /// The condition was already false under the waiters lock, so the thread never slept.
    NotWaiting,
    /// A signal arrived for this thread (its handler has run before returning).
    Interrupted,
}

struct Parker {
    lock: Mutex<()>,
    ready: Condvar,
}

struct Slot {
    /// Claimed exactly once by a waker, timeout, or signal.
    outcome: AtomicU8,
    sleeping: AtomicBool,
}

impl Slot {
    /// Wakes the thread only if it already entered the kernel sleep path (paired via `SeqCst`).
    fn wake(&self, parker: &Parker) {
        if self.sleeping.load(Ordering::SeqCst) {
            drop(parker.lock.lock().unwrap_or_else(|poison| poison.into_inner()));
            parker.ready.notify_one();
        }
    }
}

struct Waiter {
    thread: u32,
    key: u64,
    bitset: u32,
    parker: Arc<Parker>,
    slot: Arc<Slot>,
}

pub fn lock_wait_time() -> Duration {
    Duration::from_nanos(LOCK_WAIT_TICKS.with(Cell::get) * 1_000_000 / ticks_per_ms())
}

pub fn preempt_flag_address() -> u64 {
    PREEMPT.as_ptr() as u64
}

pub fn preempt_requested() -> bool {
    PREEMPT.load(Ordering::Relaxed) != 0
}

/// Marks this host thread as signal helper `number` (call before its engine is created).
pub fn become_helper(number: u32) {
    HELPER.with(|helper| helper.set(number));
}

pub fn resume_point(uc: &Uc) -> Option<u32> {
    uc.get_data().resume_at
}

pub fn share_gil(uc: &mut Uc, resume: u32) {
    if parallel() {
        return;
    }
    let tracking = suspension::enabled();
    if tracking {
        park_registers(uc, resume);
        leave_guest(uc);
    }
    let handed_over = hand_over_gil();
    if tracking {
        enter_guest(uc);
    }
    if handed_over {
        let resume_before = uc.get_data_mut().resume_at.replace(resume);
        crate::android::system_calls::signals::deliver_pending_on(uc);
        uc.get_data_mut().resume_at = resume_before;
    }
}

/// Total time this thread spent inside outermost phone functions (including nested callbacks).
pub fn phone_time(uc: &Uc) -> Duration {
    Duration::from_nanos(uc.get_data().phone_ticks * 1_000_000 / ticks_per_ms())
}

/// Reports whether this thread may touch guest state right now.
pub fn gil_held() -> bool {
    parallel() || GIL_GUARD.with(|guard| guard.borrow().is_some())
}

pub fn hold_gil() -> GilToken {
    if parallel() || gil_held() {
        return GilToken(false);
    }
    take_gil();
    GilToken(true)
}

/// Like `hold_gil`, but gives up after `limit` (used by audio callbacks with tight deadlines).
pub fn try_hold_gil(limit: Duration) -> Option<GilToken> {
    if parallel() || gil_held() {
        return Some(GilToken(false));
    }
    let guard = match GIL.try_lock() {
        Ok(guard) => guard,
        Err(_) => {
            start_preempt_ticker();
            let (started, deadline) = (ticks(), Instant::now() + limit);
            WANTING.fetch_add(1, Ordering::Relaxed);
            let got = loop {
                match GIL.try_lock() {
                    Ok(guard) => break Some(guard),
                    Err(std::sync::TryLockError::Poisoned(poison)) => break Some(poison.into_inner()),
                    Err(std::sync::TryLockError::WouldBlock) if Instant::now() >= deadline => break None,
                    // Spinning, not sleeping: a handover only waits ~100 us for a taker.
                    Err(std::sync::TryLockError::WouldBlock) => std::thread::yield_now(),
                }
            };
            WANTING.fetch_sub(1, Ordering::Relaxed);
            LOCK_WAIT_TICKS.with(|cell| cell.set(cell.get() + ticks().wrapping_sub(started)));
            got?
        }
    };
    install_gil(guard);
    Some(GilToken(true))
}

/// Runs `work` with the guest lock released (for calls that may block).
pub fn without_gil<ResultValue>(work: impl FnOnce() -> ResultValue) -> ResultValue {
    assert_no_bridge_locks("a blocking phone call");
    if parallel() {
        let result = work();
        crate::android::system_calls::signals::deliver_pending();
        return result;
    }
    let guard = GIL_GUARD.with(|cell| cell.borrow_mut().take());
    if guard.is_none() {
        return work();
    }
    drop(guard);
    let result = work();
    take_gil();
    crate::android::system_calls::signals::deliver_pending();
    result
}

/// Releases the guest lock for a suspension wait without delivering signals on return.
pub(super) fn without_gil_for_suspension<ResultValue>(work: impl FnOnce() -> ResultValue) -> ResultValue {
    let held = GIL_GUARD.with(|cell| cell.borrow_mut().take()).is_some();
    let result = work();
    if held {
        take_gil();
    }
    result
}

/// Sleeps on `key` while `still_waiting()` holds, waking on `wake_on`, `deadline`, or a signal.
///
/// Checks `still_waiting()` under the waiters lock (futex rule) so concurrent wakes are never lost.
/// Pending signals are delivered before returning.
pub fn wait_until(key: u64, deadline: Option<Instant>, still_waiting: impl FnOnce() -> bool) -> Wait {
    wait_until_bitset(key, u32::MAX, deadline, still_waiting)
}

/// Like `wait_until`, but only wakes for `wake_on_bitset` calls whose mask overlaps `bitset`.
pub fn wait_until_bitset(
    key: u64,
    bitset: u32,
    deadline: Option<Instant>,
    still_waiting: impl FnOnce() -> bool,
) -> Wait {
    assert_no_bridge_locks("a wait");
    let parker = PARKER.with(Arc::clone);
    let slot = Arc::new(Slot {
        outcome: AtomicU8::new(UNCLAIMED),
        sleeping: AtomicBool::new(false),
    });
    {
        let mut list = waiters();
        if signal_ready() {
            drop(list);
            crate::android::system_calls::signals::deliver_pending();
            return Wait::Interrupted;
        }
        if !still_waiting() {
            return Wait::NotWaiting;
        }
        let thread = crate::android::system_calls::threads::current_handle();
        list.push(Waiter {
            thread,
            key,
            bitset,
            parker: Arc::clone(&parker),
            slot: Arc::clone(&slot),
        });
    }
    let held = GIL_GUARD.with(|cell| cell.borrow_mut().take()).is_some();
    let runner = CURRENT_RUNNER.with(|current| current.borrow().clone());
    let before = runner
        .as_ref()
        .map(|runner| runner.state.swap(WAITING, Ordering::SeqCst));
    let claimed = || slot.outcome.load(Ordering::SeqCst) != UNCLAIMED;
    let spin = spin_time();
    if !spin.is_zero() {
        let started = Instant::now();
        let until = deadline.map_or(started + spin, |limit| limit.min(started + spin));
        while !claimed() && Instant::now() < until {
            std::hint::spin_loop();
        }
    }
    if !claimed() {
        let mut guard = parker.lock.lock().unwrap_or_else(|poison| poison.into_inner());
        slot.sleeping.store(true, Ordering::SeqCst);
        while !claimed() {
            guard = match deadline {
                Some(limit) => {
                    let now = Instant::now();
                    if now >= limit {
                        break;
                    }
                    parker
                        .ready
                        .wait_timeout(guard, limit - now)
                        .unwrap_or_else(|poison| poison.into_inner())
                        .0
                }
                None => parker.ready.wait(guard).unwrap_or_else(|poison| poison.into_inner()),
            };
        }
    }
    if !claimed() {
        let mut list = waiters();
        if slot
            .outcome
            .compare_exchange(UNCLAIMED, TIMED_OUT, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            list.retain(|waiter| !Arc::ptr_eq(&waiter.slot, &slot));
        }
    }
    if let (Some(runner), Some(before)) = (runner, before) {
        runner.state.store(before, Ordering::SeqCst);
    }
    if held {
        take_gil();
    }
    crate::android::system_calls::signals::deliver_pending();
    match slot.outcome.load(Ordering::SeqCst) {
        WOKEN => Wait::Woken,
        INTERRUPTED => Wait::Interrupted,
        _ => Wait::TimedOut,
    }
}

/// Wakes up to `count` waiters on `key` (oldest first), performing kernel notifies outside the lock.
pub fn wake_on_count(key: u64, count: u32) -> u32 {
    wake_on_bitset(key, count, u32::MAX)
}

/// Wakes up to `count` waiters on `key` whose wait bitset overlaps `bitset`.
pub fn wake_on_bitset(key: u64, count: u32, bitset: u32) -> u32 {
    let mut picked = Vec::new();
    {
        let mut list = waiters();
        list.retain(|waiter| {
            if picked.len() as u32 >= count || waiter.key != key || (waiter.bitset & bitset) == 0 {
                return true;
            }
            if waiter
                .slot
                .outcome
                .compare_exchange(UNCLAIMED, WOKEN, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return false;
            }
            picked.push((Arc::clone(&waiter.slot), Arc::clone(&waiter.parker)));
            false
        });
    }
    for (slot, parker) in &picked {
        slot.wake(parker);
    }
    picked.len() as u32
}

/// Wakes every thread waiting on `key`.
pub fn wake_on(key: u64) {
    wake_on_count(key, u32::MAX);
}

/// Wakes guest thread `thread` out of any bridge wait when a signal arrives for it.
pub fn wake_thread(thread: u32) {
    let mut picked = Vec::new();
    {
        let mut list = waiters();
        list.retain(|waiter| {
            if waiter.thread != thread {
                return true;
            }
            if waiter
                .slot
                .outcome
                .compare_exchange(UNCLAIMED, INTERRUPTED, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                picked.push((Arc::clone(&waiter.slot), Arc::clone(&waiter.parker)));
            }
            false
        });
    }
    for (slot, parker) in &picked {
        slot.wake(parker);
    }
}

/// Waits on `key` until woken, interrupted by a signal, or `timeout` elapses.
pub fn wait_on(key: u64, timeout: Option<Duration>) {
    wait_until(key, timeout.map(|limit| Instant::now() + limit), || true);
}

pub(super) fn unicorn_run_started(engine_handle: usize) -> Option<usize> {
    let me = std::thread::current().id();
    let mut runs = UNICORN_RUNS.lock().unwrap_or_else(|poison| poison.into_inner());
    let previous = runs
        .iter()
        .position(|(thread, _)| *thread == me)
        .map(|index| runs.swap_remove(index).1);
    runs.push((me, engine_handle));
    previous
}

pub(super) fn unicorn_run_ended(previous: Option<usize>) {
    let me = std::thread::current().id();
    let mut runs = UNICORN_RUNS.lock().unwrap_or_else(|poison| poison.into_inner());
    runs.retain(|(thread, _)| *thread != me);
    if let Some(engine_handle) = previous {
        runs.push((me, engine_handle));
    }
}

pub(super) fn share_gil_after_time_slice() {
    if !parallel()
        && WANTING.load(Ordering::Relaxed) != 0
        && ticks().wrapping_sub(HELD_SINCE.with(Cell::get)) >= TIME_SLICE_MS * ticks_per_ms()
    {
        hand_over_gil();
    }
}

fn stop_holder_run() {
    let holder = *GIL_HOLDER.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(holder) = holder {
        stop_unicorn_run(holder);
    }
}

pub(super) fn stop_unicorn_run(target: std::thread::ThreadId) {
    let runs = UNICORN_RUNS.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(&(_, engine_handle)) = runs.iter().find(|(thread, _)| *thread == target) {
        unsafe { uc_emu_stop(engine_handle as *mut std::ffi::c_void) };
    }
}

fn start_preempt_ticker() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new().name("arm32-preempt".into()).spawn(|| loop {
            if WANTING.load(Ordering::Relaxed) == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            let held = ticks().wrapping_sub(HELD_SINCE_ANY.load(Ordering::Relaxed));
            if held >= TIME_SLICE_MS * ticks_per_ms() && PREEMPT.swap(1, Ordering::Relaxed) == 0 {
                stop_holder_run();
            }
            std::thread::sleep(Duration::from_millis(1));
        });
    });
}

fn take_gil() {
    if parallel() {
        return;
    }
    let guard = match GIL.try_lock() {
        Ok(guard) => guard,
        Err(_) => {
            start_preempt_ticker();
            let started = ticks();
            WANTING.fetch_add(1, Ordering::Relaxed);
            let guard = GIL.lock().unwrap_or_else(|poison| poison.into_inner());
            WANTING.fetch_sub(1, Ordering::Relaxed);
            LOCK_WAIT_TICKS.with(|cell| cell.set(cell.get() + ticks().wrapping_sub(started)));
            guard
        }
    };
    install_gil(guard);
}

fn install_gil(guard: MutexGuard<'static, ()>) {
    LOCKS_TAKEN.fetch_add(1, Ordering::Relaxed);
    *GIL_HOLDER.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(std::thread::current().id());
    let now = ticks();
    HELD_SINCE.with(|since| since.set(now));
    HELD_SINCE_ANY.store(now, Ordering::Relaxed);
    PREEMPT.store(0, Ordering::Relaxed);
    GIL_GUARD.with(|cell| *cell.borrow_mut() = Some(guard));
}

fn hand_over_gil() -> bool {
    if WANTING.load(Ordering::Relaxed) == 0 {
        PREEMPT.store(0, Ordering::Relaxed);
        return false;
    }
    let Some(guard) = GIL_GUARD.with(|cell| cell.borrow_mut().take()) else {
        return false;
    };
    let taken = LOCKS_TAKEN.load(Ordering::Relaxed);
    drop(guard);
    let started = Instant::now();
    while LOCKS_TAKEN.load(Ordering::Relaxed) == taken && started.elapsed() < Duration::from_micros(100) {
        std::thread::yield_now();
    }
    take_gil();
    true
}

/// Brief user-space spin duration before sleeping in the kernel (`debug.arm32bridge.spin`).
fn spin_time() -> Duration {
    static SPIN: OnceLock<Duration> = OnceLock::new();
    *SPIN.get_or_init(|| {
        let micros = crate::translator::property("debug.arm32bridge.spin")
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(50);
        Duration::from_micros(micros)
    })
}

fn waiters() -> MutexGuard<'static, Vec<Waiter>> {
    WAITERS.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn signal_ready() -> bool {
    if !gil_held() {
        return false;
    }
    let uc = engine();
    let me = &uc.get_data().identity;
    uc.get_data().depth > 0 && crate::android::system_calls::signals::has_deliverable(me)
}
