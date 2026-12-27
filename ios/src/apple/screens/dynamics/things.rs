//! Screen elements (`Thing`) between frames and their solid shapes for UIKit Dynamics.
//!
//! Used by `super::{animator, attachments, world}`. Uses `super::{fields, traits}` and
//! `crate::apple::graphics::{drawing, geometry, sprite_kit}`, plus `crate::apple_objects::runtime`.
//!
//! Main parts, in order: shape constants, `place_of`, `Thing`, shape builders, and `still_body`.

use std::f64::consts::TAU;

use super::fields::Pulled;
use super::traits::USUAL;
use super::{ask, sound, sound_point};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::graphics::sprite_kit::rigid_bodies::bodies::{Body, Masks};
use crate::apple::graphics::sprite_kit::rigid_bodies::shapes::{Extent, SKIN};
use crate::apple::graphics::sprite_kit::rigid_bodies::vectors::{Place, Turn};
use crate::apple::graphics::sprite_kit::{metres, solid_of, BodyShape, Vector, PIXELS_PER_METER};
use crate::apple_objects::runtime::{self, Id};

/// `UIDynamicItemCollisionBoundsType`.
const BOUNDS_ELLIPSE: usize = 1;
const BOUNDS_PATH: usize = 2;
const ELLIPSE_CORNERS: usize = 24;

/// Where an item is, and how far it is turned.
pub(super) fn place_of(item: Id) -> (Point, f64) {
    let middle = ask::<Point>(item, "center").map_or(Point { x: 0.0, y: 0.0 }, sound_point);
    let turned = ask::<Transform>(item, "transform").unwrap_or(IDENTITY);
    (middle, sound(turned.b.atan2(turned.a)))
}

/// An item between two frames. Places and speeds are in metres.
#[derive(Clone)]
pub(super) struct Thing {
    pub(super) item: Id,
    pub(super) shape: BodyShape,
    /// Its transform when the animator met it, and how far it was turned.
    first: Transform,
    pub(super) first_angle: f64,
    pub(super) middle: Vector,
    pub(super) angle: f64,
    pub(super) velocity: Vector,
    pub(super) spin: f64,
    pub(super) resting: bool,
    pub(super) calm_for: f64,
    pub(super) leaned_on: Vec<usize>,
    pub(super) was_moved: bool,
    /// Whether it was ever turned since the animator met it.
    pub(super) has_turned: bool,
    /// What it weighed and was charged with in the last frame, for the program's own fields.
    pub(super) mass: f64,
    pub(super) charge: f64,
}

impl Thing {
    /// Asks an item where it is and what it looks like.
    pub(super) fn of(item: Id) -> Thing {
        let (middle, angle) = place_of(item);
        Thing {
            item,
            shape: shape_of(item),
            first: ask::<Transform>(item, "transform").unwrap_or(IDENTITY),
            first_angle: angle,
            middle: metres(middle.x, middle.y),
            angle,
            velocity: Vector::default(),
            spin: 0.0,
            resting: false,
            calm_for: 0.0,
            leaned_on: Vec::new(),
            was_moved: false,
            has_turned: false,
            mass: 1.0,
            charge: 0.0,
        }
    }

    /// The game moved it: it is somewhere else now, and as fast as before.
    pub(super) fn moved_to(&mut self, found: Thing) {
        *self = Thing {
            velocity: self.velocity,
            spin: self.spin,
            was_moved: true,
            mass: self.mass,
            charge: self.charge,
            ..found
        };
    }

    pub(super) fn wake(&mut self) {
        self.resting = false;
        self.calm_for = 0.0;
    }

    pub(super) fn is_awake(&self) -> bool {
        !self.resting
    }

    pub(super) fn center(&self) -> Point {
        let at = self.middle * PIXELS_PER_METER;
        Point { x: at.x, y: at.y }
    }

    /// Its transform now; `None` when it never turned.
    pub(super) fn turned(&self) -> Option<Transform> {
        let by = self.angle - self.first_angle;
        let (sine, cosine) = by.sin_cos();
        let first = self.first;
        self.has_turned.then_some(Transform {
            a: first.a * cosine - first.b * sine,
            b: first.a * sine + first.b * cosine,
            c: first.c * cosine - first.d * sine,
            d: first.c * sine + first.d * cosine,
            ..first
        })
    }

    /// What a field is told of it.
    pub(super) fn pulled(&self, seconds: f64) -> Pulled {
        Pulled {
            item: self.item,
            at: self.middle,
            velocity: self.velocity,
            mass: self.mass,
            charge: self.charge,
            seconds,
        }
    }

    /// Points and turns a second.
    pub(super) fn speeds(&self) -> (Vector, f64) {
        (self.velocity * PIXELS_PER_METER, self.spin)
    }

    pub(super) fn body(&self) -> Body {
        let place = Place {
            turn: Turn::by(self.angle),
            origin: self.middle,
        };
        let own_middle = self.shape.weight.middle;
        Body {
            velocity: self.velocity,
            spin: self.spin,
            resting: self.resting,
            calm_for: self.calm_for,
            touched: self.leaned_on.clone(),
            was_moved: self.was_moved,
            own_middle,
            middle: place.apply(own_middle),
            angle: self.angle,
            place,
            ..still_body(self.item, &self.shape)
        }
    }
}

/// A body that nothing moves.
pub(super) fn still_body(key: usize, shape: &BodyShape) -> Body {
    Body {
        key,
        pieces: shape.pieces.clone(),
        masks: Masks {
            category: 0,
            collides: 0,
            hears: 0,
        },
        own_middle: Vector::default(),
        middle: Vector::default(),
        angle: 0.0,
        velocity: Vector::default(),
        spin: 0.0,
        moves: false,
        inverse_mass: 0.0,
        inverse_inertia: 0.0,
        pull: Vector::default(),
        twist: 0.0,
        linear_damping: 0.0,
        angular_damping: 0.0,
        friction: USUAL.friction,
        bounce: 0.0,
        precise: false,
        resting: false,
        calm_for: 0.0,
        was_moved: false,
        touched: Vec::new(),
        place: Place {
            turn: Turn::by(0.0),
            origin: Vector::default(),
        },
        corners: Vec::new(),
        extents: Vec::new(),
        extent: Extent::NOTHING,
    }
}

/// An item's shape for bumping; it weighs as much as it looks.
///
/// The physics keeps bodies apart by a skin on each, so the shape is that much smaller: items rest right on things.
fn shape_of(item: Id) -> BodyShape {
    let size = ask::<Rect>(item, "bounds").map_or(
        Size {
            width: 0.0,
            height: 0.0,
        },
        |bounds| bounds.size,
    );
    let kind = ask::<usize>(item, "collisionBoundsType").unwrap_or(0);
    if kind == BOUNDS_PATH {
        let path = runtime::send(item, "collisionBoundingPath", &[]);
        if path != 0 {
            return solid_of(drawing::path_points(runtime::send(path, "CGPath", &[])));
        }
    }
    // Circles have no skin: their edge is where they end.
    let is_round = kind == BOUNDS_ELLIPSE && is_circle(size);
    let smaller = |side: f64| if is_round { side.abs() } else { without_skin(side) };
    let slim = Size {
        width: smaller(size.width),
        height: smaller(size.height),
    };
    BodyShape {
        pieces: outline(kind, slim).pieces,
        weight: outline(kind, size).weight,
    }
}

fn is_circle(size: Size) -> bool {
    (size.width - size.height).abs() < 1.0
}

fn without_skin(side: f64) -> f64 {
    (side.abs() - 2.0 * SKIN * PIXELS_PER_METER).max(side.abs() / 2.0)
}

fn outline(kind: usize, size: Size) -> BodyShape {
    let middle = Point { x: 0.0, y: 0.0 };
    if kind != BOUNDS_ELLIPSE {
        return BodyShape::rectangle(size, middle);
    }
    if is_circle(size) {
        return BodyShape::circle(size.width / 2.0, middle);
    }
    let corners = (0..ELLIPSE_CORNERS).map(|index| {
        let (sine, cosine) = (TAU * index as f64 / ELLIPSE_CORNERS as f64).sin_cos();
        Point {
            x: cosine * size.width / 2.0,
            y: sine * size.height / 2.0,
        }
    });
    solid_of(vec![corners.collect()])
}
