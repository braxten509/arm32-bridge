//! `UIRegion`: the part of the screen a field reaches.
//!
//! Used by `super::{register, fields}`. Uses `super`'s number checks, `graphics::geometry`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `Shape`, the table of regions, `holds`, `register` and the methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::sound;
use crate::apple::graphics::geometry::{Point, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// A region's shape, around the point it is used at.
#[derive(Clone, Default)]
enum Shape {
    #[default]
    Everywhere,
    Circle(f64),
    Rectangle(f64, f64),
    Outside(Box<Shape>),
    Either(Box<Shape>, Box<Shape>),
    Without(Box<Shape>, Box<Shape>),
    Both(Box<Shape>, Box<Shape>),
}

impl Shape {
    fn holds(&self, point: Point) -> bool {
        match self {
            Shape::Everywhere => true,
            Shape::Circle(radius) => point.x.hypot(point.y) <= *radius,
            Shape::Rectangle(width, height) => point.x.abs() <= width / 2.0 && point.y.abs() <= height / 2.0,
            Shape::Outside(inner) => !inner.holds(point),
            Shape::Either(first, second) => first.holds(point) || second.holds(point),
            Shape::Without(first, second) => first.holds(point) && !second.holds(point),
            Shape::Both(first, second) => first.holds(point) && second.holds(point),
        }
    }
}

static REGIONS: Mutex<Option<HashMap<Id, Shape>>> = Mutex::new(None);

fn regions() -> MutexGuard<'static, Option<HashMap<Id, Shape>>> {
    REGIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn shape_of(region: Id) -> Shape {
    regions()
        .as_ref()
        .and_then(|all| all.get(&region))
        .cloned()
        .unwrap_or_default()
}

/// Whether a point, measured from where the region is used, is in it.
pub(super) fn holds(region: Id, point: Point) -> bool {
    region == 0 || shape_of(region).holds(point)
}

fn forget(object: Id) {
    if let Some(all) = regions().as_mut() {
        all.remove(&object);
    }
}

pub(super) fn register() {
    let class = define_class("UIRegion", "NSObject", 8);
    class_methods(class, &[("infiniteRegion", infinite as usize)]);
    methods(
        class,
        &[
            ("initWithRadius:", with_radius as usize),
            ("initWithSize:", with_size as usize),
            ("inverseRegion", inverse as usize),
            ("regionByUnionWithRegion:", union as usize),
            ("regionByDifferenceFromRegion:", difference as usize),
            ("regionByIntersectionWithRegion:", intersection as usize),
            ("containsPoint:", contains as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    runtime::on_object_finished(forget);
}

fn made(shape: Shape) -> Id {
    let class = runtime::class_named("UIRegion");
    let region = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    regions().get_or_insert_with(HashMap::new).insert(region, shape);
    runtime::send(region, "autorelease", &[])
}

fn keep(region: Id, shape: Shape) -> Id {
    regions().get_or_insert_with(HashMap::new).insert(region, shape);
    region
}

extern "C" fn infinite(_: Class, _: Sel) -> Id {
    made(Shape::Everywhere)
}

extern "C" fn with_radius(this: Id, _: Sel, radius: f64) -> Id {
    keep(this, Shape::Circle(sound(radius)))
}

extern "C" fn with_size(this: Id, _: Sel, size: Size) -> Id {
    keep(this, Shape::Rectangle(sound(size.width), sound(size.height)))
}

extern "C" fn inverse(this: Id, _: Sel) -> Id {
    made(Shape::Outside(Box::new(shape_of(this))))
}

extern "C" fn union(this: Id, _: Sel, other: Id) -> Id {
    made(Shape::Either(Box::new(shape_of(this)), Box::new(shape_of(other))))
}

extern "C" fn difference(this: Id, _: Sel, other: Id) -> Id {
    made(Shape::Without(Box::new(shape_of(this)), Box::new(shape_of(other))))
}

extern "C" fn intersection(this: Id, _: Sel, other: Id) -> Id {
    made(Shape::Both(Box::new(shape_of(this)), Box::new(shape_of(other))))
}

extern "C" fn contains(this: Id, _: Sel, point: Point) -> bool {
    shape_of(this).holds(point)
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let made = made(shape_of(this));
    runtime::send(made, "retain", &[])
}
