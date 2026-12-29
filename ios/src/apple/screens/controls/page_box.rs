//! The box an old navigation controller keeps its page in: under the bars, not behind them.
//!
//! Up to iOS 6 a page's view lay in a view of its own (`UIViewControllerWrapperView`) that began below the
//! navigation bar, unless the bar was see-through. Games of that time give their page the size of the whole
//! controller and count on the box to put it lower. Since iOS 7 a page lies right in the controller's view.
//!
//! Used by `navigation` and `presenting::navigation_motion`. Uses `bar_items::large_titles`, `helpers`,
//! `screens::views` and `shared::properties`.
//!
//! Main parts, in order: whether a controller has a box, `holder_of` (where the page goes), `fit`, and the bars.

use super::bar_items::large_titles;
use super::bars::BAR_HEIGHT;
use super::helpers::{get_flag, get_id, new_view_named, set_frame};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::properties::{property_get, property_set, property_set_new};
use crate::apple_objects::runtime::{self, Id};

/// `UIBarStyleBlackTranslucent`, the see-through style from before `setTranslucent:`.
const SEE_THROUGH_STYLE: u64 = 2;

#[cfg(feature = "own_tests")]
thread_local! {
    /// Makes this thread's controllers old ones, whatever the app.
    static IS_OLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Gives the controllers of this thread boxes, as in a game made for iOS 6.
#[cfg(feature = "own_tests")]
pub(super) fn pretend_old(is_old: bool) {
    IS_OLD.with(|cell| cell.set(is_old));
}

fn has_boxes() -> bool {
    #[cfg(feature = "own_tests")]
    if IS_OLD.with(|cell| cell.get()) {
        return true;
    }
    built_for_ios6()
}

/// The view the page of `navigation` goes into: its box in an old app, else the controller's own view.
pub(super) fn holder_of(navigation: Id) -> Id {
    let container = get_id(navigation, "view");
    if container == 0 || !has_boxes() {
        return container;
    }
    let known = get_id(navigation, "pageBox");
    if known != 0 {
        if view_state(known).superview != container {
            // The controller got another view: the box moves there, with its page.
            runtime::send(container, "insertSubview:atIndex:", &[known, 0]);
            fit(navigation);
        }
        return known;
    }
    let made = new_view_named("UIView", Rect::default());
    property_set_new(navigation, "pageBox", made);
    runtime::send(container, "insertSubview:atIndex:", &[made, 0]);
    fit(navigation);
    made
}

/// Puts the box between the bars that hide what is behind them.
pub(super) fn fit(navigation: Id) {
    let (container, page_box) = (get_id(navigation, "view"), get_id(navigation, "pageBox"));
    if container == 0 || page_box == 0 {
        return;
    }
    let size = view_state(container).frame.size;
    let bar = get_id(navigation, "navigationBar");
    let top = match hides_what_is_behind(bar, container) {
        true => large_titles::bar_frame(bar, size.width).size.height,
        false => 0.0,
    };
    let bottom = match hides_what_is_behind(get_id(navigation, "toolbar"), container) {
        true => BAR_HEIGHT,
        false => 0.0,
    };
    let place = Rect::new(0.0, top, size.width, (size.height - top - bottom).max(0.0));
    if view_state(page_box).frame != place {
        set_frame(page_box, place);
    }
}

/// Where the navigation bar stands, given its `usual` place. An old app's bar keeps a height the app gave it
/// until its usual height changes, as when the phone is turned; the page's box does not follow that height.
pub(super) fn bar_place(bar: Id, usual: Rect) -> Rect {
    let known = property_get(bar, "usualHeight").map(f64::from_bits);
    property_set(bar, "usualHeight", usual.size.height.to_bits());
    let height = view_state(bar).frame.size.height;
    let is_chosen = has_boxes() && known == Some(usual.size.height) && height > 0.0;
    Rect::new(
        usual.origin.x,
        usual.origin.y,
        usual.size.width,
        if is_chosen { height } else { usual.size.height },
    )
}

fn hides_what_is_behind(bar: Id, container: Id) -> bool {
    bar != 0
        && view_state(bar).superview == container
        && !get_flag(bar, "hidden", false)
        && property_get(bar, "translucent").unwrap_or(0) == 0
        && property_get(bar, "barStyle") != Some(SEE_THROUGH_STYLE)
}
