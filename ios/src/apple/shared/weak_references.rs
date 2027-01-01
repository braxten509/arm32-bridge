//! Zeroing weak references (`objc_storeWeak`, `objc_loadWeakRetained`, and deallocation clearing).
//!
//! Tracks weak-reference slot addresses per object, respects custom `allowsWeakReference`,
//! `retainWeakReference`, and `_tryRetain` overrides on self-counted classes without holding the
//! weak lock across Objective-C calls, and zeroes all slots when an object ends.
//!
//! Used by `super::counted` (which re-exports `store_weak`, `load_weak_retained`, and
//! `forget_weak_block`). Uses `super::{counted, game_objects, self_counted}` and
//! `crate::apple_objects::runtime::Id`.
//!
//! Main parts, in order: weak-table state, `store_weak`, `load_weak_retained`, and weak clearing.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};

use super::counted::{counted_class, game_count, is_ending, is_plausible_object, is_tracked, retain, try_retain_live};
use super::self_counted::WeakLoadKind;
use super::{game_objects, self_counted};
use crate::apple_objects::runtime::Id;

/// Weak-reference slot addresses registered for each tracked object.
static WEAK: Mutex<Option<HashMap<Id, Vec<usize>>>> = Mutex::new(None);
/// Objects currently being weakly retained outside `WEAK`, and the threads holding each pin.
static WEAK_LOADING: Mutex<Option<HashMap<Id, Vec<libc::pthread_t>>>> = Mutex::new(None);
/// Number of active `WeakLoadPin` guards across all threads; zero skips locking in `wait_for_weak_loads`.
static WEAK_LOADING_COUNT: AtomicUsize = AtomicUsize::new(0);
/// Wakes threads waiting in `wait_for_weak_loads` when an object's last weak-load pin drops.
static WEAK_LOAD_DONE: Condvar = Condvar::new();
/// Whether a block was ever referred to weakly, so that freeing one rarely needs a lock.
static WEAK_BLOCKS: AtomicBool = AtomicBool::new(false);

struct WeakLoadPin(Id);

/// Which thread this is. Rust's own `thread::current()` stops the program late in a thread's end,
/// where a game may still load a weak reference.
fn current_thread() -> libc::pthread_t {
    unsafe { libc::pthread_self() }
}

impl Drop for WeakLoadPin {
    fn drop(&mut self) {
        let current = current_thread();
        let mut guard = WEAK_LOADING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut emptied = false;
        if let Some(table) = guard.as_mut() {
            if let Some(holders) = table.get_mut(&self.0) {
                if let Some(position) = holders.iter().rposition(|&id| id == current) {
                    holders.remove(position);
                }
                if holders.is_empty() {
                    table.remove(&self.0);
                    emptied = true;
                }
            }
        }
        // Lowered after removing the table entry so any waiter that sees 0 synchronizes-with
        // all memory accesses made during the unlocked weak-retain attempt.
        WEAK_LOADING_COUNT.fetch_sub(1, Ordering::Release);
        if emptied {
            WEAK_LOAD_DONE.notify_all();
        }
    }
}

/// Pins `object` while the caller still holds `WEAK` (and has verified `!is_ending(object)`).
fn pin_for_weak_load(object: Id) -> WeakLoadPin {
    let mut guard = WEAK_LOADING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .get_or_insert_with(HashMap::new)
        .entry(object)
        .or_default()
        .push(current_thread());
    WEAK_LOADING_COUNT.fetch_add(1, Ordering::Release);
    WeakLoadPin(object)
}

/// Waits until no other thread is inside an unlocked weak load on `object`.
///
/// Must never be called while `WEAK` or any runtime lock is held. In the common case (no active
/// pins anywhere), this returns after one `Acquire` load of `WEAK_LOADING_COUNT`, with no lock
/// without asking which thread this is.
///
/// A pin is only created inside `load_weak_retained` while holding `WEAK` after verifying
/// `*location == object && !is_ending(object)`, raising `WEAK_LOADING_COUNT` before `WEAK` is
/// unlocked. Every freeing site (`forget_weak_block`, `counted::root_release`,
/// `instances::dispose`, and `endings::end`) clears weak slots under `WEAK` before waiting.
///
/// Any weak load that acquired `WEAK` before clearing synchronized-with the clearing side's `WEAK`
/// lock, so its increment happens-before the `Acquire` load here (if the load reads 0, it
/// synchronizes-with `WeakLoadPin::drop`'s `Release` decrement after the pin was removed). Any
/// weak load acquiring `WEAK` after clearing sees `is_ending(object)` or `*location == 0`.
///
/// We do not skip this wait merely because `clear_weak` found no `WEAK` entry when
/// `WEAK_LOADING_COUNT > 0`: another thread could clear the last weak slot with `store_weak(s, 0)`
/// after a concurrent `load_weak_retained` already pinned `object`. Blocks with `!WEAK_BLOCKS`
/// safely skip both `clear_weak` and this wait because `WEAK_BLOCKS` is monotonic.
pub fn wait_for_weak_loads(object: Id) {
    if object == 0 || WEAK_LOADING_COUNT.load(Ordering::Acquire) == 0 {
        return;
    }
    let current = current_thread();
    let mut guard = WEAK_LOADING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while guard
        .as_ref()
        .and_then(|table| table.get(&object))
        .is_some_and(|holders| holders.iter().any(|&id| id != current))
    {
        guard = WEAK_LOAD_DONE
            .wait(guard)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

pub(super) fn weak() -> MutexGuard<'static, Option<HashMap<Id, Vec<usize>>>> {
    WEAK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Implements `objc_storeWeak` / `objc_initWeak`: updates `location` to refer weakly to `object`.
pub fn store_weak(location: *mut Id, object: Id) -> Id {
    if location.is_null() {
        return object;
    }
    // Ask custom `allowsWeakReference` / `_isDeallocating` outside the weak lock so re-entrant
    // Objective-C or GC code cannot deadlock against weak-table updates.
    let object = if object != 0 && self_counted::allows_weak(object) == Some(false) {
        0
    } else {
        object
    };
    let mut guard = weak();
    let object = if is_ending(object) || game_objects::is_remainder(object) {
        0
    } else {
        object
    };
    let old = unsafe { std::mem::replace(&mut *location, object) };
    if old != 0 || object != 0 {
        let table = guard.get_or_insert_with(HashMap::new);
        if let Some(list) = table.get_mut(&old) {
            list.retain(|&slot| slot != location as usize);
            if list.is_empty() {
                table.remove(&old);
            }
        }
        if counted_class(object) {
            if is_tracked(object) {
                table.entry(object).or_default().push(location as usize);
            } else {
                // Already gone: a weak reference to it reads nil, as on Apple.
                unsafe { *location = 0 };
                return 0;
            }
        } else if !self_counted::counts_itself(object) && game_count(object) == Some(0) {
            unsafe { *location = 0 };
            return 0;
        } else if is_plausible_object(object) {
            if self_counted::is_block(object) {
                WEAK_BLOCKS.store(true, Ordering::Release);
            }
            // Never counted, or self-counted: `object_dispose` / `objc_destructInstance` clears it.
            table.entry(object).or_default().push(location as usize);
        }
    }
    object
}

/// A block's last strong reference is gone: weak ones read nil before its memory is freed.
pub fn forget_weak_block(block: Id) {
    if WEAK_BLOCKS.load(Ordering::Acquire) {
        clear_weak(block);
        wait_for_weak_loads(block);
    }
}

/// Implements `objc_loadWeakRetained`: returns the retained object (+1), or nil once freed.
pub fn load_weak_retained(location: *const Id) -> Id {
    if location.is_null() {
        return 0;
    }
    // Under the weak lock, so the object cannot be cleared halfway through loading.
    let guard = weak();
    let object = unsafe { *location };
    if object == 0 || is_ending(object) {
        return 0;
    }
    // Pin `object` while still holding `WEAK` so storage cannot be freed between unlocking
    // and calling a block's or custom class's `retainWeakReference` / `retain` outside `WEAK`.
    match self_counted::weak_load_kind(object) {
        WeakLoadKind::RetainWeakly => {
            let _pin = pin_for_weak_load(object);
            drop(guard);
            return if self_counted::retain_weakly(object) == Some(true) {
                object
            } else {
                0
            };
        }
        WeakLoadKind::Retain => {
            let _pin = pin_for_weak_load(object);
            drop(guard);
            return retain(object);
        }
        WeakLoadKind::None => {}
    }
    if counted_class(object) {
        return if try_retain_live(object) == Some(true) {
            object
        } else {
            0
        };
    }
    if let Some(held) = game_objects::add_holder_if_held(object) {
        return if held { object } else { 0 };
    }
    // A game's own `-retain` may use weak references itself. Its objects are never freed.
    drop(guard);
    retain(object)
}

/// Zeroes all registered weak references to an object whose last reference just ended.
pub(super) fn clear_weak(object: Id) {
    if let Some(list) = weak().as_mut().and_then(|entries| entries.remove(&object)) {
        for location in list {
            let slot = location as *mut Id;
            unsafe {
                if *slot == object {
                    *slot = 0;
                }
            }
        }
    }
}
