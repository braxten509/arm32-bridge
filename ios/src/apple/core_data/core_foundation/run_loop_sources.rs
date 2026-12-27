//! CoreFoundation `CFRunLoopSource` and toll-free bridged `CFRunLoopTimer` entry points.
//!
//! Used by `super::register`, `super::run_loop_control`, `super::ports`, `super::file_security`,
//! and `super::sockets` to create, signal, fire, and invalidate sources and timers.
//!
//! Uses `super::run_loop_control`, `crate::apple::core_data::{run_loop, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: context structs, `SourceState` table, `register`, sibling helpers,
//! `CFRunLoopSource*` entry points (with a loop's add and remove of sources, and the `schedule`
//! and `cancel` calls they owe), and bridged `CFRunLoopTimer*` entry points.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::ThreadId;

use super::run_loop_control::{loop_extras, mode_key, remove_source_everywhere};
use crate::apple::core_data::run_loop::timer_bridge::{self, CfTimer};
use crate::apple::core_data::{run_loop, string};
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{block_copy, BlockHeader};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
/// Matches `run_loop::INSTANCE_SIZE` so `__CFRunLoopTimer` shares `NSTimer`'s layout.
const TIMER_INSTANCE_SIZE: usize = 16;

/// C ABI layout of `CFRunLoopSourceContext` (version 0).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFRunLoopSourceContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
    pub equal: Option<extern "C" fn(usize, usize) -> bool>,
    pub hash: Option<extern "C" fn(usize) -> usize>,
    pub schedule: Option<extern "C" fn(usize, Id, Id)>,
    pub cancel: Option<extern "C" fn(usize, Id, Id)>,
    pub perform: Option<extern "C" fn(usize)>,
}

/// C ABI layout of `CFRunLoopTimerContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFRunLoopTimerContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
}

pub(super) struct SourceState {
    order: isize,
    context: CFRunLoopSourceContext,
    valid: bool,
    signaled: bool,
    scheduled_loops: Vec<(Id, String)>,
    /// Cleared on invalidation, so that a signal still queued on a loop counts for nothing.
    live: Arc<AtomicBool>,
    /// The `schedule` and `cancel` calls still to be made, oldest first.
    owed: VecDeque<Owed>,
    /// The thread making them now.
    telling: Option<ThreadId>,
}

/// One `schedule` or `cancel` call the app is owed. It holds the source until it is made.
struct Owed {
    callback: extern "C" fn(usize, Id, Id),
    run_loop_id: Id,
    mode: String,
}

impl SourceState {
    fn owe(&mut self, source: Id, callback: Option<extern "C" fn(usize, Id, Id)>, run_loop_id: Id, mode: String) {
        if let Some(callback) = callback {
            counted::retain(source);
            self.owed.push_back(Owed {
                callback,
                run_loop_id,
                mode,
            });
        }
    }
}

static SOURCE_CLASS: OnceLock<Class> = OnceLock::new();
static SOURCE_TYPE_ID: OnceLock<usize> = OnceLock::new();
static TIMER_CLASS: OnceLock<Class> = OnceLock::new();
static TIMER_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Locked before the loops' table wherever both are needed.
fn sources() -> &'static Mutex<HashMap<Id, SourceState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SourceState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFRunLoopSource`, bridged `__CFRunLoopTimer`, and their C entry points.
pub(super) fn register(registry: &mut Registry) {
    let source_class = object::define_class("__CFRunLoopSource", "NSObject", OBJECT_INSTANCE_SIZE);
    let source_type_id = type_ids::bind_counted_class(source_class);
    SOURCE_CLASS.set(source_class).ok();
    SOURCE_TYPE_ID.set(source_type_id).ok();

    let ns_timer_class = runtime::class_named("NSTimer");
    let timer_class = object::define_class("__CFRunLoopTimer", "NSTimer", TIMER_INSTANCE_SIZE);
    let timer_type_id = if ns_timer_class != 0 {
        let shared_type_id = type_ids::register(ns_timer_class);
        type_ids::bind_counted_class(timer_class);
        type_ids::register_fixed(timer_class, shared_type_id);
        shared_type_id
    } else {
        type_ids::bind_counted_class(timer_class)
    };
    TIMER_CLASS.set(timer_class).ok();
    TIMER_TYPE_ID.set(timer_type_id).ok();

    registry.function("CFRunLoopSourceCreate", cf_run_loop_source_create as usize);
    registry.function("CFRunLoopSourceGetContext", cf_run_loop_source_get_context as usize);
    registry.function("CFRunLoopSourceGetOrder", cf_run_loop_source_get_order as usize);
    registry.function("CFRunLoopSourceGetTypeID", cf_run_loop_source_get_type_id as usize);
    registry.function("CFRunLoopSourceInvalidate", cf_run_loop_source_invalidate as usize);
    registry.function("CFRunLoopSourceIsValid", cf_run_loop_source_is_valid as usize);
    registry.function("CFRunLoopSourceSignal", cf_run_loop_source_signal as usize);

    registry.function("CFRunLoopTimerCreate", cf_run_loop_timer_create as usize);
    registry.function(
        "CFRunLoopTimerCreateWithHandler",
        cf_run_loop_timer_create_with_handler as usize,
    );
    registry.function("CFRunLoopTimerDoesRepeat", cf_run_loop_timer_does_repeat as usize);
    registry.function("CFRunLoopTimerGetContext", cf_run_loop_timer_get_context as usize);
    registry.function("CFRunLoopTimerGetInterval", cf_run_loop_timer_get_interval as usize);
    registry.function(
        "CFRunLoopTimerGetNextFireDate",
        cf_run_loop_timer_get_next_fire_date as usize,
    );
    registry.function("CFRunLoopTimerGetOrder", cf_run_loop_timer_get_order as usize);
    registry.function("CFRunLoopTimerGetTolerance", cf_run_loop_timer_get_tolerance as usize);
    registry.function("CFRunLoopTimerGetTypeID", cf_run_loop_timer_get_type_id as usize);
    registry.function("CFRunLoopTimerInvalidate", cf_run_loop_timer_invalidate as usize);
    registry.function("CFRunLoopTimerIsValid", cf_run_loop_timer_is_valid as usize);
    registry.function(
        "CFRunLoopTimerSetNextFireDate",
        cf_run_loop_timer_set_next_fire_date as usize,
    );
    registry.function("CFRunLoopTimerSetTolerance", cf_run_loop_timer_set_tolerance as usize);
}

/// Helper creating a simple version-0 `CFRunLoopSource` for ports, file descriptors, and sockets.
pub(super) fn create_simple_source(order: isize, info: usize, perform: Option<extern "C" fn(usize)>) -> Id {
    let context = CFRunLoopSourceContext {
        version: 0,
        info,
        perform,
        ..CFRunLoopSourceContext::default()
    };
    cf_run_loop_source_create(0, order, &context)
}

/// Whether any of these sources can still fire: one that was invalidated cannot.
pub(super) fn any_live_source(source_ids: &[Id]) -> bool {
    let table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    source_ids
        .iter()
        .any(|id| !matches!(table.get(id), Some(state) if !state.valid))
}

fn clean_up_source(object_id: Id) {
    let removed = sources()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
    }
    runtime::object_finished(object_id);
}

extern "C" fn cf_run_loop_source_get_type_id() -> usize {
    *SOURCE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_run_loop_source_create(_allocator: usize, order: isize, context: *const CFRunLoopSourceContext) -> Id {
    let Some(&class) = SOURCE_CLASS.get() else {
        return 0;
    };
    let mut stored = if context.is_null() {
        CFRunLoopSourceContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = stored.retain {
        stored.info = retain(stored.info);
    }
    let object_id = runtime::alloc_instance(class);
    sources()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            SourceState {
                order,
                context: stored,
                valid: true,
                signaled: false,
                scheduled_loops: Vec::new(),
                live: Arc::new(AtomicBool::new(true)),
                owed: VecDeque::new(),
                telling: None,
            },
        );
    counted::track(object_id, clean_up_source);
    object_id
}

extern "C" fn cf_run_loop_source_get_context(source: Id, context: *mut CFRunLoopSourceContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = sources()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&source)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_run_loop_source_get_order(source: Id) -> isize {
    sources()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&source)
        .map_or(0, |state| state.order)
}

/// Makes the owed `schedule` and `cancel` calls, in order and with no lock held. A thread that finds
/// another one at it leaves its calls to that one; a callback that changes its own source makes the
/// new calls at once.
fn tell_owed(source: Id) {
    let here = std::thread::current().id();
    let lock_sources = || sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let before = {
        let mut table = lock_sources();
        let Some(state) = table.get_mut(&source) else {
            return;
        };
        if state.telling.is_some_and(|thread| thread != here) {
            return;
        }
        state.telling.replace(here)
    };
    counted::retain(source);
    loop {
        // Found empty and handed back under one lock, so that no call is left behind.
        let next = lock_sources().get_mut(&source).and_then(|state| {
            let next = state.owed.pop_front().map(|owed| (owed, state.context.info));
            if next.is_none() {
                state.telling = before;
            }
            next
        });
        let Some((owed, info)) = next else {
            break;
        };
        (owed.callback)(info, owed.run_loop_id, string::hand_out(&owed.mode));
        counted::release(source);
    }
    counted::release(source);
}

/// `CFRunLoopAddSource`: an invalid source is not added.
pub(super) extern "C" fn cf_run_loop_add_source(run_loop_id: Id, source: Id, mode: Id) {
    if run_loop_id == 0 || source == 0 {
        return;
    }
    let key = mode_key(mode);
    let signaled = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = table.get_mut(&source);
        if state.as_ref().is_some_and(|state| !state.valid) {
            return;
        }
        {
            let mut loops = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let list = loops
                .entry(run_loop_id)
                .or_default()
                .sources
                .entry(key.clone())
                .or_default();
            if list.contains(&source) {
                return;
            }
            list.push(source);
        }
        counted::retain(source);
        state.is_some_and(|state| {
            state.scheduled_loops.push((run_loop_id, key.clone()));
            state.owe(source, state.context.schedule, run_loop_id, key);
            state.signaled
        })
    };
    tell_owed(source);
    if signaled {
        cf_run_loop_source_signal(source);
    }
}

pub(super) extern "C" fn cf_run_loop_remove_source(run_loop_id: Id, source: Id, mode: Id) {
    if run_loop_id == 0 || source == 0 {
        return;
    }
    let key = mode_key(mode);
    {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let removed = {
            let mut loops = loop_extras().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            loops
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
        if let Some(state) = table.get_mut(&source) {
            state
                .scheduled_loops
                .retain(|(saved_loop, saved_mode)| !(*saved_loop == run_loop_id && *saved_mode == key));
            state.owe(source, state.context.cancel, run_loop_id, key);
        }
    }
    tell_owed(source);
    // The mode's hold.
    counted::release(source);
}

extern "C" fn cf_run_loop_source_invalidate(source: Id) {
    if source == 0 {
        return;
    }
    counted::retain(source);
    {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(state) = table.get_mut(&source).filter(|state| state.valid) {
            state.valid = false;
            state.signaled = false;
            state.scheduled_loops.clear();
            state.live.store(false, Ordering::SeqCst);
            // Still locked, so that an add on another thread waits and then finds the source invalid.
            for (run_loop_id, mode_name) in remove_source_everywhere(source) {
                state.owe(source, state.context.cancel, run_loop_id, mode_name);
                // The mode's hold; the one taken above keeps this from being the last.
                counted::release(source);
            }
        }
    }
    tell_owed(source);
    counted::release(source);
}

extern "C" fn cf_run_loop_source_is_valid(source: Id) -> bool {
    sources()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&source)
        .is_some_and(|state| state.valid)
}

pub(super) extern "C" fn cf_run_loop_source_signal(source: Id) {
    let target = {
        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get_mut(&source) else {
            return;
        };
        if !state.valid {
            return;
        }
        state.signaled = true;
        state.scheduled_loops.first().map(|&(run_loop_id, _)| {
            let live = state.live.clone();
            (run_loop_id, state.context.perform, state.context.info, live)
        })
    };
    if let Some((run_loop_id, Some(perform), info, live)) = target {
        counted::retain(source);
        run_loop::post_to_object(
            run_loop_id,
            run_loop::Work::Signal(
                live,
                Box::new(move || {
                    let run_now = {
                        let mut table = sources().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        table.get_mut(&source).is_some_and(|state| {
                            let ready = state.valid && state.signaled;
                            state.signaled = false;
                            ready
                        })
                    };
                    if run_now {
                        perform(info);
                    }
                    counted::release(source);
                    run_now
                }),
            ),
        );
    }
}

// ----- Bridged CFRunLoopTimer / NSTimer entry points -----

extern "C" fn cf_run_loop_timer_get_type_id() -> usize {
    *TIMER_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_run_loop_timer_create(
    _allocator: usize,
    fire_date: f64,
    interval: f64,
    _flags: usize,
    order: isize,
    callout: Option<extern "C" fn(Id, usize)>,
    context: *const CFRunLoopTimerContext,
) -> Id {
    let Some(&class) = TIMER_CLASS.get() else {
        return 0;
    };
    let mut stored = if context.is_null() {
        CFRunLoopTimerContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = stored.retain {
        stored.info = retain(stored.info);
    }
    let cf = CfTimer {
        order,
        callout,
        block: 0,
        version: stored.version,
        info: stored.info,
        retain: stored.retain,
        release: stored.release,
        copy_description: stored.copy_description,
    };
    timer_bridge::create_cf_timer(class, fire_date, interval, cf)
}

extern "C" fn cf_run_loop_timer_create_with_handler(
    _allocator: usize,
    fire_date: f64,
    interval: f64,
    _flags: usize,
    order: isize,
    block: usize,
) -> Id {
    let Some(&class) = TIMER_CLASS.get() else {
        return 0;
    };
    let copied = if block != 0 {
        block_copy(block as *mut BlockHeader) as usize
    } else {
        0
    };
    let cf = CfTimer {
        order,
        block: copied,
        ..CfTimer::default()
    };
    timer_bridge::create_cf_timer(class, fire_date, interval, cf)
}

extern "C" fn cf_run_loop_timer_does_repeat(timer: Id) -> bool {
    timer_bridge::does_repeat(timer)
}

extern "C" fn cf_run_loop_timer_get_context(timer: Id, context: *mut CFRunLoopTimerContext) {
    if context.is_null() {
        return;
    }
    if let Some(cf) = timer_bridge::cf_state(timer) {
        unsafe {
            *context = CFRunLoopTimerContext {
                version: cf.version,
                info: cf.info,
                retain: cf.retain,
                release: cf.release,
                copy_description: cf.copy_description,
            };
        }
    }
}

extern "C" fn cf_run_loop_timer_get_interval(timer: Id) -> f64 {
    timer_bridge::interval(timer)
}

extern "C" fn cf_run_loop_timer_get_next_fire_date(timer: Id) -> f64 {
    timer_bridge::next_fire_date(timer)
}

extern "C" fn cf_run_loop_timer_get_order(timer: Id) -> isize {
    timer_bridge::order(timer)
}

extern "C" fn cf_run_loop_timer_get_tolerance(timer: Id) -> f64 {
    timer_bridge::tolerance(timer)
}

extern "C" fn cf_run_loop_timer_set_tolerance(timer: Id, tolerance: f64) {
    timer_bridge::set_tolerance(timer, tolerance);
}

extern "C" fn cf_run_loop_timer_invalidate(timer: Id) {
    timer_bridge::invalidate_timer(timer);
}

extern "C" fn cf_run_loop_timer_is_valid(timer: Id) -> bool {
    timer_bridge::is_valid(timer)
}

extern "C" fn cf_run_loop_timer_set_next_fire_date(timer: Id, fire_date: f64) {
    timer_bridge::set_next_fire_date(timer, fire_date);
}
