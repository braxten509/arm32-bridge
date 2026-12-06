//! CoreFoundation `CFRunLoopSource` and `CFRunLoopTimer` objects and scheduling helpers.
//!
//! Used by `super::register`, `super::run_loop_control`, `super::ports`, `super::file_security`,
//! and `super::sockets` to create, signal, fire, and invalidate sources and timers.
//!
//! Uses `crate::apple::core_data::run_loop`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: context structs, `SourceState`/`TimerState` tables, `register`,
//! sibling helpers, `CFRunLoopSource*` entry points, and `CFRunLoopTimer*` entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::run_loop;
use crate::apple::services::extras;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const OBJECT_INSTANCE_SIZE: usize = 8;
const FAR_FUTURE_FIRE_DATE: f64 = 1.0e12;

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
    pub(super) context: CFRunLoopSourceContext,
    valid: bool,
    pub(super) signaled: bool,
    pub(super) scheduled_loops: Vec<(Id, String)>,
}

struct TimerState {
    fire_date: f64,
    interval: f64,
    order: isize,
    callout: Option<extern "C" fn(Id, usize)>,
    block: usize,
    context: CFRunLoopTimerContext,
    valid: bool,
    schedule_count: usize,
    generation: u64,
}

static SOURCE_CLASS: OnceLock<Class> = OnceLock::new();
static SOURCE_TYPE_ID: OnceLock<usize> = OnceLock::new();
static TIMER_CLASS: OnceLock<Class> = OnceLock::new();
static TIMER_TYPE_ID: OnceLock<usize> = OnceLock::new();

pub(super) fn sources() -> &'static Mutex<HashMap<Id, SourceState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, SourceState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn timers() -> &'static Mutex<HashMap<Id, TimerState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, TimerState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `__CFRunLoopSource`, `__CFRunLoopTimer`, and their C entry points.
pub(super) fn register(registry: &mut Registry) {
    let source_class = object::define_class("__CFRunLoopSource", "NSObject", OBJECT_INSTANCE_SIZE);
    let source_type_id = type_ids::bind_counted_class(source_class);
    SOURCE_CLASS.set(source_class).ok();
    SOURCE_TYPE_ID.set(source_type_id).ok();

    let timer_class = object::define_class("__CFRunLoopTimer", "NSObject", OBJECT_INSTANCE_SIZE);
    let timer_type_id = type_ids::bind_counted_class(timer_class);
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
    registry.function("CFRunLoopTimerGetTypeID", cf_run_loop_timer_get_type_id as usize);
    registry.function("CFRunLoopTimerInvalidate", cf_run_loop_timer_invalidate as usize);
    registry.function("CFRunLoopTimerIsValid", cf_run_loop_timer_is_valid as usize);
    registry.function(
        "CFRunLoopTimerSetNextFireDate",
        cf_run_loop_timer_set_next_fire_date as usize,
    );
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

pub(super) fn next_timer_fire_date_for(timer_ids: &[Id]) -> f64 {
    let table = timers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    timer_ids
        .iter()
        .filter_map(|id| table.get(id).filter(|state| state.valid).map(|state| state.fire_date))
        .fold(FAR_FUTURE_FIRE_DATE, f64::min)
}

pub(super) fn schedule_timer_wakeup(_run_loop_id: Id, timer_id: Id) {
    let next = {
        let mut table = timers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&timer_id).and_then(|state| {
            state.schedule_count += 1;
            if state.valid && state.schedule_count == 1 {
                state.generation = state.generation.wrapping_add(1);
                Some((state.fire_date, state.generation))
            } else {
                None
            }
        })
    };
    if let Some((fire_date, expected_generation)) = next {
        post_timer_wakeup(timer_id, fire_date, expected_generation);
    }
}

pub(super) fn unschedule_timer_wakeup(timer_id: Id) {
    if let Some(state) = timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&timer_id)
    {
        state.schedule_count = state.schedule_count.saturating_sub(1);
        if state.schedule_count == 0 {
            state.generation = state.generation.wrapping_add(1);
        }
    }
}

fn post_timer_wakeup(timer_id: Id, fire_date: f64, expected_generation: u64) {
    let delay = (fire_date - extras::now_since_2001()).max(0.0);
    counted::retain(timer_id);
    run_loop::post_after(
        delay,
        Box::new(move || {
            let invocation = {
                let mut table = timers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                table.get_mut(&timer_id).and_then(|state| {
                    if !state.valid || state.schedule_count == 0 || state.generation != expected_generation {
                        return None;
                    }
                    let callout = state.callout;
                    let block = state.block;
                    let info = state.context.info;
                    if state.interval > 0.0 {
                        state.fire_date = extras::now_since_2001() + state.interval;
                    } else {
                        state.valid = false;
                    }
                    Some((callout, block, info, state.valid && state.interval > 0.0))
                })
            };
            if let Some((callout, block, info, repeat)) = invocation {
                if let Some(callback) = callout {
                    callback(timer_id, info);
                } else if block != 0 {
                    let header = block as *const BlockHeader;
                    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
                    invoke(block, timer_id);
                }
                if repeat {
                    let follow_up = {
                        let table = timers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        table.get(&timer_id).and_then(|state| {
                            (state.valid && state.schedule_count > 0 && state.generation == expected_generation)
                                .then_some((state.fire_date, state.generation))
                        })
                    };
                    if let Some((next_fire_date, next_generation)) = follow_up {
                        post_timer_wakeup(timer_id, next_fire_date, next_generation);
                    }
                }
            }
            counted::release(timer_id);
        }),
    );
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

fn clean_up_timer(object_id: Id) {
    let removed = timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    if let Some(state) = removed {
        if let Some(release) = state.context.release {
            release(state.context.info);
        }
        if state.block != 0 {
            block_release(state.block as *mut BlockHeader);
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

extern "C" fn cf_run_loop_source_invalidate(source: Id) {
    if let Some(state) = sources()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&source)
    {
        state.valid = false;
        state.signaled = false;
    }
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
        state
            .scheduled_loops
            .first()
            .map(|&(run_loop_id, _)| (run_loop_id, state.context.perform, state.context.info))
    };
    if let Some((run_loop_id, Some(perform), info)) = target {
        counted::retain(source);
        run_loop::post_to_object(
            run_loop_id,
            run_loop::Work::Native(Box::new(move || {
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
            })),
        );
    }
}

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
    let object_id = runtime::alloc_instance(class);
    timers().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        object_id,
        TimerState {
            fire_date,
            interval: interval.max(0.0),
            order,
            callout,
            block: 0,
            context: stored,
            valid: true,
            schedule_count: 0,
            generation: 0,
        },
    );
    counted::track(object_id, clean_up_timer);
    object_id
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
    let object_id = runtime::alloc_instance(class);
    timers().lock().unwrap_or_else(|poisoned| poisoned.into_inner()).insert(
        object_id,
        TimerState {
            fire_date,
            interval: interval.max(0.0),
            order,
            callout: None,
            block: copied,
            context: CFRunLoopTimerContext::default(),
            valid: true,
            schedule_count: 0,
            generation: 0,
        },
    );
    counted::track(object_id, clean_up_timer);
    object_id
}

extern "C" fn cf_run_loop_timer_does_repeat(timer: Id) -> bool {
    timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&timer)
        .is_some_and(|state| state.interval > 0.0)
}

extern "C" fn cf_run_loop_timer_get_context(timer: Id, context: *mut CFRunLoopTimerContext) {
    if context.is_null() {
        return;
    }
    if let Some(stored) = timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&timer)
        .map(|state| state.context)
    {
        unsafe { *context = stored };
    }
}

extern "C" fn cf_run_loop_timer_get_interval(timer: Id) -> f64 {
    timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&timer)
        .map_or(0.0, |state| state.interval)
}

extern "C" fn cf_run_loop_timer_get_next_fire_date(timer: Id) -> f64 {
    timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&timer)
        .map_or(0.0, |state| state.fire_date)
}

extern "C" fn cf_run_loop_timer_get_order(timer: Id) -> isize {
    timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&timer)
        .map_or(0, |state| state.order)
}

extern "C" fn cf_run_loop_timer_invalidate(timer: Id) {
    if let Some(state) = timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&timer)
    {
        state.valid = false;
        state.generation = state.generation.wrapping_add(1);
    }
}

extern "C" fn cf_run_loop_timer_is_valid(timer: Id) -> bool {
    timers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&timer)
        .is_some_and(|state| state.valid)
}

extern "C" fn cf_run_loop_timer_set_next_fire_date(timer: Id, fire_date: f64) {
    let reschedule = {
        let mut table = timers().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&timer).and_then(|state| {
            state.fire_date = fire_date;
            state.generation = state.generation.wrapping_add(1);
            (state.valid && state.schedule_count > 0).then_some((state.fire_date, state.generation))
        })
    };
    if let Some((next_fire_date, next_generation)) = reschedule {
        post_timer_wakeup(timer, next_fire_date, next_generation);
    }
}
