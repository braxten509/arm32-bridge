//! Keeps the box of a `UIAlertView` or `UIAlertController` clear of the keyboard, as an iPhone does.
//!
//! Used by `screens::typing` when the keyboard comes, changes size or goes. Uses `super::helpers`,
//! `graphics::layers`, `screens::views`, `shared::{counted, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the moved box, `box_above_keyboard`, `box_back`, and finding and moving a box.

use std::sync::Mutex;

use super::helpers::{class_is, get_id, send_point, set_frame};
use super::scroll::clamp_content_offset;
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// The room kept around the box, or around the text being typed when the box does not fit.
const MARGIN: f64 = 8.0;
/// How long the box takes to move: as long as the keyboard.
const MOVE_SECONDS: f64 = 0.25;

/// The retained box that has moved for the keyboard (`0` for none).
static MOVED: Mutex<Id> = Mutex::new(0);

/// Moves the box that holds `field`, if it is in one, into the room above a keyboard `keyboard` points high.
///
/// Phones' keyboards can leave less room than the box needs. Then the text being typed stays in view, with
/// as much of the buttons below it as fits.
pub(crate) fn box_above_keyboard(field: Id, keyboard: f64) {
    let Some((alert, panel)) = box_of(field) else { return };
    let room = view_state(alert).frame.size.height - keyboard;
    let height = view_state(panel).frame.size.height;
    let top = if height + 2.0 * MARGIN <= room {
        (room - height) / 2.0
    } else {
        let field_top = top_inside(field, panel);
        let field_end = field_top + view_state(field).frame.size.height;
        (room - height - MARGIN)
            .max(MARGIN - field_top)
            .min(room - field_end - MARGIN)
    };
    let old = std::mem::replace(&mut *moved(), counted::retain(panel));
    // A box that has just been made is put in place at once.
    move_to(panel, top, old == panel);
    counted::release(old);
}

/// Puts the moved box back in the middle of the screen.
pub(crate) fn box_back() {
    let panel = std::mem::take(&mut *moved());
    if panel == 0 {
        return;
    }
    let alert = runtime::send(panel, "superview", &[]);
    if alert != 0 {
        let room = view_state(alert).frame.size.height;
        let height = view_state(panel).frame.size.height;
        move_to(panel, ((room - height) / 2.0).max(0.0), true);
    }
    counted::release(panel);
}

/// Drops the keyboard-moved panel if it belongs to `alert` before `alert` rebuilds its box.
pub(super) fn forget_panel_of(alert: Id) {
    let dropped = {
        let mut slot = moved();
        if *slot != 0 && runtime::send(*slot, "superview", &[]) == alert {
            std::mem::take(&mut *slot)
        } else {
            0
        }
    };
    counted::release(dropped);
}

/// Reads content offsets of scroll views inside `alert`'s previous panel before rebuilding it.
pub(super) fn saved_scroll_offsets(alert: Id) -> Vec<Point> {
    let mut offsets = Vec::new();
    for child in view_state(alert).subviews.clone() {
        for part in view_state(child).subviews.clone() {
            if class_is(part, "UIScrollView") {
                offsets.push(view_state(part).bounds_origin);
            }
        }
    }
    offsets
}

/// Restores saved scroll offsets onto a rebuilt panel's scroll views, clamped to their new ranges.
pub(super) fn restore_scroll_offsets(panel: Id, offsets: &[Point]) {
    if offsets.is_empty() {
        return;
    }
    let mut index = 0;
    for part in view_state(panel).subviews.clone() {
        if !class_is(part, "UIScrollView") {
            continue;
        }
        if let Some(&offset) = offsets.get(index) {
            let clamped = clamp_content_offset(part, offset);
            if clamped != view_state(part).bounds_origin {
                send_point(part, "setContentOffset:", clamped);
            }
        }
        index += 1;
    }
}

fn moved() -> std::sync::MutexGuard<'static, Id> {
    MOVED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The alert that shows `field`, and its box.
fn box_of(field: Id) -> Option<(Id, Id)> {
    let mut child = field;
    loop {
        let parent = match child {
            0 => return None,
            _ => runtime::send(child, "superview", &[]),
        };
        if parent != 0 && get_id(parent, "shownButtons") != 0 {
            return Some((parent, child));
        }
        child = parent;
    }
}

/// How far below the box's top `field` starts, also when it is in a part that scrolls.
fn top_inside(field: Id, panel: Id) -> f64 {
    let mut top = 0.0;
    let mut view = field;
    while view != 0 && view != panel {
        top += view_state(view).frame.origin.y;
        view = runtime::send(view, "superview", &[]);
    }
    top
}

fn move_to(panel: Id, top: f64, slowly: bool) {
    let mut frame = view_state(panel).frame;
    if frame.origin.y == top.round() {
        return;
    }
    frame.origin.y = top.round();
    let views = runtime::class_named("UIView");
    if slowly {
        runtime::send(views, "beginAnimations:context:", &[0, 0]);
        send_struct(views, "setAnimationDuration:", MOVE_SECONDS);
    }
    set_frame(panel, frame);
    if slowly {
        runtime::send(views, "commitAnimations", &[]);
    }
}
