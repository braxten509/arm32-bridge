//! Scrolling the keyboard away: what `keyboardDismissMode` of a scroll view asks for.
//!
//! Used by `super::scroll_drag`. Uses `super::auto_layout`, `super::super::typing` and `apple_objects::runtime`.
//!
//! Main parts, in order: the modes, a drag beginning, and a finger moving.

use super::helpers::get_id;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::typing;
use crate::apple_objects::runtime::{self, Id};

/// `UIScrollViewKeyboardDismissMode`: a drag alone dismisses, or the finger has to reach the keyboard.
const ON_DRAG: [usize; 2] = [1, 3];
const INTERACTIVE: [usize; 2] = [2, 4];

fn mode(scroll: Id) -> usize {
    get_id(scroll, "keyboardDismissMode")
}

fn put_away() {
    if typing::shown_frame().is_none() {
        return;
    }
    typing::with_responder(|responder| {
        if responder != 0 {
            runtime::send(responder, "resignFirstResponder", &[]);
        }
    });
}

pub(super) fn drag_began(scroll: Id) {
    if ON_DRAG.contains(&mode(scroll)) {
        put_away();
    }
}

/// `finger` is in screen points.
pub(super) fn finger_moved(scroll: Id, finger: Point) {
    if !INTERACTIVE.contains(&mode(scroll)) {
        return;
    }
    let reach = super::auto_layout::keyboard_dismiss_padding(scroll);
    if typing::shown_frame().is_some_and(|keyboard| finger.y >= keyboard.origin.y - reach) {
        put_away();
    }
}
