//! Threads, timers, `CADisplayLink`, delayed performs, media/animation clocks, and run loops.
//!
//! Used by `crate::apple::register`, `crate::apple_system::mach`, `crate::loader::{android,
//! java_text, report}`, `super::{changes, foundation, operations, progress}`, and UIKit modules.
//!
//! Uses `crate::apple::core_data::{changes, collections, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::{mach, threads}`, `crate::fw::{animation, controls, eagl, pictures, uikit,
//! vsync}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, public re-exports, shared mode constants,
//! `register`, and small cross-submodule helpers (`is_common_mode`, `mode_name`, `waiting`,
//! `runtime_send_f64`).

mod clock;
mod loop_core;
mod perform;
mod port;
mod thread;
mod timer;
mod timer_blocks;

#[cfg(test)]
mod loop_tests;
#[cfg(test)]
mod perform_tests;
#[cfg(test)]
mod timer_tests;

use crate::apple::core_data::string;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

#[cfg(test)]
pub(crate) use clock::lead_with_extra;
#[cfg(test)]
pub use clock::with_animation_lead;
pub use clock::{animation_time, media_time, set_animation_lead};
#[cfg(test)]
pub use loop_core::{as_main, run_main_loop_briefly, run_this_threads_loop_briefly};
pub use loop_core::{
    is_main_thread, is_main_thread_id, mark_main_thread, post, post_after, post_to, post_to_object, run_main_loop,
    this_threads_loop, wake_main, Loop, Work,
};
pub use perform::perform_pending;
pub(crate) use timer::refresh_seconds;
pub use timer::{asked_at_once, timers_fired, timers_holding, Timer, TimerState};

pub(super) const DEFAULT_MODE: &str = "kCFRunLoopDefaultMode";
pub(super) const COMMON_MODES: &str = "kCFRunLoopCommonModes";
pub(super) const TRACKING_MODE: &str = "UITrackingRunLoopMode";
pub(super) const INSTANCE_SIZE: usize = 16;
pub(super) const STATE_OFFSET: usize = 8;

/// Registers `NSTimer`, `CADisplayLink`, `NSRunLoop`, `CFRunLoop*`, `CACurrentMediaTime`,
/// `NSObject` perform methods, and `NSThread`.
pub fn register(registry: &mut Registry) {
    timer::register();
    loop_core::register(registry);
    port::register();
    clock::register(registry);
    perform::register();
    thread::register();
}

/// Reports whether `mode` is included in `kCFRunLoopCommonModes` (default and UIKit tracking).
pub(super) fn is_common_mode(mode: &str) -> bool {
    matches!(mode, DEFAULT_MODE | TRACKING_MODE | COMMON_MODES)
}

/// Converts a run-loop mode `NSString` argument to a Rust string (`nil` becomes default mode).
pub(super) fn mode_name(mode: Id) -> String {
    if mode == 0 {
        DEFAULT_MODE.to_string()
    } else {
        string::get(mode)
    }
}

/// Runs a blocking wait without holding the 32-bit guest lock in GIL mode (`ARM32_PARALLEL=0`).
pub(super) fn waiting<R>(wait: impl FnOnce() -> R) -> R {
    use arm32_bridge::engine::runtime::{gil_held, parallel, without_gil};
    if !parallel() && gil_held() {
        without_gil(wait)
    } else {
        wait()
    }
}

/// Sends a zero-argument `f64`-returning Objective-C message (such as `timeIntervalSinceNow`).
pub(super) fn runtime_send_f64(object: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    match runtime::imp_for(object, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            method(object, selector)
        }
        None => 0.0,
    }
}
