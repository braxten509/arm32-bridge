//! The view that draws a background configuration behind a cell, heading or button.
//!
//! Used by `super::{register, hosting}` and `controls::modern`. Uses `super::background`, `controls::helpers`,
//! `graphics`, `shared` and `apple_objects::runtime`.
//!
//! From back to front it has the filled shape, an effect, a picture and the program's own view, all inside the
//! insets and cut to the round corners. The border lies around them.
//!
//! Main parts, in order: `register`, showing a configuration, its parts, and laying them out.

use super::background::{insets, resolved_color, resolved_stroke};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    frame_of, get_float, get_id, new_view_named, reads_leftwards, set_frame, view_class, Insets,
};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "_UISystemBackgroundView";
const SETTINGS: &str = "configuration";
/// How round the ends of a list's section are.
pub(super) const LIST_RADIUS: f64 = 10.0;
/// The parts from back to front.
const PARTS: [&str; 5] = ["fill", "effect", "picture", "custom", "border"];

pub(super) fn register() {
    methods(
        view_class(CLASS, "UIView"),
        &[
            ("configuration", configuration as usize),
            ("setConfiguration:", set_configuration as usize),
            ("layoutSubviews", lay_out as usize),
        ],
    );
}

/// A new view for a configuration; the caller has it.
pub(in crate::apple::screens::controls) fn made(settings: Id, frame: Rect) -> Id {
    let view = new_view_named(CLASS, frame);
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    runtime::send(view, "setConfiguration:", &[settings]);
    view
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    get_id(this, SETTINGS)
}

// ----- Showing a configuration -----

extern "C" fn set_configuration(this: Id, _: Sel, settings: Id) {
    let old = get_id(this, SETTINGS);
    if old != 0 && settings != 0 && runtime::send(old, "isEqual:", &[settings]) as u8 != 0 {
        return;
    }
    let copy = if settings == 0 {
        0
    } else {
        runtime::send(settings, "copy", &[])
    };
    property_set_object(this, SETTINGS, copy);
    counted::release(copy);
    show(this, copy);
    runtime::send(this, "setNeedsLayout", &[]);
}

fn color_number(color: Id) -> usize {
    runtime::send(color, "CGColor", &[])
}

fn show(this: Id, settings: Id) {
    if settings == 0 {
        PARTS.iter().for_each(|name| put(this, name, 0));
        return;
    }
    let tint = runtime::send(this, "tintColor", &[]);
    let radius = get_float(settings, "cornerRadius", 0.0);
    let effect = get_id(settings, "visualEffect");
    let view = part(this, "fill", "UIView");
    runtime::send(view, "setBackgroundColor:", &[resolved_color(settings, 0, tint)]);
    round(view, radius, false);
    give_shadow(view, runtime::send(settings, "shadowProperties", &[]));
    if effect == 0 {
        put(this, "effect", 0);
    } else {
        let view = part(this, "effect", "UIVisualEffectView");
        runtime::send(view, "setEffect:", &[effect]);
        round(view, radius, true);
    }
    match get_id(settings, "image") {
        0 => put(this, "picture", 0),
        image => {
            let view = part(this, "picture", "UIImageView");
            runtime::send(view, "setImage:", &[image]);
            let mode = property_get(settings, "imageContentMode").unwrap_or(0) as usize;
            runtime::send(view, "setContentMode:", &[mode]);
            round(view, radius, true);
        }
    }
    let custom = get_id(settings, "customView");
    put(this, "custom", custom);
    if custom != 0 && radius > 0.0 {
        round(custom, radius, true);
    }
    let width = get_float(settings, "strokeWidth", 0.0);
    if width == 0.0 {
        put(this, "border", 0);
    } else {
        let view = part(this, "border", "UIView");
        round(view, radius + get_float(settings, "strokeOutset", 0.0).max(0.0), false);
        let layer = runtime::send(view, "layer", &[]);
        send_struct(layer, "setBorderWidth:", width);
        let color = color_number(resolved_stroke(settings, 0, tint));
        runtime::send(layer, "setBorderColor:", &[color]);
    }
    let corners = property_get(this, "listCorners").unwrap_or(0) as usize;
    if corners != 0 {
        round_corners(this, corners, LIST_RADIUS);
    }
    put_in_order(this);
}

fn round(view: Id, radius: f64, cuts: bool) {
    let layer = runtime::send(view, "layer", &[]);
    send_struct(layer, "setCornerRadius:", radius);
    if cuts {
        runtime::send(view, "setClipsToBounds:", &[1]);
    }
}

/// Rounds some corners (a `CACornerMask`) of all there is, as the ends of a list's section have it.
pub(super) fn round_corners(this: Id, corners: usize, radius: f64) {
    for view in PARTS
        .map(|name| get_id(this, name))
        .into_iter()
        .filter(|&view| view != 0)
    {
        let layer = runtime::send(view, "layer", &[]);
        runtime::send(layer, "setMaskedCorners:", &[corners]);
        round(view, radius, false);
    }
}

fn give_shadow(view: Id, shadow: Id) {
    let layer = runtime::send(view, "layer", &[]);
    let opacity = get_float(shadow, "opacity", 0.0);
    send_struct(layer, "setShadowOpacity:", opacity as f32);
    if opacity == 0.0 {
        return;
    }
    send_struct(layer, "setShadowRadius:", get_float(shadow, "radius", 3.0));
    send_struct::<Size>(layer, "setShadowOffset:", ask(shadow, "offset"));
    let color = get_id(shadow, "color");
    if color != 0 {
        runtime::send(layer, "setShadowColor:", &[color_number(color)]);
    }
    let path = get_id(shadow, "path");
    if path != 0 {
        runtime::send(layer, "setShadowPath:", &[runtime::send(path, "CGPath", &[])]);
    }
}

// ----- Its parts -----

/// Puts a view in the place of a part, or nothing for 0.
fn put(this: Id, name: &'static str, view: Id) {
    let old = get_id(this, name);
    if old == view {
        return;
    }
    if old != 0 && runtime::send(old, "superview", &[]) == this {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    property_set_object(this, name, view);
    if view != 0 {
        runtime::send(this, "addSubview:", &[view]);
    }
}

/// The view of a part, made when it is missing.
fn part(this: Id, name: &'static str, class: &str) -> Id {
    if get_id(this, name) == 0 {
        let view = new_view_named(class, Rect::default());
        runtime::send(view, "setUserInteractionEnabled:", &[0]);
        put(this, name, view);
        counted::release(view);
    }
    get_id(this, name)
}

fn put_in_order(this: Id) {
    for view in PARTS.map(|name| get_id(this, name)) {
        if view != 0 {
            runtime::send(this, "bringSubviewToFront:", &[view]);
        }
    }
}

// ----- Laying them out -----

extern "C" fn lay_out(this: Id, _: Sel) {
    let settings = get_id(this, SETTINGS);
    if settings == 0 {
        return;
    }
    let mut room = insets(settings, 0);
    let edges = property_get(settings, "edgesAddingLayoutMarginsToBackgroundInsets").unwrap_or(0);
    let host = runtime::send(this, "superview", &[]);
    if edges != 0 && host != 0 {
        let margins: Insets = ask(host, "layoutMargins");
        let turned = reads_leftwards(this);
        let [leading, trailing] = if turned {
            [margins.right, margins.left]
        } else {
            [margins.left, margins.right]
        };
        // `NSDirectionalRectEdge`: top, leading, bottom, trailing.
        let sides = [
            (&mut room.top, margins.top),
            (&mut room.left, leading),
            (&mut room.bottom, margins.bottom),
            (&mut room.right, trailing),
        ];
        for (place, (side, margin)) in sides.into_iter().enumerate() {
            if edges >> place & 1 == 1 {
                *side += margin;
            }
        }
    }
    let size = frame_of(this).size;
    let left = if reads_leftwards(this) { room.right } else { room.left };
    let place = Rect::new(
        left,
        room.top,
        (size.width - room.left - room.right).max(0.0),
        (size.height - room.top - room.bottom).max(0.0),
    );
    for name in PARTS {
        let view = get_id(this, name);
        if view == 0 {
            continue;
        }
        let out = if name == "border" {
            get_float(settings, "strokeOutset", 0.0)
        } else {
            0.0
        };
        let grown = Rect::new(
            place.origin.x - out,
            place.origin.y - out,
            place.size.width + 2.0 * out,
            place.size.height + 2.0 * out,
        );
        set_frame(view, grown);
    }
}
