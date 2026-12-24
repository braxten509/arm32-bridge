//! The threads this layer runs for itself, which games must not see, suspend, or handle faults on.
//!
//! Used by `super::exception_delivery` (which never forwards a fault of its own threads) and
//! `super::thread_state` (`task_threads` leaves them out). Uses only atomics and `gettid`, so
//! the check is safe inside a signal handler.
//!
//! Main parts, in order: the thread table, `InternalThread`, `mark_current`, and `is_internal`.

use std::sync::atomic::{AtomicI32, Ordering};

/// Room for the exception relay and one delivery thread per fault slot, with some spare.
const INTERNAL_THREAD_SLOTS: usize = 32;

static INTERNAL_THREADS: [AtomicI32; INTERNAL_THREAD_SLOTS] = [const { AtomicI32::new(0) }; INTERNAL_THREAD_SLOTS];

/// Keeps the calling thread marked as internal until dropped.
pub(super) struct InternalThread(Option<&'static AtomicI32>);

impl Drop for InternalThread {
    fn drop(&mut self) {
        if let Some(cell) = self.0 {
            cell.store(0, Ordering::Release);
        }
    }
}

/// Marks the calling thread as one of this layer's own.
pub(super) fn mark_current() -> InternalThread {
    let thread_id = unsafe { libc::gettid() };
    InternalThread(INTERNAL_THREADS.iter().find(|cell| {
        cell.compare_exchange(0, thread_id, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }))
}

/// Whether `thread_id` is one of this layer's own threads.
pub(super) fn is_internal(thread_id: i32) -> bool {
    thread_id != 0
        && INTERNAL_THREADS
            .iter()
            .any(|cell| cell.load(Ordering::Acquire) == thread_id)
}
