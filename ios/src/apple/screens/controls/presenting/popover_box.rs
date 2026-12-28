//! The box of a popover: where it goes beside what it belongs to, and its outline with an arrow.
//!
//! Used by `super::{popovers, old_popovers}`. Uses `controls::helpers`, `graphics::{drawing, geometry, layers}`,
//! `screens::{traits, views}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `Spot` and `find_place`, making a box, and laying it out.

use super::transition::layer_of;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{get_id, new_view, new_view_named, set_frame, view_class};
use crate::apple::screens::controls::Insets;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const BOX: &str = "_UIPopoverView";
/// `UIPopoverArrowDirection`: where the arrow points, so the box is on the other side.
pub(super) const UP: usize = 1;
pub(super) const DOWN: usize = 2;
pub(super) const LEFT: usize = 4;
pub(super) const RIGHT: usize = 8;
const ARROW_HEIGHT: f64 = 13.0;
const ARROW_BASE: f64 = 26.0;
const CORNER: f64 = 13.0;
const SHADOW_RADIUS: f64 = 32.0;
const SHADOW_STRENGTH: f32 = 0.2;
const LEAST_SIDE: f64 = 40.0;

pub(super) fn register() {
    view_class(BOX, "UIView");
}

/// How thick a box's edge and arrow are; a program's own background says it for itself.
#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub(super) arrow: f64,
    pub(super) base: f64,
    pub(super) insets: Insets,
}

impl Edge {
    pub(super) fn of(background: Class) -> Self {
        if background == 0 {
            return Edge {
                arrow: ARROW_HEIGHT,
                base: ARROW_BASE,
                insets: Insets::default(),
            };
        }
        Edge {
            arrow: ask(background, "arrowHeight"),
            base: ask(background, "arrowBase"),
            insets: ask(background, "contentViewInsets"),
        }
    }
}

/// Where a box goes: its whole frame, where its arrow points, and how far the arrow is from the middle.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Spot {
    pub(super) frame: Rect,
    pub(super) arrow: usize,
    pub(super) offset: f64,
}

/// What a box is placed by.
#[derive(Clone, Copy)]
pub(super) struct Wish {
    pub(super) content: Size,
    pub(super) beside: Rect,
    /// The part of the container it may use.
    pub(super) room: Rect,
    pub(super) allowed: usize,
    pub(super) edge: Edge,
}

fn right_of(place: Rect) -> f64 {
    place.origin.x + place.size.width
}

fn bottom_of(place: Rect) -> f64 {
    place.origin.y + place.size.height
}

/// The place for a box: beside `beside`, on the first allowed side with enough room, or that with the most.
pub(super) fn find_place(wish: Wish) -> Spot {
    let Wish {
        content,
        beside,
        room,
        allowed,
        edge,
    } = wish;
    let whole = Size {
        width: content.width + edge.insets.left + edge.insets.right,
        height: content.height + edge.insets.top + edge.insets.bottom,
    };
    // For each arrow the room on the side it leaves for the box, without the arrow.
    let free = |arrow: usize| match arrow {
        UP => Size {
            width: room.size.width,
            height: bottom_of(room) - bottom_of(beside) - edge.arrow,
        },
        DOWN => Size {
            width: room.size.width,
            height: beside.origin.y - room.origin.y - edge.arrow,
        },
        LEFT => Size {
            width: right_of(room) - right_of(beside) - edge.arrow,
            height: room.size.height,
        },
        _ => Size {
            width: beside.origin.x - room.origin.x - edge.arrow,
            height: room.size.height,
        },
    };
    let sides: Vec<usize> = [UP, DOWN, LEFT, RIGHT]
        .into_iter()
        .filter(|side| allowed & side != 0)
        .collect();
    let fits = |side: &usize| free(*side).width >= whole.width && free(*side).height >= whole.height;
    let shown_part = |side: usize| {
        let free = free(side);
        free.width.clamp(0.0, whole.width) * free.height.clamp(0.0, whole.height)
    };
    let largest = || {
        sides
            .iter()
            .copied()
            .max_by(|&one, &two| shown_part(one).total_cmp(&shown_part(two)))
    };
    let Some(arrow) = sides.iter().copied().find(fits).or_else(largest) else {
        // No arrow at all: in the middle.
        let size = Size {
            width: whole.width.min(room.size.width),
            height: whole.height.min(room.size.height),
        };
        let frame = Rect::new(
            room.origin.x + (room.size.width - size.width) / 2.0,
            room.origin.y + (room.size.height - size.height) / 2.0,
            size.width,
            size.height,
        );
        return Spot {
            frame,
            arrow: 0,
            offset: 0.0,
        };
    };
    let free = free(arrow);
    let width = whole.width.min(free.width).max(LEAST_SIDE);
    let height = whole.height.min(free.height).max(LEAST_SIDE);
    let middle = Point {
        x: beside.origin.x + beside.size.width / 2.0,
        y: beside.origin.y + beside.size.height / 2.0,
    };
    let along =
        |middle: f64, length: f64, low: f64, high: f64| (middle - length / 2.0).min(high - length).max(low).round();
    let (frame, center) = match arrow {
        UP | DOWN => {
            let left = along(middle.x, width, room.origin.x, right_of(room));
            let top = if arrow == UP {
                bottom_of(beside)
            } else {
                beside.origin.y - height - edge.arrow
            };
            let frame = Rect::new(left, top, width, height + edge.arrow);
            (frame, middle.x - left - width / 2.0)
        }
        _ => {
            let top = along(middle.y, height, room.origin.y, bottom_of(room));
            let left = if arrow == LEFT {
                right_of(beside)
            } else {
                beside.origin.x - width - edge.arrow
            };
            let frame = Rect::new(left, top, width + edge.arrow, height);
            (frame, middle.y - top - height / 2.0)
        }
    };
    let length = if matches!(arrow, UP | DOWN) { width } else { height };
    let most = (length / 2.0 - edge.base / 2.0 - CORNER).max(0.0);
    Spot {
        frame,
        arrow,
        offset: center.clamp(-most, most),
    }
}

// ----- The box -----

/// A box around a view; `background` is a program's `UIPopoverBackgroundView` class, or 0. The caller has it.
pub(super) fn make(content: Id, background: Class) -> Id {
    let view = new_view_named(BOX, Rect::new(0.0, 0.0, 320.0, 320.0));
    if background != 0 {
        let own = new_view(background, ask(view, "bounds"));
        runtime::send(view, "addSubview:", &[own]);
        property_set_object(view, "ownBackground", own);
        counted::release(own);
    }
    let inside = new_view_named("UIView", ask(view, "bounds"));
    runtime::send(inside, "setClipsToBounds:", &[1]);
    runtime::send(view, "addSubview:", &[inside]);
    property_set_object(view, "inside", inside);
    counted::release(inside);
    runtime::send(inside, "addSubview:", &[content]);
    property_set_object(view, "content", content);
    view
}

/// Gives a box its frame, its outline and its color, and its content the room without the arrow.
pub(super) fn lay_out(view: Id, spot: Spot, edge: Edge, color: Id) {
    let Spot { frame, arrow, offset } = spot;
    set_frame(view, frame);
    let size = frame.size;
    let mut body = Rect::new(0.0, 0.0, size.width, size.height);
    match arrow {
        UP => (body.origin.y, body.size.height) = (edge.arrow, size.height - edge.arrow),
        DOWN => body.size.height -= edge.arrow,
        LEFT => (body.origin.x, body.size.width) = (edge.arrow, size.width - edge.arrow),
        RIGHT => body.size.width -= edge.arrow,
        _ => {}
    }
    let inside = get_id(view, "inside");
    let content = get_id(view, "content");
    let own = get_id(view, "ownBackground");
    if own != 0 {
        set_frame(own, Rect::new(0.0, 0.0, size.width, size.height));
        runtime::send(own, "setArrowDirection:", &[arrow]);
        send_struct(own, "setArrowOffset:", offset);
        let insets = edge.insets;
        let place = Rect::new(
            body.origin.x + insets.left,
            body.origin.y + insets.top,
            body.size.width - insets.left - insets.right,
            body.size.height - insets.top - insets.bottom,
        );
        set_frame(inside, place);
        set_frame(content, Rect::new(0.0, 0.0, place.size.width, place.size.height));
        return;
    }
    set_frame(inside, Rect::new(0.0, 0.0, size.width, size.height));
    runtime::send(inside, "setBackgroundColor:", &[color]);
    set_frame(content, body);
    let path = outline(body, arrow, offset, edge);
    let outline = runtime::send(path, "CGPath", &[]);
    let mask = runtime::send(runtime::class_named("CAShapeLayer"), "layer", &[]);
    runtime::send(mask, "setPath:", &[outline]);
    runtime::send(layer_of(inside), "setMask:", &[mask]);
    let shadow = layer_of(view);
    runtime::send(shadow, "setShadowPath:", &[outline]);
    send_struct(shadow, "setShadowRadius:", SHADOW_RADIUS);
    send_struct(shadow, "setShadowOpacity:", SHADOW_STRENGTH);
}

/// The box's outline: a rectangle with round corners, and the arrow on one side.
fn outline(body: Rect, arrow: usize, offset: f64, edge: Edge) -> Id {
    let class = runtime::class_named("UIBezierPath");
    let selector = runtime::sel("bezierPathWithRoundedRect:cornerRadius:");
    let Some(function) = runtime::imp_for(class, selector) else {
        return 0;
    };
    // SAFETY: Apple's method takes a rectangle and a number.
    let make: extern "C" fn(Id, Sel, Rect, f64) -> Id = unsafe { std::mem::transmute(function) };
    let path = make(class, selector, body, CORNER);
    if arrow == 0 {
        return path;
    }
    let middle = Point {
        x: body.origin.x + body.size.width / 2.0,
        y: body.origin.y + body.size.height / 2.0,
    };
    // The middle of the arrow's foot, the way to its tip, and the way along the side.
    let (foot, out, side) = match arrow {
        UP => ((middle.x + offset, body.origin.y), (0.0, -1.0), (1.0, 0.0)),
        DOWN => ((middle.x + offset, bottom_of(body)), (0.0, 1.0), (1.0, 0.0)),
        LEFT => ((body.origin.x, middle.y + offset), (-1.0, 0.0), (0.0, 1.0)),
        _ => ((right_of(body), middle.y + offset), (1.0, 0.0), (0.0, 1.0)),
    };
    let half = edge.base / 2.0;
    let at = |along: f64, up: f64| Point {
        x: foot.0 + side.0 * along + out.0 * up,
        y: foot.1 + side.1 * along + out.1 * up,
    };
    let line = |name: &str, point: Point| send_struct(path, name, point);
    line("moveToPoint:", at(-half, 0.0));
    // The tip is a little round.
    let near = 3.0;
    let tip = edge.arrow;
    line("addLineToPoint:", at(-near, tip - near * tip / half));
    let selector = runtime::sel("addQuadCurveToPoint:controlPoint:");
    if let Some(function) = runtime::imp_for(path, selector) {
        // SAFETY: Apple's method takes two points.
        let curve: extern "C" fn(Id, Sel, Point, Point) = unsafe { std::mem::transmute(function) };
        curve(path, selector, at(near, tip - near * tip / half), at(0.0, tip));
    }
    line("addLineToPoint:", at(half, 0.0));
    runtime::send(path, "closePath", &[]);
    path
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    /// A box that would reach over the screen's edge, or point away from what it belongs to.
    #[own_test]
    fn boxes_stay_in_their_room_and_point_at_their_source() {
        let wish = Wish {
            content: Size {
                width: 300.0,
                height: 200.0,
            },
            beside: Rect::new(980.0, 700.0, 20.0, 20.0),
            room: Rect::new(10.0, 10.0, 1004.0, 748.0),
            allowed: 15,
            edge: Edge::of(0),
        };
        let spot = find_place(wish);
        assert_eq!(spot.arrow, DOWN, "there is no room below");
        assert!(right_of(spot.frame) <= right_of(wish.room));
        assert!(bottom_of(spot.frame) <= wish.beside.origin.y);
        assert!(spot.offset > 0.0, "the arrow moves towards the source");
    }
}
