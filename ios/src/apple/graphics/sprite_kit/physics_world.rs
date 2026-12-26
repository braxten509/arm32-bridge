//! `SKPhysicsWorld` and `SKPhysicsContact` classes.
//!
//! Used by `sprite_kit::register`, `scene` (`create_world`), `physics_engine` (creating contacts
//! and reading world gravity/delegate), and `physics_queries`.
//!
//! Uses `super::{physics_engine, physics_joints, physics_queries, state}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: world/contact state structs, global tables, public creation and
//! cleanup helpers, `register`, and Objective-C methods for worlds and contacts.

use std::collections::HashMap;
use std::sync::Mutex;

use super::state::DEFAULT_GRAVITY_Y;
use super::{physics_engine, physics_joints, physics_queries};
use super::{Vector, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::{note_named, unless_ended};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Stored state for an `SKPhysicsWorld`.
#[derive(Clone)]
pub(super) struct PhysicsWorldState {
    pub(super) scene: Id,
    pub(super) gravity: Vector,
    pub(super) speed: f64,
    pub(super) contact_delegate: Id,
    pub(super) joints: Vec<Id>,
}

/// Stored state for an `SKPhysicsContact`.
#[derive(Clone, Copy)]
pub(super) struct PhysicsContactState {
    pub(super) body_first: Id,
    pub(super) body_second: Id,
    pub(super) contact_point: Point,
    pub(super) contact_normal: Vector,
    pub(super) collision_impulse: f64,
}

pub(super) static WORLDS: Mutex<Option<HashMap<Id, PhysicsWorldState>>> = Mutex::new(None);
static CONTACTS: Mutex<Option<HashMap<Id, PhysicsContactState>>> = Mutex::new(None);

/// Creates a fresh `SKPhysicsWorld` owned by `scene`.
pub(super) fn create_world(scene: Id) -> Id {
    let world = runtime::alloc_instance(runtime::class_named("SKPhysicsWorld"));
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            world,
            PhysicsWorldState {
                scene,
                gravity: Vector {
                    x: 0.0,
                    y: DEFAULT_GRAVITY_Y,
                },
                speed: 1.0,
                contact_delegate: 0,
                joints: Vec::new(),
            },
        );
    world
}

/// Allocates a populated `SKPhysicsContact` instance for delegate notifications.
pub(super) fn make_contact(state: PhysicsContactState) -> Id {
    let contact = runtime::alloc_instance(runtime::class_named("SKPhysicsContact"));
    counted::track_and_free(contact, end_contact);
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(contact, state);
    contact
}

/// Ends a contact nobody holds any more: games get one for every touch.
fn end_contact(contact: Id) {
    if let Some(map) = CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&contact);
    }
}

/// Removes `object` from world, contact, and joint tables on deallocation.
pub(super) fn cleanup_world(object: Id) {
    if let Some(map) = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        map.remove(&object);
    }
    if let Some(map) = CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        map.remove(&object);
    }
    physics_joints::cleanup_joint(object);
    physics_engine::forget_world(object);
}

/// Registers `SKPhysicsWorld`, `SKPhysicsContact`, and all `SKPhysicsJoint*` classes.
pub(super) fn register() {
    let world_class = define_class("SKPhysicsWorld", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        world_class,
        &[
            ("gravity", world_gravity as usize),
            ("setGravity:", world_set_gravity as usize),
            ("speed", world_speed as usize),
            ("setSpeed:", world_set_speed as usize),
            ("contactDelegate", world_contact_delegate as usize),
            ("setContactDelegate:", world_set_contact_delegate as usize),
            ("addJoint:", world_add_joint as usize),
            ("removeJoint:", world_remove_joint as usize),
            ("removeAllJoints", world_remove_all_joints as usize),
            ("bodyAtPoint:", physics_queries::world_body_at_point as usize),
            ("bodyInRect:", physics_queries::world_body_in_rect as usize),
            (
                "enumerateBodiesAtPoint:usingBlock:",
                physics_queries::world_enumerate_point as usize,
            ),
            (
                "enumerateBodiesInRect:usingBlock:",
                physics_queries::world_enumerate_rect as usize,
            ),
            ("bodyAlongRayStart:end:", physics_queries::world_body_along_ray as usize),
            (
                "enumerateBodiesAlongRayStart:end:usingBlock:",
                physics_queries::world_enumerate_ray as usize,
            ),
        ],
    );

    let contact_class = define_class("SKPhysicsContact", "NSObject", OBJECT_INSTANCE_SIZE);
    counted::count_class(contact_class);
    methods(
        contact_class,
        &[
            ("bodyA", contact_body_first as usize),
            ("bodyB", contact_body_second as usize),
            ("contactPoint", contact_point as usize),
            ("contactNormal", contact_normal as usize),
            ("collisionImpulse", contact_collision_impulse as usize),
        ],
    );

    physics_joints::register_joints();
}

extern "C" fn world_gravity(this: Id, _selector: Sel) -> Vector {
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(
            Vector {
                x: 0.0,
                y: DEFAULT_GRAVITY_Y,
            },
            |world| world.gravity,
        )
}

extern "C" fn world_set_gravity(this: Id, _selector: Sel, gravity: Vector) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.gravity = gravity;
    }
}

extern "C" fn world_speed(this: Id, _selector: Sel) -> f64 {
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(1.0, |world| world.speed)
}

extern "C" fn world_set_speed(this: Id, _selector: Sel, speed: f64) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.speed = speed.max(0.0);
    }
}

extern "C" fn world_contact_delegate(this: Id, _selector: Sel) -> Id {
    WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |world| unless_ended(world.contact_delegate))
}

extern "C" fn world_set_contact_delegate(this: Id, _selector: Sel, delegate: Id) {
    note_named(delegate);
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&this)) {
        world.contact_delegate = delegate;
    }
}

fn change_joints(world: Id, change: impl FnOnce(&mut Vec<Id>)) {
    let mut guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(world) = guard.as_mut().and_then(|map| map.get_mut(&world)) {
        change(&mut world.joints);
    }
}

pub(super) fn scene_of(world: Id) -> Id {
    let guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&world))
        .map_or(0, |state| state.scene)
}

/// The joints of every world that hold a body.
pub(super) fn joints_of(body: Id) -> Vec<Id> {
    let guard = WORLDS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = guard
        .iter()
        .flat_map(|map| map.values())
        .flat_map(|world| &world.joints);
    all.copied()
        .filter(|joint| physics_joints::joins(*joint, body))
        .collect()
}

/// Holds the joint's bodies as they are now. The world keeps the joint until it is removed.
extern "C" fn world_add_joint(this: Id, _selector: Sel, joint: Id) {
    if joint == 0 {
        return;
    }
    let mut added = false;
    change_joints(this, |joints| {
        added = !joints.contains(&joint);
        if added {
            joints.push(joint);
        }
    });
    if added {
        counted::retain(joint);
        physics_joints::hold_bodies(joint);
    }
}

extern "C" fn world_remove_joint(this: Id, _selector: Sel, joint: Id) {
    let mut removed = false;
    change_joints(this, |joints| {
        removed = joints.contains(&joint);
        joints.retain(|&item| item != joint);
    });
    if removed {
        physics_joints::wake_bodies(joint);
        counted::release(joint);
    }
}

extern "C" fn world_remove_all_joints(this: Id, _selector: Sel) {
    let mut removed = Vec::new();
    change_joints(this, |joints| removed = std::mem::take(joints));
    for joint in removed {
        physics_joints::wake_bodies(joint);
        counted::release(joint);
    }
}

extern "C" fn contact_body_first(this: Id, _selector: Sel) -> Id {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |contact| contact.body_first)
}

extern "C" fn contact_body_second(this: Id, _selector: Sel) -> Id {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0, |contact| contact.body_second)
}

extern "C" fn contact_point(this: Id, _selector: Sel) -> Point {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or_else(Point::default, |contact| contact.contact_point)
}

extern "C" fn contact_normal(this: Id, _selector: Sel) -> Vector {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or_else(Vector::default, |contact| contact.contact_normal)
}

extern "C" fn contact_collision_impulse(this: Id, _selector: Sel) -> f64 {
    CONTACTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&this))
        .map_or(0.0, |contact| contact.collision_impulse)
}
