//! The pointer itself: the phone's own icon, or a shape and arrows we draw where it is.
//!
//! Used by `super` and `super::pointing`. Uses `super::shapes`, `screens::{touch, views}`, `controls::helpers`,
//! `graphics::{geometry, layers}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the platform's icon, the ways a pointer is shown, and drawing shapes and arrows.

use std::sync::{Mutex, MutexGuard, OnceLock};

use super::shapes::{self, Kind};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::color_of as colored;
use crate::apple::screens::touch::view_to_window;
use crate::apple::screens::views::{key_window, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// How the platform shows its own pointer.
pub(crate) const ARROW: i32 = 0;
pub(crate) const HIDDEN: i32 = 1;
/// The text cursor of horizontal writing, and of vertical writing.
pub(crate) const TEXT: i32 = 2;
pub(crate) const SIDEWAYS_TEXT: i32 = 3;

const FILL: [f64; 4] = [0.45, 0.45, 0.48, 0.75];
/// Half the width of an arrow accessory.
const ARROW_HALF: f64 = 4.0;

static SCREEN: OnceLock<fn(i32)> = OnceLock::new();

/// How the platform changes its pointer's icon.
pub fn set_pointer_screen(change: fn(i32)) {
    SCREEN.set(change).ok();
}

/// The shape layer drawn now, with what it follows the pointer by.
struct Drawn {
    layer: Id,
    /// What of the pointer's place stays fixed: the middle of the region along constrained axes.
    held: (Option<f64>, Option<f64>),
    follows: bool,
    icon: i32,
}

static DRAWN: Mutex<Drawn> = Mutex::new(Drawn {
    layer: 0,
    held: (None, None),
    follows: false,
    icon: ARROW,
});

fn drawn() -> MutexGuard<'static, Drawn> {
    DRAWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn platform(icon: i32) {
    if std::mem::replace(&mut drawn().icon, icon) != icon {
        if let Some(change) = SCREEN.get() {
            change(icon);
        }
    }
}

fn remove_layer() {
    let layer = std::mem::take(&mut drawn().layer);
    if layer != 0 {
        runtime::send(layer, "removeFromSuperlayer", &[]);
        counted::release(layer);
    }
}

pub(super) fn system(_point: Point) {
    remove_layer();
    platform(ARROW);
}

pub(super) fn hidden(_point: Point) {
    remove_layer();
    platform(HIDDEN);
}

/// Follows the pointer with the drawn shape, if any.
pub(super) fn moved(point: Point) {
    let (layer, held, follows) = {
        let drawn = drawn();
        (drawn.layer, drawn.held, drawn.follows)
    };
    if layer != 0 && follows {
        let at = Point {
            x: held.0.unwrap_or(point.x),
            y: held.1.unwrap_or(point.y),
        };
        send_struct(layer, "setPosition:", at);
    }
}

/// Shows a style's shape and accessories: a beam becomes the platform's text cursor, the rest is drawn.
pub(super) fn shaped(shape: Id, accessories: Id, axes: usize, target: Id, region: Rect, point: Point) {
    remove_layer();
    let outline = shapes::outline_of(shape);
    if let Some(Kind::Fixed { rect, .. }) = outline.map(|outline| outline.kind) {
        let thin = rect.size.width.min(rect.size.height) <= 3.0;
        if thin && is_centred(rect) && accessories == 0 && axes == 0 {
            return platform(if rect.size.height > rect.size.width {
                TEXT
            } else {
                SIDEWAYS_TEXT
            });
        }
    }
    let window = key_window();
    if window == 0 {
        return platform(ARROW);
    }
    // A shape placed by itself lies in the view's superview; one around the origin goes with the pointer.
    let (path, follows) = match shape {
        0 => (0, true),
        shape => {
            let (area, path) = shapes::resolve(shape, Rect::default());
            if is_centred(area) {
                (path, true)
            } else {
                let parent = view_state(target).superview;
                let origin = view_to_window(if parent == 0 { target } else { parent });
                let offset = Point {
                    x: origin.tx,
                    y: origin.ty,
                };
                (shapes::moved_path(path, offset), false)
            }
        }
    };
    let layer = shape_layer(path);
    if accessories != 0 {
        add_accessories(layer, accessories);
    }
    let middle = {
        let transform = view_to_window(target);
        Point {
            x: transform.tx + region.origin.x + region.size.width / 2.0,
            y: transform.ty + region.origin.y + region.size.height / 2.0,
        }
    };
    let held = ((axes & 1 != 0).then_some(middle.x), (axes & 2 != 0).then_some(middle.y));
    send_struct(layer, "setZPosition:", 10_000.0_f64);
    runtime::send(runtime::send(window, "layer", &[]), "addSublayer:", &[layer]);
    counted::retain(layer);
    {
        let mut drawn = drawn();
        drawn.layer = layer;
        drawn.held = held;
        drawn.follows = follows;
    }
    if follows {
        moved(point);
    }
    platform(if shape == 0 { ARROW } else { HIDDEN });
}

fn is_centred(rect: Rect) -> bool {
    (rect.origin.x + rect.size.width / 2.0).abs() < 0.5 && (rect.origin.y + rect.size.height / 2.0).abs() < 0.5
}

fn shape_layer(path: Id) -> Id {
    let layer = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    if path != 0 {
        runtime::send(layer, "setPath:", &[runtime::send(path, "CGPath", &[])]);
    }
    let fill = runtime::send(colored(FILL), "CGColor", &[]);
    runtime::send(layer, "setFillColor:", &[fill]);
    layer
}

/// Small shapes around the pointer, each at its angle from the top.
fn add_accessories(layer: Id, accessories: Id) {
    for accessory in crate::apple::core_data::collections::array_items(accessories) {
        let position = super::styles::accessory_position(accessory, runtime::sel("position") as Sel);
        let (offset, angle) = (position.x, position.y);
        let at = Point {
            x: offset * angle.sin(),
            y: -offset * angle.cos(),
        };
        let shape = property_get(accessory, "shape").unwrap_or(0) as Id;
        let path = match shape {
            0 => arrow_path(angle),
            shape => shapes::resolve(shape, Rect::default()).1,
        };
        let path = shapes::moved_path(path, at);
        runtime::send(layer, "addSublayer:", &[shape_layer(path)]);
    }
}

/// A triangle pointing away from the pointer.
fn arrow_path(angle: f64) -> Id {
    let path = runtime::send(runtime::class_named("UIBezierPath"), "bezierPath", &[]);
    let (sine, cosine) = angle.sin_cos();
    let turned = |x: f64, y: f64| Point {
        x: x * cosine - y * sine,
        y: x * sine + y * cosine,
    };
    send_struct(path, "moveToPoint:", turned(0.0, -ARROW_HALF));
    send_struct(path, "addLineToPoint:", turned(ARROW_HALF, ARROW_HALF / 2.0));
    send_struct(path, "addLineToPoint:", turned(-ARROW_HALF, ARROW_HALF / 2.0));
    runtime::send(path, "closePath", &[]);
    path
}
