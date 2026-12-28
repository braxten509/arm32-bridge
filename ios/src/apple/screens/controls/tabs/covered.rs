//! The safe area under the floating tab bar of iOS 26.
//!
//! The content runs on below the bar, and is told how much of it the bar covers.
//!
//! Used by `super::controller` (`layout`), which says how much of its shown view the bar covers, and by
//! `controls::{scroll, navigation, auto_layout}`. Uses `screens::views`, `shared::properties` and
//! `apple_objects::runtime`.
//!
//! Apple's answer (`differences/apple-27/bar_parts.txt`): a table under the floating bar is as high as the
//! screen, with the bar's 83 points as its bottom inset.
//!
//! Main parts, in order: what the controller says, and what a view is told.

use crate::apple::core_data::system_version::newer_looks;
use crate::apple::screens::views::view_state;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// On a tab controller's view: the shown view in it, and how much of that view's lower edge is covered.
const SHOWN: &str = "coveringShown";
const HEIGHT: &str = "coveringHeight";

/// Says that `height` of the lower edge of `shown`, a view in `container`, lies under a floating bar.
pub(super) fn say_covered(container: Id, shown: Id, height: f64) {
    if !newer_looks() {
        return;
    }
    let before = property_get(container, HEIGHT).map_or(0.0, f64::from_bits);
    property_set(container, SHOWN, shown as u64);
    property_set(container, HEIGHT, height.to_bits());
    if shown != 0 && before != height {
        runtime::send(shown, "setNeedsLayout", &[]);
        runtime::send(shown, "safeAreaInsetsDidChange", &[]);
    }
}

/// How much of `view`, from its lower edge up, lies under a floating bar: its bottom safe area.
pub(in crate::apple::screens::controls) fn covered_below(view: Id) -> f64 {
    if !newer_looks() {
        return 0.0;
    }
    let scroll_class = runtime::class_named("UIScrollView");
    let mut current = view;
    // How far the lower edge of `view` stands above the one of `current`.
    let mut above = 0.0;
    while current != 0 {
        let state = view_state(current);
        let (parent, lower_edge) = (state.superview, state.frame.origin.y + state.frame.size.height);
        if parent == 0 {
            break;
        }
        if property_get(parent, SHOWN) == Some(current as u64) {
            let covered = property_get(parent, HEIGHT).map_or(0.0, f64::from_bits);
            return (covered - above).clamp(0.0, view_state(view).frame.size.height.max(0.0));
        }
        // What scrolls has no edge of the screen of its own.
        if runtime::is_kind_of(parent, scroll_class) {
            break;
        }
        let outer = view_state(parent);
        above += outer.bounds_origin.y + outer.frame.size.height - lower_edge;
        current = parent;
    }
    0.0
}
