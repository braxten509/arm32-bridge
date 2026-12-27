//! The view with the buttons of a row's actions, and how they share its width.
//!
//! Used by `super::{register, pulling}`. Uses `controls::helpers`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, making, natural widths, laying out, and one button.

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::helpers::{frame_of, get_id, new_view_named, set_frame, view_class};
use crate::apple::screens::controls::{system_font, text_size};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UISwipeActionPullView";
const BUTTON: &str = "UISwipeActionStandardButton";
const BUTTONS: &str = "actionButtons";
/// Which action a button stands for, counted from the outer edge.
pub(super) const PLACE: &str = "actionPlace";
const LEAST_WIDTH: f64 = 74.0;
const PADDING: f64 = 15.0;
const FONT_SIZE: f64 = 15.0;
/// Rows lower than this show only the picture of an action that has one.
const HEIGHT_FOR_BOTH: f64 = 91.0;
const BETWEEN: f64 = 4.0;

pub(super) fn register() {
    view_class(CLASS, "UIView");
    methods(
        view_class(BUTTON, "UIControl"),
        &[("layoutSubviews", lay_out_button as usize)],
    );
}

fn list_of(view: Id) -> Vec<Id> {
    match get_id(view, BUTTONS) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

// ----- Making -----

/// A new view with a button for each action, which tells `target` when it is tapped; the caller has it.
pub(super) fn made(actions: &[Id], height: f64, target: Id, message: &str) -> Id {
    let view = new_view_named(CLASS, Rect::default());
    runtime::send(view, "setClipsToBounds:", &[1]);
    let buttons = actions.iter().enumerate().map(|(place, &action)| {
        let button = button(action, height);
        property_set(button, PLACE, place as u64);
        /// `UIControlEventTouchUpInside`
        const TAPPED: usize = 1 << 6;
        let arguments = [target, runtime::sel(message), TAPPED];
        runtime::send(button, "addTarget:action:forControlEvents:", &arguments);
        // The first one lies above the others, as it covers them when the row is pulled all the way.
        runtime::send(view, "insertSubview:atIndex:", &[button, 0]);
        button
    });
    let buttons = collections::array_autoreleased(&buttons.collect::<Vec<_>>());
    property_set_object(view, BUTTONS, buttons);
    view
}

fn button(action: Id, height: f64) -> Id {
    let button = counted::autorelease(new_view_named(BUTTON, Rect::default()));
    runtime::send(button, "setClipsToBounds:", &[1]);
    let color = runtime::send(action, "backgroundColor", &[]);
    runtime::send(button, "setBackgroundColor:", &[color]);
    let white = runtime::send(runtime::class_named("UIColor"), "whiteColor", &[]);
    let image = if runtime::responds(action, "image") {
        runtime::send(action, "image", &[])
    } else {
        0
    };
    let title = runtime::send(action, "title", &[]);
    if image != 0 {
        let picture = new_view_named("UIImageView", Rect::default());
        runtime::send(picture, "setImage:", &[image]);
        runtime::send(picture, "setTintColor:", &[white]);
        put(button, "picture", picture);
    }
    if title != 0 && (image == 0 || height >= HEIGHT_FOR_BOTH) {
        let label = new_view_named("UILabel", Rect::default());
        runtime::send(label, "setText:", &[title]);
        runtime::send(label, "setFont:", &[system_font(0, FONT_SIZE)]);
        runtime::send(label, "setTextColor:", &[white]);
        runtime::send(label, "setTextAlignment:", &[1]);
        runtime::send(label, "setNumberOfLines:", &[0]);
        put(button, "label", label);
    }
    button
}

fn put(button: Id, name: &'static str, view: Id) {
    property_set_object(button, name, view);
    runtime::send(button, "addSubview:", &[view]);
    counted::release(view);
}

// ----- Widths -----

fn text_of(button: Id) -> Size {
    let label = get_id(button, "label");
    if label == 0 {
        return Size::default();
    }
    let text = string::get(runtime::send(label, "text", &[]));
    text_size(&text, runtime::send(label, "font", &[]), f64::INFINITY, 0)
}

fn picture_of(button: Id) -> Size {
    match get_id(button, "picture") {
        0 => Size::default(),
        picture => ask(runtime::send(picture, "image", &[]), "size"),
    }
}

fn natural_width(button: Id) -> f64 {
    let inside = text_of(button).width.max(picture_of(button).width);
    (inside.ceil() + 2.0 * PADDING).max(LEAST_WIDTH)
}

/// How wide the view is when it is all out.
pub(super) fn full_width(view: Id) -> f64 {
    list_of(view).into_iter().map(natural_width).sum()
}

// ----- Laying out -----

/// Shares `width` among the buttons; with `is_all_first` the first one takes everything.
pub(super) fn lay_out(view: Id, is_right: bool, width: f64, is_all_first: bool) {
    let height = frame_of(view).size.height;
    let full = full_width(view).max(1.0);
    // Counted from the outer edge.
    let mut start = 0.0;
    for button in list_of(view) {
        let is_first = property_get(button, PLACE) == Some(0);
        let share = match (is_all_first, is_first) {
            (true, true) => width,
            (true, false) => 0.0,
            _ => natural_width(button) * width / full,
        };
        let left = if is_right { width - start - share } else { start };
        property_set(button, "contentsAtLeft", u64::from(is_right));
        set_frame(button, Rect::new(left, 0.0, share, height));
        runtime::send(button, "layoutIfNeeded", &[]);
        start += share;
    }
}

/// The picture above the text, at the button's inner side, where they stay while the button grows.
extern "C" fn lay_out_button(this: Id, _: Sel) {
    let size = frame_of(this).size;
    let own = natural_width(this);
    let at_left = property_get(this, "contentsAtLeft").unwrap_or(0) != 0;
    let middle = if at_left { own / 2.0 } else { size.width - own / 2.0 };
    let (text, picture) = (text_of(this), picture_of(this));
    let has_both = text.height > 0.0 && picture.height > 0.0;
    let tall = text.height + picture.height + if has_both { BETWEEN } else { 0.0 };
    let mut top = ((size.height - tall) / 2.0).round();
    for (name, part) in [("picture", picture), ("label", text)] {
        let view = get_id(this, name);
        if view == 0 {
            continue;
        }
        let left = (middle - part.width / 2.0).round();
        set_frame(view, Rect::new(left, top, part.width.ceil(), part.height.ceil()));
        top += part.height + BETWEEN;
    }
}
