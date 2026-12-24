//! The reentrant lock of a JavaScript context group, and the work that waits until it is free.
//!
//! Used by `super::runtime` to serialise the threads entering one QuickJS runtime, and by the
//! class, `ArrayBuffer`, block, and object finalizers. Those run inside QuickJS's garbage
//! collector, where the lock must stay held and guest code must not run, so they only queue.
//!
//! Uses `rquickjs_sys`, `super::classes`, `crate::apple::shared::counted`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: per-thread counters, the `Deferred` work kinds, `RecursiveLock` with its
//! guard, the outermost-entry question, `defer`, and the queue runner.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Condvar, Mutex};
use std::thread::{self, ThreadId};

use rquickjs_sys as quickjs;

use super::classes::{self, JavaScriptClassHandle};
use super::handles::ObjectHandle;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_release, BlockHeader};

thread_local! {
    /// Lock levels this thread holds right now, over all groups.
    static HELD_LEVELS: Cell<usize> = const { Cell::new(0) };
    /// Guest callbacks this thread is inside of, started from JavaScript.
    static CALLBACK_LEVELS: Cell<usize> = const { Cell::new(0) };
    static DEFERRED: RefCell<VecDeque<Deferred>> = const { RefCell::new(VecDeque::new()) };
    static RUNNING_DEFERRED: Cell<bool> = const { Cell::new(false) };
}

/// Guest-visible work found by the garbage collector, run once no lock is held.
pub(super) enum Deferred {
    /// The `finalize` callbacks of a collected class instance.
    Finalize {
        object: ObjectHandle,
        class_handle: JavaScriptClassHandle,
        private_data: usize,
    },
    /// The `bytesDeallocator` of a collected `ArrayBuffer` over guest memory.
    FreeBytes {
        deallocator: extern "C" fn(*mut c_void, *mut c_void),
        bytes: *mut c_void,
        context: *mut c_void,
    },
    /// An Objective-C block held by a collected function.
    ReleaseBlock(usize),
    /// An Objective-C object held by a collected wrapper.
    ReleaseObject(Id),
}

struct RecursiveLockState {
    owner: Option<ThreadId>,
    depth: usize,
    last_owner: Option<ThreadId>,
}

/// Reentrant mutex serializing threads entering a `ContextGroup` while allowing same-thread re-entry.
pub(super) struct RecursiveLock {
    state: Mutex<RecursiveLockState>,
    available: Condvar,
}

impl RecursiveLock {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(RecursiveLockState {
                owner: None,
                depth: 0,
                last_owner: None,
            }),
            available: Condvar::new(),
        }
    }

    pub(super) fn acquire(&self, runtime_pointer: *mut quickjs::JSRuntime) -> RecursiveGuard<'_> {
        let current_thread = thread::current().id();
        let mut state = self.state.lock().unwrap();
        while state.owner.is_some_and(|owner| owner != current_thread) {
            state = self.available.wait(state).unwrap();
        }
        let first_level = state.depth == 0;
        let changed_thread = state.last_owner != Some(current_thread);
        state.owner = Some(current_thread);
        state.last_owner = Some(current_thread);
        state.depth += 1;
        drop(state);
        HELD_LEVELS.with(|levels| levels.set(levels.get() + 1));
        // A re-entry from inside a callback keeps the outer stack limit, so that endless
        // JavaScript -> native -> JavaScript recursion still ends in a RangeError.
        let outside_callbacks = CALLBACK_LEVELS.with(Cell::get) == 0;
        if (changed_thread || (first_level && outside_callbacks)) && !runtime_pointer.is_null() {
            unsafe { quickjs::JS_UpdateStackTop(runtime_pointer) };
        }
        RecursiveGuard { lock: self }
    }

    /// Fully releases this thread's hold while `action` runs guest code, then takes it back.
    pub(super) fn run_unlocked<R>(&self, runtime_pointer: *mut quickjs::JSRuntime, action: impl FnOnce() -> R) -> R {
        let current_thread = thread::current().id();
        let saved_depth = {
            let mut state = self.state.lock().unwrap();
            if state.owner == Some(current_thread) && state.depth > 0 {
                let depth = state.depth;
                state.depth = 0;
                state.owner = None;
                self.available.notify_one();
                depth
            } else {
                0
            }
        };
        HELD_LEVELS.with(|levels| levels.set(levels.get() - saved_depth));
        CALLBACK_LEVELS.with(|levels| levels.set(levels.get() + 1));
        let outcome = action();
        CALLBACK_LEVELS.with(|levels| levels.set(levels.get() - 1));
        if saved_depth > 0 {
            let mut state = self.state.lock().unwrap();
            while state.owner.is_some() {
                state = self.available.wait(state).unwrap();
            }
            let changed_thread = state.last_owner != Some(current_thread);
            state.owner = Some(current_thread);
            state.last_owner = Some(current_thread);
            state.depth = saved_depth;
            drop(state);
            HELD_LEVELS.with(|levels| levels.set(levels.get() + saved_depth));
            if changed_thread && !runtime_pointer.is_null() {
                unsafe { quickjs::JS_UpdateStackTop(runtime_pointer) };
            }
        }
        outcome
    }
}

/// One held level of a `RecursiveLock`; dropping the thread's last one runs the deferred work.
pub(super) struct RecursiveGuard<'a> {
    lock: &'a RecursiveLock,
}

impl Drop for RecursiveGuard<'_> {
    fn drop(&mut self) {
        let mut state = self.lock.state.lock().unwrap();
        state.depth -= 1;
        if state.depth == 0 {
            state.owner = None;
            self.lock.available.notify_one();
        }
        drop(state);
        let still_held = HELD_LEVELS.with(|levels| {
            levels.set(levels.get() - 1);
            levels.get()
        });
        if still_held == 0 {
            run_deferred();
        }
    }
}

/// Reports whether this thread is in its outermost API call, with no JavaScript below it.
pub(super) fn at_outermost_entry() -> bool {
    HELD_LEVELS.with(Cell::get) == 1 && CALLBACK_LEVELS.with(Cell::get) == 0
}

/// Queues `work` until this thread holds no group lock.
pub(super) fn defer(work: Deferred) {
    DEFERRED.with(|queue| queue.borrow_mut().push_back(work));
}

fn run_deferred() {
    // Work may call back into JavaScriptCore; the running loop then picks up what that queues.
    if RUNNING_DEFERRED.with(|running| running.replace(true)) {
        return;
    }
    while let Some(work) = DEFERRED.with(|queue| queue.borrow_mut().pop_front()) {
        match work {
            Deferred::Finalize {
                object,
                class_handle,
                private_data,
            } => classes::finalize_object(object, class_handle, private_data),
            Deferred::FreeBytes {
                deallocator,
                bytes,
                context,
            } => deallocator(bytes, context),
            Deferred::ReleaseBlock(block) => block_release(block as *mut BlockHeader),
            Deferred::ReleaseObject(object) => counted::release(object),
        }
    }
    RUNNING_DEFERRED.with(|running| running.set(false));
}
