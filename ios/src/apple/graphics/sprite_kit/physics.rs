//! `SKPhysicsBody` shapes, physical material properties, forces, impulses, and bit masks.
//!
//! Used by `sprite_kit::register`, `node` (attaching bodies), `physics_engine` (stepping bodies),
//! and `physics_queries` (spatial lookups).
//!
//! Uses `super::{bridge, state}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::object`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default physics constants, `BodyShape` and `PhysicsBodyState`, `BODIES`
//! table, shared attachment/cleanup helpers, `register`, and `SKPhysicsBody` Objective-C methods.

use std::collections::HashMap;
use std::sync::Mutex;

use super::bridge::attach_protocols;
use super::state::ALL_MASK_BITS;
use super::{Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_FRICTION: f64 = 0.2;
const DEFAULT_RESTITUTION: f64 = 0.2;
const DEFAULT_DAMPING: f64 = 0.1;
const DEFAULT_DENSITY: f64 = 1.0;
const PIXELS_PER_METER: f64 = 150.0;

/// Geometric shape backing an `SKPhysicsBody`.
#[derive(Clone)]
pub(super) enum BodyShape {
    Circle { radius: f64, center: Point },
    Rectangle { size: Size, center: Point },
    Polygon { bounds: Rect },
    EdgeSegment { start: Point, end: Point },
    EdgeLoopRect { rect: Rect },
    EdgePath { bounds: Rect },
    Compound { bounds: Rect },
}

impl BodyShape {
    /// Returns the local bounding rectangle of this shape.
    pub(super) fn local_bounds(&self) -> Rect {
        match self {
            BodyShape::Circle { radius, center } => {
                Rect::new(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0)
            }
            BodyShape::Rectangle { size, center } => Rect::new(
                center.x - size.width.abs() * 0.5,
                center.y - size.height.abs() * 0.5,
                size.width.abs(),
                size.height.abs(),
            ),
            BodyShape::Polygon { bounds } | BodyShape::EdgePath { bounds } | BodyShape::Compound { bounds } => *bounds,
            BodyShape::EdgeSegment { start, end } => {
                let min_x = start.x.min(end.x);
                let min_y = start.y.min(end.y);
                Rect::new(min_x, min_y, (start.x - end.x).abs(), (start.y - end.y).abs())
            }
            BodyShape::EdgeLoopRect { rect } => *rect,
        }
    }

    /// Computes area in square meters (SpriteKit uses ~150 points per meter).
    pub(super) fn area_meters(&self) -> f64 {
        let points_area = match self {
            BodyShape::Circle { radius, .. } => std::f64::consts::PI * radius * radius,
            BodyShape::Rectangle { size, .. } => (size.width * size.height).abs(),
            BodyShape::Polygon { bounds } | BodyShape::EdgePath { bounds } | BodyShape::Compound { bounds } => {
                (bounds.size.width * bounds.size.height).abs()
            }
            BodyShape::EdgeSegment { .. } | BodyShape::EdgeLoopRect { .. } => 0.0,
        };
        (points_area / (PIXELS_PER_METER * PIXELS_PER_METER)).max(0.01)
    }
}

/// Complete physical state stored for an `SKPhysicsBody`.
#[derive(Clone)]
pub(super) struct PhysicsBodyState {
    pub(super) shape: BodyShape,
    pub(super) is_edge: bool,
    pub(super) dynamic: bool,
    pub(super) affected_by_gravity: bool,
    pub(super) allows_rotation: bool,
    pub(super) pinned: bool,
    pub(super) resting: bool,
    pub(super) friction: f64,
    pub(super) charge: f64,
    pub(super) restitution: f64,
    pub(super) linear_damping: f64,
    pub(super) angular_damping: f64,
    pub(super) density: f64,
    pub(super) mass: f64,
    pub(super) area: f64,
    pub(super) velocity: Vector,
    pub(super) angular_velocity: f64,
    pub(super) force: Vector,
    pub(super) torque: f64,
    pub(super) category_bit_mask: u32,
    pub(super) collision_bit_mask: u32,
    pub(super) contact_test_bit_mask: u32,
    pub(super) field_bit_mask: u32,
    pub(super) precise_collision: bool,
    pub(super) node: Id,
    pub(super) contacted_bodies: Vec<Id>,
}

impl PhysicsBodyState {
    fn from_shape(shape: BodyShape, is_edge: bool) -> Self {
        let area = shape.area_meters();
        Self {
            shape,
            is_edge,
            dynamic: !is_edge,
            affected_by_gravity: !is_edge,
            allows_rotation: !is_edge,
            pinned: false,
            resting: false,
            friction: DEFAULT_FRICTION,
            charge: 0.0,
            restitution: DEFAULT_RESTITUTION,
            linear_damping: DEFAULT_DAMPING,
            angular_damping: DEFAULT_DAMPING,
            density: DEFAULT_DENSITY,
            mass: if is_edge { 0.0 } else { area * DEFAULT_DENSITY },
            area,
            velocity: Vector::default(),
            angular_velocity: 0.0,
            force: Vector::default(),
            torque: 0.0,
            category_bit_mask: ALL_MASK_BITS,
            collision_bit_mask: ALL_MASK_BITS,
            contact_test_bit_mask: 0,
            field_bit_mask: ALL_MASK_BITS,
            precise_collision: false,
            node: 0,
            contacted_bodies: Vec::new(),
        }
    }
}

pub(super) static BODIES: Mutex<Option<HashMap<Id, PhysicsBodyState>>> = Mutex::new(None);

/// Links `body` to `node` when `node.physicsBody = body`.
pub(super) fn attach_body_node(body: Id, node: Id) {
    let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body)) {
        state.node = node;
    }
}

/// Clears `body`'s back-reference to its node.
pub(super) fn detach_body_node(body: Id) {
    let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body)) {
        state.node = 0;
    }
}

/// Returns the node `body` is attached to, or `0`.
pub(super) fn body_node_of(body: Id) -> Id {
    read_body(body, |state| state.node, 0)
}

/// Removes `object` from the physics body table on deallocation.
pub(super) fn cleanup_physics(object: Id) {
    if let Some(map) = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
}

/// Registers `SKPhysicsBody` and all shape constructors and physics methods.
pub(super) fn register() {
    let body_class = define_class("SKPhysicsBody", "NSObject", OBJECT_INSTANCE_SIZE);
    attach_protocols(body_class, &["NSCopying", "NSCoding"]);
    class_methods(
        body_class,
        &[
            ("bodyWithCircleOfRadius:", body_circle as usize),
            ("bodyWithCircleOfRadius:center:", body_circle_center as usize),
            ("bodyWithRectangleOfSize:", body_rect as usize),
            ("bodyWithRectangleOfSize:center:", body_rect_center as usize),
            ("bodyWithPolygonFromPath:", body_polygon as usize),
            ("bodyWithEdgeFromPoint:toPoint:", body_edge_segment as usize),
            ("bodyWithEdgeLoopFromRect:", body_edge_loop_rect as usize),
            ("bodyWithEdgeLoopFromPath:", body_edge_loop_path as usize),
            ("bodyWithEdgeChainFromPath:", body_edge_chain_path as usize),
            ("bodyWithBodies:", body_with_bodies as usize),
            ("bodyWithTexture:size:", body_texture_size as usize),
            (
                "bodyWithTexture:alphaThreshold:size:",
                body_texture_threshold_size as usize,
            ),
        ],
    );
    methods(
        body_class,
        &[
            ("isDynamic", body_is_dynamic as usize),
            ("setDynamic:", body_set_dynamic as usize),
            ("affectedByGravity", body_affected_by_gravity as usize),
            ("setAffectedByGravity:", body_set_affected_by_gravity as usize),
            ("allowsRotation", body_allows_rotation as usize),
            ("setAllowsRotation:", body_set_allows_rotation as usize),
            ("pinned", body_pinned as usize),
            ("setPinned:", body_set_pinned as usize),
            ("isResting", body_is_resting as usize),
            ("setResting:", body_set_resting as usize),
            ("friction", body_friction as usize),
            ("setFriction:", body_set_friction as usize),
            ("charge", body_charge as usize),
            ("setCharge:", body_set_charge as usize),
            ("restitution", body_restitution as usize),
            ("setRestitution:", body_set_restitution as usize),
            ("linearDamping", body_linear_damping as usize),
            ("setLinearDamping:", body_set_linear_damping as usize),
            ("angularDamping", body_angular_damping as usize),
            ("setAngularDamping:", body_set_angular_damping as usize),
            ("density", body_density as usize),
            ("setDensity:", body_set_density as usize),
            ("mass", body_mass as usize),
            ("setMass:", body_set_mass as usize),
            ("area", body_area as usize),
            ("velocity", body_velocity as usize),
            ("setVelocity:", body_set_velocity as usize),
            ("angularVelocity", body_angular_velocity as usize),
            ("setAngularVelocity:", body_set_angular_velocity as usize),
            ("categoryBitMask", body_category_mask as usize),
            ("setCategoryBitMask:", body_set_category_mask as usize),
            ("collisionBitMask", body_collision_mask as usize),
            ("setCollisionBitMask:", body_set_collision_mask as usize),
            ("contactTestBitMask", body_contact_mask as usize),
            ("setContactTestBitMask:", body_set_contact_mask as usize),
            ("fieldBitMask", body_field_mask as usize),
            ("setFieldBitMask:", body_set_field_mask as usize),
            ("usesPreciseCollisionDetection", body_precise as usize),
            ("setUsesPreciseCollisionDetection:", body_set_precise as usize),
            ("node", body_node as usize),
            ("applyForce:", body_apply_force as usize),
            ("applyForce:atPoint:", body_apply_force_at_point as usize),
            ("applyImpulse:", body_apply_impulse as usize),
            ("applyImpulse:atPoint:", body_apply_impulse_at_point as usize),
            ("applyTorque:", body_apply_torque as usize),
            ("applyAngularImpulse:", body_apply_angular_impulse as usize),
            ("allContactedBodies", body_all_contacted as usize),
            ("copyWithZone:", body_copy_with_zone as usize),
        ],
    );
}

fn make_body(shape: BodyShape, is_edge: bool) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("SKPhysicsBody"));
    BODIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(instance, PhysicsBodyState::from_shape(shape, is_edge));
    instance
}

fn read_body<ResultType>(
    body: Id,
    read: impl FnOnce(&PhysicsBodyState) -> ResultType,
    fallback: ResultType,
) -> ResultType {
    let guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&body))
        .map(read)
        .unwrap_or(fallback)
}

fn with_body_mut(body: Id, update: impl FnOnce(&mut PhysicsBodyState)) {
    let mut guard = BODIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&body)) {
        update(state);
    }
}

extern "C" fn body_circle(_class: Class, _selector: Sel, radius: f64) -> Id {
    make_body(
        BodyShape::Circle {
            radius: radius.abs(),
            center: Point::default(),
        },
        false,
    )
}

/// Texture outlines are not traced: the body is the rectangle the texture is drawn in.
extern "C" fn body_texture_size(_class: Class, _selector: Sel, _texture: Id, size: Size) -> Id {
    body_rect(0, 0, size)
}

extern "C" fn body_texture_threshold_size(
    _class: Class,
    _selector: Sel,
    _texture: Id,
    _alpha_threshold: f32,
    size: Size,
) -> Id {
    body_rect(0, 0, size)
}

extern "C" fn body_circle_center(_class: Class, _selector: Sel, radius: f64, center: Point) -> Id {
    make_body(
        BodyShape::Circle {
            radius: radius.abs(),
            center,
        },
        false,
    )
}

extern "C" fn body_rect(_class: Class, _selector: Sel, size: Size) -> Id {
    make_body(
        BodyShape::Rectangle {
            size,
            center: Point::default(),
        },
        false,
    )
}

extern "C" fn body_rect_center(_class: Class, _selector: Sel, size: Size, center: Point) -> Id {
    make_body(BodyShape::Rectangle { size, center }, false)
}

extern "C" fn body_polygon(_class: Class, _selector: Sel, path: Id) -> Id {
    let bounds = if path != 0 {
        drawing::path_bounds(path)
    } else {
        Rect::default()
    };
    make_body(BodyShape::Polygon { bounds }, false)
}

extern "C" fn body_edge_segment(_class: Class, _selector: Sel, start: Point, end: Point) -> Id {
    make_body(BodyShape::EdgeSegment { start, end }, true)
}

extern "C" fn body_edge_loop_rect(_class: Class, _selector: Sel, rect: Rect) -> Id {
    make_body(BodyShape::EdgeLoopRect { rect }, true)
}

extern "C" fn body_edge_loop_path(_class: Class, _selector: Sel, path: Id) -> Id {
    let bounds = if path != 0 {
        drawing::path_bounds(path)
    } else {
        Rect::default()
    };
    make_body(BodyShape::EdgePath { bounds }, true)
}

extern "C" fn body_edge_chain_path(_class: Class, _selector: Sel, path: Id) -> Id {
    body_edge_loop_path(0, 0, path)
}

extern "C" fn body_with_bodies(_class: Class, _selector: Sel, bodies_array: Id) -> Id {
    let items = collections::array_items(bodies_array);
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for child_body in items {
        let rect = read_body(child_body, |state| state.shape.local_bounds(), Rect::default());
        min_x = min_x.min(rect.origin.x);
        min_y = min_y.min(rect.origin.y);
        max_x = max_x.max(rect.origin.x + rect.size.width);
        max_y = max_y.max(rect.origin.y + rect.size.height);
    }
    let bounds = if min_x.is_finite() && min_y.is_finite() {
        Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
    } else {
        Rect::default()
    };
    make_body(BodyShape::Compound { bounds }, false)
}

extern "C" fn body_is_dynamic(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.dynamic, false)
}

extern "C" fn body_set_dynamic(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| {
        if !state.is_edge {
            state.dynamic = value != 0;
        }
    });
}

extern "C" fn body_affected_by_gravity(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.affected_by_gravity, false)
}

extern "C" fn body_set_affected_by_gravity(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| state.affected_by_gravity = value != 0);
}

extern "C" fn body_allows_rotation(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.allows_rotation, false)
}

extern "C" fn body_set_allows_rotation(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| state.allows_rotation = value != 0);
}

extern "C" fn body_pinned(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.pinned, false)
}

extern "C" fn body_set_pinned(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| state.pinned = value != 0);
}

extern "C" fn body_is_resting(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.resting, false)
}

extern "C" fn body_set_resting(this: Id, _selector: Sel, value: u8) {
    with_body_mut(this, |state| state.resting = value != 0);
}

extern "C" fn body_friction(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.friction, DEFAULT_FRICTION)
}

extern "C" fn body_set_friction(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| state.friction = value.clamp(0.0, 1.0));
}

extern "C" fn body_charge(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.charge, 0.0)
}

extern "C" fn body_set_charge(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| state.charge = value);
}

extern "C" fn body_restitution(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.restitution, DEFAULT_RESTITUTION)
}

extern "C" fn body_set_restitution(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| state.restitution = value.clamp(0.0, 1.0));
}

extern "C" fn body_linear_damping(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.linear_damping, DEFAULT_DAMPING)
}

extern "C" fn body_set_linear_damping(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| state.linear_damping = value.clamp(0.0, 1.0));
}

extern "C" fn body_angular_damping(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.angular_damping, DEFAULT_DAMPING)
}

extern "C" fn body_set_angular_damping(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| state.angular_damping = value.clamp(0.0, 1.0));
}

extern "C" fn body_density(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.density, DEFAULT_DENSITY)
}

extern "C" fn body_set_density(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| {
        state.density = value.max(0.0);
        if !state.is_edge {
            state.mass = (state.area * state.density).max(0.001);
        }
    });
}

extern "C" fn body_mass(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.mass, 0.0)
}

extern "C" fn body_set_mass(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| {
        state.mass = value.max(0.0);
        if state.area > 0.0 {
            state.density = state.mass / state.area;
        }
    });
}

extern "C" fn body_area(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.area, 0.0)
}

extern "C" fn body_velocity(this: Id, _selector: Sel) -> Vector {
    read_body(this, |state| state.velocity, Vector::default())
}

extern "C" fn body_set_velocity(this: Id, _selector: Sel, velocity: Vector) {
    with_body_mut(this, |state| {
        state.velocity = velocity;
        state.resting = false;
    });
}

extern "C" fn body_angular_velocity(this: Id, _selector: Sel) -> f64 {
    read_body(this, |state| state.angular_velocity, 0.0)
}

extern "C" fn body_set_angular_velocity(this: Id, _selector: Sel, value: f64) {
    with_body_mut(this, |state| {
        state.angular_velocity = value;
        state.resting = false;
    });
}

extern "C" fn body_category_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.category_bit_mask, ALL_MASK_BITS)
}

extern "C" fn body_set_category_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| state.category_bit_mask = mask);
}

extern "C" fn body_collision_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.collision_bit_mask, ALL_MASK_BITS)
}

extern "C" fn body_set_collision_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| state.collision_bit_mask = mask);
}

extern "C" fn body_contact_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.contact_test_bit_mask, 0)
}

extern "C" fn body_set_contact_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| state.contact_test_bit_mask = mask);
}

extern "C" fn body_field_mask(this: Id, _selector: Sel) -> u32 {
    read_body(this, |state| state.field_bit_mask, ALL_MASK_BITS)
}

extern "C" fn body_set_field_mask(this: Id, _selector: Sel, mask: u32) {
    with_body_mut(this, |state| state.field_bit_mask = mask);
}

extern "C" fn body_precise(this: Id, _selector: Sel) -> bool {
    read_body(this, |state| state.precise_collision, false)
}

extern "C" fn body_set_precise(this: Id, _selector: Sel, enabled: u8) {
    with_body_mut(this, |state| state.precise_collision = enabled != 0);
}

extern "C" fn body_node(this: Id, _selector: Sel) -> Id {
    read_body(this, |state| state.node, 0)
}

extern "C" fn body_apply_force(this: Id, _selector: Sel, force: Vector) {
    with_body_mut(this, |state| {
        state.force.x += force.x;
        state.force.y += force.y;
        state.resting = false;
    });
}

extern "C" fn body_apply_force_at_point(this: Id, _selector: Sel, force: Vector, _point: Point) {
    body_apply_force(this, 0, force);
}

extern "C" fn body_apply_impulse(this: Id, _selector: Sel, impulse: Vector) {
    with_body_mut(this, |state| {
        if state.dynamic && !state.pinned && state.mass > 0.0 {
            let factor = PIXELS_PER_METER / state.mass;
            state.velocity.x += impulse.x * factor;
            state.velocity.y += impulse.y * factor;
            state.resting = false;
        }
    });
}

extern "C" fn body_apply_impulse_at_point(this: Id, _selector: Sel, impulse: Vector, _point: Point) {
    body_apply_impulse(this, 0, impulse);
}

extern "C" fn body_apply_torque(this: Id, _selector: Sel, torque: f64) {
    with_body_mut(this, |state| {
        state.torque += torque;
        state.resting = false;
    });
}

extern "C" fn body_apply_angular_impulse(this: Id, _selector: Sel, impulse: f64) {
    with_body_mut(this, |state| {
        if state.dynamic && state.allows_rotation && state.mass > 0.0 {
            state.angular_velocity += impulse / state.mass;
            state.resting = false;
        }
    });
}

extern "C" fn body_all_contacted(this: Id, _selector: Sel) -> Id {
    let list = read_body(this, |state| state.contacted_bodies.clone(), Vec::new());
    collections::array_from(&list)
}

extern "C" fn body_copy_with_zone(this: Id, _selector: Sel, _zone: usize) -> Id {
    let copied = read_body(
        this,
        |state| {
            let mut clone = state.clone();
            clone.node = 0;
            clone.contacted_bodies.clear();
            clone
        },
        PhysicsBodyState::from_shape(
            BodyShape::Circle {
                radius: 1.0,
                center: Point::default(),
            },
            false,
        ),
    );
    let instance = runtime::alloc_instance(runtime::class_named("SKPhysicsBody"));
    BODIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(instance, copied);
    instance
}
