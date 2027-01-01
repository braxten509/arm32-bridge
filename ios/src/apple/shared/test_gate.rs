//! How tests wait for something that happens on another thread: the event itself wakes them.
//!
//! Used by unit tests across the iOS crate instead of sleeping or checking again. A test's callback
//! opens a `Gate` and the test waits on it; code that blocks a thread can tell a test so through
//! `about_to_block`, which the few places a test needs it call in test builds only.
//!
//! Main parts, in order: `HANG_LIMIT`, `Gate`, then the "this thread is about to block" hook.

use std::cell::RefCell;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::apple_system::threads::lasting::Lasting;

/// The longest any wait lasts. A passing test never gets here; it only ends a hung run.
pub const HANG_LIMIT: Duration = Duration::from_secs(20);

/// A door a test waits at until another thread opens it.
///
/// Each `open` is counted and wakes every waiter, so one gate serves a callback that runs once, a
/// count of callbacks, or a condition that the callbacks make true.
#[derive(Default)]
pub struct Gate {
    opens: Mutex<usize>,
    opened: Condvar,
}

impl Gate {
    pub const fn new() -> Gate {
        Gate {
            opens: Mutex::new(0),
            opened: Condvar::new(),
        }
    }

    /// Opens the gate once more. Record what happened before calling this.
    pub fn open(&self) {
        *self.opens.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        self.opened.notify_all();
    }

    /// How many times the gate has been opened so far, without waiting.
    pub fn opened(&self) -> usize {
        *self.opens.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until the gate has been opened at least once.
    pub fn wait(&self) {
        self.wait_for_opens(1);
    }

    /// Waits until the gate has been opened at least `count` times.
    pub fn wait_for_opens(&self, count: usize) {
        let opens = self.opens.lock().unwrap_or_else(PoisonError::into_inner);
        let (opens, limit) = self
            .opened
            .wait_timeout_while(opens, HANG_LIMIT, |opens| *opens < count)
            .unwrap_or_else(PoisonError::into_inner);
        let (seen, hung) = (*opens, limit.timed_out());
        drop(opens);
        assert!(!hung, "hung: the gate opened {seen} times, not {count}");
    }

    /// Waits until `done` is true, looking again only when the gate is opened.
    ///
    /// Whatever makes `done` true must open this gate afterwards.
    pub fn wait_until(&self, mut done: impl FnMut() -> bool) {
        let opens = self.opens.lock().unwrap_or_else(PoisonError::into_inner);
        let (opens, limit) = self
            .opened
            .wait_timeout_while(opens, HANG_LIMIT, |_| !done())
            .unwrap_or_else(PoisonError::into_inner);
        let hung = limit.timed_out();
        drop(opens);
        assert!(!hung, "hung: what the test waits for never happened");
    }
}

/// What to run when a thread next blocks at a place that says so; each thread has its own.
static ON_BLOCK: Lasting<RefCell<Option<Box<dyn FnOnce()>>>> = Lasting::new();

/// Opens `gate` when the calling thread is next about to block.
pub fn open_when_blocking(gate: &Arc<Gate>) {
    let gate = gate.clone();
    ON_BLOCK.with(|hook| *hook.borrow_mut() = Some(Box::new(move || gate.open())));
}

/// Clears any pending hook installed by [`open_when_blocking`] on this thread.
pub fn clear_when_blocking() {
    ON_BLOCK.with(|hook| *hook.borrow_mut() = None);
}

/// Called right before a thread blocks, while it still holds the lock its waker needs.
pub fn about_to_block() {
    let hook = ON_BLOCK.with(|hook| hook.borrow_mut().take());
    if let Some(hook) = hook {
        hook();
    }
}

static OFFLINE_SETTING: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Keeps the offline setting, which the whole test program shares, off until the guard is dropped.
///
/// For a test whose result depends on it. Take it before any other test lock or a turn as the main
/// thread, so that no two tests wait for each other.
pub fn keep_offline_setting_off() -> std::sync::RwLockReadGuard<'static, ()> {
    OFFLINE_SETTING
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Lets one test switch the offline setting while every test that depends on it waits.
pub fn take_offline_setting() -> std::sync::RwLockWriteGuard<'static, ()> {
    OFFLINE_SETTING
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
