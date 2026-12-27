//! `NSTimer` with a block instead of a target and a method.
//!
//! Used by `super::timer::register`. Uses `super::timer` (`make_timer`, `schedule`),
//! `super::loop_core`, `crate::apple::shared::{object, stored_settings, type_ids}`,
//! `crate::apple_objects::runtime` and `crate::apple_system::mach` blocks.
//!
//! Main parts, in order: `register`, the small target object that holds the block, and the
//! `NSTimer` methods.

use super::loop_core::current_loop;
use super::timer::{make_timer, schedule, timer_init_with_fire_date};
use super::timer_bridge;
use super::DEFAULT_MODE;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::type_ids::bind_counted_class;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const TARGET_CLASS: &str = "_GBTimerBlock";
const TARGET_INSTANCE_SIZE: usize = 16;
const BLOCK_OFFSET: usize = 8;
const FIRE: &str = "gamebridgeTimerFired:";

/// Adds the block forms to `NSTimer`, and its tolerance, which is only remembered.
///
/// Both kinds of timer share the tolerance.
pub(super) fn register(timer_class: Class) {
    let target = define_class(TARGET_CLASS, "NSObject", TARGET_INSTANCE_SIZE);
    bind_counted_class(target);
    methods(target, &[(FIRE, call_the_block as usize)]);
    class_methods(
        timer_class,
        &[
            (
                "scheduledTimerWithTimeInterval:repeats:block:",
                scheduled_with_block as usize,
            ),
            ("timerWithTimeInterval:repeats:block:", with_block as usize),
        ],
    );
    methods(
        timer_class,
        &[
            ("initWithFireDate:interval:repeats:block:", init_with_block as usize),
            ("tolerance", timer_tolerance as usize),
            ("setTolerance:", timer_set_tolerance as usize),
        ],
    );
}

extern "C" fn timer_tolerance(this: Id, _: Sel) -> f64 {
    timer_bridge::tolerance(this)
}

extern "C" fn timer_set_tolerance(this: Id, _: Sel, tolerance: f64) {
    timer_bridge::set_tolerance(this, tolerance);
}

fn block_of(target: Id) -> usize {
    unsafe { *((target + BLOCK_OFFSET) as *const usize) }
}

/// An object whose one method calls `block`; the timer holds it and lets go of it at its end.
fn target_for(block: usize) -> Id {
    let target = runtime::alloc_instance(runtime::class_named(TARGET_CLASS));
    let copy = block_copy(block as *mut BlockHeader) as usize;
    unsafe { *((target + BLOCK_OFFSET) as *mut usize) = copy };
    counted::track(target, |target| {
        block_release(block_of(target) as *mut BlockHeader);
    });
    target
}

extern "C" fn call_the_block(this: Id, _: Sel, timer: Id) {
    let block = block_of(this);
    if block == 0 {
        return;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(block, timer);
}

extern "C" fn with_block(class: Class, _: Sel, interval: f64, repeats: u8, block: usize) -> Id {
    let target = target_for(block);
    let made = make_timer(class, interval, target, runtime::sel(FIRE), 0, repeats != 0);
    // The timer has its own hold on the target.
    counted::release(target);
    counted::autorelease(made)
}

extern "C" fn scheduled_with_block(class: Class, selector: Sel, interval: f64, repeats: u8, block: usize) -> Id {
    let made = with_block(class, selector, interval, repeats, block);
    schedule(made, current_loop(), DEFAULT_MODE);
    made
}

extern "C" fn init_with_block(this: Id, selector: Sel, date: Id, interval: f64, repeats: u8, block: usize) -> Id {
    let target = target_for(block);
    let fire = runtime::sel(FIRE);
    let made = timer_init_with_fire_date(this, selector, date, interval, target, fire, 0, repeats);
    counted::release(target);
    made
}
