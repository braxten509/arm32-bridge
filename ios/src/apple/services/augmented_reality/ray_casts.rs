//! `ARRaycastQuery`: a ray a game casts into the world.
//!
//! Used by `super::register`, `frame` and the AR views. Uses `super::vectors`.
//!
//! A query can be made and read; casting it finds nothing, as no surfaces are ever found here.
//!
//! Main parts, in order: `register`, `query`, and what a query answers.

use std::arch::aarch64::float32x4_t;

use super::{handed_out, has_camera, new_object, vectors};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::per_object::PerObject;
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;

#[derive(Clone, Copy, Default)]
struct Ray {
    origin: [f32; 3],
    direction: [f32; 3],
    target: isize,
    alignment: isize,
}

static RAYS: PerObject<Ray> = PerObject::new();

pub(super) fn register() {
    let query = define_class("ARRaycastQuery", "NSObject", INSTANCE_SIZE);
    methods(
        query,
        &[
            ("initWithOrigin:direction:allowingTarget:alignment:", init as usize),
            ("origin", origin as usize),
            ("direction", direction as usize),
            ("target", target as usize),
            ("targetAlignment", alignment as usize),
        ],
    );
    sweeper::sweep_releasing_class(query, ended);
}

fn ended(query: Id) {
    RAYS.forget(query);
}

/// A new query, handed to the game.
pub(super) fn query(origin: [f32; 3], direction: [f32; 3], target: isize, alignment: isize) -> Id {
    let made = new_object("ARRaycastQuery");
    let ray = Ray {
        origin,
        direction,
        target,
        alignment,
    };
    RAYS.set(made, ray);
    let handed = handed_out(made);
    counted::release(made);
    handed
}

extern "C" fn init(
    this: Id,
    _: Sel,
    origin: float32x4_t,
    direction: float32x4_t,
    target: isize,
    alignment: isize,
) -> Id {
    // The simulator keeps none of what a query is made with.
    if this != 0 && has_camera() {
        let ray = Ray {
            origin: vectors::numbers3(origin),
            direction: vectors::numbers3(direction),
            target,
            alignment,
        };
        RAYS.set(this, ray);
    }
    this
}

fn ray(query: Id) -> Ray {
    RAYS.read(query, |ray| *ray).unwrap_or_default()
}

extern "C" fn origin(this: Id, _: Sel) -> float32x4_t {
    vectors::vector3(ray(this).origin)
}

extern "C" fn direction(this: Id, _: Sel) -> float32x4_t {
    vectors::vector3(ray(this).direction)
}

extern "C" fn target(this: Id, _: Sel) -> isize {
    ray(this).target
}

extern "C" fn alignment(this: Id, _: Sel) -> isize {
    ray(this).alignment
}

/// The answer to every ray cast and hit test: nothing was found.
pub(super) extern "C" fn nothing_found(_: Id, _: Sel) -> Id {
    let none = runtime::class_named("NSArray");
    runtime::send(none, "array", &[])
}
