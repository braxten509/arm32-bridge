//! `UISwitch`: the on/off control, drawn as a track and a thumb, toggled by a tap or a drag.
//!
//! Used by `super::register`. Uses `super::{control, control_parts, helpers}`, `graphics::{animation,
//! geometry}`, `screens::touch`, `shared::{object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: sizes and colours, `register`, drawing the parts, and the Objective-C
//! methods.
//!
//! It is always 51 by 31 points (63 by 28 with the looks of iOS 26, whose thumb is a wide pill), whatever
//! frame the game gives it. The player's changes send
//! `UIControlEventValueChanged`; `setOn:` from the game does not.

use super::control::{control_set_enabled, send_actions};
use super::control_parts::{
    center_of, color_or, kept_part, paint, round, shadow, slide, view_init, view_set_frame, VALUE_CHANGED,
};
use super::helpers::{get_flag, get_float, set_float, set_frame, view_class, Insets};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::animation::Value;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::touch;
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const ALIGNMENT_INSETS: Insets = Insets {
    top: 0.0,
    left: 0.0,
    bottom: 0.0,
    right: 2.0,
};
const THUMB_MARGIN: f64 = 2.0;
/// The track and the thumb before iOS 26, and with its looks.
const OLDER_SIZES: Sizes = Sizes {
    track: Size {
        width: 51.0,
        height: 31.0,
    },
    thumb: Size {
        width: 27.0,
        height: 27.0,
    },
};
const NEWER_SIZES: Sizes = Sizes {
    track: Size {
        width: 63.0,
        height: 28.0,
    },
    thumb: Size {
        width: 37.0,
        height: 24.0,
    },
};
/// A finger that moved further than this sideways is dragging the thumb, not tapping.
const DRAG_DISTANCE: f64 = 10.0;
/// How far outside the switch a finger may lift and still tap it (UIKit's control margin).
const TOUCH_MARGIN: f64 = 70.0;
const DISABLED_ALPHA: f64 = 0.5;
const STYLE_SLIDING: isize = 2;
const ON_GREEN: Shade = ([0.204, 0.78, 0.349, 1.0], [0.188, 0.82, 0.345, 1.0]);
const OFF_GRAY: Shade = ([0.914, 0.914, 0.918, 1.0], [0.224, 0.224, 0.239, 1.0]);
const WHITE: [f64; 4] = [1.0, 1.0, 1.0, 1.0];

/// How big the parts of a switch are.
struct Sizes {
    track: Size,
    thumb: Size,
}

/// The sizes of the looks the app has.
fn sizes() -> &'static Sizes {
    if newer_looks() {
        &NEWER_SIZES
    } else {
        &OLDER_SIZES
    }
}

/// Registers `UISwitch`.
pub(super) fn register() {
    let class = view_class("UISwitch", "UIControl");
    methods(
        class,
        &[
            ("initWithFrame:", init_with_frame as usize),
            ("setFrame:", set_switch_frame as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", intrinsic_size as usize),
            ("alignmentRectInsets", alignment_insets as usize),
            ("layoutSubviews", layout as usize),
            ("isOn", is_on as usize),
            ("setOn:", set_on as usize),
            ("setOn:animated:", set_on_animated as usize),
            ("setEnabled:", set_enabled as usize),
            ("onTintColor", on_tint as usize),
            ("setOnTintColor:", set_on_tint as usize),
            ("thumbTintColor", thumb_tint as usize),
            ("setThumbTintColor:", set_thumb_tint as usize),
            ("tintColor", tint as usize),
            ("setTintColor:", set_tint as usize),
            ("onImage", on_image as usize),
            ("setOnImage:", set_on_image as usize),
            ("offImage", off_image as usize),
            ("setOffImage:", set_off_image as usize),
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("style", style as usize),
            ("preferredStyle", preferred_style as usize),
            ("setPreferredStyle:", set_preferred_style as usize),
            ("beginTrackingWithTouch:withEvent:", begin_tracking as usize),
            ("continueTrackingWithTouch:withEvent:", continue_tracking as usize),
            ("endTrackingWithTouch:withEvent:", end_tracking as usize),
        ],
    );
}

define_property!(on_tint, set_on_tint_value, "onTintColor", id, 0);
define_property!(thumb_tint, set_thumb_tint_value, "thumbTintColor", id, 0);
define_property!(tint, set_tint_value, "tintColor", id, 0);
define_property!(on_image, set_on_image, "onImage", id, 0);
define_property!(off_image, set_off_image, "offImage", id, 0);
define_property!(title, set_title, "title", copy, 0);
define_property!(preferred_style, set_preferred_style, "preferredStyle", isize, 0);

/// Builds or updates the track and thumb; `animated` slides them from where they were.
fn refresh(this: Id, animated: bool) {
    let body = kept_part(this, "switchBody", this, "UIView");
    let track = kept_part(this, "switchTrack", body, "UIView");
    let thumb = kept_part(this, "switchThumb", body, "UIView");
    let on = get_flag(this, "on", false);
    let was_at = center_of(thumb);
    let was_color = color_or(this, "trackShown", shade(OFF_GRAY));
    let Sizes {
        track: full,
        thumb: pill,
    } = sizes();
    let whole = Rect::new(0.0, 0.0, full.width, full.height);
    set_frame(body, whole);
    set_frame(track, whole);
    let color = if on {
        color_or(this, "onTintColor", shade(ON_GREEN))
    } else {
        shade(OFF_GRAY)
    };
    paint(track, color);
    property_set(this, "trackShown", runtime::send(track, "backgroundColor", &[]) as u64);
    round(track, full.height / 2.0);
    let x = if on {
        full.width - pill.width - THUMB_MARGIN
    } else {
        THUMB_MARGIN
    };
    set_frame(thumb, Rect::new(x, THUMB_MARGIN, pill.width, pill.height));
    paint(thumb, color_or(this, "thumbTintColor", WHITE));
    round(thumb, pill.height / 2.0);
    shadow(thumb, 0.25, 2.0, 2.0);
    let alpha = if get_flag(this, "enabled", true) {
        1.0
    } else {
        DISABLED_ALPHA
    };
    send_struct(body, "setAlpha:", alpha);
    if animated {
        slide(thumb, "position", Value::Point(was_at));
        slide(track, "backgroundColor", Value::Color(was_color));
    }
}

extern "C" fn init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    let sized = Rect::new(
        frame.origin.x,
        frame.origin.y,
        sizes().track.width,
        sizes().track.height,
    );
    let this = view_init(this, sized);
    refresh(this, false);
    this
}

extern "C" fn set_switch_frame(this: Id, _: Sel, frame: Rect) {
    let Size { width, height } = sizes().track;
    view_set_frame(this, Rect::new(frame.origin.x, frame.origin.y, width, height));
}

extern "C" fn size_that_fits(_this: Id, _: Sel, _size: Size) -> Size {
    sizes().track
}

extern "C" fn intrinsic_size(_this: Id, _: Sel) -> Size {
    let track = sizes().track;
    Size {
        width: track.width - ALIGNMENT_INSETS.right,
        height: track.height,
    }
}

extern "C" fn alignment_insets(_this: Id, _: Sel) -> Insets {
    ALIGNMENT_INSETS
}

extern "C" fn layout(this: Id, _: Sel) {
    refresh(this, false);
}

extern "C" fn is_on(this: Id, _: Sel) -> bool {
    get_flag(this, "on", false)
}

extern "C" fn set_on(this: Id, _: Sel, on: u8) {
    property_set(this, "on", u64::from(on != 0));
    refresh(this, false);
}

extern "C" fn set_on_animated(this: Id, _: Sel, on: u8, animated: u8) {
    let changed = get_flag(this, "on", false) != (on != 0);
    property_set(this, "on", u64::from(on != 0));
    refresh(this, animated != 0 && changed);
}

extern "C" fn set_enabled(this: Id, selector: Sel, enabled: u8) {
    control_set_enabled(this, selector, enabled);
    refresh(this, false);
}

extern "C" fn set_on_tint(this: Id, selector: Sel, color: Id) {
    set_on_tint_value(this, selector, color);
    refresh(this, false);
}

extern "C" fn set_thumb_tint(this: Id, selector: Sel, color: Id) {
    set_thumb_tint_value(this, selector, color);
    refresh(this, false);
}

extern "C" fn set_tint(this: Id, selector: Sel, color: Id) {
    set_tint_value(this, selector, color);
    refresh(this, false);
}

extern "C" fn style(_this: Id, _: Sel) -> isize {
    STYLE_SLIDING
}

fn finger(this: Id, touch_object: Id) -> Point {
    touch::location_in(touch_object, this)
}

extern "C" fn begin_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    set_float(this, "touchStart", finger(this, touch_object).x);
    property_set(this, "dragged", 0);
    true
}

extern "C" fn continue_tracking(this: Id, _: Sel, touch_object: Id, _event: Id) -> bool {
    let at = finger(this, touch_object);
    if (at.x - get_float(this, "touchStart", at.x)).abs() > DRAG_DISTANCE {
        property_set(this, "dragged", 1);
    }
    true
}

/// A drag leaves the thumb on the side the finger lifted; a tap flips it.
extern "C" fn end_tracking(this: Id, _: Sel, touch_object: Id, event: Id) {
    if touch_object == 0 {
        return;
    }
    let at = finger(this, touch_object);
    let was = get_flag(this, "on", false);
    let on = if get_flag(this, "dragged", false) {
        at.x > sizes().track.width / 2.0
    } else {
        let near = at.x >= -TOUCH_MARGIN
            && at.y >= -TOUCH_MARGIN
            && at.x < sizes().track.width + TOUCH_MARGIN
            && at.y < sizes().track.height + TOUCH_MARGIN;
        was != near
    };
    if on != was {
        property_set(this, "on", u64::from(on));
        refresh(this, true);
        send_actions(this, VALUE_CHANGED, event);
    }
}
