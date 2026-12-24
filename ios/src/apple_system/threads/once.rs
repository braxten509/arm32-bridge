//! Darwin `pthread_once` one-time initialization for 64-bit iPhone games.
//!
//! Used by `threads::register` to expose `pthread_once` over Apple's 16-byte `pthread_once_t`
//! layout without touching Linux's 4-byte `libc::pthread_once`.
//!
//! Uses `crate::apple_system::{host_errno, io::apple_errno}` and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: Darwin signature constants, `ApplePthreadOnce`, per-address coordination
//! state with the per-thread list that survives cancellation, `register`, and `ios_pthread_once`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use crate::apple_system::{host_errno, io::apple_errno};
use crate::loader::symbols::Registry;

/// Signature written to `ApplePthreadOnce::signature` once initialization completes.
const PTHREAD_ONCE_DONE_SIGNATURE: i64 = 0x30B1_BCBC;

/// Darwin 64-bit `pthread_once_t` layout (16 bytes total, initialized with `0x30B1BCBA`).
#[repr(C)]
pub(crate) struct ApplePthreadOnce {
    signature: i64,
    opaque: [u8; 8],
}

struct OnceCoordinator {
    running: Mutex<HashSet<usize>>,
    changed: Condvar,
}

/// The controls this thread is initializing now.
///
/// A thread cancelled or exiting inside `init_routine` never returns here, and the frames below
/// game code are not unwound. Its thread-local values are still dropped, which frees the marks.
#[derive(Default)]
struct RunningHere(Vec<usize>);

impl Drop for RunningHere {
    fn drop(&mut self) {
        self.0.drain(..).for_each(release);
    }
}

thread_local! {
    static RUNNING_HERE: RefCell<RunningHere> = RefCell::default();
}

/// Registers `pthread_once`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("pthread_once", ios_pthread_once as usize);
}

/// Runs `init_routine` at most once for `once_control`, returning `0` or an Apple errno directly.
extern "C" fn ios_pthread_once(once_control: *mut ApplePthreadOnce, init_routine: Option<extern "C" fn()>) -> i32 {
    let Some(routine) = init_routine else {
        return apple_errno(libc::EINVAL);
    };
    if once_control.is_null() {
        return apple_errno(libc::EINVAL);
    }
    if is_done_fast(once_control) {
        return 0;
    }

    let address = once_control as usize;
    let state = coordinator();
    // Waiting may set the host errno, which `pthread_once` must leave as it was.
    let saved_errno = unsafe { *host_errno() };
    {
        let mut running = state.running.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        loop {
            if is_done_locked(once_control) {
                unsafe { *host_errno() = saved_errno };
                return 0;
            }
            if !running.contains(&address) {
                running.insert(address);
                break;
            }
            running = state
                .changed
                .wait(running)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    // `try_with` fails only while the thread is already dropping its thread-local values.
    let _ = RUNNING_HERE.try_with(|running| running.borrow_mut().0.push(address));
    unsafe { *host_errno() = saved_errno };
    routine();
    mark_done(once_control);
    let _ = RUNNING_HERE.try_with(|running| running.borrow_mut().0.retain(|&held| held != address));
    release(address);
    0
}

/// Takes the running mark off `address` and wakes the threads waiting for it.
fn release(address: usize) {
    let state = coordinator();
    let mut running = state.running.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    running.remove(&address);
    state.changed.notify_all();
}

fn coordinator() -> &'static OnceCoordinator {
    static COORDINATOR: OnceLock<OnceCoordinator> = OnceLock::new();
    COORDINATOR.get_or_init(|| OnceCoordinator {
        running: Mutex::new(HashSet::new()),
        changed: Condvar::new(),
    })
}

fn is_aligned(once_control: *const ApplePthreadOnce) -> bool {
    (once_control as usize).is_multiple_of(std::mem::align_of::<AtomicI64>())
}

fn is_done_fast(once_control: *const ApplePthreadOnce) -> bool {
    if !is_aligned(once_control) {
        return false;
    }
    let atomic = unsafe { &*(once_control as *const AtomicI64) };
    atomic.load(Ordering::Acquire) == PTHREAD_ONCE_DONE_SIGNATURE
}

fn is_done_locked(once_control: *const ApplePthreadOnce) -> bool {
    if is_aligned(once_control) {
        let atomic = unsafe { &*(once_control as *const AtomicI64) };
        atomic.load(Ordering::Acquire) == PTHREAD_ONCE_DONE_SIGNATURE
    } else {
        unsafe { std::ptr::addr_of!((*once_control).signature).read_unaligned() == PTHREAD_ONCE_DONE_SIGNATURE }
    }
}

fn mark_done(once_control: *mut ApplePthreadOnce) {
    if is_aligned(once_control) {
        let atomic = unsafe { &*(once_control as *const AtomicI64) };
        atomic.store(PTHREAD_ONCE_DONE_SIGNATURE, Ordering::Release);
    } else {
        unsafe {
            std::ptr::addr_of_mut!((*once_control).signature).write_unaligned(PTHREAD_ONCE_DONE_SIGNATURE);
        }
    }
}
