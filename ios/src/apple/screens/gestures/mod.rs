//! UIKit gesture recognizers: tap, pan, swipe, long-press, pinch, and rotation.
//!
//! Used by `apple::register` (`register`) and `screens::touch` (`touch_changed_in`, `Verdict`,
//! `held`, `tap_gap_passed`) to feed touches to attached recognizers and coordinate view touch
//! holds and cancellations.
//!
//! Uses sibling `storyboard::coder`, `touch`, and `views`, `core_data::{collections, run_loop}`,
//! `graphics::geometry`, `services::extras`, `shared::{object, properties, stubs}`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: job submodules (`agreements`, `dispatch`, `methods`, `motion`, `rules`, `state`, and tests),
//! public and crate-internal re-exports, and `register` for installing recognizer classes.

mod agreements;
mod dispatch;
mod methods;
mod motion;
mod rules;
mod state;

#[cfg(feature = "own_tests")]
mod gestures_tests;

#[cfg(feature = "own_tests")]
pub(crate) use dispatch::{held, tap_gap_passed};
pub use dispatch::{touch_changed, touch_changed_in, Verdict};
pub(crate) use dispatch::{touches_changed_in, touches_moved_in, ChangedTouch, MovedTouch};
pub use methods::recognizers_of;
pub(crate) use methods::{add_own, view_ended};
#[cfg(feature = "own_tests")]
pub(crate) use motion::set_speed;
pub(crate) use motion::{count_from_here, motion_of, watches_fingers, Motion};
pub use state::{BEGAN, CANCELLED, CHANGED, ENDED, FAILED, POSSIBLE};

/// Registers `UIGestureRecognizer`, all built-in subclasses, and `UIView` attachment methods.
pub fn register() {
    methods::register();
}
