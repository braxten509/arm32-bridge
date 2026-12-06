//! CoreFoundation `CFRunLoop` mode/run/block management and `CFRunLoopObserver` functions.
//!
//! Used by `super::register` at startup and integrated with `core_data::run_loop` and
//! `super::run_loop_sources` for observer, source, and timer registration per mode.
//!
//! Uses `super::run_loop_sources`, `crate::apple::core_data::{collections, run_loop, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `CFRunLoopObserverContext`, observer/loop state tables, `register`,
//! `CFRunLoop*` mode/run/block calls, and `CFRunLoopObserver*` C entry points.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::run_loop_sources::{cf_run_loop_source_signal, next_timer_fire_date_for, schedule_timer_wakeup, sources};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::services::extras;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const DEFAULT_MODE_NAME: &str = "kCFRunLoopDefaultMode";
const COMMON_MODES_NAME: &str = "kCFRunLoopCommonModes";
const RUN_LOOP_SLICE_SECONDS: f64 = 0.01;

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
}

#[derive(Default)]
struct RunLoopExtras {
    common_modes: HashSet<String>,
    observers: HashMap<String, Vec<Id>>,
    sources: HashMap<String, Vec<Id>>,
    timers: HashMap<String, Vec<Id>>,
    stopped: bool,
}

static RUN_LOOP_TYPE_ID: OnceLock<usize> = OnceLock::new();
static OBSERVER_CLASS: OnceLock<Class> = OnceLock::new();
static OBSERVER_TYPE_ID: OnceLock<usize> = OnceLock::new();

fn observers() -> &'static Mutex<HashMap<Id, ObserverState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ObserverState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn loop_extras() -> &'static Mutex<HashMap<Id, RunLoopExtras>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, RunLoopExtras>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CFRunLoop*` control calls and `CFRunLoopObserver*` C functions.
pub(super) fn register(registry: &mut Registry) {
    let run_loop_class = runtime::class_named("NSRunLoop");
    if run_loop_class != 0 {
        RUN_LOOP_TYPE_ID.set(type_ids::register(run_loop_class)).ok();
    }
    let observer_class = object::define_class("__CFRunLoopObserver", "NSObject", OBJECT_INSTANCE_SIZE);
    let observer_type_id = type_ids::bind_counted_class(observer_class);
    OBSERVER_CLASS.set(observer_class).ok();
    OBSERVER_TYPE_ID.set(observer_type_id).ok();

    registry.function("CFRunLoopAddCommonMode", cf_run_loop_add_common_mode as usize);
    registry.function("CFRunLoopAddObserver", cf_run_loop_add_observer as usize);
    registry.function("CFRunLoopAddSource", cf_run_loop_add_source as usize);
    registry.function("CFRunLoopAddTimer", cf_run_loop_add_timer as usize);
    registry.function("CFRunLoopContainsObserver", cf_run_loop_contains_observer as usize);
    registry.function("CFRunLoopContainsSource", cf_run_loop_contains_source as usize);
    registry.function("CFRunLoopContainsTimer", cf_run_loop_contains_timer as usize);
    registry.function("CFRunLoopCopyAllModes", cf_run_loop_copy_all_modes as usize);
    registry.function("CFRunLoopCopyCurrentMode", cf_run_loop_copy_current_mode as usize);
    registry.function(
        "CFRunLoopGetNextTimerFireDate",
        cf_run_loop_get_next_timer_fire_date as usize,
    );
    registry.function("CFRunLoopGetTypeID", cf_run_loop_get_type_id as usize);
    registry.function("CFRunLoopIsWaiting", cf_run_loop_is_waiting as usize);
    registry.function("CFRunLoopPerformBlock", cf_run_loop_perform_block as usize);
    registry.function("CFRunLoopRemoveObserver", cf_run_loop_remove_observer as usize);
    registry.function("CFRunLoopRemoveSource", cf_run_loop_remove_source as usize);
    registry.function("CFRunLoopRemoveTimer", cf_run_loop_remove_timer as usize);
    registry.function("CFRunLoopRun", cf_run_loop_run as usize);
    registry.function("CFRunLoopStop", cf_run_loop_stop as usize);
    registry.function("CFRunLoopWakeUp", cf_run_loop_wake_up as usize);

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

fn mode_key(mode: Id) -> String {
    if mode == 0 {
        DEFAULT_MODE_NAME.to_string()
    } else {
        string::get(mode)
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

extern "C" fn cf_run_loop_get_type_id() -> usize {
    *RUN_LOOP_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_run_loop_add_common_mode(run_loop_id: Id, mode: Id) {
    if run_loop_id == 0 || mode == 0 {
        return;
    }
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(run_loop_id)
        .or_default()
        .common_modes
        .insert(mode_key(mode));
}

extern "C" fn cf_run_loop_add_observer(run_loop_id: Id, observer: Id, mode: Id) {
    if run_loop_id == 0 || observer == 0 {
        return;
    }
    let key = mode_key(mode);
    let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let list = table.entry(run_loop_id).or_default().observers.entry(key).or_default();
    if !list.contains(&observer) {
        list.push(observer);
        counted::retain(observer);
    }
}

extern "C" fn cf_run_loop_remove_observer(run_loop_id: Id, observer: Id, mode: Id) {
    if run_loop_id == 0 || observer == 0 {
        return;
    }
    let key = mode_key(mode);
    let removed = {
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&run_loop_id)
            .and_then(|entry| entry.observers.get_mut(&key))
            .is_some_and(|list| {
                let before = list.len();
                list.retain(|&item| item != observer);
                list.len() != before
            })
    };
    if removed {
        counted::release(observer);
    }
}

extern "C" fn cf_run_loop_contains_observer(run_loop_id: Id, observer: Id, mode: Id) -> bool {
    let key = mode_key(mode);
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
        .and_then(|entry| entry.observers.get(&key))
        .is_some_and(|list| list.contains(&observer))
}

extern "C" fn cf_run_loop_add_source(run_loop_id: Id, source: Id, mode: Id) {
    if run_loop_id == 0 || source == 0 {
        return;
    }
    let key = mode_key(mode);
    let added = {
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let list = table
            .entry(run_loop_id)
            .or_default()
            .sources
            .entry(key.clone())
            .or_default();
        if list.contains(&source) {
            false
        } else {
            list.push(source);
            true
        }
    };
    if !added {
        return;
    }
    counted::retain(source);
    let schedule_call = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&source).map(|state| {
            state.scheduled_loops.push((run_loop_id, key.clone()));
            (state.context.schedule, state.context.info, state.signaled)
        })
    };
    if let Some((schedule, info, signaled)) = schedule_call {
        if let Some(callback) = schedule {
            callback(info, run_loop_id, if mode != 0 { mode } else { string::make(&key) });
        }
        if signaled {
            cf_run_loop_source_signal(source);
        }
    }
}

extern "C" fn cf_run_loop_remove_source(run_loop_id: Id, source: Id, mode: Id) {
    if run_loop_id == 0 || source == 0 {
        return;
    }
    let key = mode_key(mode);
    let removed = {
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&run_loop_id)
            .and_then(|entry| entry.sources.get_mut(&key))
            .is_some_and(|list| {
                let before = list.len();
                list.retain(|&item| item != source);
                list.len() != before
            })
    };
    if !removed {
        return;
    }
    let cancel_call = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&source).map(|state| {
            state
                .scheduled_loops
                .retain(|(rl, saved_mode)| !(*rl == run_loop_id && *saved_mode == key));
            (state.context.cancel, state.context.info)
        })
    };
    if let Some((Some(cancel), info)) = cancel_call {
        cancel(info, run_loop_id, if mode != 0 { mode } else { string::make(&key) });
    }
    counted::release(source);
}

extern "C" fn cf_run_loop_contains_source(run_loop_id: Id, source: Id, mode: Id) -> bool {
    let key = mode_key(mode);
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
        .and_then(|entry| entry.sources.get(&key))
        .is_some_and(|list| list.contains(&source))
}

extern "C" fn cf_run_loop_add_timer(run_loop_id: Id, timer: Id, mode: Id) {
    if run_loop_id == 0 || timer == 0 {
        return;
    }
    let key = mode_key(mode);
    let added = {
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let list = table.entry(run_loop_id).or_default().timers.entry(key).or_default();
        if list.contains(&timer) {
            false
        } else {
            list.push(timer);
            true
        }
    };
    if added {
        counted::retain(timer);
        schedule_timer_wakeup(run_loop_id, timer);
    }
}

extern "C" fn cf_run_loop_remove_timer(run_loop_id: Id, timer: Id, mode: Id) {
    if run_loop_id == 0 || timer == 0 {
        return;
    }
    let key = mode_key(mode);
    let removed = {
        let mut table = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .get_mut(&run_loop_id)
            .and_then(|entry| entry.timers.get_mut(&key))
            .is_some_and(|list| {
                let before = list.len();
                list.retain(|&item| item != timer);
                list.len() != before
            })
    };
    if removed {
        super::run_loop_sources::unschedule_timer_wakeup(timer);
        counted::release(timer);
    }
}

extern "C" fn cf_run_loop_contains_timer(run_loop_id: Id, timer: Id, mode: Id) -> bool {
    let key = mode_key(mode);
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
        .and_then(|entry| entry.timers.get(&key))
        .is_some_and(|list| list.contains(&timer))
}

extern "C" fn cf_run_loop_copy_all_modes(run_loop_id: Id) -> Id {
    let mut modes = HashSet::new();
    modes.insert(DEFAULT_MODE_NAME.to_string());
    if let Some(entry) = loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
    {
        modes.extend(entry.common_modes.iter().cloned());
        modes.extend(entry.observers.keys().cloned());
        modes.extend(entry.sources.keys().cloned());
        modes.extend(entry.timers.keys().cloned());
    }
    let list: Vec<Id> = modes.into_iter().map(|mode| string::make(&mode)).collect();
    collections::array_from(&list)
}

extern "C" fn cf_run_loop_copy_current_mode(run_loop_id: Id) -> Id {
    if run_loop_id == 0 {
        return 0;
    }
    let current = runtime::send(run_loop_id, "currentMode", &[]);
    if current == 0 {
        0
    } else {
        string::make(&string::get(current))
    }
}

extern "C" fn cf_run_loop_get_next_timer_fire_date(run_loop_id: Id, mode: Id) -> f64 {
    let key = mode_key(mode);
    let timer_ids = loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&run_loop_id)
        .and_then(|entry| {
            entry
                .timers
                .get(&key)
                .or_else(|| entry.timers.get(COMMON_MODES_NAME))
                .cloned()
        })
        .unwrap_or_default();
    next_timer_fire_date_for(&timer_ids)
}

extern "C" fn cf_run_loop_is_waiting(_run_loop_id: Id) -> bool {
    false
}

extern "C" fn cf_run_loop_perform_block(run_loop_id: Id, _mode: Id, block: usize) {
    if block == 0 {
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    run_loop::post_to_object(run_loop_id, run_loop::Work::Block(copied));
}

extern "C" fn cf_run_loop_run() {
    let current = runtime::send(runtime::class_named("NSRunLoop"), "currentRunLoop", &[]);
    if let Some(entry) = loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&current)
    {
        entry.stopped = false;
    }
    let deadline = extras::date(extras::now_since_2001() + RUN_LOOP_SLICE_SECONDS);
    runtime::send(
        current,
        "runMode:beforeDate:",
        &[string::make(DEFAULT_MODE_NAME), deadline],
    );
}

extern "C" fn cf_run_loop_stop(run_loop_id: Id) {
    if run_loop_id == 0 {
        return;
    }
    loop_extras()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(run_loop_id)
        .or_default()
        .stopped = true;
    run_loop::wake_main();
}

extern "C" fn cf_run_loop_wake_up(run_loop_id: Id) {
    run_loop::post_to_object(run_loop_id, run_loop::Work::Native(Box::new(|| {})));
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

extern "C" fn cf_run_loop_observer_invalidate(observer: Id) {
    if let Some(state) = observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&observer)
    {
        state.valid = false;
    }
}

extern "C" fn cf_run_loop_observer_is_valid(observer: Id) -> bool {
    observers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&observer)
        .is_some_and(|state| state.valid)
}
