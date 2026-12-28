//! The tint color: what a view and all in it use for buttons, bars and chosen things.
//!
//! A view without a color of its own takes the one of the view it is in, up to the window; blue where
//! nobody chose one. A dimmed view and those in it show the color in gray. Used by the buttons, bars,
//! tab bars, sliders, pictures and texts of `crate::apple::screens`. Uses `UIView`'s stored properties.
//!
//! Main parts, in order: registration, asking for the color, setting it, and dimming.

use super::helpers::get_id;
use crate::apple::core_data::changes;
use crate::apple::graphics::drawing::color_rgba;
use crate::apple::screens::traits::{tint_blue, Shade};
use crate::apple::screens::views::{color, view_state};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const TINT: &str = "tintColor";
const MODE: &str = "tintAdjustmentMode";
/// `UIViewTintAdjustmentMode`: 0 follows the view above.
const NORMAL: u64 = 1;
const DIMMED: u64 = 2;
/// How much of a color is seen when it is dimmed, and in the words of a disabled button.
const DIMMED_ALPHA: f64 = 0.8;
const DISABLED_ALPHA: f64 = 0.45;
/// iOS system blue, before iOS 26. The plain tint is the light one also in the dark.
const SYSTEM_BLUE: Shade = ([0.0, 122.0 / 255.0, 1.0, 1.0], [0.0, 122.0 / 255.0, 1.0, 1.0]);
/// How bright red, green and blue are for the eye under the light of print.
const BRIGHTNESS: [f64; 3] = [0.2225, 0.7169, 0.0606];

pub(super) fn register() {
    methods(
        runtime::class_named("UIView"),
        &[
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("tintAdjustmentMode", mode as usize),
            ("setTintAdjustmentMode:", set_mode as usize),
            ("tintColorDidChange", stubs::return_nothing as usize),
        ],
    );
}

// ----- Asking -----

extern "C" fn tint(this: Id, _: Sel) -> Id {
    tint_of(this)
}

/// A view's own tint color, or the one of the view it is in; blue where nobody chose one.
pub(crate) fn tint_of(view: Id) -> Id {
    let chosen = match chosen_tint(view) {
        0 => {
            let ([red, green, blue, alpha], _) = tint_blue(SYSTEM_BLUE);
            color(red, green, blue, alpha)
        }
        chosen => chosen,
    };
    if mode_of(view) == DIMMED {
        grayed(chosen, DIMMED_ALPHA)
    } else {
        chosen
    }
}

/// The nearest tint color somebody chose for a view or one it is in; 0 for none.
pub(crate) fn chosen_tint(view: Id) -> Id {
    let mut current = view;
    while current != 0 {
        let own = get_id(current, TINT);
        if own != 0 {
            return own;
        }
        current = view_state(current).superview;
    }
    0
}

/// The tint color as the words of a disabled button show it.
pub(super) fn disabled_tint(view: Id) -> Id {
    grayed(tint_of(view), DISABLED_ALPHA)
}

/// A color without its hue, as bright as before.
fn grayed(from: Id, share: f64) -> Id {
    let [red, green, blue, alpha] = color_rgba(from).unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let light: f64 = [red, green, blue]
        .into_iter()
        .zip(BRIGHTNESS)
        .map(|(part, weight)| to_light(part) * weight)
        .sum();
    let gray = from_light(light);
    color(gray, gray, gray, alpha * share)
}

/// From a stored part of a color to the light it gives (sRGB).
fn to_light(part: f64) -> f64 {
    if part <= 0.04045 {
        part / 12.92
    } else {
        ((part + 0.055) / 1.055).powf(2.4)
    }
}

fn from_light(light: f64) -> f64 {
    if light <= 0.003_130_8 {
        light * 12.92
    } else {
        1.055 * light.powf(1.0 / 2.4) - 0.055
    }
}

// ----- Setting -----

/// Tells a view that came from where `before` was the chosen tint, if another one holds here.
pub(crate) fn tint_moved(view: Id, before: Id) {
    if chosen_tint(view) != before {
        tint_changed(view);
    }
}

pub(super) extern "C" fn set_tint(this: Id, _: Sel, color: Id) {
    if get_id(this, TINT) == color {
        return;
    }
    property_set_object(this, TINT, color);
    tint_changed(this);
}

/// Tells a view and those in it that have no tint color of their own.
fn tint_changed(view: Id) {
    tell(view, TINT);
}

/// Tells a view, and those in it that have nothing of their own under `key`.
fn tell(view: Id, key: &'static str) {
    changes::changed(view);
    let inside = view_state(view).subviews.clone();
    runtime::send(view, "tintColorDidChange", &[]);
    for view in inside {
        if property_get(view, key).unwrap_or(0) == 0 {
            tell(view, key);
        }
    }
}

// ----- Dimming -----

/// The mode of the nearest view that has one.
fn mode_of(view: Id) -> u64 {
    let mut current = view;
    while current != 0 {
        match property_get(current, MODE) {
            None | Some(0) => current = view_state(current).superview,
            Some(mode) => return mode,
        }
    }
    NORMAL
}

extern "C" fn mode(this: Id, _: Sel) -> u64 {
    mode_of(this)
}

extern "C" fn set_mode(this: Id, _: Sel, mode: u64) {
    let before = mode_of(this);
    property_set(this, MODE, mode);
    if mode_of(this) != before {
        tell(this, MODE);
    }
}
