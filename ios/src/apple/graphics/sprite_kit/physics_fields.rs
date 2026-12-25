//! `SKFieldNode`: nodes that pull, slow, whirl or shake the bodies near them.
//!
//! Used by `sprite_kit::register` and `physics_engine` (`fields_of`, `Field::pull`). Uses
//! `super::{constraints, node, node_query, rigid_bodies, state}`, `crate::apple::shared::{object,
//! properties}` and `crate::apple_objects::runtime`.
//!
//! Written from Apple's descriptions of each kind. How strong they are next to each other is not
//! compared with an iPhone yet: a strength of 1 is one metre a second faster in a second.
//!
//! Main parts, in order: the kinds, `Field` and what it does to a body, `register`, the methods that
//! make fields, and their properties.

// Directions are passed in vector registers; Rust only warns that C has no name for them.
#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::float32x4_t;

use super::constraints::region_holds;
use super::node::ensure_node;
use super::node_query::world_transform;
use super::physics_shapes::metres;
use super::rigid_bodies::vectors::{direction, dot, vector, Turn};
use super::state::NODES;
use super::{Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::{self, Point};
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The kinds, as they are kept in the node's "fieldKind".
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Drag = 1,
    Vortex,
    RadialGravity,
    LinearGravity,
    Velocity,
    Noise,
    Turbulence,
    Spring,
    Electric,
    Magnetic,
}

const KINDS: [Kind; 10] = [
    Kind::Drag,
    Kind::Vortex,
    Kind::RadialGravity,
    Kind::LinearGravity,
    Kind::Velocity,
    Kind::Noise,
    Kind::Turbulence,
    Kind::Spring,
    Kind::Electric,
    Kind::Magnetic,
];

/// How fast a velocity field brings bodies to its speed: this part of the difference in a second.
const FOLLOWING: f64 = 60.0;
/// The size of a swirl of noise when its smoothness is 1, in metres.
const SWIRL: f64 = 1.0;

/// A field of the scene for the length of a frame.
pub(super) struct Field {
    node: Id,
    kind: Kind,
    category: u32,
    pub(super) exclusive: bool,
    strength: f64,
    falloff: f64,
    least_radius: f64,
    region: Id,
    /// Where it is, in metres, and its direction in the scene.
    origin: Vector,
    way: Vector,
    smoothness: f64,
    time: f64,
}

/// What a field has to know of a body, in metres.
pub(super) struct Pulled {
    pub(super) at: Vector,
    pub(super) velocity: Vector,
    pub(super) mass: f64,
    pub(super) charge: f64,
    pub(super) mask: u32,
    /// How long the pull will last: the length of the frame.
    pub(super) seconds: f64,
}

/// The fields of the scene that are turned on. `time` moves the changing ones.
pub(super) fn fields_of(scene: Id, time: f64) -> Vec<Field> {
    let class = runtime::class_named("SKFieldNode");
    let nodes: Vec<Id> = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stack = vec![scene];
        let mut found = Vec::new();
        while let Some(node) = stack.pop() {
            if let Some(state) = guard.as_ref().and_then(|map| map.get(&node)) {
                found.push(node);
                stack.extend(&state.children);
            }
        }
        found
    };
    nodes
        .into_iter()
        .filter(|&node| runtime::is_kind_of(node, class))
        .filter_map(|node| field_of(node, time))
        .collect()
}

/// How hard the scene's fields pull at a place on a body with a mass and a charge of 1 that rests there.
pub(super) fn pull_at(scene: Id, x: f64, y: f64) -> Vector {
    let body = Pulled {
        at: metres(x, y),
        velocity: Vector::default(),
        mass: 1.0,
        charge: 1.0,
        mask: u32::MAX,
        seconds: 1.0 / 60.0,
    };
    let mut whole = Vector::default();
    for field in fields_of(scene, 0.0) {
        if let Some(pull) = field.pull(&body, Point { x, y }) {
            if field.exclusive {
                return pull;
            }
            whole += pull;
        }
    }
    whole
}

fn field_of(node: Id, time: f64) -> Option<Field> {
    let kind = KINDS
        .into_iter()
        .find(|&kind| property_get(node, "fieldKind") == Some(kind as u64))?;
    if !field_enabled(node, 0) {
        return None;
    }
    let place = world_transform(node);
    let way = direction_of(node);
    let (from, to) = (geometry::apply(place, 0.0, 0.0), geometry::apply(place, way.x, way.y));
    Some(Field {
        node,
        kind,
        category: field_category_mask(node, 0),
        exclusive: field_exclusive(node, 0),
        strength: f64::from(field_strength(node, 0)),
        falloff: f64::from(field_falloff(node, 0)),
        least_radius: f64::from(field_minimum_radius(node, 0)).max(1e-6),
        region: field_region(node, 0),
        origin: metres(from.0, from.1),
        way: vector(to.0 - from.0, to.1 - from.1),
        smoothness: f64::from(field_smoothness(node, 0)),
        time: time * f64::from(field_animation_speed(node, 0)),
    })
}

impl Field {
    /// How much faster the body gets in a second; nothing when the field doesn't reach it.
    pub(super) fn pull(&self, body: &Pulled, scene_point: Point) -> Option<Vector> {
        if self.category & body.mask == 0 {
            return None;
        }
        if self.region != 0 {
            let back = geometry::invert(world_transform(self.node))?;
            let (x, y) = geometry::apply(back, scene_point.x, scene_point.y);
            region_holds(self.region, Point { x, y }).then_some(())?;
        }
        let (out, far) = direction(body.at - self.origin);
        let weaker = far.max(self.least_radius).powf(-self.falloff);
        let strength = self.strength * if self.falloff == 0.0 { 1.0 } else { weaker };
        // What slows a body must not turn it around in a long frame: the part of the difference that is
        // gone after the frame, for each of its seconds.
        let easing = |rate: f64| match rate * body.seconds {
            small if small.abs() < 1e-9 => rate,
            whole => (1.0 - (-whole).exp()) / body.seconds,
        };
        let lighter = if body.mass > 0.0 { 1.0 / body.mass } else { 0.0 };
        Some(match self.kind {
            Kind::Drag => body.velocity * -easing(strength),
            Kind::Vortex => vector(-out.y, out.x) * strength,
            Kind::RadialGravity => out * -strength,
            Kind::LinearGravity => self.way * strength,
            Kind::Velocity => (self.way * strength - body.velocity) * easing(FOLLOWING),
            Kind::Noise => self.swirl(body.at) * strength,
            Kind::Turbulence => self.swirl(body.at) * (strength * dot(body.velocity, body.velocity).sqrt()),
            Kind::Spring => out * (-strength * far),
            Kind::Electric => out * (strength * body.charge * lighter),
            Kind::Magnetic => {
                // It only turns the way the body goes, and never makes it faster.
                let turn = Turn::by(-strength * body.charge * lighter * body.seconds);
                (turn.apply(body.velocity) - body.velocity) * (1.0 / body.seconds)
            }
        })
    }

    /// A direction that changes smoothly from place to place and with time.
    fn swirl(&self, at: Vector) -> Vector {
        let size = SWIRL * self.smoothness.max(0.05);
        let (x, y) = (at.x / size, at.y / size);
        vector(smooth_noise(x, y, self.time, 0), smooth_noise(x, y, self.time, 1))
    }
}

/// Between -1 and 1: random at whole numbers and smooth between them.
fn smooth_noise(x: f64, y: f64, time: f64, which: u64) -> f64 {
    let corner = |x: f64, y: f64, time: f64| {
        let mut hash = which.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        for whole in [x, y, time] {
            hash = (hash ^ (whole as i64 as u64)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            hash ^= hash >> 31;
        }
        (hash >> 11) as f64 / (1u64 << 52) as f64 - 1.0
    };
    let ease = |part: f64| part * part * (3.0 - 2.0 * part);
    let (left, bottom, now) = (x.floor(), y.floor(), time.floor());
    let (across, up, later) = (ease(x - left), ease(y - bottom), ease(time - now));
    let between = |low: f64, high: f64, part: f64| low + (high - low) * part;
    let row = |y: f64, time: f64| between(corner(left, y, time), corner(left + 1.0, y, time), across);
    let layer = |time: f64| between(row(bottom, time), row(bottom + 1.0, time), up);
    between(layer(now), layer(now + 1.0), later)
}

// ----- Methods -----

/// Registers `SKFieldNode`.
pub(super) fn register() {
    let class = define_class("SKFieldNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("dragField", drag_field as usize),
            ("vortexField", vortex_field as usize),
            ("radialGravityField", radial_gravity_field as usize),
            ("linearGravityFieldWithVector:", linear_gravity_field as usize),
            ("velocityFieldWithVector:", velocity_field as usize),
            ("noiseFieldWithSmoothness:animationSpeed:", noise_field as usize),
            (
                "turbulenceFieldWithSmoothness:animationSpeed:",
                turbulence_field as usize,
            ),
            ("springField", spring_field as usize),
            ("electricField", electric_field as usize),
            ("magneticField", magnetic_field as usize),
        ],
    );
    methods(
        class,
        &[
            ("isEnabled", field_enabled as usize),
            ("setEnabled:", field_set_enabled as usize),
            ("strength", field_strength as usize),
            ("setStrength:", field_set_strength as usize),
            ("falloff", field_falloff as usize),
            ("setFalloff:", field_set_falloff as usize),
            ("minimumRadius", field_minimum_radius as usize),
            ("setMinimumRadius:", field_set_minimum_radius as usize),
            ("categoryBitMask", field_category_mask as usize),
            ("setCategoryBitMask:", field_set_category_mask as usize),
            ("region", field_region as usize),
            ("setRegion:", field_set_region as usize),
            ("isExclusive", field_exclusive as usize),
            ("setExclusive:", field_set_exclusive as usize),
            ("direction", field_direction as usize),
            ("setDirection:", field_set_direction as usize),
            ("smoothness", field_smoothness as usize),
            ("setSmoothness:", field_set_smoothness as usize),
            ("animationSpeed", field_animation_speed as usize),
            ("setAnimationSpeed:", field_set_animation_speed as usize),
        ],
    );
}

fn make(class: Class, kind: Kind) -> Id {
    let node = ensure_node(runtime::alloc_instance(class));
    property_set(node, "fieldKind", kind as u64);
    node
}

/// Takes in what Apple's scene editor saved; the kind of field is the saved class.
pub(super) fn read_saved(node: Id, saved: &Saved) {
    let kind = match saved.class_name().as_str() {
        "SKDragFieldNode" => Kind::Drag,
        "SKVortexFieldNode" => Kind::Vortex,
        "SKRadialGravityFieldNode" => Kind::RadialGravity,
        "SKLinearGravityFieldNode" => Kind::LinearGravity,
        "SKVelocityFieldNode" => Kind::Velocity,
        "SKNoiseFieldNode" => Kind::Noise,
        "SKTurbulenceFieldNode" => Kind::Turbulence,
        "SKSpringFieldNode" => Kind::Spring,
        "SKElectricFieldNode" => Kind::Electric,
        "SKMagneticFieldNode" => Kind::Magnetic,
        name => {
            crate::log!("SpriteKit: a saved {name} is not known; it does nothing");
            return;
        }
    };
    property_set(node, "fieldKind", kind as u64);
    let real = |key, usual| saved.real(key, usual) as f32;
    field_set_enabled(node, 0, u8::from(saved.flag("_active", true)));
    field_set_exclusive(node, 0, u8::from(saved.flag("_exclusive", false)));
    field_set_strength(node, 0, real("_strength", 1.0));
    field_set_falloff(node, 0, real("_falloff", 0.0));
    field_set_minimum_radius(node, 0, real("_minimumRadius", 0.0));
    field_set_smoothness(node, 0, real("_smoothness", 0.0));
    field_set_animation_speed(node, 0, real("_animationSpeed", 0.0));
    field_set_category_mask(node, 0, saved.whole("_categoryBitMask", -1) as u32);
    let way = saved.bytes("_direction").unwrap_or_default();
    if let [x, y, z] = way
        .chunks_exact(4)
        .map(|part| f32::from_le_bytes([part[0], part[1], part[2], part[3]]))
        .collect::<Vec<f32>>()[..]
    {
        field_set_direction(node, 0, unsafe {
            std::mem::transmute::<[f32; 4], float32x4_t>([x, y, z, 0.0])
        });
    }
}

/// Makes the class method of a kind that takes nothing.
macro_rules! plain_fields {
    ($($name:ident: $kind:ident),+ $(,)?) => {
        $(extern "C" fn $name(class: Class, _: Sel) -> Id {
            make(class, Kind::$kind)
        })+
    };
}
plain_fields!(
    drag_field: Drag,
    vortex_field: Vortex,
    radial_gravity_field: RadialGravity,
    spring_field: Spring,
    electric_field: Electric,
    magnetic_field: Magnetic,
);

extern "C" fn linear_gravity_field(class: Class, selector: Sel, way: float32x4_t) -> Id {
    let node = make(class, Kind::LinearGravity);
    field_set_direction(node, selector, way);
    node
}

extern "C" fn velocity_field(class: Class, selector: Sel, way: float32x4_t) -> Id {
    let node = make(class, Kind::Velocity);
    field_set_direction(node, selector, way);
    node
}

fn changing(class: Class, kind: Kind, smoothness: f64, speed: f64) -> Id {
    let node = make(class, kind);
    field_set_smoothness(node, 0, smoothness as f32);
    field_set_animation_speed(node, 0, speed as f32);
    node
}

extern "C" fn noise_field(class: Class, _: Sel, smoothness: f64, speed: f64) -> Id {
    changing(class, Kind::Noise, smoothness, speed)
}

extern "C" fn turbulence_field(class: Class, _: Sel, smoothness: f64, speed: f64) -> Id {
    changing(class, Kind::Turbulence, smoothness, speed)
}

// ----- Properties -----

define_property!(field_enabled, field_set_enabled, "enabled", bool, true);
define_property!(field_falloff, field_set_falloff, "falloff", f32, 0.0);
define_property!(field_strength, field_set_strength, "strength", f32, 1.0);
define_property!(
    field_minimum_radius,
    field_set_minimum_radius,
    "minimumRadius",
    f32,
    0.001
);
define_property!(field_region, field_set_region, "region", id, 0);
define_property!(field_exclusive, field_set_exclusive, "exclusive", bool, false);
define_property!(field_smoothness, field_set_smoothness, "smoothness", f32, 0.0);
define_property!(
    field_animation_speed,
    field_set_animation_speed,
    "animationSpeed",
    f32,
    0.0
);

extern "C" fn field_category_mask(this: Id, _: Sel) -> u32 {
    property_get(this, "categoryBitMask").map_or(u32::MAX, |value| value as u32)
}

extern "C" fn field_set_category_mask(this: Id, _: Sel, mask: u32) {
    property_set(this, "categoryBitMask", u64::from(mask));
}

fn direction_of(field: Id) -> Vector {
    let part = |key: &'static str| f64::from(f32::from_bits(property_get(field, key).unwrap_or(0) as u32));
    vector(part("directionX"), part("directionY"))
}

extern "C" fn field_direction(this: Id, _: Sel) -> float32x4_t {
    let part = |key: &'static str| f32::from_bits(property_get(this, key).unwrap_or(0) as u32);
    unsafe { std::mem::transmute([part("directionX"), part("directionY"), part("directionZ"), 0.0]) }
}

extern "C" fn field_set_direction(this: Id, _: Sel, way: float32x4_t) {
    let numbers: [f32; 4] = unsafe { std::mem::transmute(way) };
    for (key, number) in ["directionX", "directionY", "directionZ"].into_iter().zip(numbers) {
        property_set(this, key, u64::from(number.to_bits()));
    }
}
