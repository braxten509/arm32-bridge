//! `SCNPhysicsWorld`: its settings, moving its bodies on once a frame, and telling the contact delegate.
//!
//! Used by `super::register`, `super::scene`, and `super::scene_view`. Uses `super::world_step`, which moves the bodies,
//! `super::{force_fields, node, node_hierarchy, physics, physics_queries}`, `crate::apple::core_data::collections`,
//! `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `WorldState`, `register`, `step_physics_world`, telling the delegate, and the methods.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use super::force_fields::fields_among;
use super::math::ScnVector3;
use super::node::with_node;
use super::node_hierarchy::collect_subtree_nodes;
use super::physics::{make_contact, ContactState};
use super::physics_queries::{world_contact_between, world_contact_with_body, world_ray_test, world_sweep};
use super::world_step::{self, Around, Bump};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::{note_named, unless_ended};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const DEFAULT_GRAVITY_Y: f32 = -9.8;
/// A longer frame than this counts as this long, so that a pause does not throw everything about.
const LONGEST_FRAME: f64 = 0.1;

static WORLD_TABLE: Mutex<Option<HashMap<Id, WorldState>>> = Mutex::new(None);

#[derive(Clone)]
struct WorldState {
    scene_root: Id,
    gravity: ScnVector3,
    speed: f64,
    contact_delegate: Id,
    behaviors: Vec<Id>,
    active_contacts: HashSet<(Id, Id)>,
}

impl Default for WorldState {
    fn default() -> Self {
        Self {
            scene_root: 0,
            gravity: ScnVector3 {
                x: 0.0,
                y: DEFAULT_GRAVITY_Y,
                z: 0.0,
            },
            speed: 1.0,
            contact_delegate: 0,
            behaviors: Vec::new(),
            active_contacts: HashSet::new(),
        }
    }
}

/// Registers `SCNPhysicsWorld` and its simulation/query Objective-C methods.
pub(super) fn register() {
    let world_class = define_class("SCNPhysicsWorld", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        world_class,
        &[
            ("gravity", world_gravity as usize),
            ("setGravity:", world_set_gravity as usize),
            ("speed", world_speed as usize),
            ("setSpeed:", world_set_speed as usize),
            ("contactDelegate", world_contact_delegate as usize),
            ("setContactDelegate:", world_set_contact_delegate as usize),
            ("addBehavior:", world_add_behavior as usize),
            ("removeBehavior:", world_remove_behavior as usize),
            ("removeAllBehaviors", world_remove_all_behaviors as usize),
            ("allBehaviors", world_all_behaviors as usize),
            ("rayTestWithSegmentFromPoint:toPoint:options:", world_ray_test as usize),
            (
                "contactTestBetweenBody:andBody:options:",
                world_contact_between as usize,
            ),
            ("contactTestWithBody:options:", world_contact_with_body as usize),
            (
                "convexSweepTestWithShape:fromTransform:toTransform:options:",
                world_sweep as usize,
            ),
            ("updateCollisionPairs", world_update_collision_pairs as usize),
        ],
    );
    stored_settings(world_class, &[("timeStep", Setting::Number(1.0 / 60.0))]);
}

/// Associates `world` with its owning scene's `root_node`.
pub fn attach_world_root(world: Id, root_node: Id) {
    with_world_mut(world, |state| {
        state.scene_root = root_node;
    });
}

/// The root node of the scene `world` belongs to, or 0.
pub(super) fn scene_root(world: Id) -> Id {
    with_world(world, |state| state.scene_root)
}

/// What everything in this world falls with.
pub(super) fn gravity_of(world: Id) -> ScnVector3 {
    with_world(world, |state| state.gravity)
}

/// Moves the bodies of `world` on by `delta_seconds` and tells the contact delegate what touched.
pub fn step_physics_world(world: Id, root_node: Id, delta_seconds: f64) {
    if world == 0 || root_node == 0 || delta_seconds.is_nan() || delta_seconds <= 0.0 {
        return;
    }
    let (gravity, speed, behaviors) = with_world_mut(world, |state| {
        state.scene_root = root_node;
        (state.gravity, state.speed, state.behaviors.clone())
    });
    let seconds = (delta_seconds * speed.max(0.0)).min(LONGEST_FRAME);
    if seconds <= 0.0 {
        return;
    }
    let nodes = collect_subtree_nodes(root_node);
    let bodies = nodes
        .iter()
        .map(|&node| (node, with_node(node, |state| state.physics_body)));
    let bodies: Vec<(Id, Id)> = bodies.filter(|(_, body)| *body != 0).collect();
    if bodies.is_empty() {
        return;
    }
    let around = Around {
        gravity,
        fields: &fields_among(root_node),
        behaviors: &behaviors,
        longest: property_get(world, "timeStep").map_or(1.0 / 60.0, f64::from_bits),
    };
    for bumps in world_step::run(world, &bodies, &around, seconds) {
        tell(world, bumps);
    }
}

/// Tells the delegate which bodies began to touch in a step, still do, and no longer do.
fn tell(world: Id, bumps: Vec<Bump>) {
    let (mut began, mut updated) = (Vec::new(), Vec::new());
    let now: HashSet<(Id, Id)> = bumps
        .iter()
        .map(|bump| ordered_pair(bump.nodes.0, bump.nodes.1))
        .collect();
    let (delegate, before) = with_world_mut(world, |state| {
        let before = std::mem::replace(&mut state.active_contacts, now.clone());
        (state.contact_delegate, before)
    });
    if delegate == 0 {
        return;
    }
    for bump in bumps {
        let contact = make_contact(ContactState {
            node_first: bump.nodes.0,
            node_second: bump.nodes.1,
            contact_point: bump.at,
            contact_normal: bump.normal,
            collision_impulse: bump.push,
            penetration_distance: bump.depth,
            ..ContactState::default()
        });
        match before.contains(&ordered_pair(bump.nodes.0, bump.nodes.1)) {
            true => updated.push(contact),
            false => began.push(contact),
        }
    }
    let ended = before.difference(&now).copied().collect();
    dispatch_contact_delegate(world, delegate, began, updated, ended);
}

fn dispatch_contact_delegate(world: Id, delegate: Id, began: Vec<Id>, updated: Vec<Id>, ended: Vec<(Id, Id)>) {
    // The contacts last until the pool drains, for a delegate that holds none of them.
    for &contact in began.iter().chain(updated.iter()) {
        counted::autorelease(contact);
    }
    if runtime::responds(delegate, "physicsWorld:didBeginContact:") {
        for &contact in &began {
            runtime::send(delegate, "physicsWorld:didBeginContact:", &[world, contact]);
        }
    }
    if runtime::responds(delegate, "physicsWorld:didUpdateContact:") {
        for &contact in &updated {
            runtime::send(delegate, "physicsWorld:didUpdateContact:", &[world, contact]);
        }
    }
    if runtime::responds(delegate, "physicsWorld:didEndContact:") {
        for (first, second) in ended {
            let contact = make_contact(ContactState {
                node_first: first,
                node_second: second,
                ..ContactState::default()
            });
            counted::autorelease(contact);
            runtime::send(delegate, "physicsWorld:didEndContact:", &[world, contact]);
        }
    }
}

fn with_world<ResultType>(world: Id, operation: impl FnOnce(&WorldState) -> ResultType) -> ResultType {
    let mut guard = WORLD_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    operation(table.entry(world).or_default())
}

fn with_world_mut<ResultType>(world: Id, operation: impl FnOnce(&mut WorldState) -> ResultType) -> ResultType {
    let mut guard = WORLD_TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = guard.get_or_insert_with(HashMap::new);
    operation(table.entry(world).or_default())
}

fn ordered_pair(first: Id, second: Id) -> (Id, Id) {
    if first <= second {
        (first, second)
    } else {
        (second, first)
    }
}

extern "C" fn world_gravity(this: Id, _: Sel) -> ScnVector3 {
    with_world(this, |state| state.gravity)
}
extern "C" fn world_set_gravity(this: Id, _: Sel, value: ScnVector3) {
    with_world_mut(this, |state| state.gravity = value);
}
extern "C" fn world_speed(this: Id, _: Sel) -> f64 {
    with_world(this, |state| state.speed)
}
extern "C" fn world_set_speed(this: Id, _: Sel, value: f64) {
    with_world_mut(this, |state| state.speed = value);
}
extern "C" fn world_contact_delegate(this: Id, _: Sel) -> Id {
    with_world(this, |state| unless_ended(state.contact_delegate))
}
extern "C" fn world_set_contact_delegate(this: Id, _: Sel, delegate: Id) {
    note_named(delegate);
    with_world_mut(this, |state| state.contact_delegate = delegate);
}
extern "C" fn world_add_behavior(this: Id, _: Sel, behavior: Id) {
    if behavior != 0 {
        counted::keep(behavior);
        with_world_mut(this, |state| state.behaviors.push(behavior));
    }
}
extern "C" fn world_remove_behavior(this: Id, _: Sel, behavior: Id) {
    let removed = with_world_mut(this, |state| {
        let before = state.behaviors.len();
        state.behaviors.retain(|&entry| entry != behavior);
        before - state.behaviors.len()
    });
    for _ in 0..removed {
        counted::release(behavior);
    }
}
extern "C" fn world_remove_all_behaviors(this: Id, _: Sel) {
    let removed = with_world_mut(this, |state| std::mem::take(&mut state.behaviors));
    removed.into_iter().for_each(counted::release);
}
extern "C" fn world_all_behaviors(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&with_world(this, |state| state.behaviors.clone()))
}
extern "C" fn world_update_collision_pairs(_this: Id, _: Sel) {}
