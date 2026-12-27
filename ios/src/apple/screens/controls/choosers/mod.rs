//! The controls and screens that let the user choose from the system: pasting, colors and fonts.
//!
//! Used by `controls::register`. Uses `controls`, `graphics`, `shared` and `apple_objects::runtime`.
//!
//! `paste_control` is `UIPasteControl`; `color_well` and `color_picker` choose colors; `font_picker` chooses
//! a font. The pickers are screens of our own that tell their delegate as Apple's do.
//!
//! Main parts, in order: the parts, `register`, and what the screens share.

mod color_picker;
mod color_well;
mod font_picker;
mod paste_control;

use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{get_flag, new_view_named};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id};

const TOUCH_UP_INSIDE: usize = 1 << 6;
const VALUE_CHANGED: usize = 1 << 12;

pub(super) fn register() {
    paste_control::register();
    color_picker::register();
    color_well::register();
    font_picker::register();
}

/// A part of a screen of ours, taken away when the screen is built again.
fn part(parent: Id, class: &str, frame: Rect) -> Id {
    let view = new_view_named(class, frame);
    property_set(view, "chooserManaged", 1);
    runtime::send(parent, "addSubview:", &[view]);
    counted::autorelease(view);
    view
}

fn clear_parts(view: Id) {
    for child in view_state(view).subviews.clone() {
        if get_flag(child, "chooserManaged", false) {
            runtime::send(child, "removeFromSuperview", &[]);
        }
    }
}

/// Calls `message` on `target` at these control events.
fn on(control: Id, target: Id, message: &str, events: usize) {
    let action = [target, runtime::sel(message), events];
    runtime::send(control, "addTarget:action:forControlEvents:", &action);
}
