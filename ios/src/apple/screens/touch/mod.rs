//! `UITouch` and `UIEvent` objects, view hit-testing, touch delivery, and scripted PC taps.
//!
//! Used by `apple::register`, `loader::{android, report}`, `graphics::{layers, pictures}`, and
//! sibling `screens::{controls, gestures, pickers, tables, typing, views}`.
//!
//! Uses sibling `controls`, `gestures`, and `views`, along with `core_data::{collections,
//! exception, run_loop, string}`, `graphics::{eagl, geometry, layers, pictures}`,
//! `services::extras`, `shared::{counted, object, properties}`, `apple_objects::{forward,
//! runtime}`, and `loader::symbols`.
//!
//! Main parts, in order: job submodules (`delivery`, `geometry`, `hit_test`, `objects`,
//! `test_taps`, and split companion tests), public and crate-internal re-exports, and `register`.

mod batch;
pub mod delivery;
pub mod geometry;
mod hit_test;
mod holds;
mod moves;
pub mod objects;
pub mod samples;
mod test_pinches;
pub mod test_taps;

#[cfg(feature = "own_tests")]
mod batch_tests;
#[cfg(feature = "own_tests")]
mod delivery_tests;
#[cfg(feature = "own_tests")]
mod hit_test_tests;
#[cfg(feature = "own_tests")]
mod test_taps_tests;

use crate::loader::symbols::Registry;

#[cfg(target_os = "android")]
pub use delivery::cancel_all;
pub(crate) use delivery::heard_by;
#[cfg(feature = "own_tests")]
pub(crate) use delivery::{content_delay_passed, deliver_in, touch_seq};
pub use delivery::{deliver, fingers_down, seconds_since_touch};
#[cfg(feature = "own_tests")]
pub(crate) use geometry::origin_in_window;
pub(crate) use geometry::screen_to_window_with;
pub use geometry::window_to_points;
pub(crate) use geometry::{point_in_view, view_to_screen, view_to_window, window_to_screen};
pub(crate) use hit_test::{hit_test, view_hit_test, view_point_inside};
pub(crate) use holds::{release_many, take_from_views};
pub use objects::{location_in, Phase};
pub(crate) use objects::{make_motion_event, preserve_event};
pub(crate) use samples::coalesced_touches;
pub use samples::Sample;
pub use test_taps::{line_logged, schedule_test_taps, screen_settled};

/// Registers the `UITouch` and `UIEvent` Objective-C classes and their methods.
pub fn register(registry: &mut Registry) {
    objects::register_classes();
    registry.function("UIEventButtonMaskForButtonNumber", button_mask_for_number as usize);
}

/// `UIEventButtonMaskForButtonNumber(buttonNumber)`: bitmask for a 1-based mouse button index.
extern "C" fn button_mask_for_number(button_number: isize) -> isize {
    if button_number <= 1 {
        1
    } else if button_number >= isize::BITS as isize {
        0
    } else {
        1isize << (button_number - 1)
    }
}
