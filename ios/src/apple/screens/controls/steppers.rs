//! `UIStepper`: the minus and plus buttons that step a number, repeating while held.
//!
//! Used by `super::register`. Uses `super::{control, control_parts, fonts, helpers}`,
//! `core_data::{collections, run_loop}`, `graphics::{geometry, layers}`, `screens::touch`,
//! `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: sizes, colours and timing, `register`, drawing the parts, stepping and
//! repeating, and the Objective-C methods.
//!
//! It is always 94 by 32 points. As on iOS a value outside the range is brought inside it, and a
//! step of zero or less raises `NSInvalidArgumentException`.

use super::control::{control_set_enabled, send_actions, state_get, state_set_kept};
use super::control_parts::{color_or, kept_part, paint, round, view_init, view_set_frame, write, VALUE_CHANGED};
use super::fonts::{font, SYSTEM_FONT};
use super::helpers::{get_flag, get_float, set_float, set_frame, view_class};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::core_data::{collections, run_loop};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::touch;
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const WIDTH: f64 = 94.0;
/// With the looks of iOS 26 the control asks for one point less than it is.
const NEWER_ASKED_WIDTH: f64 = 93.0;
const HEIGHT: f64 = 32.0;
const CORNER: f64 = 8.0;
const HALF: f64 = WIDTH / 2.0;
const DIVIDER_HEIGHT: f64 = 18.0;
const SIGN_SIZE: f64 = 22.0;
const DEFAULT_MAXIMUM: f64 = 100.0;
/// Time a button is held before it starts repeating, and between its steps.
const REPEAT_AFTER_SECONDS: f64 = 0.5;
const REPEAT_EVERY_SECONDS: f64 = 0.1;
const DISABLED_ALPHA: f64 = 0.5;
const BACKGROUND: Shade = ([0.933, 0.933, 0.937, 1.0], [0.224, 0.224, 0.239, 1.0]);
const DIVIDER: Shade = ([0.76, 0.76, 0.78, 1.0], [0.33, 0.33, 0.345, 1.0]);
const SIGN: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
const SIGN_OFF: Shade = ([0.0, 0.0, 0.0, 0.25], [1.0, 1.0, 1.0, 0.25]);
/// The minus and plus sides.
const SIDES: [isize; 2] = [-1, 1];
/// `UIViewContentModeCenter`.
const CONTENT_MODE_CENTER: usize = 4;

/// The width the control says it wants with the looks the app has.
fn asked_width() -> f64 {
    if newer_looks() {
        NEWER_ASKED_WIDTH
    } else {
        WIDTH
    }
}

/// Registers `UIStepper`.
pub(super) fn register() {
    let class = view_class("UIStepper", "UIControl");
    methods(
        class,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("setFrame:", set_stepper_frame as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("layoutSubviews", layout as usize),
            ("setEnabled:", set_enabled as usize),
            ("value", value as usize),
            ("setValue:", set_value as usize),
            ("minimumValue", minimum as usize),
            ("setMinimumValue:", set_minimum as usize),
            ("maximumValue", maximum as usize),
            ("setMaximumValue:", set_maximum as usize),
            ("stepValue", step as usize),
            ("setStepValue:", set_step as usize),
            ("isContinuous", continuous as usize),
            ("setContinuous:", set_continuous as usize),
            ("autorepeat", autorepeat as usize),
            ("setAutorepeat:", set_autorepeat as usize),
            ("wraps", wraps as usize),
            ("setWraps:", set_wraps as usize),
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("setDecrementImage:forState:", set_decrement_image as usize),
            ("decrementImageForState:", decrement_image as usize),
            ("setIncrementImage:forState:", set_increment_image as usize),
            ("incrementImageForState:", increment_image as usize),
            ("setBackgroundImage:forState:", set_background_image as usize),
            ("backgroundImageForState:", background_image as usize),
            (
                "setDividerImage:forLeftSegmentState:rightSegmentState:",
                set_divider_image as usize,
            ),
            (
                "dividerImageForLeftSegmentState:rightSegmentState:",
                divider_image as usize,
            ),
            ("beginTrackingWithTouch:withEvent:", begin_tracking as usize),
            ("continueTrackingWithTouch:withEvent:", continue_tracking as usize),
            ("endTrackingWithTouch:withEvent:", end_tracking as usize),
        ],
    );
}

define_property!(continuous, set_continuous, "continuous", bool, true);
define_property!(autorepeat, set_autorepeat, "autorepeat", bool, true);
define_property!(wraps, set_wraps_value, "wraps", bool, false);
define_property!(tint, set_tint_value, "tintColor", id, 0);

/// Whether the button on `side` can still change the value.
fn can_step(this: Id, side: isize) -> bool {
    if wraps(this, 0) {
        return true;
    }
    let value = value(this, 0);
    if side < 0 {
        value > minimum(this, 0)
    } else {
        value < maximum(this, 0)
    }
}

/// Builds or updates the background, divider, and the two signs (or the game's images).
fn refresh(this: Id) {
    let body = kept_part(this, "stepperBody", this, "UIView");
    let background = kept_part(this, "stepperBackground", body, "UIImageView");
    let divider = kept_part(this, "stepperDivider", body, "UIView");
    let whole = Rect::new(0.0, 0.0, WIDTH, HEIGHT);
    set_frame(body, whole);
    set_frame(background, whole);
    let picture = state_get(this, "backgroundImage", 0);
    runtime::send(background, "setImage:", &[picture]);
    if picture == 0 {
        paint(background, shade(BACKGROUND));
        round(background, if newer_looks() { HEIGHT / 2.0 } else { CORNER });
    } else {
        runtime::send(background, "setBackgroundColor:", &[0]);
    }
    set_frame(
        divider,
        Rect::new(HALF - 0.5, (HEIGHT - DIVIDER_HEIGHT) / 2.0, 1.0, DIVIDER_HEIGHT),
    );
    paint(divider, shade(DIVIDER));
    for (side, label_key, picture_key, image_key, sign) in [
        (SIDES[0], "minusSign", "minusPicture", "decrementImage", "\u{2212}"),
        (SIDES[1], "plusSign", "plusPicture", "incrementImage", "+"),
    ] {
        let area = Rect::new(if side < 0 { 0.0 } else { HALF }, 0.0, HALF, HEIGHT);
        let label = kept_part(this, label_key, body, "UILabel");
        let image_view = kept_part(this, picture_key, body, "UIImageView");
        let image = state_get(this, image_key, 0);
        let enabled = can_step(this, side);
        let color = if enabled {
            color_or(this, "tintColor", shade(SIGN))
        } else {
            shade(SIGN_OFF)
        };
        let shown = if image == 0 { sign } else { "" };
        write(label, area, shown, font(SYSTEM_FONT, SIGN_SIZE), color);
        set_frame(image_view, area);
        runtime::send(image_view, "setImage:", &[image]);
        runtime::send(image_view, "setContentMode:", &[CONTENT_MODE_CENTER]);
    }
    let alpha = if get_flag(this, "enabled", true) {
        1.0
    } else {
        DISABLED_ALPHA
    };
    send_struct(body, "setAlpha:", alpha);
}

/// Moves the value one step towards `side`, sending the change if the stepper is continuous.
fn step_once(this: Id, side: isize, event: Id) {
    let (low, high) = (minimum(this, 0), maximum(this, 0));
    let old = value(this, 0);
    let mut new = old + side as f64 * step(this, 0);
    new = match (wraps(this, 0), new > high, new < low) {
        (true, true, _) => low,
        (true, _, true) => high,
        _ => new.clamp(low, high),
    };
    if new == old {
        return;
    }
    set_float(this, "stepperValue", new);
    property_set(this, "steppedSinceTouch", 1);
    refresh(this);
    if continuous(this, 0) {
        send_actions(this, VALUE_CHANGED, event);
    }
}

/// Steps again after `delay` for as long as the same press lasts.
fn repeat_after(this: Id, delay: f64, press: u64, side: isize) {
    // Held until the timer fires, so a removed stepper is not freed under it.
    counted::retain(this);
    run_loop::post_after(
        delay,
        Box::new(move || {
            if get_flag(this, "tracking", false) && property_get(this, "press") == Some(press) {
                if get_flag(this, "pressInside", true) {
                    step_once(this, side, 0);
                }
                repeat_after(this, REPEAT_EVERY_SECONDS, press, side);
            }
            counted::release(this);
        }),
    );
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let this = view_init(this, Rect::new(frame.origin.x, frame.origin.y, WIDTH, HEIGHT));
    refresh(this);
    this
}

extern "C" fn set_stepper_frame(this: Id, _: Sel, frame: Rect) {
    view_set_frame(this, Rect::new(frame.origin.x, frame.origin.y, WIDTH, HEIGHT));
}

extern "C" fn size_that_fits(_this: Id, _: Sel, _size: Size) -> Size {
    Size {
        width: asked_width(),
        height: HEIGHT,
    }
}

extern "C" fn intrinsic_size(_this: Id, _: Sel) -> Size {
    Size {
        width: asked_width(),
        height: HEIGHT,
    }
}

extern "C" fn layout(this: Id, _: Sel) {
    refresh(this);
}

extern "C" fn set_enabled(this: Id, selector: Sel, enabled: u8) {
    control_set_enabled(this, selector, enabled);
    refresh(this);
}

extern "C" fn value(this: Id, _: Sel) -> f64 {
    get_float(this, "stepperValue", 0.0)
}

extern "C" fn set_value(this: Id, _: Sel, new: f64) {
    let (low, high) = (minimum(this, 0), maximum(this, 0));
    set_float(this, "stepperValue", new.min(high).max(low));
    refresh(this);
}

extern "C" fn minimum(this: Id, _: Sel) -> f64 {
    get_float(this, "stepperMinimum", 0.0)
}

extern "C" fn set_minimum(this: Id, _: Sel, low: f64) {
    set_float(this, "stepperMinimum", low);
    if maximum(this, 0) < low {
        set_float(this, "stepperMaximum", low);
    }
    set_value(this, 0, value(this, 0));
}

extern "C" fn maximum(this: Id, _: Sel) -> f64 {
    get_float(this, "stepperMaximum", DEFAULT_MAXIMUM)
}

extern "C" fn set_maximum(this: Id, _: Sel, high: f64) {
    set_float(this, "stepperMaximum", high);
    if minimum(this, 0) > high {
        set_float(this, "stepperMinimum", high);
    }
    set_value(this, 0, value(this, 0));
}

extern "C" fn step(this: Id, _: Sel) -> f64 {
    get_float(this, "stepperStep", 1.0)
}

extern "C" fn set_step(this: Id, _: Sel, size: f64) {
    if size.is_nan() || size <= 0.0 {
        collections::raise_named(
            "NSInvalidArgumentException",
            format!("stepValue {size} must be greater than 0"),
        );
        return;
    }
    set_float(this, "stepperStep", size);
}

extern "C" fn set_wraps(this: Id, selector: Sel, wrapping: u8) {
    set_wraps_value(this, selector, wrapping);
    refresh(this);
}

extern "C" fn set_tint(this: Id, selector: Sel, color: Id) {
    set_tint_value(this, selector, color);
    refresh(this);
}

extern "C" fn set_decrement_image(this: Id, _: Sel, image: Id, state: usize) {
    state_set_kept(this, "decrementImage", state, image);
    refresh(this);
}

extern "C" fn decrement_image(this: Id, _: Sel, state: usize) -> Id {
    state_get(this, "decrementImage", state)
}

extern "C" fn set_increment_image(this: Id, _: Sel, image: Id, state: usize) {
    state_set_kept(this, "incrementImage", state, image);
    refresh(this);
}

extern "C" fn increment_image(this: Id, _: Sel, state: usize) -> Id {
    state_get(this, "incrementImage", state)
}

extern "C" fn set_background_image(this: Id, _: Sel, image: Id, state: usize) {
    state_set_kept(this, "backgroundImage", state, image);
    refresh(this);
}

extern "C" fn background_image(this: Id, _: Sel, state: usize) -> Id {
    state_get(this, "backgroundImage", state)
}

extern "C" fn set_divider_image(this: Id, _: Sel, image: Id, left: usize, right: usize) {
    state_set_kept(this, "dividerImage", left << 16 | right, image);
}

extern "C" fn divider_image(this: Id, _: Sel, left: usize, right: usize) -> Id {
    state_get(this, "dividerImage", left << 16 | right)
}

extern "C" fn begin_tracking(this: Id, _: Sel, touch_object: Id, event: Id) -> bool {
    let side = if touch::location_in(touch_object, this).x < HALF {
        SIDES[0]
    } else {
        SIDES[1]
    };
    let press = property_get(this, "press").unwrap_or(0) + 1;
    property_set(this, "press", press);
    property_set(this, "pressSide", side as u64);
    property_set(this, "pressInside", 1);
    property_set(this, "steppedSinceTouch", 0);
    if autorepeat(this, 0) {
        step_once(this, side, event);
        repeat_after(this, REPEAT_AFTER_SECONDS, press, side);
    }
    true
}

/// Whether the finger is still on the button it pressed.
fn on_pressed_side(this: Id, touch_object: Id) -> bool {
    let at = touch::location_in(touch_object, this);
    let side = property_get(this, "pressSide").unwrap_or(0) as isize;
    let across = if side < 0 {
        at.x >= 0.0 && at.x < HALF
    } else {
        at.x >= HALF && at.x < WIDTH
    };
    across && at.y >= 0.0 && at.y < HEIGHT
}

extern "C" fn continue_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    property_set(this, "pressInside", u64::from(on_pressed_side(this, touch_object)));
    true
}

extern "C" fn end_tracking(this: Id, _: Sel, touch_object: Id, event: Id) {
    if touch_object != 0 && !autorepeat(this, 0) && on_pressed_side(this, touch_object) {
        step_once(this, property_get(this, "pressSide").unwrap_or(0) as isize, event);
    }
    property_set(this, "press", property_get(this, "press").unwrap_or(0) + 1);
    // Not continuous: one change once the finger lifts.
    if !continuous(this, 0) && get_flag(this, "steppedSinceTouch", false) {
        send_actions(this, VALUE_CHANGED, event);
    }
}
