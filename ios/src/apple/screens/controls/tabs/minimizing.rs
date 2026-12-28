//! The tab bar that shrinks to a circle while the content scrolls.
//!
//! Used by `super::controller` and, through `super::scrolled`, by `controls::scroll`. Uses
//! `super::{bar, bar_drawing, controller}`, `controls::{bar_items, helpers}`, `screens::views`,
//! `shared::properties` and `apple_objects::runtime`.
//!
//! The controller marks the shown screen's scroll view; each move of it says which way the user goes.
//!
//! Main parts, in order: `watch` and `scrolled`.

use super::controller::{layout, place_of, tab_bar_of, Place};
use super::{bar, bar_drawing};
use crate::apple::screens::controls::bar_items::large_titles;
use crate::apple::screens::controls::helpers::{get_flag, get_float, get_id, set_float};
use crate::apple::screens::views::view_state;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::Id;

/// `UITabBarMinimizeBehavior` values that move the bar.
const ON_SCROLL_DOWN: u64 = 2;
const ON_SCROLL_UP: u64 = 3;

/// Follows the shown screen's scroll view while the bar is to be minimized by scrolling.
pub(super) fn watch(this: Id) {
    let behavior = property_get(this, "tabBarMinimizeBehavior").unwrap_or(0);
    let mut hosted = get_id(this, "hostedView");
    let controller = get_id(this, "hostedController");
    if controller != 0 && get_id(controller, "hostedView") != 0 {
        hosted = get_id(controller, "hostedView");
    }
    let moves = behavior == ON_SCROLL_DOWN || behavior == ON_SCROLL_UP;
    let scroll = if moves { large_titles::content_scroll(hosted) } else { 0 };
    let previous = get_id(this, "watchedScroll");
    if previous == scroll {
        return;
    }
    if previous != 0 {
        property_set(previous, "tabWatcher", 0);
    }
    property_set(this, "watchedScroll", scroll as u64);
    if scroll != 0 {
        property_set(scroll, "tabWatcher", this as u64);
    }
}

/// The watched content moved: the bar shrinks or grows as its behavior says.
pub(super) fn scrolled(this: Id, scroll: Id) {
    if get_id(this, "watchedScroll") != scroll {
        return;
    }
    let offset = view_state(scroll).bounds_origin.y;
    let last = get_float(this, "lastScroll", offset);
    set_float(this, "lastScroll", offset);
    let start = -get_float(scroll, "barInsetTop", 0.0);
    let (down, up) = (offset > last + 1.0, offset < last - 1.0);
    let behavior = property_get(this, "tabBarMinimizeBehavior").unwrap_or(0);
    let bar = tab_bar_of(this);
    let was = get_flag(bar, "tabMinimized", false);
    let away = offset > start + bar::bar_height();
    let minimized = match behavior {
        ON_SCROLL_DOWN if down && away => true,
        ON_SCROLL_DOWN if up => false,
        ON_SCROLL_UP if up && away => true,
        ON_SCROLL_UP if down => false,
        _ => was && away,
    };
    if minimized != was && place_of(this) == Place::Bottom {
        property_set(bar, "tabMinimized", minimized.into());
        bar_drawing::draw(bar);
        layout(this);
    }
}
