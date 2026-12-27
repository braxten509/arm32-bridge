//! The recognizers a scroll view makes for itself: one finger drags it or its bar, two fingers zoom it.
//!
//! Used by `screens::gestures` when a finger comes and when one of these recognizers begins or goes on, and by
//! `scroll` for the getters; `presenting` uses `goes_first`. Uses `super::{helpers, scroll_bar_drag, scroll_drag, scroll_zoom}`, `screens::gestures`,
//! `shared::properties` and `apple_objects::runtime`.
//!
//! Main parts, in order: making them, the getters, turning them on and off, and passing on what they tell.

use super::helpers::{class_is, get_flag, get_id, set_float_of};
use super::{scroll_bar_drag, scroll_drag, scroll_zoom};
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::gestures;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

const PAN: &str = "panGestureRecognizer";
const PINCH: &str = "pinchGestureRecognizer";
/// Holds one of the thin bars.
const BAR: &str = "barGestureRecognizer";
/// What a recognizer's delegate is asked so that scroll views wait for it.
pub(super) const GOES_FIRST: &str = "gestureRecognizer:shouldBeRequiredToFailByGestureRecognizer:";

fn own(scroll: Id, key: &'static str, class_name: &str) -> Id {
    let made = get_id(scroll, key);
    if made != 0 {
        return made;
    }
    let recognizer = gestures::add_own(scroll, class_name);
    // Its view holds it, as long as there is one.
    property_set(scroll, key, recognizer as u64);
    runtime::send(recognizer, "setDelaysTouchesEnded:", &[0]);
    if key != PINCH {
        let is_on = get_flag(scroll, "scrollEnabled", true);
        runtime::send(recognizer, "setEnabled:", &[usize::from(is_on)]);
    }
    recognizer
}

/// Gives a view that is a scroll view its recognizers before a finger is looked at.
pub(crate) fn make_scroll_gestures(view: Id) {
    if !class_is(view, "UIScrollView") {
        return;
    }
    own(view, PAN, "UIScrollViewPanGestureRecognizer");
    if get_id(view, PINCH) == 0 && scroll_zoom::has_range(view) {
        own(view, PINCH, "UIScrollViewPinchGestureRecognizer");
    }
    if get_id(view, BAR) == 0 {
        let holding = own(view, BAR, "UILongPressGestureRecognizer");
        set_float_of(holding, "setMinimumPressDuration:", scroll_bar_drag::HOLD_SECONDS);
    }
}

/// Whether a scroll view's own recognizer minds a finger that comes at `point` of the window.
pub(crate) fn scroll_gesture_takes(scroll: Id, recognizer: Id, point: Point) -> bool {
    recognizer != get_id(scroll, BAR) || scroll_bar_drag::takes(scroll, point)
}

pub(super) extern "C" fn pan_gesture(this: Id, _: Sel) -> Id {
    own(this, PAN, "UIScrollViewPanGestureRecognizer")
}

/// Nil as long as the scroll view can't be zoomed.
pub(super) extern "C" fn pinch_gesture(this: Id, _: Sel) -> Id {
    if get_id(this, PINCH) == 0 && !scroll_zoom::has_range(this) {
        return 0;
    }
    own(this, PINCH, "UIScrollViewPinchGestureRecognizer")
}

/// The answer of those whose recognizer goes before the one that drags a scroll view.
pub(super) extern "C" fn goes_first(_: Id, _: Sel, _recognizer: Id, other: Id) -> bool {
    let view = runtime::send(other, "view", &[]);
    view != 0 && class_is(view, "UIScrollView") && get_id(view, PAN) == other
}

/// The recognizers follow `scrollEnabled`; turning it off ends a drag.
pub(super) fn enabled_changed(scroll: Id, is_on: bool) {
    for key in [PAN, BAR] {
        let recognizer = get_id(scroll, key);
        if recognizer != 0 {
            runtime::send(recognizer, "setEnabled:", &[usize::from(is_on)]);
        }
    }
}

/// Whether a finger is down that the scroll view follows or may still follow.
pub(super) fn has_finger(scroll: Id) -> bool {
    [PAN, PINCH].iter().any(|key| {
        let recognizer = get_id(scroll, key);
        recognizer != 0 && gestures::watches_fingers(recognizer)
    })
}

/// Whether a scroll view's own recognizer has something to do for these fingers.
pub(crate) fn scroll_gesture_may_begin(scroll: Id, recognizer: Id) -> bool {
    let motion = gestures::motion_of(recognizer);
    if recognizer == get_id(scroll, PINCH) {
        scroll_zoom::may_begin(scroll) && scroll_drag::content_lets_go(scroll, &motion.fingers)
    } else if recognizer == get_id(scroll, BAR) {
        true
    } else {
        scroll_drag::may_begin(scroll, &motion) && scroll_drag::content_lets_go(scroll, &motion.fingers)
    }
}

/// Moves or zooms a scroll view as its own recognizer tells, before the game hears of it.
pub(crate) fn scroll_gesture_told(scroll: Id, recognizer: Id) {
    if recognizer == get_id(scroll, PINCH) {
        scroll_zoom::pinched(scroll, recognizer);
    } else if recognizer == get_id(scroll, BAR) {
        scroll_bar_drag::moved(scroll, &gestures::motion_of(recognizer));
    } else {
        scroll_drag::dragged(scroll, &gestures::motion_of(recognizer));
    }
}
