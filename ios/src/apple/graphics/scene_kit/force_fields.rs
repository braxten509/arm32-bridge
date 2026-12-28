//! `SCNPhysicsField`: forces that pull at the bodies around a node.
//!
//! Used by `super::register`, and by `super::{physics_world, world_step, particles}` once a step. Uses
//! `super::{joints, math, node, node_hierarchy}`,
//! `crate::apple::shared` (including `noise_field`) and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the class, its vectors, `Field` and `pull_of_fields`, and the methods.

use std::sync::atomic::{AtomicBool, Ordering};

use super::joints::{held, read, vector_property, write, Keys};
use super::math::{
    matrix4_transform_direction, matrix4_transform_point, matrix4_try_invert, vector3_add, vector3_cross,
    vector3_length, vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4, ScnVector3, VECTOR3_ZERO,
};
use super::node::node_world_matrix;
use super::node_hierarchy::collect_subtree_nodes;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Flag, Real, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::noise_field::rotating_simplex_force;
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
        ("smoothness", Real(0.0)),
        ("animationSpeed", Real(0.0)),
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

/// A field as it is in one step.
pub(super) struct Field {
    kind: u64,
    mask: usize,
    back: ScnMatrix4,
    /// Its middle in its node's points and in the world, and its direction in the world.
    offset: ScnVector3,
    middle: ScnVector3,
    way: ScnVector3,
    half: ScnVector3,
    is_round: bool,
    outside: bool,
    exclusive: bool,
    strength: f32,
    falloff: f32,
    least: f32,
    smoothness: f64,
    animation_speed: f64,
}

/// What a field pulls at.
pub(super) struct Pulled {
    pub(super) velocity: ScnVector3,
    pub(super) mass: f64,
    pub(super) charge: f64,
    pub(super) category: usize,
}

/// The working fields below this root node.
pub(super) fn fields_among(root: Id) -> Vec<Field> {
    if !ANY_FIELDS.load(Ordering::Relaxed) {
        return Vec::new();
    }
    let field = |node: &Id| Some((*node, held(*node, "physicsField"))).filter(|(_, field)| *field != 0);
    let nodes = collect_subtree_nodes(root);
    nodes.iter().filter_map(field).filter_map(read_field).collect()
}

fn read_field((node, field): (Id, Id)) -> Option<Field> {
    if property_get(field, "active") == Some(0) {
        return None;
    }
    let world = node_world_matrix(node);
    let wide_number = |key, usual: f64| {
        let value = property_get(field, key).map_or(usual, f64::from_bits);
        if value.is_finite() {
            value
        } else {
            usual
        }
    };
    let number = |key, usual: f64| wide_number(key, usual) as f32;
    let flag = |key| property_get(field, key).is_some_and(|value| value != 0);
    let offset = read(field, OFFSET, VECTOR3_ZERO);
    Some(Field {
        kind: property_get(field, "fieldKind").unwrap_or(0),
        mask: property_get(field, "categoryBitMask").unwrap_or(u64::MAX) as usize,
        back: matrix4_try_invert(world)?,
        offset,
        middle: matrix4_transform_point(world, offset),
        way: vector3_normalize(matrix4_transform_direction(world, read(field, DIRECTION, DOWN))),
        half: read(field, EXTENT, EVERYWHERE),
        is_round: flag("usesEllipsoidalExtent"),
        outside: property_get(field, "scope") == Some(1),
        exclusive: flag("exclusive"),
        strength: number("strength", 1.0),
        falloff: number("falloffExponent", 0.0),
        least: number("minimumDistance", 1e-6).max(1e-6),
        smoothness: wide_number("smoothness", 0.0),
        animation_speed: wide_number("animationSpeed", 0.0),
    })
}

/// How much faster the fields make something at this place in a second.
pub(super) fn pull_of_fields(fields: &[Field], pulled: &Pulled, at: ScnVector3, time: f64) -> ScnVector3 {
    if !(at.x.is_finite() && at.y.is_finite() && at.z.is_finite()) {
        return VECTOR3_ZERO;
    }
    let mut whole = VECTOR3_ZERO;
    for field in fields.iter().filter(|field| field.mask & pulled.category != 0) {
        let inside = vector3_sub(matrix4_transform_point(field.back, at), field.offset);
        let parts = [
            inside.x / field.half.x,
            inside.y / field.half.y,
            inside.z / field.half.z,
        ];
        let beyond = match field.is_round {
            true => parts.iter().map(|part| part * part).sum::<f32>() > 1.0,
            false => parts.iter().any(|part| part.abs() > 1.0),
        };
        if beyond != field.outside {
            continue;
        }
        let pull = pull_of(field, pulled, at, time);
        if field.exclusive {
            return pull;
        }
        whole = vector3_add(whole, pull);
    }
    whole
}

fn pull_of(field: &Field, pulled: &Pulled, at: ScnVector3, time: f64) -> ScnVector3 {
    let base_strength = if field.strength.is_finite() {
        field.strength
    } else {
        0.0
    };
    if base_strength == 0.0 {
        return VECTOR3_ZERO;
    }
    let away = vector3_sub(at, field.middle);
    let far = vector3_length(away);
    let out = if far > 1e-6 {
        vector3_scale(away, 1.0 / far)
    } else {
        VECTOR3_ZERO
    };
    let strength = if field.falloff == 0.0 {
        base_strength
    } else {
        base_strength * far.max(field.least).powf(-field.falloff)
    };
    let (charge, lighter) = (pulled.charge as f32, (1.0 / pulled.mass.max(1e-6)) as f32);
    match field.kind {
        // No more than stops a body, whatever strength the game gives.
        DRAG => vector3_scale(pulled.velocity, -strength.min(MOST_DRAG)),
        VORTEX => {
            let tangent = vector3_cross(field.way, away);
            let tangent_length = vector3_length(tangent);
            if tangent_length > 1e-6 {
                vector3_scale(tangent, (strength * far) / tangent_length)
            } else {
                VECTOR3_ZERO
            }
        }
        RADIAL => vector3_scale(out, -strength),
        LINEAR => vector3_scale(field.way, strength),
        SPRING => vector3_scale(out, -strength * far),
        ELECTRIC => vector3_scale(out, strength * charge * lighter),
        MAGNETIC => vector3_scale(vector3_cross(pulled.velocity, field.way), strength * charge * lighter),
        NOISE => noise_pull(at, field, f64::from(base_strength) * f64::from(lighter), time),
        TURBULENCE => {
            let speed = vector3_length(pulled.velocity);
            if speed == 0.0 {
                VECTOR3_ZERO
            } else {
                noise_pull(at, field, f64::from(base_strength) * f64::from(speed), time)
            }
        }
        _ => VECTOR3_ZERO,
    }
}

/// Evaluates Apple's 3D rotating simplex noise at world coordinates `at` without falloff.
fn noise_pull(at: ScnVector3, field: &Field, scale: f64, time: f64) -> ScnVector3 {
    let force = rotating_simplex_force(
        [f64::from(at.x), f64::from(at.y), f64::from(at.z)],
        field.smoothness,
        time * field.animation_speed,
    );
    ScnVector3 {
        x: (force[0] * scale) as f32,
        y: (force[1] * scale) as f32,
        z: (force[2] * scale) as f32,
    }
}

fn made(class: Class, kind: u64) -> Id {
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
            made(class, $kind)
        })*
    };
}

field_makers!(drag: DRAG, vortex: VORTEX, radial: RADIAL, linear: LINEAR, spring: SPRING, electric: ELECTRIC,
    magnetic: MAGNETIC);

fn finite_real(value: f64) -> f64 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
}

fn changing(class: Class, kind: u64, smoothness: f64, speed: f64) -> Id {
    let field = made(class, kind);
    property_set(field, "smoothness", finite_real(smoothness).to_bits());
    property_set(field, "animationSpeed", finite_real(speed).to_bits());
    field
}

extern "C" fn noise(class: Class, _: Sel, smoothness: f64, speed: f64) -> Id {
    changing(class, NOISE, smoothness, speed)
}

extern "C" fn turbulence(class: Class, _: Sel, smoothness: f64, speed: f64) -> Id {
    changing(class, TURBULENCE, smoothness, speed)
}

extern "C" fn node_field(this: Id, _: Sel) -> Id {
    held(this, "physicsField")
}

extern "C" fn node_set_field(this: Id, _: Sel, field: Id) {
    ANY_FIELDS.store(true, Ordering::Relaxed);
    property_set_object(this, "physicsField", field);
}
