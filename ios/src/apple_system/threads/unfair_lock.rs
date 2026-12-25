//! Apple's `os_unfair_lock` and the recursive one built on it.
//!
//! The lock is one 32-bit word: zero when free, else its owner's thread number.
//!
//! Used by `super::register`. Uses `crate::apple_system::suspend` for Linux futex waits and wakes,
//! `crate::loader::report` to stop the game where iOS would crash it, and `crate::loader::symbols`.
//!
//! Main parts, in order: the waiters bit, `register`, the recursive lock, the lock, try-lock, unlock and owner-check
//! entry points, and the owner-number helper.

use crate::apple_system::{host_errno, suspend};
use crate::loader::report;
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU32, Ordering};

/// Set in the lock word while some thread sleeps on it (Linux thread numbers never reach it).
const HAS_WAITERS: u32 = 1 << 31;

pub(super) fn register(registry: &mut Registry) {
    registry.function("os_unfair_lock_lock", lock as usize);
    registry.function("os_unfair_lock_trylock", try_lock as usize);
    registry.function("os_unfair_lock_unlock", unlock as usize);
    registry.function("os_unfair_lock_assert_owner", assert_owner as usize);
    registry.function("os_unfair_lock_assert_not_owner", assert_not_owner as usize);
    registry.function("os_unfair_recursive_lock_lock_with_options", lock_again as usize);
    registry.function("os_unfair_recursive_lock_trylock", try_lock_again as usize);
    registry.function("os_unfair_recursive_lock_unlock", unlock_once as usize);
    registry.function("os_unfair_recursive_lock_owned", is_held as usize);
}

/// `os_unfair_recursive_lock`: the thread that holds it may lock it again.
#[repr(C)]
struct RecursiveLock {
    lock: AtomicU32,
    /// How often its owner locked it beyond the first time; only the owner reads or writes it.
    count: AtomicU32,
}

extern "C" fn is_held(recursive: *const RecursiveLock) -> bool {
    unsafe { &*recursive }.lock.load(Ordering::Relaxed) & !HAS_WAITERS == own_number()
}

/// The options only say how to wait, which the system here decides.
extern "C" fn lock_again(recursive: *const RecursiveLock, _options: u32) {
    if !try_lock_again(recursive) {
        lock(unsafe { &(*recursive).lock });
    }
}

extern "C" fn try_lock_again(recursive: *const RecursiveLock) -> bool {
    if is_held(recursive) {
        unsafe { &*recursive }.count.fetch_add(1, Ordering::Relaxed);
        return true;
    }
    try_lock(unsafe { &(*recursive).lock })
}

extern "C" fn unlock_once(recursive: *const RecursiveLock) {
    if is_held(recursive) {
        let count = unsafe { &(*recursive).count };
        let more = count.load(Ordering::Relaxed);
        if more > 0 {
            count.store(more - 1, Ordering::Relaxed);
            return;
        }
    }
    unlock(unsafe { &(*recursive).lock });
}

extern "C" fn lock(word: *const AtomicU32) {
    let word = unsafe { &*word };
    let own = own_number();
    let Err(mut seen) = word.compare_exchange(0, own, Ordering::Acquire, Ordering::Relaxed) else {
        return;
    };
    loop {
        if seen & !HAS_WAITERS == own {
            stop("a thread locked an os_unfair_lock it already holds");
        }
        if seen == 0 {
            match word.compare_exchange(0, own, Ordering::Acquire, Ordering::Relaxed) {
                Ok(_) => return,
                Err(now) => seen = now,
            }
            continue;
        }
        let marked = seen | HAS_WAITERS;
        if seen != marked {
            if let Err(now) = word.compare_exchange(seen, marked, Ordering::Relaxed, Ordering::Relaxed) {
                seen = now;
                continue;
            }
        }
        // Taking a lock leaves errno alone, even when the futex wait returns early.
        let error = unsafe { *host_errno() };
        suspend::wait_while(word, marked, None);
        unsafe { *host_errno() = error };
        seen = word.load(Ordering::Relaxed);
    }
}

/// Never stops the game: trying a lock the thread already holds just fails.
extern "C" fn try_lock(word: *const AtomicU32) -> bool {
    unsafe { &*word }
        .compare_exchange(0, own_number(), Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
}

extern "C" fn unlock(word: *const AtomicU32) {
    let word = unsafe { &*word };
    if word.load(Ordering::Relaxed) & !HAS_WAITERS != own_number() {
        stop("a thread unlocked an os_unfair_lock it does not hold");
    }
    // Every sleeper wakes and marks the word again if it loses, so none is forgotten.
    if word.swap(0, Ordering::Release) & HAS_WAITERS != 0 {
        suspend::wake(word);
    }
}

extern "C" fn assert_owner(word: *const AtomicU32) {
    if unsafe { &*word }.load(Ordering::Relaxed) & !HAS_WAITERS != own_number() {
        stop("os_unfair_lock_assert_owner failed");
    }
}

extern "C" fn assert_not_owner(word: *const AtomicU32) {
    if unsafe { &*word }.load(Ordering::Relaxed) & !HAS_WAITERS == own_number() {
        stop("os_unfair_lock_assert_not_owner failed");
    }
}

/// The calling thread's Mach thread number, as `mach_thread_self` gives it.
fn own_number() -> u32 {
    thread_local! {
        static NUMBER: u32 = unsafe { libc::gettid() as u32 };
    }
    NUMBER
        .try_with(|number| *number)
        .unwrap_or_else(|_| unsafe { libc::gettid() as u32 })
}

/// iOS crashes the program on these mistakes.
fn stop(mistake: &str) -> ! {
    crate::log!("STOP: {mistake} (iOS crashes the game here)");
    report::finish(1);
}
