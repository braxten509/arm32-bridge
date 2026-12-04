//! Apple Foundation lock stand-ins (`NSLock`, `NSRecursiveLock`, `NSCondition`, `NSConditionLock`).
//!
//! Used by `crate::apple::register` to expose Foundation locking classes backed by `{ isa, *mut Lock }`.
//! Uses `crate::apple::shared::{object, stubs}`, `crate::apple_objects::runtime`,
//! `crate::loader::symbols::Registry`, `libc`, and `std::sync`.
//!
//! Main parts, in order: layout constants, `State` and `Lock` types, `register`, internal lock
//! acquisition/wait helpers, and Objective-C method handlers.

use std::sync::atomic::{AtomicPtr, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

const LOCK_INSTANCE_SIZE: usize = 16;
const LOCK_POINTER_OFFSET: usize = 8;
const CONDITION_WAIT_STEP: Duration = Duration::from_millis(1);

struct State {
    owner: u64,
    depth: u32,
    condition: isize,
}

pub struct Lock {
    state: Mutex<State>,
    wake: Condvar,
    recursive: bool,
}

/// Registers `NSLock`, `NSRecursiveLock`, `NSCondition`, and `NSConditionLock`.
pub fn register(_registry: &mut Registry) {
    let common: &[(&str, usize)] = &[
        ("lock", do_lock as usize),
        ("unlock", do_unlock as usize),
        ("tryLock", try_lock as usize),
        ("lockBeforeDate:", lock_before as usize),
        ("setName:", stubs::ignore_object as usize),
    ];
    let lock_class = define_class("NSLock", "NSObject", LOCK_INSTANCE_SIZE);
    methods(lock_class, common);
    let recursive_class = define_class("NSRecursiveLock", "NSObject", LOCK_INSTANCE_SIZE);
    methods(recursive_class, common);
    let condition_class = define_class("NSCondition", "NSObject", LOCK_INSTANCE_SIZE);
    methods(condition_class, common);
    methods(
        condition_class,
        &[
            ("wait", condition_wait as usize),
            ("waitUntilDate:", condition_wait_until as usize),
            ("signal", condition_signal as usize),
            ("broadcast", condition_signal as usize),
        ],
    );
    let condition_lock_class = define_class("NSConditionLock", "NSObject", LOCK_INSTANCE_SIZE);
    methods(condition_lock_class, common);
    methods(
        condition_lock_class,
        &[
            ("initWithCondition:", condition_lock_init as usize),
            ("condition", condition_lock_condition as usize),
            ("lockWhenCondition:", lock_when as usize),
            ("lockWhenCondition:beforeDate:", lock_when_before as usize),
            ("tryLockWhenCondition:", try_lock_when as usize),
            ("unlockWithCondition:", unlock_with as usize),
        ],
    );
}

fn current_thread_id() -> u64 {
    unsafe { libc::pthread_self() as u64 }
}

fn lock_of(object: Id) -> &'static Lock {
    unsafe {
        let slot = &*((object + LOCK_POINTER_OFFSET) as *const AtomicPtr<Lock>);
        let found = slot.load(Ordering::Acquire);
        if !found.is_null() {
            return &*found;
        }
        let class = runtime::lock().class_of(object);
        let recursive = runtime::lock().class_name(class) == "NSRecursiveLock";
        let made = Box::into_raw(Box::new(Lock {
            state: Mutex::new(State {
                owner: 0,
                depth: 0,
                condition: 0,
            }),
            wake: Condvar::new(),
            recursive,
        }));
        // Two threads may race here on a brand-new lock; keep the first.
        match slot.compare_exchange(std::ptr::null_mut(), made, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => &*made,
            Err(winner) => {
                drop(Box::from_raw(made));
                &*winner
            }
        }
    }
}

/// Seconds from now until an `NSDate` (0 means no date given).
fn seconds_until(date: Id) -> Option<f64> {
    if date == 0 {
        return None;
    }
    let selector = runtime::sel("timeIntervalSinceNow");
    let implementation = runtime::imp_for(date, selector)?;
    let method: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
    Some(method(date, selector))
}

/// Takes the lock, optionally only when `condition` matches, waiting at most `limit` seconds.
fn acquire(lock: &Lock, condition: Option<isize>, limit: Option<f64>) -> bool {
    let caller = current_thread_id();
    let deadline = limit.map(|seconds| Instant::now() + Duration::from_secs_f64(seconds.max(0.0)));
    let mut state = lock.state.lock().unwrap();
    loop {
        let free = state.depth == 0 || (lock.recursive && state.owner == caller);
        let condition_matches = condition.map(|expected| expected == state.condition).unwrap_or(true);
        if free && condition_matches {
            state.owner = caller;
            state.depth += 1;
            return true;
        }
        match deadline {
            None => state = lock.wake.wait(state).unwrap(),
            Some(at) => {
                let now = Instant::now();
                if now >= at {
                    return false;
                }
                state = lock.wake.wait_timeout(state, at - now).unwrap().0;
            }
        }
    }
}

fn release(lock: &Lock, condition: Option<isize>) {
    let mut state = lock.state.lock().unwrap();
    if state.depth > 0 {
        state.depth -= 1;
        if state.depth == 0 {
            state.owner = 0;
        }
    }
    if let Some(next_condition) = condition {
        state.condition = next_condition;
    }
    lock.wake.notify_all();
}

/// `NSCondition` wait: releases the lock, sleeps until signalled or timed out, and re-acquires it.
fn wait_condition(this: Id, limit: Option<f64>) -> bool {
    let lock = lock_of(this);
    let deadline = limit.map(|seconds| Instant::now() + Duration::from_secs_f64(seconds.max(0.0)));
    let mut state = lock.state.lock().unwrap();
    let depth = state.depth;
    state.depth = 0;
    state.owner = 0;
    let generation = state.condition;
    lock.wake.notify_all();
    let mut signalled = false;
    loop {
        if state.condition != generation {
            signalled = true;
        }
        if signalled && state.depth == 0 {
            break;
        }
        match deadline {
            None => state = lock.wake.wait(state).unwrap(),
            Some(at) => {
                let now = Instant::now();
                if now >= at && state.depth == 0 {
                    break;
                }
                let remaining = if at > now { at - now } else { CONDITION_WAIT_STEP };
                state = lock.wake.wait_timeout(state, remaining).unwrap().0;
            }
        }
    }
    state.depth = depth;
    state.owner = current_thread_id();
    signalled
}

extern "C" fn do_lock(this: Id, _: Sel) {
    acquire(lock_of(this), None, None);
}

extern "C" fn do_unlock(this: Id, _: Sel) {
    release(lock_of(this), None);
}

extern "C" fn try_lock(this: Id, _: Sel) -> bool {
    acquire(lock_of(this), None, Some(0.0))
}

extern "C" fn lock_before(this: Id, _: Sel, date: Id) -> bool {
    acquire(lock_of(this), None, seconds_until(date))
}

extern "C" fn condition_wait(this: Id, _: Sel) {
    wait_condition(this, None);
}

extern "C" fn condition_wait_until(this: Id, _: Sel, date: Id) -> bool {
    wait_condition(this, seconds_until(date))
}

/// Signals or broadcasts on an `NSCondition` so waiting threads notice the generation bump.
extern "C" fn condition_signal(this: Id, _: Sel) {
    let lock = lock_of(this);
    let mut state = lock.state.lock().unwrap();
    state.condition = state.condition.wrapping_add(1);
    lock.wake.notify_all();
}

extern "C" fn condition_lock_init(this: Id, _: Sel, condition: isize) -> Id {
    lock_of(this).state.lock().unwrap().condition = condition;
    this
}

extern "C" fn condition_lock_condition(this: Id, _: Sel) -> isize {
    lock_of(this).state.lock().unwrap().condition
}

extern "C" fn lock_when(this: Id, _: Sel, condition: isize) {
    acquire(lock_of(this), Some(condition), None);
}

extern "C" fn lock_when_before(this: Id, _: Sel, condition: isize, date: Id) -> bool {
    acquire(lock_of(this), Some(condition), seconds_until(date))
}

extern "C" fn try_lock_when(this: Id, _: Sel, condition: isize) -> bool {
    acquire(lock_of(this), Some(condition), Some(0.0))
}

extern "C" fn unlock_with(this: Id, _: Sel, condition: isize) {
    release(lock_of(this), Some(condition));
}
