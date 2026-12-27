//! How a hovered or pointed-at view looks: highlighted, lifted, or tinted, scaled and shadowed.
//!
//! Used by `super::{hover, pointing}`. Uses `super::shapes`, `controls::{helpers, surfaces::motion}`,
//! `graphics::geometry`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Look`, `show`, `clear`, and the layers behind the looks.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::shapes;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::surfaces::corners::rounded_path;
use crate::apple::screens::controls::surfaces::motion;
use crate::apple::screens::controls::{color_of as colored, surfaces::glass};
use crate::apple::screens::views::view_state;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// How far a highlight reaches past the view.
const HIGHLIGHT_REACH: f64 = 4.0;
const HIGHLIGHT_RADIUS: f64 = 8.0;
const LIFT_SCALE: f64 = 1.06;
const HOVER_SCALE: f64 = 1.03;
/// The tint a hover effect lays over or under a view.
const HOVER_TINT: f64 = 0.14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Look {
    Highlight,
    Lift,
    /// `tint`: none, over or under the content (`UIPointerEffectTintMode`).
    Hover {
        tint: usize,
        shadow: bool,
        scaled: bool,
    },
}

/// What was added to a view, to be taken away again.
#[derive(Clone, Copy, Default)]
struct Shown {
    layer: Id,
    scale: f64,
    shadow: Option<(f32, f64, Size)>,
}

static SHOWN: Mutex<Option<HashMap<Id, Shown>>> = Mutex::new(None);

fn shown() -> MutexGuard<'static, Option<HashMap<Id, Shown>>> {
    SHOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Puts `look` on the view, with `path` (in its bounds) or a rounded rectangle around it.
pub(super) fn show(view: Id, look: Look, path: Id) {
    clear(view);
    let bounds = ask::<Rect>(view, "bounds");
    let path = match path {
        0 => {
            let reach = if look == Look::Highlight { HIGHLIGHT_REACH } else { 0.0 };
            let around = Rect::new(
                bounds.origin.x - reach,
                bounds.origin.y - reach,
                bounds.size.width + 2.0 * reach,
                bounds.size.height + 2.0 * reach,
            );
            rounded_path(around, [HIGHLIGHT_RADIUS; 4])
        }
        path => path,
    };
    let layer = runtime::send(view, "layer", &[]);
    let mut kept = Shown {
        scale: 1.0,
        ..Shown::default()
    };
    match look {
        Look::Highlight => {
            kept.layer = tint_layer(layer, path, [0.47, 0.47, 0.5, 0.2], false);
        }
        Look::Lift => {
            kept.scale = LIFT_SCALE;
            kept.shadow = Some(lift_shadow(layer));
        }
        Look::Hover { tint, shadow, scaled } => {
            if tint != 0 {
                kept.layer = tint_layer(layer, path, [0.5, 0.5, 0.5, HOVER_TINT], tint == 1);
            }
            if shadow {
                kept.shadow = Some(lift_shadow(layer));
            }
            if scaled {
                kept.scale = HOVER_SCALE;
            }
        }
    }
    if kept.scale != 1.0 {
        motion::scale_layer(layer, 1.0, kept.scale, true);
    }
    if kept.layer != 0 {
        counted::retain(kept.layer);
    }
    shown().get_or_insert_with(HashMap::new).insert(view, kept);
}

fn tint_layer(layer: Id, path: Id, color: [f64; 4], over: bool) -> Id {
    let tint = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    runtime::send(tint, "setPath:", &[runtime::send(path, "CGPath", &[])]);
    let color = colored(color);
    runtime::send(tint, "setFillColor:", &[runtime::send(color, "CGColor", &[])]);
    if over {
        runtime::send(layer, "addSublayer:", &[tint]);
        send_struct(tint, "setZPosition:", 800.0_f64);
    } else {
        runtime::send(layer, "insertSublayer:atIndex:", &[tint, 0]);
    }
    tint
}

fn lift_shadow(layer: Id) -> (f32, f64, Size) {
    let before = (
        ask::<f32>(layer, "shadowOpacity"),
        ask::<f64>(layer, "shadowRadius"),
        ask::<Size>(layer, "shadowOffset"),
    );
    let black = runtime::send(colored([0.0, 0.0, 0.0, 1.0]), "CGColor", &[]);
    runtime::send(layer, "setShadowColor:", &[black]);
    send_struct(layer, "setShadowOpacity:", 0.3_f32);
    send_struct(layer, "setShadowRadius:", 12.0_f64);
    send_struct(
        layer,
        "setShadowOffset:",
        Size {
            width: 0.0,
            height: 8.0,
        },
    );
    before
}

/// Takes away what `show` put on the view.
pub(super) fn clear(view: Id) {
    let Some(kept) = shown().as_mut().and_then(|all| all.remove(&view)) else {
        return;
    };
    if kept.layer != 0 {
        runtime::send(kept.layer, "removeFromSuperlayer", &[]);
        counted::release(kept.layer);
    }
    // A view that is gone takes its layer with it.
    if view_state(view).layer == 0 {
        return;
    }
    let layer = runtime::send(view, "layer", &[]);
    if kept.scale != 1.0 {
        motion::scale_layer(layer, kept.scale, 1.0, false);
    }
    if let Some((opacity, radius, offset)) = kept.shadow {
        send_struct(layer, "setShadowOpacity:", opacity);
        send_struct(layer, "setShadowRadius:", radius);
        send_struct(layer, "setShadowOffset:", offset);
    }
}

pub(super) fn forget(view: Id) {
    let kept = shown().as_mut().and_then(|all| all.remove(&view));
    if let Some(kept) = kept.filter(|kept| kept.layer != 0) {
        counted::release(kept.layer);
    }
}

/// The path of a shape in a view's bounds, or none for no shape.
pub(super) fn path_of(shape: Id, view: Id) -> Id {
    match shape {
        0 => 0,
        shape => shapes::resolve(shape, ask::<Rect>(view, "bounds")).1,
    }
}

/// Whether glass of the view already reacts to the finger, so a lift is not added to it.
pub(super) fn is_glass_view(view: Id) -> bool {
    let effect_view = runtime::class_named("UIVisualEffectView");
    runtime::is_kind_of(view, effect_view) && glass::is_glass(runtime::send(view, "effect", &[]))
}
