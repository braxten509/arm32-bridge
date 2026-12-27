//! `UIDynamicItemGroup`: several screen elements that move and turn as one.
//!
//! Used by `super::register`. Uses `super`'s `ask`, `core_data::collections`, `graphics::geometry`,
//! `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, where the group is, and moving it.
//!
//! The group is an item itself: the animator moves its middle and turns it, and it carries its
//! members with it.

use super::ask;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple::screens::controls::get_id;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const TRANSFORM_KEYS: [&str; 4] = ["turnA", "turnB", "turnC", "turnD"];

pub(super) fn register() {
    let class = define_class("UIDynamicItemGroup", "NSObject", super::INSTANCE_SIZE);
    methods(
        class,
        &[
            ("initWithItems:", init as usize),
            ("items", items as usize),
            ("center", center as usize),
            ("setCenter:", set_center as usize),
            ("bounds", bounds as usize),
            ("transform", transform as usize),
            ("setTransform:", set_transform as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, list: Id) -> Id {
    let members = collections::array_items(list);
    let kept = collections::array_from(&members);
    property_set_object(this, "items", kept);
    runtime::send(kept, "release", &[]);
    this
}

fn members(group: Id) -> Vec<Id> {
    match get_id(group, "items") {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

extern "C" fn items(this: Id, _: Sel) -> Id {
    get_id(this, "items")
}

// ----- Where the group is -----

/// The smallest rectangle round all the members.
fn around(group: Id) -> Rect {
    let mut edges: Option<(f64, f64, f64, f64)> = None;
    for item in members(group) {
        let middle = ask::<Point>(item, "center").unwrap_or_default();
        let size = ask::<Rect>(item, "bounds").unwrap_or_default().size;
        let found = (
            middle.x - size.width / 2.0,
            middle.y - size.height / 2.0,
            middle.x + size.width / 2.0,
            middle.y + size.height / 2.0,
        );
        edges = Some(edges.map_or(found, |old| {
            (
                old.0.min(found.0),
                old.1.min(found.1),
                old.2.max(found.2),
                old.3.max(found.3),
            )
        }));
    }
    let (left, top, right, bottom) = edges.unwrap_or_default();
    Rect::new(left, top, right - left, bottom - top)
}

extern "C" fn center(this: Id, _: Sel) -> Point {
    let whole = around(this);
    Point {
        x: whole.origin.x + whole.size.width / 2.0,
        y: whole.origin.y + whole.size.height / 2.0,
    }
}

extern "C" fn bounds(this: Id, _: Sel) -> Rect {
    let whole = around(this);
    Rect::new(0.0, 0.0, whole.size.width, whole.size.height)
}

extern "C" fn transform(this: Id, _: Sel) -> Transform {
    let [a, b, c, d] = TRANSFORM_KEYS.map(|key| property_get(this, key).map(f64::from_bits));
    match (a, b, c, d) {
        (Some(a), Some(b), Some(c), Some(d)) => Transform { a, b, c, d, ..IDENTITY },
        _ => IDENTITY,
    }
}

// ----- Moving it -----

fn send_center(item: Id, point: Point) {
    let selector = runtime::sel("setCenter:");
    if let Some(found) = runtime::imp_for(item, selector) {
        let set: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(found) };
        set(item, selector, point);
    }
}

extern "C" fn set_center(this: Id, selector: Sel, to: Point) {
    let from = center(this, selector);
    for item in members(this) {
        let middle = ask::<Point>(item, "center").unwrap_or_default();
        send_center(
            item,
            Point {
                x: middle.x + to.x - from.x,
                y: middle.y + to.y - from.y,
            },
        );
    }
}

/// Turning the group swings every member round its middle and turns it by as much.
extern "C" fn set_transform(this: Id, selector: Sel, to: Transform) {
    let from = transform(this, selector);
    let turn = to.b.atan2(to.a) - from.b.atan2(from.a);
    for (key, value) in TRANSFORM_KEYS.into_iter().zip([to.a, to.b, to.c, to.d]) {
        property_set(this, key, value.to_bits());
    }
    if turn.abs() < 1e-9 {
        return;
    }
    let middle = center(this, selector);
    let (sine, cosine) = turn.sin_cos();
    let rotation = Transform {
        a: cosine,
        b: sine,
        c: -sine,
        d: cosine,
        ..IDENTITY
    };
    for item in members(this) {
        let at = ask::<Point>(item, "center").unwrap_or_default();
        let (x, y) = geometry::apply(rotation, at.x - middle.x, at.y - middle.y);
        send_center(
            item,
            Point {
                x: middle.x + x,
                y: middle.y + y,
            },
        );
        let own = ask::<Transform>(item, "transform").unwrap_or(IDENTITY);
        let angle = own.b.atan2(own.a) + turn;
        let (sine, cosine) = angle.sin_cos();
        let turned = Transform {
            a: cosine,
            b: sine,
            c: -sine,
            d: cosine,
            ..own
        };
        let selector = runtime::sel("setTransform:");
        if let Some(found) = runtime::imp_for(item, selector) {
            let set: extern "C" fn(Id, Sel, Transform) = unsafe { std::mem::transmute(found) };
            set(item, selector, turned);
        }
    }
}
