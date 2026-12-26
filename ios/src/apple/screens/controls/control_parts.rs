//! The small views the newer controls are built from, and what those controls share.
//!
//! Used by `switches`, `steppers`, `segmented_control`, `date_picker`, and `visual_effects`.
//! Uses `super::helpers`, `graphics::{animation, drawing, geometry, layers}`, `core_data::run_loop`,
//! `screens::views`, `shared::properties`, and `apple_objects::runtime`.
//!
//! Main parts, in order: constants, making and styling part views, moving them with an animation,
//! and the shared superclass calls.
//!
//! Parts are ordinary `UIView`s and `UILabel`s inside the control, so they are drawn on screen and
//! by `renderInContext:` alike; they take no touches, which stay with the control.

use super::helpers::{call_rect, colored, frame_of, get_id, new_view_named, set_frame};
use crate::apple::core_data::{run_loop, string};
use crate::apple::graphics::animation::{self, Curve, Value, ViewTiming};
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, lock, Id, Sel};

/// `UIControlEventValueChanged | UIControlEventPrimaryActionTriggered`.
pub(super) const VALUE_CHANGED: usize = (1 << 12) | (1 << 13);
pub(super) const ALIGN_CENTER: usize = 1;
/// How long a control's parts take to slide to a new state.
const SLIDE_SECONDS: f64 = 0.25;

/// Adds a view of `class` to `parent` that lets touches through to the control.
pub(super) fn add_part(parent: Id, class: &str, frame: Rect) -> Id {
    let part = new_view_named(class, frame);
    runtime::send(part, "setUserInteractionEnabled:", &[0]);
    runtime::send(parent, "addSubview:", &[part]);
    part
}

/// The part `owner` keeps under `key`, made inside `parent` the first time.
pub(super) fn kept_part(owner: Id, key: &'static str, parent: Id, class: &str) -> Id {
    match get_id(owner, key) {
        0 => {
            let part = add_part(parent, class, Rect::default());
            property_set(owner, key, part as u64);
            part
        }
        part => part,
    }
}

/// Fills a part with a colour.
pub(super) fn paint(view: Id, rgba: [f64; 4]) {
    runtime::send(view, "setBackgroundColor:", &[colored(rgba)]);
}

/// Rounds a part's corners.
pub(super) fn round(view: Id, radius: f64) {
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setCornerRadius:", radius);
}

/// Gives a part a soft drop shadow.
pub(super) fn shadow(view: Id, opacity: f32, radius: f64, down: f64) {
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setShadowOpacity:", opacity);
    send_struct(layer, "setShadowRadius:", radius);
    send_struct(
        layer,
        "setShadowOffset:",
        Size {
            width: 0.0,
            height: down,
        },
    );
}

/// Sets a label part's text, font, colour, and place, centred.
pub(super) fn write(label: Id, frame: Rect, text: &str, font: Id, rgba: [f64; 4]) {
    set_frame(label, frame);
    runtime::send(label, "setText:", &[string::make(text)]);
    runtime::send(label, "setFont:", &[font]);
    runtime::send(label, "setTextColor:", &[colored(rgba)]);
    runtime::send(label, "setTextAlignment:", &[ALIGN_CENTER]);
}

/// The colour the control keeps under `key`, or `fallback`.
pub(super) fn color_or(this: Id, key: &'static str, fallback: [f64; 4]) -> [f64; 4] {
    color_rgba(get_id(this, key)).unwrap_or(fallback)
}

/// The middle of a part in its parent.
pub(super) fn center_of(view: Id) -> Point {
    let frame = frame_of(view);
    Point {
        x: frame.origin.x + frame.size.width / 2.0,
        y: frame.origin.y + frame.size.height / 2.0,
    }
}

/// Animates `view`'s layer from `from` to what its `key` is now (`position`, `backgroundColor`).
pub(crate) fn slide(view: Id, key: &str, from: Value) {
    slide_for(view, key, from, SLIDE_SECONDS);
}

/// The same over a time of `seconds`.
pub(super) fn slide_for(view: Id, key: &str, from: Value, seconds: f64) {
    let layer = runtime::send(view, "layer", &[]);
    animation::animate_view_change(
        layer,
        key,
        from,
        ViewTiming {
            duration: seconds,
            delay: 0.0,
            curve: Curve::named("easeInEaseOut").unwrap_or(Curve::LINEAR),
            spring: None,
            repeat_count: 0.0,
            autoreverses: false,
            asked: run_loop::media_time(),
        },
    );
}

/// Runs `UIView`'s own `setFrame:`, for controls that keep their own size.
pub(super) fn view_set_frame(this: Id, frame: Rect) {
    let selector = runtime::sel("setFrame:");
    let view = runtime::class_named("UIView");
    let found = lock().lookup(view, selector);
    if let Some(implementation) = found {
        let function: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
        function(this, selector, frame);
    }
}

/// Runs `UIView`'s own `initWithFrame:`.
pub(super) fn view_init(this: Id, frame: Rect) -> Id {
    let selector = runtime::sel("initWithFrame:");
    let view = runtime::class_named("UIView");
    let found = lock().lookup(view, selector);
    match found {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel, Rect) -> Id = unsafe { std::mem::transmute(implementation) };
            function(this, selector, frame)
        }
        None => call_rect(this, "initWithFrame:", frame),
    }
}
