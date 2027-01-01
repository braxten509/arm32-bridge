//! CoreFoundation's `CFRunLoopObserver`: calls an app gets at fixed points of each turn of a run loop.
//!
//! Used by `super::register`, `super::run_loop_control` (which keeps each loop's list), and
//! `core_data::run_loop`, whose turns call `tell_observers`. Some engines draw every frame from one.
//!
//! Uses `super::run_loop_control`, `crate::apple::core_data::run_loop`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `Activity`, `CFRunLoopObserverContext`, the observer table, `register`,
//! `tell_observers`, and the `CFRunLoopObserver*` C entry points.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::run_loop_control::loop_extras;
use crate::apple::core_data::run_loop::{current_run_loop, is_loop_common_mode};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const COMMON_MODES_NAME: &str = "kCFRunLoopCommonModes";
/// Core Animation commits layout and display as a `BeforeWaiting` observer at order `0x1e8480`.
const CORE_ANIMATION_COMMIT_ORDER: isize = 2_000_000;
/// Stack-buffered observer capacity so turns with few observers make zero heap allocations.
const INLINE_OBSERVERS: usize = 8;

/// The points of a run loop's turn, with the bits of `CFRunLoopActivity`.
#[derive(Clone, Copy)]
pub(in crate::apple::core_data) enum Activity {
    Entry = 1,
    BeforeTimers = 2,
    BeforeSources = 4,
    BeforeWaiting = 0x20,
    AfterWaiting = 0x40,
    Exit = 0x80,
}

/// C ABI layout of `CFRunLoopObserverContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFRunLoopObserverContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

struct ObserverState {
    activities: usize,
    repeats: bool,
    order: isize,
    callout: Option<extern "C" fn(Id, usize, usize)>,
    block: usize,
    context: CFRunLoopObserverContext,
    valid: bool,
    /// Its callout is running: a loop inside it does not call it again.
    running: bool,
}

static OBSERVER_CLASS: OnceLock<Class> = OnceLock::new();
static OBSERVER_TYPE_ID: OnceLock<usize> = OnceLock::new();
/// Bitmask of `CFRunLoopActivity` values that at least one added observer has ever requested.
static OBSERVED_ACTIVITIES: AtomicUsize = AtomicUsize::new(0);
/// Whether any added `BeforeWaiting` observer has `order < CORE_ANIMATION_COMMIT_ORDER`.
static BEFORE_WAITING_EARLY: AtomicBool = AtomicBool::new(false);
/// Whether any added `BeforeWaiting` observer has `order >= CORE_ANIMATION_COMMIT_ORDER`.
static BEFORE_WAITING_LATE: AtomicBool = AtomicBool::new(false);

fn observers() -> &'static Mutex<HashMap<Id, ObserverState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ObserverState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CFRunLoopObserver*` C functions and their class.
pub(super) fn register(registry: &mut Registry) {
    let observer_class = object::define_class("__CFRunLoopObserver", "NSObject", OBJECT_INSTANCE_SIZE);
    let observer_type_id = type_ids::bind_counted_class(observer_class);
    OBSERVER_CLASS.set(observer_class).ok();
    OBSERVER_TYPE_ID.set(observer_type_id).ok();
    registry.function("CFRunLoopObserverCreate", cf_run_loop_observer_create as usize);
    registry.function(
        "CFRunLoopObserverCreateWithHandler",
        cf_run_loop_observer_create_with_handler as usize,
    );
    registry.function("CFRunLoopObserverDoesRepeat", cf_run_loop_observer_does_repeat as usize);
    registry.function(
        "CFRunLoopObserverGetActivities",
        cf_run_loop_observer_get_activities as usize,
    );
    registry.function("CFRunLoopObserverGetContext", cf_run_loop_observer_get_context as usize);
    registry.function("CFRunLoopObserverGetOrder", cf_run_loop_observer_get_order as usize);
    registry.function("CFRunLoopObserverGetTypeID", cf_run_loop_observer_get_type_id as usize);
    registry.function("CFRunLoopObserverInvalidate", cf_run_loop_observer_invalidate as usize);
    registry.function("CFRunLoopObserverIsValid", cf_run_loop_observer_is_valid as usize);
}

/// Runs `change` if `observer` is still valid, with no invalidation able to come in between.
///
/// When `change` returns `true` (an observer was newly attached), records its activity bits so
/// hot run-loop turns skip locking and allocation whenever no matching observer exists. The
/// observers' table is locked before the loops' table wherever both are needed.
pub(super) fn while_valid_add(observer: Id, change: impl FnOnce() -> bool) {
    let table = observers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get(&observer).filter(|state| state.valid) else {
        return;
    };
    if change() {
        OBSERVED_ACTIVITIES.fetch_or(state.activities, Ordering::Relaxed);
        if state.activities & Activity::BeforeWaiting as usize != 0 {
            if state.order < CORE_ANIMATION_COMMIT_ORDER {
                BEFORE_WAITING_EARLY.store(true, Ordering::Relaxed);
            } else {
                BEFORE_WAITING_LATE.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// Calls the current loop's observers that wait for `activity` in `mode`, lowest order first.
pub(in crate::apple::core_data) fn tell_observers(mode: &str, activity: Activity) {
    if OBSERVED_ACTIVITIES.load(Ordering::Relaxed) & activity as usize == 0 {
        return;
    }
    tell_matching(mode, activity, |_| true);
}

/// Calls `BeforeWaiting` observers ordered before (`after_commit == false`) or at/after
/// (`after_commit == true`) Core Animation's commit order (`2_000_000`).
pub(in crate::apple::core_data) fn tell_before_waiting(mode: &str, after_commit: bool) {
    let present = if after_commit {
        BEFORE_WAITING_LATE.load(Ordering::Relaxed)
    } else {
        BEFORE_WAITING_EARLY.load(Ordering::Relaxed)
    };
    if !present {
        return;
    }
    tell_matching(mode, Activity::BeforeWaiting, |order| {
        if after_commit {
            order >= CORE_ANIMATION_COMMIT_ORDER
        } else {
            order < CORE_ANIMATION_COMMIT_ORDER
        }
    });
}

/// Stack-backed small list so turns with up to `INLINE_OBSERVERS` entries never allocate.
struct SmallList<T: Copy> {
    inline: [T; INLINE_OBSERVERS],
    count: usize,
    overflow: Vec<T>,
}

impl<T: Copy> SmallList<T> {
    fn new(zero: T) -> Self {
        Self {
            inline: [zero; INLINE_OBSERVERS],
            count: 0,
            overflow: Vec::new(),
        }
    }

    fn push(&mut self, value: T) {
        if !self.overflow.is_empty() {
            self.overflow.push(value);
        } else if self.count < INLINE_OBSERVERS {
            self.inline[self.count] = value;
            self.count += 1;
        } else {
            self.overflow.reserve(INLINE_OBSERVERS * 2);
            self.overflow.extend_from_slice(&self.inline);
            self.overflow.push(value);
        }
    }

    fn as_slice(&self) -> &[T] {
        if self.overflow.is_empty() {
            &self.inline[..self.count]
        } else {
            &self.overflow
        }
    }

    fn as_mut_slice(&mut self) -> &mut [T] {
        if self.overflow.is_empty() {
            &mut self.inline[..self.count]
        } else {
            &mut self.overflow
        }
    }

    fn is_empty(&self) -> bool {
        self.count == 0 && self.overflow.is_empty()
    }
}

fn tell_matching(mode: &str, activity: Activity, accept: impl Fn(isize) -> bool) {
    let run_loop = current_run_loop();
    let mut listed = SmallList::new(0usize);
    {
        let extras = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(entry) = extras.get(&run_loop) {
            for (added, list) in &entry.observers {
                if added == mode || (added == COMMON_MODES_NAME && is_loop_common_mode(run_loop, mode)) {
                    for &observer in list {
                        listed.push(observer);
                    }
                }
            }
        }
    }
    if listed.is_empty() {
        return;
    }
    let mut due = SmallList::new((0isize, 0usize));
    {
        let table = observers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for &observer in listed.as_slice() {
            if let Some(state) = table.get(&observer) {
                if state.valid && state.activities & activity as usize != 0 && accept(state.order) {
                    due.push((state.order, observer));
                }
            }
        }
    }
    if due.is_empty() {
        return;
    }
    let slice = due.as_mut_slice();
    let count = if slice.len() > 1 {
        slice.sort_by_key(|&(order, _)| order);
        let mut unique = 1;
        for index in 1..slice.len() {
            if slice[index] != slice[unique - 1] {
                slice[unique] = slice[index];
                unique += 1;
            }
        }
        unique
    } else {
        slice.len()
    };
    let entries = &due.as_slice()[..count];
    for &(_, observer) in entries {
        counted::retain(observer);
    }
    for &(_, observer) in entries {
        call_out(observer, activity);
        counted::release(observer);
    }
}

/// Runs one observer's function or block, unless it is running already or was ended meanwhile.
fn call_out(observer: Id, activity: Activity) {
    let (callout, block, info, repeats) = {
        let mut table = observers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&observer).filter(|state| state.valid && !state.running) else {
            return;
        };
        state.running = true;
        (state.callout, state.block, state.context.info, state.repeats)
    };
    if let Some(callout) = callout {
        callout(observer, activity as usize, info);
    } else if block != 0 {
        let header = block as *const BlockHeader;
        // The handler is a `void (^)(CFRunLoopObserverRef, CFRunLoopActivity)`.
        let invoke: extern "C" fn(usize, Id, usize) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(block, observer, activity as usize);
    }
    if let Some(state) = observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&observer)
    {
        state.running = false;
    }
    if !repeats {
        cf_run_loop_observer_invalidate(observer);
    }
}

fn clean_up_observer(object_id: Id) {
    let removed = observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        let _ = state.callout;
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
        if state.block != 0 {
            block_release(state.block as *mut BlockHeader);
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_run_loop_observer_get_type_id() -> usize {
    *OBSERVER_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_run_loop_observer_create(
    _allocator: usize,
    activities: usize,
    repeats: bool,
    order: isize,
    callout: Option<extern "C" fn(Id, usize, usize)>,
    context: *const CFRunLoopObserverContext,
) -> Id {
    let Some(&class) = OBSERVER_CLASS.get() else {
        return 0;
    };
    let mut stored = if context.is_null() {
        CFRunLoopObserverContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = stored.retain {
        stored.info = retain(stored.info);
    }
    let object_id = runtime::alloc_instance(class);
    observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            ObserverState {
                activities,
                repeats,
                order,
                callout,
                block: 0,
                context: stored,
                valid: true,
                running: false,
            },
        );
    counted::track(object_id, clean_up_observer);
    object_id
}

extern "C" fn cf_run_loop_observer_create_with_handler(
    _allocator: usize,
    activities: usize,
    repeats: bool,
    order: isize,
    block: usize,
) -> Id {
    let Some(&class) = OBSERVER_CLASS.get() else {
        return 0;
    };
    let copied = if block != 0 {
        block_copy(block as *mut BlockHeader) as usize
    } else {
        0
    };
    let object_id = runtime::alloc_instance(class);
    observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            ObserverState {
                activities,
                repeats,
                order,
                callout: None,
                block: copied,
                context: CFRunLoopObserverContext::default(),
                valid: true,
                running: false,
            },
        );
    counted::track(object_id, clean_up_observer);
    object_id
}

extern "C" fn cf_run_loop_observer_does_repeat(observer: Id) -> bool {
    observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&observer)
        .is_some_and(|state| state.repeats)
}

extern "C" fn cf_run_loop_observer_get_activities(observer: Id) -> usize {
    observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&observer)
        .map_or(0, |state| state.activities)
}

extern "C" fn cf_run_loop_observer_get_context(observer: Id, context: *mut CFRunLoopObserverContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&observer)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_run_loop_observer_get_order(observer: Id) -> isize {
    observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&observer)
        .map_or(0, |state| state.order)
}

/// Ends an observer and takes it out of every loop it was added to.
extern "C" fn cf_run_loop_observer_invalidate(observer: Id) {
    let mut held = 0;
    {
        let mut states = observers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = states.get_mut(&observer) {
            state.valid = false;
        }
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for list in table.values_mut().flat_map(|entry| entry.observers.values_mut()) {
            let before = list.len();
            list.retain(|&item| item != observer);
            held += before - list.len();
        }
    }
    (0..held).for_each(|_| counted::release(observer));
}

extern "C" fn cf_run_loop_observer_is_valid(observer: Id) -> bool {
    observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&observer)
        .is_some_and(|state| state.valid)
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::super::run_loop_control::cf_run_loop_add_observer;
    use super::*;
    use crate::apple::core_data::run_loop::run_this_threads_loop_in;
    use crate::apple::core_data::string;
    use crate::loader::run;

    /// Other tests turn the shared main loop too, but never in this mode.
    const OWN_MODE: &str = "ObserverOrderMode";

    type Calls = Mutex<Vec<(isize, usize)>>;

    extern "C" fn note_call(observer: Id, activity: usize, calls: usize) {
        // SAFETY: the test hands its own list, which outlives its observers' turns.
        let calls = unsafe { &*(calls as *const Calls) };
        calls
            .lock()
            .unwrap()
            .push((cf_run_loop_observer_get_order(observer), activity));
    }

    /// Lowest order first whatever was added first; one that does not repeat is called once.
    #[own_test]
    fn observers_are_called_in_their_order_and_single_ones_once() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(run::setup);
        let calls = Calls::default();
        let context = CFRunLoopObserverContext {
            info: &calls as *const Calls as usize,
            ..Default::default()
        };
        let (entry, exit) = (Activity::Entry as usize, Activity::Exit as usize);
        let add = |activities: usize, repeats: bool, order: isize| {
            let observer = cf_run_loop_observer_create(0, activities, repeats, order, Some(note_call), &context);
            cf_run_loop_add_observer(current_run_loop(), observer, string::hand_out(OWN_MODE));
            observer
        };
        let repeating = add(entry | exit, true, 5);
        let single = add(entry, false, -5);
        run_this_threads_loop_in(OWN_MODE);
        run_this_threads_loop_in(OWN_MODE);
        cf_run_loop_observer_invalidate(repeating);
        run_this_threads_loop_in(OWN_MODE);
        let first_turn = [(-5, entry), (5, entry), (5, exit)];
        let second_turn = [(5, entry), (5, exit)];
        assert_eq!(*calls.lock().unwrap(), [&first_turn[..], &second_turn[..]].concat());
        assert!(!cf_run_loop_observer_is_valid(single));
    }
}
