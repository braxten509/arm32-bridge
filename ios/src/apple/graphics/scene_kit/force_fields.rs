//! `SCNPhysicsField`: forces that pull at the bodies around a node.
//!
//! Used by `super::register` and `super::physics_world`, once a step. Uses `super::{joints, math, node, physics}`,
//! `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the class, its vectors, `pull_of_fields`, and the methods.

use std::sync::atomic::{AtomicBool, Ordering};

use super::joints::{held, read, vector_property, write, Keys};
use super::math::{
    matrix4_transform_direction, matrix4_transform_point, matrix4_try_invert, vector3_add, vector3_cross,
    vector3_length, vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, VECTOR3_ZERO,
};
use super::node::node_world_matrix;
use super::physics::BodyState;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Real, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

static ANY_FIELDS: AtomicBool = AtomicBool::new(false);

/// The part of its speed a body can lose in a second, as a multiple: at 60 steps a second, nothing swings back.
const MOST_DRAG: f32 = 60.0;

/// `SCNPhysicsField`'s kinds, as kept under "fieldKind".
const DRAG: u64 = 1;
const VORTEX: u64 = 2;
const RADIAL: u64 = 3;
const LINEAR: u64 = 4;
const NOISE: u64 = 5;
const TURBULENCE: u64 = 6;
const SPRING: u64 = 7;
const ELECTRIC: u64 = 8;
const MAGNETIC: u64 = 9;

const CLASSES: &[Described] = &[Described {
    name: "SCNPhysicsField",
    properties: &[
        ("strength", Real(1.0)),
        ("falloffExponent", Real(0.0)),
        ("minimumDistance", Real(1e-6)),
        ("active", Flag(true)),
        ("exclusive", Flag(false)),
        ("usesEllipsoidalExtent", Flag(false)),
        ("scope", Whole(0)),
        ("categoryBitMask", Whole(-1)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let field = runtime::class_named("SCNPhysicsField");
    class_methods(
        field,
        &[
            ("dragField", drag as usize),
            ("vortexField", vortex as usize),
            ("radialGravityField", radial as usize),
            ("linearGravityField", linear as usize),
            ("noiseFieldWithSmoothness:animationSpeed:", noise as usize),
            ("turbulenceFieldWithSmoothness:animationSpeed:", turbulence as usize),
            ("springField", spring as usize),
            ("electricField", electric as usize),
            ("magneticField", magnetic as usize),
        ],
    );
    methods(
        field,
        &[
            ("direction", direction as usize),
            ("setDirection:", set_direction as usize),
            ("offset", offset as usize),
            ("setOffset:", set_offset as usize),
            ("halfExtent", extent as usize),
            ("setHalfExtent:", set_extent as usize),
        ],
    );
    methods(
        runtime::class_named("SCNNode"),
        &[
            ("physicsField", node_field as usize),
            ("setPhysicsField:", node_set_field as usize),
        ],
    );
}

const DIRECTION: Keys = ["fieldWayX", "fieldWayY", "fieldWayZ"];
const OFFSET: Keys = ["fieldOffsetX", "fieldOffsetY", "fieldOffsetZ"];
const EXTENT: Keys = ["fieldHalfX", "fieldHalfY", "fieldHalfZ"];

const DOWN: ScnVector3 = ScnVector3 {
    x: 0.0,
    y: -1.0,
    z: 0.0,
};
const EVERYWHERE: ScnVector3 = ScnVector3 {
    x: f32::INFINITY,
    y: f32::INFINITY,
    z: f32::INFINITY,
};
vector_property!(direction, set_direction, DIRECTION, DOWN);
vector_property!(offset, set_offset, OFFSET, VECTOR3_ZERO);
vector_property!(extent, set_extent, EXTENT, EVERYWHERE);

// ----- How they pull -----

/// The nodes among these that have a field.
pub(super) fn fields_among(nodes: &[Id]) -> Vec<(Id, Id)> {
    if !ANY_FIELDS.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let field = |node: &Id| Some((*node, held(*node, "physicsField"))).filter(|(_, field)| *field != 0);
    nodes.iter().filter_map(field).collect()
}

/// How much faster the fields make a body at this place in a second.
pub(super) fn pull_of_fields(fields: &[(Id, Id)], body: Id, state: &BodyState, at: ScnVector3) -> ScnVector3 {
    let charge = property_get(body, "charge").map_or(0.0, f64::from_bits) as f32;
    let mut whole = VECTOR3_ZERO;
    for &(node, field) in fields {
        let mask = property_get(field, "categoryBitMask").unwrap_or(u64::MAX) as usize;
        if property_get(field, "active") == Some(0) || mask & state.category_bit_mask == 0 {
            continue;
        }
        let world = node_world_matrix(node);
        let Some(back) = matrix4_try_invert(world) else {
            continue;
        };
        let middle = read(field, OFFSET, VECTOR3_ZERO);
        let half = read(field, EXTENT, EVERYWHERE);
        let inside = vector3_sub(matrix4_transform_point(back, at), middle);
        let parts = [inside.x / half.x, inside.y / half.y, inside.z / half.z];
        let is_round = property_get(field, "usesEllipsoidalExtent").is_some_and(|value| value != 0);
        let beyond = match is_round {
            true => parts.iter().map(|part| part * part).sum::<f32>() > 1.0,
            false => parts.iter().any(|part| part.abs() > 1.0),
        };
        if beyond != (property_get(field, "scope") == Some(1)) {
            continue;
        }
        let pull = pull_of(field, (world, middle), (state, charge), at);
        if property_get(field, "exclusive").is_some_and(|value| value != 0) {
            return pull;
        }
        whole = vector3_add(whole, pull);
    }
    whole
}

fn pull_of(
    field: Id,
    (world, middle): (ScnMatrix4, ScnVector3),
    (state, charge): (&BodyState, f32),
    at: ScnVector3,
) -> ScnVector3 {
    let number = |key, usual: f64| property_get(field, key).map_or(usual, f64::from_bits) as f32;
    let away = vector3_sub(at, matrix4_transform_point(world, middle));
    let far = vector3_length(away);
    let out = if far > 1e-6 {
        vector3_scale(away, 1.0 / far)
    } else {
        VECTOR3_ZERO
    };
    let (strength, falloff) = (number("strength", 1.0), number("falloffExponent", 0.0));
    let least = number("minimumDistance", 1e-6).max(1e-6);
    let strength = strength * far.max(least).powf(-falloff);
    let lighter = (1.0 / state.mass.max(1e-6)) as f32;
    let way = vector3_normalize(matrix4_transform_direction(world, read(field, DIRECTION, DOWN)));
    match property_get(field, "fieldKind").unwrap_or(0) {
        // No more than stops a body, whatever strength the game gives.
        DRAG => vector3_scale(state.velocity, -strength.min(MOST_DRAG)),
        VORTEX => vector3_scale(vector3_cross(way, out), strength),
        RADIAL => vector3_scale(out, -strength),
        LINEAR => vector3_scale(way, strength),
        SPRING => vector3_scale(out, -strength * far),
        ELECTRIC => vector3_scale(out, strength * charge * lighter),
        MAGNETIC => vector3_scale(vector3_cross(state.velocity, way), strength * charge * lighter),
        NOISE => vector3_scale(swirl(at), strength),
        TURBULENCE => vector3_scale(swirl(at), strength * vector3_length(state.velocity)),
        _ => VECTOR3_ZERO,
    }
}

/// A direction that changes smoothly from place to place.
fn swirl(at: ScnVector3) -> ScnVector3 {
    let wave = |one: f32, other: f32, shift: f32| ((one * 1.7 + shift).sin() + (other * 2.3 - shift).cos()) * 0.5;
    ScnVector3 {
        x: wave(at.y, at.z, 0.3),
        y: wave(at.z, at.x, 1.9),
        z: wave(at.x, at.y, 4.1),
    }
}

fn field(class: Class, kind: u64) -> Id {
    let made = runtime::alloc_instance(class);
    property_set(made, "fieldKind", kind);
    if matches!(kind, RADIAL | ELECTRIC) {
        // As Apple's documentation says of these two.
        property_set(made, "falloffExponent", 2.0_f64.to_bits());
    }
    counted::autorelease(made)
}

macro_rules! field_makers {
    ($($name:ident: $kind:ident),*) => {
        $(extern "C" fn $name(class: Class, _: Sel) -> Id {
            field(class, $kind)
        })*
    };
}

field_makers!(drag: DRAG, vortex: VORTEX, radial: RADIAL, linear: LINEAR, spring: SPRING, electric: ELECTRIC,
    magnetic: MAGNETIC);

extern "C" fn noise(class: Class, _: Sel, _smoothness: f64, _speed: f64) -> Id {
    field(class, NOISE)
}

extern "C" fn turbulence(class: Class, _: Sel, _smoothness: f64, _speed: f64) -> Id {
    field(class, TURBULENCE)
}

extern "C" fn node_field(this: Id, _: Sel) -> Id {
    held(this, "physicsField")
}

extern "C" fn node_set_field(this: Id, _: Sel, field: Id) {
    ANY_FIELDS.store(true, Ordering::Relaxed);
    property_set_object(this, "physicsField", field);
}
