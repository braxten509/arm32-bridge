//! The guards of C++ function statics: `__cxa_guard_acquire`, `__cxa_guard_release` and `__cxa_guard_abort`.
//!
//! Used by `super::register`. Uses the futex helpers of `crate::apple_system::suspend`.
//!
//! Every static has a guard of its own, so a set-up may wait for another thread that sets up
//! something else. The compiler's own check reads the first byte: 1 means done.
//!
//! Main parts, in order: what a guard holds, `register`, and the three calls.

use crate::apple_system::suspend::{wait_while, wake};
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};

const DONE: u32 = 1;
/// A thread is running the set-up.
const BUSY: u32 = 1 << 8;
/// Other threads sleep until it is done.
const AWAITED: u32 = 1 << 9;

/// A 64-bit guard, which starts as zeros.
#[repr(C)]
struct Guard {
    state: AtomicU32,
    /// The thread running the set-up.
    owner: AtomicI32,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("__cxa_guard_acquire", acquire as usize);
    registry.function("__cxa_guard_release", release as usize);
    registry.function("__cxa_guard_abort", abort as usize);
}

/// 1 when the caller has to run the set-up, 0 when it is done.
extern "C" fn acquire(guard: &Guard) -> i32 {
    let own = unsafe { libc::gettid() };
    loop {
        let state = guard.state.load(Ordering::Acquire);
        if state & DONE != 0 {
            return 0;
        }
        if state & BUSY == 0 {
            let taken = guard
                .state
                .compare_exchange(state, state | BUSY, Ordering::Acquire, Ordering::Relaxed);
            if taken.is_ok() {
                guard.owner.store(own, Ordering::Relaxed);
                return 1;
            }
            continue;
        }
        // A set-up that comes back to its own static runs it again, instead of waiting for itself.
        if guard.owner.load(Ordering::Relaxed) == own {
            return 1;
        }
        let awaited = state | AWAITED;
        let noted = state == awaited
            || guard
                .state
                .compare_exchange(state, awaited, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok();
        if noted {
            wait_while(&guard.state, awaited, None);
        }
    }
}

extern "C" fn release(guard: &Guard) {
    finish(guard, DONE);
}

/// The set-up threw: the next thread that needs the static tries again.
extern "C" fn abort(guard: &Guard) {
    finish(guard, 0);
}

fn finish(guard: &Guard, state: u32) {
    guard.owner.store(0, Ordering::Relaxed);
    if guard.state.swap(state, Ordering::Release) & AWAITED != 0 {
        wake(&guard.state);
    }
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// One static's set-up waits for a thread that sets up another, then lets in those that waited for itself.
    #[own_test]
    fn statics_do_not_wait_for_each_other() {
        static OUTER: Guard = Guard {
            state: AtomicU32::new(0),
            owner: AtomicI32::new(0),
        };
        static INNER: Guard = Guard {
            state: AtomicU32::new(0),
            owner: AtomicI32::new(0),
        };
        assert_eq!(acquire(&OUTER), 1);
        let inner = std::thread::spawn(|| {
            assert_eq!(acquire(&INNER), 1);
            release(&INNER);
        });
        inner.join().unwrap();
        assert_eq!(acquire(&INNER), 0);
        let waiting = std::thread::spawn(|| acquire(&OUTER));
        abort(&OUTER);
        assert_eq!(waiting.join().unwrap(), 1, "the next thread tries again");
        release(&OUTER);
        assert_eq!(acquire(&OUTER), 0);
    }
}
