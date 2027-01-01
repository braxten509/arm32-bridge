//! CoreFoundation toll-free bridged `CFRunLoopTimer` entry points.
//!
//! Used by `super::run_loop_sources::register` and re-exported as `CFRunLoopTimerContext` for
//! `super` and `crate::iphone_32bit::apple`.
//!
//! Uses `crate::apple::core_data::run_loop::timer_bridge`, `crate::apple::shared::{object, type_ids}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: `CFRunLoopTimerContext`, registration, and `CFRunLoopTimer*` C entry points.

use std::sync::OnceLock;

use crate::apple::core_data::run_loop::timer_bridge::{self, CfTimer};
use crate::apple::shared::{object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::{block_copy, BlockHeader};
use crate::loader::symbols::Registry;

/// Matches `run_loop::INSTANCE_SIZE` so `__CFRunLoopTimer` shares `NSTimer`'s layout.
const TIMER_INSTANCE_SIZE: usize = 16;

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

static TIMER_CLASS: OnceLock<Class> = OnceLock::new();
static TIMER_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Registers the bridged `__CFRunLoopTimer` class and `CFRunLoopTimer*` C entry points.
pub(super) fn register(registry: &mut Registry) {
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
