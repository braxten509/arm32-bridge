//! Core Animation timing curves, `CAAnimation` classes, running animations, and layer key paths.
//!
//! Used by `crate::apple::register`, `crate::apple::screens::views`, `crate::apple::core_data::run_loop`,
//! `crate::apple::graphics::{layers, pictures}`, and `crate::iphone_32bit::apple::core_foundation`.
//!
//! Uses sibling `graphics::{drawing, geometry, layers, pictures}`, `crate::apple::core_data::{changes,
//! collections, run_loop, string}`, `crate::apple::services::small_classes`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Added animations are copied and run on their layer's time (`layers::local_time`), driving
//! delegate callbacks (`animationDidStart:` / `animationDidStop:finished:`) and presentation values
//! read by `pictures` on every frame.
//!
//! `steered` shows view animations that a game moves by hand;
//! `spring` holds `CASpringAnimation` and its damped spring curve.
//!
//! Main parts, in order: submodule declarations, public and crate-internal re-exports, default
//! duration constant, and `register` to bind Core Animation classes, layer hooks, and constants.

pub mod constants;
pub mod curves;
pub mod layer_bridge;
mod objects;
mod program;
pub mod query;
pub mod running;
pub mod spring;
pub mod steered;
mod timing;
pub mod values;

#[cfg(feature = "own_tests")]
mod program_tests;
#[cfg(feature = "own_tests")]
mod running_tests;
#[cfg(feature = "own_tests")]
mod timing_tests;

use crate::loader::symbols::Registry;

pub use constants::CONSTANT_NAMES;
pub use curves::{curve_of, timing_function, Curve};
pub use layer_bridge::{model_of, shown_value};
pub(crate) use objects::{
    hold as hold_stored, number as stored_number, object as stored_object, set_number as set_stored_number,
};
pub use program::{present, program_of, runs_on_phone, Program, ProgramKind, Property};
pub use query::{
    animated_layers, animates_contents, animating, any_running, keys, latest_end, presented, presented_at,
    presented_contents_at, presented_value_at, programs, running_layers, transitions, TransitionLook,
};
pub use running::lead_changed;
#[cfg(feature = "own_tests")]
pub use running::tick_at;
pub use running::{
    add, animate_view_change, animate_view_keys, call_off, commit, reschedule, tick, uncommitted, when_stopped,
    ViewTiming,
};
pub use spring::Spring;
pub use steered::{steer, stop_steering};
pub use timing::{State, Timing};
pub use values::{boxed_value, read_value, Animated, Shown, Value};

/// Fallback animation duration (in seconds) when an animation's own duration is zero.
pub(super) const DEFAULT_DURATION: f64 = 0.25;

/// Registers `CAMediaTimingFunction`, `CAAnimation` subclasses, `CALayer` animation methods, and constants.
pub fn register(registry: &mut Registry) {
    curves::register();
    objects::register();
    spring::register();
    layer_bridge::register();
    constants::register(registry);
}
