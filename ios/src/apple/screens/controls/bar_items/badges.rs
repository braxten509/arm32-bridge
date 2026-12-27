//! `UIBarButtonItemBadge`: the count, word or dot at the corner of a bar's button.
//!
//! Used by `super::decorations`. Uses `controls::{fonts, helpers}`, `core_data::string`,
//! `shared::{counted, described, object, properties}` and `apple_objects::runtime`.
//!
//! Main parts, in order: the class, its makers, and drawing it over a button.

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::fonts::{font, text_size, BOLD_FONT};
use crate::apple::screens::controls::helpers::{get_id, new_view_named, text_of};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::class_methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASS: &str = "UIBarButtonItemBadge";
const KIND: &str = "badgeKind";
/// A badge with only its background.
const DOT: u64 = 1;
const DOT_SIDE: f64 = 10.0;
const HEIGHT: f64 = 17.0;
const PADDING: f64 = 5.0;
const TEXT_SIZE: f64 = 12.0;

const CLASSES: &[Described] = &[Described {
    name: CLASS,
    properties: &[
        ("backgroundColor", Strong),
        ("font", Strong),
        ("foregroundColor", Strong),
        ("stringValue", Copied),
        (KIND, Whole(0)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    class_methods(
        runtime::class_named(CLASS),
        &[
            ("badgeWithCount:", with_count as usize),
            ("badgeWithString:", with_string as usize),
            ("indicatorBadge", indicator as usize),
        ],
    );
}

fn made(class: Class) -> Id {
    let badge = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::autorelease(badge)
}

extern "C" fn with_count(class: Class, _: Sel, count: usize) -> Id {
    let badge = made(class);
    let words = string::make(&count.to_string());
    property_set_object(badge, "stringValue", words);
    counted::release(words);
    badge
}

extern "C" fn with_string(class: Class, _: Sel, words: Id) -> Id {
    let badge = made(class);
    runtime::send(badge, "setStringValue:", &[words]);
    badge
}

extern "C" fn indicator(class: Class, _: Sel) -> Id {
    let badge = made(class);
    property_set(badge, KIND, DOT);
    badge
}

fn color(badge: Id, key: &'static str, usual: &str) -> Id {
    match get_id(badge, key) {
        0 => runtime::send(runtime::class_named("UIColor"), usual, &[]),
        own => own,
    }
}

/// Puts `badge` at the upper right corner of `place` (or upper left when the bar reads leftwards).
pub(super) fn draw(bar: Id, badge: Id, place: Rect, turned: bool) {
    let is_dot = property_get(badge, KIND) == Some(DOT);
    let words = text_of(get_id(badge, "stringValue"));
    let letters = match get_id(badge, "font") {
        0 => font(BOLD_FONT, TEXT_SIZE),
        own => own,
    };
    let (width, height) = if is_dot {
        (DOT_SIDE, DOT_SIDE)
    } else {
        let wide = text_size(&words, letters, 200.0, 1).width;
        ((wide + 2.0 * PADDING).max(HEIGHT).ceil(), HEIGHT)
    };
    let corner = if turned {
        place.origin.x
    } else {
        place.origin.x + place.size.width
    };
    let frame = Rect::new(
        corner - width / 2.0 - 2.0,
        (place.origin.y - 2.0).max(0.0),
        width,
        height,
    );
    let view = new_view_named("UILabel", frame);
    property_set(view, "barManaged", 1);
    runtime::send(
        view,
        "setBackgroundColor:",
        &[color(badge, "backgroundColor", "systemRedColor")],
    );
    let layer = runtime::send(view, "layer", &[]);
    crate::apple::graphics::layers::send_struct(layer, "setCornerRadius:", height / 2.0);
    runtime::send(view, "setClipsToBounds:", &[1]);
    if !is_dot {
        runtime::send(view, "setText:", &[string::hand_out(&words)]);
        runtime::send(view, "setFont:", &[letters]);
        runtime::send(view, "setTextColor:", &[color(badge, "foregroundColor", "whiteColor")]);
        runtime::send(view, "setTextAlignment:", &[1]);
    }
    runtime::send(bar, "addSubview:", &[view]);
    counted::release(view);
}
