//! Deferred `pthread_cancel` emulation and cancellable sleeps and I/O calls.
//!
//! Used by `super::{lifecycle, locks, mod, threads_tests}`, `crate::apple_system::{io, net}`.
//! Uses `crate::apple_system::{host_errno, suspend}` to pick a free real-time wake signal and
//! preserve `errno`, `crate::apple::graphics::pictures` when sleeping, and `crate::loader::symbols`.
//!
//! Android lacks `pthread_cancel`, so pending requests are tracked per thread and fulfilled at
//! exported cancellation points (`read`, `write`, `open`, `fsync`, `pause`, `sleep`, `usleep`,
//! `nanosleep`, `pthread_join`, condition waits, socket calls, `poll`, `select`, `pthread_testcancel`).
//!
//! Main parts, in order: assembly exit shim, cancellation state types, public cancellation-point
//! helpers (`cancel_point`, `waiting`, `blocking`, `ios_read`/`write`/`fsync`), `register`,
//! super-visible thread hooks, and private wake-signal and sleep helpers.

use crate::apple_system::{host_errno, suspend};
use crate::loader::symbols::Registry;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, Once};
use std::time::Duration;

pub(super) const APPLE_PTHREAD_CANCELED: usize = 1;

const BLOCKED_IN_NONE: usize = 0;
const BLOCKED_IN_SYSCALL: usize = 1;
const REALTIME_SIGNAL_OFFSET: i32 = 7;
const INITIAL_WAKE_PAUSE_MILLISECONDS: u64 = 10;
const MAX_WAKE_PAUSE_MILLISECONDS: u64 = 1000;
const MICROSECONDS_PER_SECOND: u32 = 1_000_000;
const NANOSECONDS_PER_MICROSECOND: u32 = 1_000;
const NANOSECONDS_PER_SECOND_FLOAT: f64 = 1e9;
const APPLE_CANCEL_DISABLE: i32 = 0;
const APPLE_CANCEL_ENABLE: i32 = 1;
const APPLE_CANCEL_ASYNCHRONOUS: i32 = 0;
const APPLE_CANCEL_DEFERRED: i32 = 2;

std::arch::global_asm!(
    // Calls pthread_exit from code with no unwind tables so glibc stops unwinding here
    // instead of walking through this layer's Rust stack frames.
    ".globl ios_cancel_exit",
    ".p2align 2",
    "ios_cancel_exit:",
    "mov x16, x0",
    "mov x0, x1",
    "blr x16",
    "brk #0",
);

extern "C" {
    fn ios_cancel_exit(exit: usize, value: usize) -> !;
}

/// Ends the thread that calls this, from however deep inside a game's calls.
pub(crate) fn leave_this_thread() -> ! {
    unsafe { ios_cancel_exit(libc::pthread_exit as usize, 0) }
}

/// Per-thread cancellation state shared with any thread that cancels this one.
struct CancelSlot {
    /// Current wait target: `0` none, `1` blocking system call, or a `pthread_cond_t` address.
    blocked_in: AtomicUsize,
    /// `pthread_setcancelstate`: whether deferred cancellation is enabled.
    enabled: AtomicBool,
    /// `pthread_setcanceltype`: whether the thread asked to be cancelled anywhere, not only in a wait.
    asynchronous: AtomicBool,
    /// Set when our wake signal interrupted this thread while blocked in a system call.
    woken: AtomicBool,
    /// The real-time wake signal this thread has already unblocked (`0` means none yet).
    unblocked: AtomicI32,
}

#[derive(Default)]
struct CancelState {
    /// Live threads that reached a cancellation point or toggle, mapped to their slot.
    slots: HashMap<usize, &'static CancelSlot>,
    pending: HashSet<usize>,
}

/// Registers the calling thread's cancellation slot on first use and removes it at exit.
struct RegisteredSlot(&'static CancelSlot, usize);

/// Clears any pending cancel request when a thread created through this layer exits.
struct ThreadEnd(usize);

static CANCEL: Mutex<Option<CancelState>> = Mutex::new(None);
static ANY_PENDING: AtomicUsize = AtomicUsize::new(0);
/// Real-time signal chosen to interrupt blocked system calls (`0` if not chosen or none free).
static WAKE_SIGNAL: AtomicI32 = AtomicI32::new(0);
static SIGNAL_ARRIVED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static SLOT: RegisteredSlot = {
        let slot: &'static CancelSlot = Box::leak(Box::new(CancelSlot {
            blocked_in: AtomicUsize::new(BLOCKED_IN_NONE),
            enabled: AtomicBool::new(true),
            asynchronous: AtomicBool::new(false),
            woken: AtomicBool::new(false),
            unblocked: AtomicI32::new(0),
        }));
        let current = unsafe { libc::pthread_self() } as usize;
        cancel_state().get_or_insert_with(Default::default).slots.insert(current, slot);
        RegisteredSlot(slot, current)
    };
    static THREAD_END: RefCell<Option<ThreadEnd>> = const { RefCell::new(None) };
}

impl Drop for RegisteredSlot {
    fn drop(&mut self) {
        if let Some(state) = cancel_state().as_mut() {
            state.slots.remove(&self.1);
        }
        forget_cancel(self.1);
    }
}

impl Drop for ThreadEnd {
    fn drop(&mut self) {
        forget_cancel(self.0);
    }
}

/// Ends the calling thread with `APPLE_PTHREAD_CANCELED` if a cancel is pending and enabled.
pub fn cancel_point() {
    if ANY_PENDING.load(Ordering::SeqCst) == 0 {
        return;
    }
    if !current_slot().is_none_or(|slot| slot.enabled.load(Ordering::SeqCst)) {
        return;
    }
    let current = unsafe { libc::pthread_self() } as usize;
    let found = cancel_state()
        .as_mut()
        .is_some_and(|state| state.pending.remove(&current));
    if !found {
        return;
    }
    ANY_PENDING.fetch_sub(1, Ordering::SeqCst);
    crate::log!("a cancelled game thread ends at a cancellation point");
    unsafe { ios_cancel_exit(libc::pthread_exit as usize, APPLE_PTHREAD_CANCELED) }
}

/// Whether the calling thread is to end at its next cancellation point.
pub fn cancel_waiting() -> bool {
    if ANY_PENDING.load(Ordering::SeqCst) == 0 || !current_slot().is_none_or(|slot| slot.enabled.load(Ordering::SeqCst))
    {
        return false;
    }
    let current = unsafe { libc::pthread_self() } as usize;
    cancel_state()
        .as_ref()
        .is_some_and(|state| state.pending.contains(&current))
}

/// Wraps a condition wait as a cancellation point; cancelling broadcasts the condition variable.
pub fn waiting<T>(condition: usize, work: impl FnOnce() -> T) -> T {
    let slot = current_slot();
    if let Some(slot) = slot {
        slot.blocked_in.store(condition, Ordering::SeqCst);
    }
    cancel_point();
    #[cfg(feature = "own_tests")]
    crate::apple::shared::test_gate::about_to_block();
    let result = work();
    if let Some(slot) = slot {
        slot.blocked_in.store(BLOCKED_IN_NONE, Ordering::SeqCst);
    }
    cancel_point();
    result
}

/// Wraps a blocking system call as a cancellation point, retrying spurious wake `EINTR` errors.
///
/// If our wake signal interrupted the call without cancelling the thread, `work` is invoked again
/// (closures with timeouts track remaining time themselves).
pub fn blocking<T: PartialEq + From<i8>>(mut work: impl FnMut() -> T) -> T {
    let slot = current_slot();
    if let Some(slot) = slot {
        let signal = WAKE_SIGNAL.load(Ordering::Relaxed);
        if signal != 0 && slot.unblocked.load(Ordering::Relaxed) != signal {
            unblock_signal(signal);
            slot.unblocked.store(signal, Ordering::Relaxed);
        }
    }
    loop {
        if let Some(slot) = slot {
            slot.woken.store(false, Ordering::SeqCst);
            slot.blocked_in.store(BLOCKED_IN_SYSCALL, Ordering::SeqCst);
        }
        cancel_point();
        #[cfg(feature = "own_tests")]
        crate::apple::shared::test_gate::about_to_block();
        let result = work();
        let error = unsafe { *host_errno() };
        if let Some(slot) = slot {
            slot.blocked_in.store(BLOCKED_IN_NONE, Ordering::SeqCst);
        }
        // A call that worked is handed back first (an opened file would be lost otherwise): the
        // thread ends at its next cancellation point.
        if result == T::from(-1) {
            cancel_point();
        }
        let woken = slot.is_some_and(|slot| slot.woken.swap(false, Ordering::SeqCst));
        if woken && result == T::from(-1) && error == libc::EINTR {
            continue;
        }
        unsafe { *host_errno() = error };
        return result;
    }
}

pub extern "C" fn ios_read(descriptor: i32, buffer: *mut libc::c_void, count: usize) -> isize {
    blocking(|| unsafe { libc::read(descriptor, buffer, count) })
}

pub extern "C" fn ios_write(descriptor: i32, buffer: *const libc::c_void, count: usize) -> isize {
    blocking(|| unsafe { libc::write(descriptor, buffer, count) })
}

pub extern "C" fn ios_fsync(descriptor: i32) -> i32 {
    blocking(|| unsafe { libc::fsync(descriptor) })
}

/// Registers cancellation controls, cancellable sleep calls, and cancellable I/O calls.
pub(super) fn register(registry: &mut Registry) {
    registry.function("pause", ios_pause as usize);
    registry.function("sleep", ios_sleep as usize);
    registry.function("read", ios_read as usize);
    registry.function("write", ios_write as usize);
    registry.function("fsync", ios_fsync as usize);
    registry.function("pthread_cancel", ios_pthread_cancel as usize);
    registry.function("pthread_setcancelstate", ios_pthread_setcancelstate as usize);
    registry.function("pthread_setcanceltype", ios_pthread_setcanceltype as usize);
    registry.function("pthread_testcancel", ios_pthread_testcancel as usize);
    registry.function("usleep", ios_usleep as usize);
    registry.function("nanosleep", ios_nanosleep as usize);
}

/// Drops any pending cancel request for `thread` so a reused `pthread_t` never inherits it.
pub(super) fn forget_cancel(thread: usize) {
    if let Some(state) = cancel_state().as_mut() {
        if state.pending.remove(&thread) {
            ANY_PENDING.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Installs the thread-local cleanup guard that calls `forget_cancel` when a game thread exits.
pub(super) fn register_thread_end(thread: usize) {
    THREAD_END.with(|cell| *cell.borrow_mut() = Some(ThreadEnd(thread)));
}

pub(super) extern "C" fn ios_pthread_cancel(thread: libc::pthread_t) -> i32 {
    let target = thread as usize;
    let signal = wake_signal();
    {
        let mut state = cancel_state();
        if state.get_or_insert_with(Default::default).pending.insert(target) {
            ANY_PENDING.fetch_add(1, Ordering::SeqCst);
        }
    }
    if unsafe { libc::pthread_equal(thread, libc::pthread_self()) } != 0 {
        return 0;
    }
    std::thread::spawn(move || {
        let mut pause_milliseconds = INITIAL_WAKE_PAUSE_MILLISECONDS;
        loop {
            {
                let state = cancel_state();
                let Some(state) = state.as_ref() else { return };
                if !state.pending.contains(&target) {
                    return;
                }
                // Threads in `slots` are alive: they leave it (under this lock) before exiting.
                if let Some(slot) = state.slots.get(&target) {
                    if slot.enabled.load(Ordering::SeqCst) {
                        match slot.blocked_in.load(Ordering::SeqCst) {
                            BLOCKED_IN_NONE => {}
                            BLOCKED_IN_SYSCALL if signal != 0 => unsafe {
                                slot.woken.store(true, Ordering::SeqCst);
                                libc::pthread_kill(target as libc::pthread_t, signal);
                            },
                            BLOCKED_IN_SYSCALL => {}
                            condition => unsafe {
                                libc::pthread_cond_broadcast(condition as *mut libc::pthread_cond_t);
                            },
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(pause_milliseconds));
            pause_milliseconds = (pause_milliseconds * 2).min(MAX_WAKE_PAUSE_MILLISECONDS);
        }
    });
    0
}

fn cancel_state() -> MutexGuard<'static, Option<CancelState>> {
    CANCEL.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn current_slot() -> Option<&'static CancelSlot> {
    SLOT.try_with(|registered| registered.0).ok()
}

extern "C" fn ignore_signal(_signal: i32) {
    SIGNAL_ARRIVED.store(true, Ordering::SeqCst);
}

/// Checks whether `signal` is actually deliverable (emulators can omit some real-time numbers).
fn signal_arrives(signal: i32) -> bool {
    SIGNAL_ARRIVED.store(false, Ordering::SeqCst);
    std::thread::spawn(move || {
        unblock_signal(signal);
        unsafe { libc::pthread_kill(libc::pthread_self(), signal) };
    })
    .join()
    .is_ok()
        && SIGNAL_ARRIVED.load(Ordering::SeqCst)
}

fn unblock_signal(signal: i32) {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, signal);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
    }
}

/// Picks an unused real-time signal from `SIGRTMIN + 7` upward and installs a no-op handler.
///
/// Avoids signals reserved by libc and `suspend::suspend_signal`, and installs without
/// `SA_RESTART` so blocked system calls return `EINTR`.
fn wake_signal() -> i32 {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        for signal in libc::SIGRTMIN() + REALTIME_SIGNAL_OFFSET..=libc::SIGRTMAX() {
            if signal == suspend::suspend_signal() {
                continue;
            }
            let mut current: libc::sigaction = std::mem::zeroed();
            if libc::sigaction(signal, std::ptr::null(), &mut current) != 0 || current.sa_sigaction != libc::SIG_DFL {
                continue;
            }
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = ignore_signal as usize;
            action.sa_flags = 0;
            libc::sigemptyset(&mut action.sa_mask);
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                continue;
            }
            if signal_arrives(signal) {
                WAKE_SIGNAL.store(signal, Ordering::SeqCst);
                return;
            }
            libc::sigaction(signal, &current, std::ptr::null_mut());
        }
        crate::log!(
            "pthread_cancel: no free real-time signal; blocked system calls end only at their next cancellation point"
        );
    });
    WAKE_SIGNAL.load(Ordering::SeqCst)
}

/// Apple cancellation states: `PTHREAD_CANCEL_ENABLE` is `1` and `PTHREAD_CANCEL_DISABLE` is `0`.
extern "C" fn ios_pthread_setcancelstate(state: i32, old: *mut i32) -> i32 {
    if state != APPLE_CANCEL_DISABLE && state != APPLE_CANCEL_ENABLE {
        return libc::EINVAL;
    }
    let before = match current_slot() {
        Some(slot) => slot.enabled.swap(state == APPLE_CANCEL_ENABLE, Ordering::SeqCst),
        None => true,
    };
    if !old.is_null() {
        unsafe { *old = before as i32 };
    }
    0
}

/// Apple cancellation types: `PTHREAD_CANCEL_DEFERRED` is `2` and `PTHREAD_CANCEL_ASYNCHRONOUS` is `0`.
///
/// The type is remembered and read back; a cancel still takes effect at the next cancellation point.
extern "C" fn ios_pthread_setcanceltype(kind: i32, old: *mut i32) -> i32 {
    if kind != APPLE_CANCEL_ASYNCHRONOUS && kind != APPLE_CANCEL_DEFERRED {
        return libc::EINVAL;
    }
    let was_asynchronous = current_slot().is_some_and(|slot| {
        slot.asynchronous
            .swap(kind == APPLE_CANCEL_ASYNCHRONOUS, Ordering::SeqCst)
    });
    if !old.is_null() {
        let before = if was_asynchronous {
            APPLE_CANCEL_ASYNCHRONOUS
        } else {
            APPLE_CANCEL_DEFERRED
        };
        unsafe { *old = before };
    }
    0
}

extern "C" fn ios_pthread_testcancel() {
    cancel_point();
}

/// Runs `nanosleep` as a cancellation point, sleeping only the remaining span after wake retries.
fn sleep_for(span: libc::timespec, remaining: *mut libc::timespec) -> i32 {
    let mut request = span;
    // Notify the frame presenter so a main-thread sleep does not freeze queued animations.
    crate::apple::graphics::pictures::sleep_starting(
        span.tv_sec as f64 + span.tv_nsec as f64 / NANOSECONDS_PER_SECOND_FLOAT,
    );
    let result = blocking(|| {
        let mut leftover = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        let outcome = unsafe { libc::nanosleep(&request, &mut leftover) };
        if outcome != 0 && unsafe { *host_errno() } == libc::EINTR {
            request = leftover;
        }
        outcome
    });
    if result != 0 && !remaining.is_null() {
        unsafe { *remaining = request };
    }
    result
}

extern "C" fn ios_usleep(microseconds: u32) -> i32 {
    let span = libc::timespec {
        tv_sec: (microseconds / MICROSECONDS_PER_SECOND) as _,
        tv_nsec: ((microseconds % MICROSECONDS_PER_SECOND) * NANOSECONDS_PER_MICROSECOND) as _,
    };
    sleep_for(span, std::ptr::null_mut())
}

extern "C" fn ios_nanosleep(span: *const libc::timespec, remaining: *mut libc::timespec) -> i32 {
    if span.is_null() {
        unsafe { *host_errno() = libc::EFAULT };
        return -1;
    }
    sleep_for(unsafe { *span }, remaining)
}

/// Sleeps for whole seconds as a cancellation point, returning unslept seconds if interrupted.
extern "C" fn ios_sleep(seconds: u32) -> u32 {
    let mut remaining = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    if sleep_for(
        libc::timespec {
            tv_sec: seconds as _,
            tv_nsec: 0,
        },
        &mut remaining,
    ) != 0
    {
        return remaining.tv_sec as u32 + (remaining.tv_nsec > 0) as u32;
    }
    0
}

extern "C" fn ios_pause() -> i32 {
    blocking(|| unsafe { libc::pause() })
}
