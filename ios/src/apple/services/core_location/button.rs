//! `CLLocationButton`: the system's "share my location" button.
//!
//! Used by `super::register_map`, once UIKit's classes are there. A tap asks for the permission as a press of
//! the real button gives it, and the game's own action then finds the place. Uses `shared::{object,
//! properties}`, `graphics::layers` and `super::authorization`.
//!
//! Main parts, in order: what it shows, `register`, its settings, and its look.

use super::authorization;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UIControlEventTouchUpInside`.
const TOUCH_UP_INSIDE: usize = 1 << 6;
/// The words of each `CLLocationButtonLabel`.
const LABELS: [&str; 6] = [
    "",
    "Current Location",
    "Send Current Location",
    "Send My Current Location",
    "Share Current Location",
    "Share My Current Location",
];
/// The sign shown for a `CLLocationButtonIcon`: none, filled and outlined.
const ICONS: [&str; 3] = ["", "➤", "➢"];
const USUAL_FONT_SIZE: f64 = 17.0;
const USUAL_CORNER: f64 = 0.0;
const USUAL_HEIGHT: f64 = 44.0;
/// Room left and right of the words, and the width of one letter for a font of size 1.
const MARGIN: f64 = 12.0;
const LETTER_WIDTH: f64 = 0.55;
/// `NSTextAlignmentCenter`.
const CENTERED: usize = 1;

/// Makes the button's class.
pub(super) fn register() {
    if runtime::class_named("UIControl") == 0 {
        return;
    }
    let class = define_class("CLLocationButton", "UIControl", 16);
    methods(
        class,
        &[
            ("icon", icon as usize),
            ("setIcon:", set_icon as usize),
            ("label", label as usize),
            ("setLabel:", set_label as usize),
            ("fontSize", font_size as usize),
            ("setFontSize:", set_font_size as usize),
            ("cornerRadius", corner as usize),
            ("setCornerRadius:", set_corner as usize),
            ("intrinsicContentSize", size as usize),
            ("didMoveToWindow", moved as usize),
            ("layoutSubviews", lay_out as usize),
            ("gameBridgeTapped", tapped as usize),
        ],
    );
}

define_property!(icon, set_icon, "icon", isize, 1);
define_property!(label, set_label, "label", isize, 1);
define_property!(font_size, set_font_size, "fontSize", f64, USUAL_FONT_SIZE);
define_property!(corner, set_corner, "cornerRadius", f64, USUAL_CORNER);

fn words(button: Id) -> String {
    let sign = ICONS.get(icon(button, 0) as usize).copied().unwrap_or(ICONS[1]);
    let text = LABELS.get(label(button, 0) as usize).copied().unwrap_or(LABELS[1]);
    [sign, text]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

extern "C" fn size(this: Id, _: Sel) -> Size {
    let letters = words(this).chars().count() as f64;
    Size {
        width: (letters * LETTER_WIDTH * font_size(this, 0) + 2.0 * MARGIN).max(USUAL_HEIGHT),
        height: USUAL_HEIGHT,
    }
}

fn color(name: &str) -> Id {
    runtime::send(runtime::class_named("UIColor"), name, &[])
}

/// Puts on the blue ground and the words the first time the button is shown.
extern "C" fn moved(this: Id, _: Sel) {
    if property_get(this, "words").is_some() {
        return;
    }
    let words_view = runtime::send(
        runtime::send(runtime::class_named("UILabel"), "alloc", &[]),
        "init",
        &[],
    );
    runtime::send(words_view, "setText:", &[string::hand_out(&words(this))]);
    runtime::send(words_view, "setTextColor:", &[color("whiteColor")]);
    runtime::send(words_view, "setTextAlignment:", &[CENTERED]);
    runtime::send(words_view, "setUserInteractionEnabled:", &[0]);
    property_set_object(this, "words", words_view);
    runtime::send(this, "addSubview:", &[words_view]);
    counted::release(words_view);
    runtime::send(this, "setBackgroundColor:", &[color("systemBlueColor")]);
    let selector = runtime::sel("gameBridgeTapped");
    runtime::send(
        this,
        "addTarget:action:forControlEvents:",
        &[this, selector, TOUCH_UP_INSIDE],
    );
}

extern "C" fn lay_out(this: Id, _: Sel) {
    let words_view = property_get(this, "words").unwrap_or(0) as Id;
    if words_view == 0 {
        return;
    }
    let frame = Rect {
        origin: Point { x: 0.0, y: 0.0 },
        size: bounds_of(this).size,
    };
    layers::send_struct(words_view, "setFrame:", frame);
}

fn bounds_of(view: Id) -> Rect {
    let selector = runtime::sel("bounds");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            // SAFETY: `bounds` takes nothing and gives a rectangle.
            let call: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            call(view, selector)
        }
        None => Rect::new(0.0, 0.0, 0.0, 0.0),
    }
}

extern "C" fn tapped(_: Id, _: Sel) {
    authorization::ask(false);
}
