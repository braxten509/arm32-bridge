//! `SKFieldNode`: nodes that pull, slow, whirl or shake the bodies near them.
//!
//! Used by `sprite_kit::register`, `physics_engine` (`fields_of`, `Field::pull`), and
//! `newer_nodes` (`pull_at`). Uses `super::{constraints, node, node_query, physics,
//! rigid_bodies, state}`, `crate::apple::shared::{noise_field, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Each kind follows what a body does in Apple's simulator, step by step: a strength of 1 is one metre a
//! second faster in a second, or that for each kilogram. Noise and turbulence share Apple's rotating
//! 3D simplex noise from `crate::apple::shared::noise_field`.
//!
//! Main parts, in order: the kinds, `Field` and what it does to a body, `register`, the methods that
//! make fields, and their properties.

// Directions are passed in vector registers; Rust only warns that C has no name for them.
#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::float32x4_t;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::bridge::RetainedBlock;
use super::constraints::region_holds;
use super::node::ensure_node;
use super::node_query::world_transform;
use super::physics::PIXELS_PER_METER;
use super::physics_shapes::metres;
use super::rigid_bodies::vectors::{direction, dot, vector};
use super::state::NODES;
use super::texture::texture_state;
use super::{Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::{self, Point};
use crate::apple::services::system::saved_entries::Saved;
use crate::apple::shared::noise_field::plane_swirl_at;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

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
    Custom,
    VelocityTexture,
}

const KINDS: [Kind; 12] = [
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
    Kind::Custom,
    Kind::VelocityTexture,
];

fn custom_blocks() -> &'static Mutex<HashMap<Id, Arc<RetainedBlock>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Arc<RetainedBlock>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Creates a custom `SKFieldNode` backed by an `SKFieldForceEvaluator` block.
pub(super) fn make_custom_field(class: Class, block: usize) -> Id {
    let node = make(class, Kind::Custom);
    if let Some(retained) = RetainedBlock::capture(block) {
        custom_blocks()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(node, retained);
    }
    node
}

/// Creates a texture-driven velocity `SKFieldNode` sampling RG channels in `[-1, 1]`.
pub(super) fn make_velocity_texture_field(class: Class, texture: Id) -> Id {
    let node = make(class, Kind::VelocityTexture);
    property_set_object(node, "texture", texture);
    node
}

/// The nearest a field looks at a body when the game says nothing, in points.
const USUAL_LEAST_RADIUS: f64 = 0.004_577_64;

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
    /// Rotation and scale extracted from the node's world transform for noise sampling.
    turn_cos: f64,
    turn_sin: f64,
    scale_x: f64,
    scale_y: f64,
    scale_gain: f64,
    smoothness: f64,
    animation_speed: f64,
}

/// What a field has to know of a body, in metres.
pub(super) struct Pulled {
    pub(super) at: Vector,
    pub(super) velocity: Vector,
    pub(super) mass: f64,
    pub(super) charge: f64,
    pub(super) mask: u32,
    /// How long the pull will last: the length of a small step.
    pub(super) seconds: f64,
}

/// The fields of the scene that are turned on.
pub(super) fn fields_of(scene: Id) -> Vec<Field> {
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
        .filter_map(field_of)
        .collect()
}

/// How hard the scene's fields pull at a place on a body with a mass and a charge of 1 that rests there. Those
/// that only change a speed say nothing.
pub(super) fn pull_at(scene: Id, x: f64, y: f64, time: f64) -> Vector {
    let body = Pulled {
        at: metres(x, y),
        velocity: Vector::default(),
        mass: 1.0,
        charge: 1.0,
        mask: u32::MAX,
        seconds: 1.0 / 60.0,
    };
    let mut whole = Vector::default();
    let pulling = |field: &Field| !matches!(field.kind, Kind::Velocity | Kind::VelocityTexture);
    for field in fields_of(scene).into_iter().filter(pulling) {
        if let Some(pull) = field.pull(&body, Point { x, y }, time) {
            if field.exclusive {
                return pull;
            }
            whole += pull;
        }
    }
    whole
}

fn field_of(node: Id) -> Option<Field> {
    let kind = KINDS
        .into_iter()
        .find(|&kind| property_get(node, "fieldKind") == Some(kind as u64))?;
    if !field_enabled(node, 0) {
        return None;
    }
    let place = world_transform(node);
    let way = direction_of(node);
    let (from, to) = (geometry::apply(place, 0.0, 0.0), geometry::apply(place, way.x, way.y));
    let scale_x = place.a.hypot(place.b);
    let scale_y = place.c.hypot(place.d);
    let (turn_cos, turn_sin) = if scale_x > 0.0 {
        (place.a / scale_x, place.b / scale_x)
    } else {
        (1.0, 0.0)
    };
    let determinant = place.a * place.d - place.b * place.c;
    Some(Field {
        node,
        kind,
        category: field_category_mask(node, 0),
        exclusive: field_exclusive(node, 0),
        strength: f64::from(field_strength(node, 0)),
        falloff: f64::from(field_falloff(node, 0)),
        least_radius: (f64::from(field_minimum_radius(node, 0)) / PIXELS_PER_METER).max(1e-6),
        region: field_region(node, 0),
        origin: metres(from.0, from.1),
        way: vector(to.0 - from.0, to.1 - from.1),
        turn_cos,
        turn_sin,
        scale_x,
        scale_y,
        scale_gain: determinant.abs().sqrt(),
        smoothness: f64::from(field_smoothness(node, 0)),
        animation_speed: f64::from(field_animation_speed(node, 0)),
    })
}

impl Field {
    /// How much faster the body gets in a second; nothing when the field doesn't reach it.
    pub(super) fn pull(&self, body: &Pulled, scene_point: Point, time: f64) -> Option<Vector> {
        if self.category & body.mask == 0 {
            return None;
        }
        if !(body.at.x.is_finite() && body.at.y.is_finite()) {
            return Some(Vector::default());
        }
        if self.region != 0 {
            let back = geometry::invert(world_transform(self.node))?;
            let (x, y) = geometry::apply(back, scene_point.x, scene_point.y);
            region_holds(self.region, Point { x, y }).then_some(())?;
        }
        let offset = body.at - self.origin;
        let (out, far) = direction(offset);
        let strength = if !self.strength.is_finite() || self.strength == 0.0 {
            0.0
        } else if self.falloff == 0.0 {
            self.strength
        } else {
            self.strength * far.max(self.least_radius).powf(-self.falloff)
        };
        let lighter = if body.mass > 0.0 { 1.0 / body.mass } else { 0.0 };
        let velocity = body.velocity;
        let speed = dot(velocity, velocity).sqrt();
        let phase = time * self.animation_speed;
        Some(match self.kind {
            // Slows by the square of the speed, but never turns a body around.
            Kind::Drag => velocity * -(strength * speed * lighter).min(1.0 / body.seconds),
            // Twice by the mass: a light body whirls away, as it does on Apple's side.
            Kind::Vortex => vector(-out.y, out.x) * (strength * lighter * lighter),
            Kind::RadialGravity => out * -strength,
            Kind::LinearGravity => self.way * strength,
            // The body has this speed at once, whatever the strength.
            Kind::Velocity => (self.way - velocity) * (1.0 / body.seconds),
            Kind::Noise => {
                if strength == 0.0 {
                    Vector::default()
                } else {
                    self.noise_vector(offset, phase) * (strength * lighter)
                }
            }
            Kind::Turbulence => {
                if strength == 0.0 || speed == 0.0 {
                    Vector::default()
                } else {
                    self.noise_vector(offset, phase) * (strength * speed * speed)
                }
            }
            Kind::Spring => out * (-strength * lighter),
            Kind::Electric => out * (strength * body.charge * lighter),
            Kind::Magnetic => vector(velocity.y, -velocity.x) * (strength * body.charge * lighter),
            Kind::Custom => evaluate_custom_field(self.node, body, strength, lighter),
            Kind::VelocityTexture => evaluate_velocity_texture(self, body, scene_point),
        })
    }

    /// Evaluates the 2D rotating simplex noise in the field node's turned and scaled frame.
    fn noise_vector(&self, offset: Vector, phase: f64) -> Vector {
        if self.scale_x == 0.0 || self.scale_y == 0.0 {
            return Vector::default();
        }
        let local_x = (self.turn_cos * offset.x - self.turn_sin * offset.y) / self.scale_x;
        let local_y = (self.turn_sin * offset.x + self.turn_cos * offset.y) / self.scale_y;
        let (force_x, force_y) = plane_swirl_at(local_x, local_y, self.smoothness, phase);
        vector(force_x, force_y) * self.scale_gain
    }
}

fn evaluate_custom_field(node: Id, body: &Pulled, strength: f64, lighter: f64) -> Vector {
    let block = custom_blocks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&node)
        .cloned();
    let Some(retained) = block else {
        return Vector::default();
    };
    let invoke = unsafe { (*(retained.raw() as *const BlockHeader)).invoke };
    if invoke == 0 {
        return Vector::default();
    }
    let evaluator: extern "C" fn(usize, float32x4_t, float32x4_t, f32, f32, f64) -> float32x4_t =
        unsafe { std::mem::transmute(invoke) };
    let position: float32x4_t = unsafe { std::mem::transmute([body.at.x as f32, body.at.y as f32, 0.0f32, 0.0f32]) };
    let velocity: float32x4_t =
        unsafe { std::mem::transmute([body.velocity.x as f32, body.velocity.y as f32, 0.0f32, 0.0f32]) };
    let result = evaluator(
        retained.raw(),
        position,
        velocity,
        body.mass as f32,
        body.charge as f32,
        body.seconds,
    );
    let lanes: [f32; 4] = unsafe { std::mem::transmute(result) };
    vector(f64::from(lanes[0]), f64::from(lanes[1])) * (strength * lighter)
}

fn evaluate_velocity_texture(field: &Field, body: &Pulled, scene_point: Point) -> Vector {
    let texture_id = property_get(field.node, "texture").unwrap_or(0) as Id;
    let Some(texture) = texture_state(texture_id) else {
        return Vector::default();
    };
    let Some(bitmap) = texture.bitmap.as_ref() else {
        return Vector::default();
    };
    if bitmap.width == 0 || bitmap.height == 0 {
        return Vector::default();
    }
    let Some(back) = geometry::invert(world_transform(field.node)) else {
        return Vector::default();
    };
    let (local_x, local_y) = geometry::apply(back, scene_point.x, scene_point.y);
    let horizontal = ((local_x / texture.size.width.max(1.0)) + 0.5).clamp(0.0, 1.0);
    let vertical = (1.0 - ((local_y / texture.size.height.max(1.0)) + 0.5)).clamp(0.0, 1.0);
    let pixel_x = ((horizontal * (bitmap.width - 1) as f64).round() as usize).min(bitmap.width - 1);
    let pixel_y = ((vertical * (bitmap.height - 1) as f64).round() as usize).min(bitmap.height - 1);
    let offset = pixel_y * bitmap.bytes_per_row + pixel_x * 4;
    if offset + 2 > bitmap.data.len() {
        return Vector::default();
    }
    let velocity_x = (f64::from(bitmap.data[offset]) / 127.5 - 1.0) * field.strength;
    let velocity_y = (f64::from(bitmap.data[offset + 1]) / 127.5 - 1.0) * field.strength;
    (vector(velocity_x, velocity_y) - body.velocity) * (1.0 / body.seconds)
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
    field_set_falloff(node, 0, usual_falloff(kind));
    node
}

/// How fast a kind gets weaker with distance when the game says nothing.
fn usual_falloff(kind: Kind) -> f32 {
    match kind {
        Kind::RadialGravity => 2.0,
        Kind::Electric | Kind::Magnetic => 1.0,
        Kind::Spring => -1.0,
        _ => 0.0,
    }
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
    field_set_falloff(node, 0, real("_falloff", f64::from(usual_falloff(kind))));
    field_set_minimum_radius(node, 0, real("_minimumRadius", USUAL_LEAST_RADIUS));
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
    field_set_smoothness(node, 0, finite_float(smoothness as f32));
    field_set_animation_speed(node, 0, finite_float(speed as f32));
    node
}

fn finite_float(value: f32) -> f32 {
    if value.is_finite() {
        value
    } else {
        0.0
    }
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
    USUAL_LEAST_RADIUS
);
define_property!(field_region, field_set_region, "region", id, 0);
define_property!(field_exclusive, field_set_exclusive, "exclusive", bool, false);

extern "C" fn field_smoothness(this: Id, _: Sel) -> f32 {
    property_get(this, "smoothness").map_or(0.0, |bits| f32::from_bits(bits as u32))
}

extern "C" fn field_set_smoothness(this: Id, _: Sel, value: f32) {
    property_set(this, "smoothness", u64::from(finite_float(value).to_bits()));
}

extern "C" fn field_animation_speed(this: Id, _: Sel) -> f32 {
    property_get(this, "animationSpeed").map_or(0.0, |bits| f32::from_bits(bits as u32))
}

extern "C" fn field_set_animation_speed(this: Id, _: Sel, value: f32) {
    property_set(this, "animationSpeed", u64::from(finite_float(value).to_bits()));
}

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
