//! `SCNPhysicsVehicle` and its wheels: cars that ride on springs, steer, drive and brake.
//!
//! Used by `super::register` and `super::world_step`, once a step. Uses `super::{body_shapes, joints, math, newer_values,
//! node}`, `super::solid_bodies`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! A wheel is no body: it feels down to the ground along a line, a spring pushes the car up from there, and the ground
//! holds it against slipping sideways.
//!
//! Main parts, in order: the classes, `rides`, `drive`, `finish`, and the methods.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::body_shapes::{narrow, place_and_scale, turn_of, wide};
use super::joints::{held, read, vector_property, write, Keys};
use super::math::{vector3_sub, ScnVector3, ScnVector4, VECTOR3_ZERO};
use super::newer_values::mass_offset_of;
use super::node::{node_local_bounds, node_set_orientation, node_set_position, node_state_snapshot, node_world_matrix};
use super::solid_bodies::{ray, Body, Turn, Vector};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Real, Strong};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "SCNPhysicsVehicleWheel",
        properties: &[
            ("node", Strong),
            ("suspensionStiffness", Real(STIFFNESS)),
            ("suspensionCompression", Real(COMPRESSION)),
            ("suspensionDamping", Real(DAMPING)),
            ("maximumSuspensionTravel", Real(TRAVEL)),
            ("frictionSlip", Real(SLIP)),
            ("maximumSuspensionForce", Real(MOST_FORCE)),
            ("suspensionRestLength", Real(REST)),
            ("radius", Real(1.0)),
        ],
        ..BARE
    },
    Described {
        name: "SCNPhysicsVehicle",
        parent: "SCNPhysicsBehavior",
        properties: &[("chassisBody", Strong), ("wheels", Copied)],
        ..BARE
    },
];

const STIFFNESS: f64 = 2.0;
const COMPRESSION: f64 = 4.4;
const DAMPING: f64 = 2.3;
/// In hundredths of a unit.
const TRAVEL: f64 = 500.0;
const SLIP: f64 = 1.0;
const MOST_FORCE: f64 = 6000.0;
const REST: f64 = 1.6;
/// How much of a wheel's height below the car makes it lean in a bend.
const LEAN: f64 = 0.1;

const CONNECTION: Keys = ["connectionX", "connectionY", "connectionZ"];
const AXLE: Keys = ["axleX", "axleY", "axleZ"];
const STEERING: Keys = ["steeringX", "steeringY", "steeringZ"];

const TO_THE_LEFT: ScnVector3 = ScnVector3 {
    x: -1.0,
    y: 0.0,
    z: 0.0,
};
const DOWN: ScnVector3 = ScnVector3 {
    x: 0.0,
    y: -1.0,
    z: 0.0,
};

pub(super) fn register() {
    describe(CLASSES);
    let wheel = runtime::class_named("SCNPhysicsVehicleWheel");
    class_methods(
        wheel,
        &[
            ("wheelWithNode:", wheel_with_node as usize),
            ("wheelWithNode:connectionPosition:axle:", wheel_with_connection as usize),
        ],
    );
    methods(
        wheel,
        &[
            ("connectionPosition", connection as usize),
            ("setConnectionPosition:", set_connection as usize),
            ("axle", axle as usize),
            ("setAxle:", set_axle as usize),
            ("steeringAxis", steering_axis as usize),
            ("setSteeringAxis:", set_steering_axis as usize),
        ],
    );
    let vehicle = runtime::class_named("SCNPhysicsVehicle");
    class_methods(
        vehicle,
        &[("vehicleWithChassisBody:wheels:", vehicle_with_wheels as usize)],
    );
    methods(
        vehicle,
        &[
            ("speedInKilometersPerHour", speed as usize),
            ("addWheel:", add_wheel as usize),
            ("removeWheel:", remove_wheel as usize),
            ("applyEngineForce:forWheelAtIndex:", engine_force as usize),
            ("setSteeringAngle:forWheelAtIndex:", steering_angle as usize),
            ("applyBrakingForce:forWheelAtIndex:", braking_force as usize),
        ],
    );
}

// ----- What is remembered -----

/// What the game does with a wheel, and how it stands.
#[derive(Clone, Copy, Default)]
struct Turning {
    engine: f64,
    brake: f64,
    steering: f64,
    /// How far it has rolled, in radians, and how fast it rolls.
    rolled: f64,
    rolling: f64,
    /// The turn its node had at first.
    at_first: Option<Turn>,
}

#[derive(Clone, Default)]
struct Driving {
    wheels: Vec<Turning>,
    speed: f64,
}

static DRIVING: Mutex<Option<HashMap<Id, Driving>>> = Mutex::new(None);

fn driving() -> MutexGuard<'static, Option<HashMap<Id, Driving>>> {
    DRIVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn change(vehicle: Id, wheel: isize, work: impl FnOnce(&mut Turning)) {
    let Ok(place) = usize::try_from(wheel) else {
        return;
    };
    if place >= wheels_of(vehicle).len() {
        return;
    }
    let mut driving = driving();
    let wheels = &mut driving
        .get_or_insert_with(HashMap::new)
        .entry(vehicle)
        .or_default()
        .wheels;
    if wheels.len() <= place {
        wheels.resize(place + 1, Turning::default());
    }
    work(&mut wheels[place]);
}

pub(super) fn forget(vehicle: Id) {
    if let Some(driving) = driving().as_mut() {
        driving.remove(&vehicle);
    }
}

fn wheels_of(vehicle: Id) -> Vec<Id> {
    match held(vehicle, "wheels") {
        0 => Vec::new(),
        wheels => collections::array_items(wheels),
    }
}

// ----- Riding -----

struct Wheel {
    node: Id,
    /// Where its spring hangs, and the ways of its spring and axle, seen from the middle of the car's mass.
    hangs: Vector,
    down: Vector,
    axle: Vector,
    /// What it turns around to steer: usually down, but a game may turn it over for the rear wheels.
    steers_around: Vector,
    /// The same, in the space of the car's node.
    hangs_in_node: Vector,
    radius: f64,
    rest: f64,
    travel: f64,
    stiffness: f64,
    compression: f64,
    damping: f64,
    slip: f64,
    most_force: f64,
    /// How long the spring is now.
    length: f64,
    turning: Turning,
}

/// A vehicle whose car is the body at `car`.
pub(super) struct Ride {
    vehicle: Id,
    car: usize,
    wheels: Vec<Wheel>,
    speed: f64,
}

/// The vehicles among the behaviors of a world.
pub(super) fn rides(behaviors: &[Id], nodes: &[(Id, Id)]) -> Vec<Ride> {
    let class = runtime::class_named("SCNPhysicsVehicle");
    let vehicles = behaviors
        .iter()
        .filter(|behavior| runtime::is_kind_of(**behavior, class));
    vehicles.filter_map(|&vehicle| ride(vehicle, nodes)).collect()
}

fn ride(vehicle: Id, nodes: &[(Id, Id)]) -> Option<Ride> {
    let body = held(vehicle, "chassisBody");
    let car = nodes.iter().position(|(_, other)| *other == body && body != 0)?;
    let (_, scale) = place_and_scale(node_world_matrix(nodes[car].0));
    let offset = wide(mass_offset_of(body));
    let known = driving()
        .as_ref()
        .and_then(|driving| driving.get(&vehicle).cloned())
        .unwrap_or_default();
    let wheels = wheels_of(vehicle).into_iter().enumerate();
    let wheels = wheels.map(|(place, wheel)| {
        let real = |key: &'static str, usual: f64| {
            let set = property_get(wheel, key).map(f64::from_bits);
            set.filter(|value| !value.is_nan()).unwrap_or(usual).max(0.0)
        };
        let node = held(wheel, "node");
        let hangs = wide(read(wheel, CONNECTION, default_connection(node)));
        let steers_around = wide(read(wheel, STEERING, DOWN)).unit().unwrap_or(wide(DOWN));
        let mut turning = known.wheels.get(place).copied().unwrap_or_default();
        let first = || turn_of(node_state_snapshot(node).orientation);
        turning.at_first = turning.at_first.or_else(|| (node != 0).then(first));
        Wheel {
            node,
            hangs: hangs.by_parts(scale) - offset,
            down: if steers_around.y > 0.0 {
                -steers_around
            } else {
                steers_around
            },
            steers_around,
            axle: wide(read(wheel, AXLE, TO_THE_LEFT)).unit().unwrap_or_default(),
            hangs_in_node: hangs,
            radius: real("radius", 1.0).max(1e-3),
            rest: real("suspensionRestLength", REST),
            travel: real("maximumSuspensionTravel", TRAVEL) / 100.0,
            stiffness: real("suspensionStiffness", STIFFNESS),
            compression: real("suspensionCompression", COMPRESSION),
            damping: real("suspensionDamping", DAMPING),
            slip: real("frictionSlip", SLIP),
            most_force: real("maximumSuspensionForce", MOST_FORCE),
            length: real("suspensionRestLength", REST),
            turning,
        }
    });
    Some(Ride {
        vehicle,
        car,
        wheels: wheels.collect(),
        speed: 0.0,
    })
}

/// A wheel with nothing said of it hangs where its node is.
fn default_connection(node: Id) -> ScnVector3 {
    node_state_snapshot(node).position
}

/// Where a wheel stands on the ground, and how it may push there.
struct Standing {
    at: Vector,
    /// Sideways and to the front, along the ground.
    side: Vector,
    front: Vector,
    most: f64,
}

/// Lets the springs, engines and brakes push the cars for one step.
pub(super) fn drive(rides: &mut [Ride], bodies: &mut [Body], carries: &dyn Fn(usize, usize) -> bool, seconds: f64) {
    for ride in rides {
        let mut car = bodies[ride.car].clone();
        if car.ease <= 0.0 {
            continue;
        }
        let working = ride.wheels.iter().any(|wheel| wheel.turning.engine != 0.0);
        if working {
            car.quiet = 0.0;
        }
        for wheel in &mut ride.wheels {
            let standing = spring(wheel, &mut car, ride.car, bodies, carries, seconds);
            roll(wheel, &mut car, standing, seconds);
        }
        // The front is where the first wheel would roll to.
        let front = ride
            .wheels
            .first()
            .map_or_else(Vector::default, |wheel| wheel.down.cross(wheel.axle));
        ride.speed = car.speed.dot(car.place.turn.of(front));
        bodies[ride.car] = car;
    }
}

/// Finds the ground below a wheel, and pushes the car up from it.
///
/// `carries` tells whether the car, named first, bumps against another body.
fn spring(
    wheel: &mut Wheel,
    car: &mut Body,
    own: usize,
    bodies: &[Body],
    carries: &dyn Fn(usize, usize) -> bool,
    seconds: f64,
) -> Option<Standing> {
    let from = car.place.out(wheel.hangs);
    let down = car.place.turn.of(wheel.down);
    let reach = wheel.rest + wheel.radius;
    let others = bodies
        .iter()
        .enumerate()
        .filter(|&(place, _)| place != own && carries(own, place));
    let strikes = others.filter_map(|(_, body)| ray(&body.shape, &body.place, from, from + down * reach, true));
    let ground = strikes.min_by(|one, other| one.part.total_cmp(&other.part));
    let Some(ground) = ground else {
        wheel.length = wheel.rest;
        return None;
    };
    let shortest = (wheel.rest - wheel.travel).max(0.0);
    wheel.length = (ground.part * reach - wheel.radius).clamp(shortest, wheel.rest + wheel.travel);
    let arm = ground.at - car.place.at;
    let steepness = -ground.normal.dot(down);
    let (steepness, coming) = match steepness > 0.1 {
        true => (steepness, car.speed_at(arm).dot(ground.normal) / steepness),
        false => (0.1, 0.0),
    };
    let slowing = if coming < 0.0 { wheel.compression } else { wheel.damping };
    let lift = wheel.stiffness * (wheel.rest - wheel.length) / steepness - slowing * coming;
    let force = (lift / car.ease).clamp(0.0, wheel.most_force);
    car.push(arm, ground.normal * (force * seconds));
    let axle = Turn::from_spin(wheel.steers_around * wheel.turning.steering).of(wheel.axle);
    let axle = car.place.turn.of(axle);
    let side = (axle - ground.normal * axle.dot(ground.normal)).unit()?;
    Some(Standing {
        at: arm,
        side,
        // With the usual axle, a car's front is where its z axis is negative.
        front: side.cross(ground.normal),
        most: force * seconds * wheel.slip,
    })
}

/// Holds a wheel against slipping sideways, and drives or brakes it.
fn roll(wheel: &mut Wheel, car: &mut Body, standing: Option<Standing>, seconds: f64) {
    let turning = &mut wheel.turning;
    if let Some(ground) = standing {
        let speed = car.speed_at(ground.at);
        // Where the push acts decides how much the car leans.
        let up = car.place.turn.of(-wheel.down);
        let held_at = ground.at - up * (ground.at.dot(up) * (1.0 - LEAN));
        // What stops the slipping along a way; nothing for a car that can't be pushed that way.
        let stop = |way: Vector| match car.ease_at(ground.at, way) {
            ease if ease > 1e-12 => -speed.dot(way) / ease,
            _ => 0.0,
        };
        let mut side = stop(ground.side);
        let mut front = turning.engine * seconds;
        if turning.engine == 0.0 {
            // Nothing stronger than a brake with no force: the wheel rolls freely.
            let most = turning.brake * seconds;
            front = stop(ground.front).clamp(-most, most);
        }
        let whole = side.hypot(front * 0.5);
        if whole > ground.most {
            let share = ground.most / whole;
            (side, front) = (side * share, front * share);
        }
        car.push(ground.at, ground.front * front);
        car.push(held_at, ground.side * side);
        turning.rolling = car.speed_at(ground.at).dot(ground.front) / wheel.radius;
    } else {
        // In the air it slowly stops.
        turning.rolling *= 0.99_f64.powf(seconds * 60.0);
    }
    turning.rolled = (turning.rolled + turning.rolling * seconds) % std::f64::consts::TAU;
}

/// Puts the wheels' nodes where the wheels are, and remembers how they turn.
pub(super) fn finish(rides: Vec<Ride>) {
    for ride in rides {
        for wheel in ride.wheels.iter().filter(|wheel| wheel.node != 0) {
            let steered = Turn::from_spin(wheel.steers_around * wheel.turning.steering);
            // Rolling to the front turns the wheel's top to the front.
            let rolled = Turn::from_spin(wheel.axle * -wheel.turning.rolled);
            let turn = steered.after(rolled).after(wheel.turning.at_first.unwrap_or_default());
            node_set_position(wheel.node, narrow(wheel.hangs_in_node + wheel.down * wheel.length));
            node_set_orientation(
                wheel.node,
                ScnVector4 {
                    x: turn.way.x as f32,
                    y: turn.way.y as f32,
                    z: turn.way.z as f32,
                    w: turn.w as f32,
                },
            );
        }
        let new = Driving {
            wheels: ride.wheels.iter().map(|wheel| wheel.turning).collect(),
            speed: ride.speed,
        };
        driving().get_or_insert_with(HashMap::new).insert(ride.vehicle, new);
    }
}

// ----- Methods -----

vector_property!(raw_connection, set_connection, CONNECTION, VECTOR3_ZERO);
vector_property!(axle, set_axle, AXLE, TO_THE_LEFT);
vector_property!(steering_axis, set_steering_axis, STEERING, DOWN);

extern "C" fn connection(this: Id, selector: Sel) -> ScnVector3 {
    match property_get(this, CONNECTION[0]) {
        Some(_) => raw_connection(this, selector),
        None => default_connection(held(this, "node")),
    }
}

extern "C" fn wheel_with_node(class: Class, _: Sel, node: Id) -> Id {
    let made = runtime::alloc_instance(class);
    property_set_object(made, "node", node);
    if let Some(bounds) = node_local_bounds(node) {
        let size = vector3_sub(bounds.maximum, bounds.minimum);
        let largest = f64::from(size.x.max(size.y).max(size.z));
        property_set(made, "radius", (largest / 2.0).to_bits());
    }
    counted::autorelease(made)
}

extern "C" fn wheel_with_connection(class: Class, selector: Sel, node: Id, at: ScnVector3, axle: ScnVector3) -> Id {
    let made = wheel_with_node(class, selector, node);
    write(made, CONNECTION, at);
    write(made, AXLE, axle);
    made
}

extern "C" fn vehicle_with_wheels(class: Class, _: Sel, body: Id, wheels: Id) -> Id {
    let made = runtime::alloc_instance(class);
    property_set_object(made, "chassisBody", body);
    set_wheels(made, &collections::array_items(wheels));
    counted::autorelease(made)
}

fn set_wheels(vehicle: Id, wheels: &[Id]) {
    let list = collections::array_from(wheels);
    property_set_object(vehicle, "wheels", list);
    counted::release(list);
}

extern "C" fn speed(this: Id, _: Sel) -> f64 {
    let driving = driving();
    let known = driving.as_ref().and_then(|driving| driving.get(&this));
    // From units a second.
    known.map_or(0.0, |driving| driving.speed * 3.6)
}

extern "C" fn add_wheel(this: Id, _: Sel, wheel: Id) {
    let mut wheels = wheels_of(this);
    wheels.extend((wheel != 0).then_some(wheel));
    set_wheels(this, &wheels);
}

extern "C" fn remove_wheel(this: Id, _: Sel, wheel: Id) {
    let mut wheels = wheels_of(this);
    if let Some(place) = wheels.iter().position(|other| *other == wheel) {
        wheels.remove(place);
        if let Some(driving) = driving().as_mut().and_then(|driving| driving.get_mut(&this)) {
            if place < driving.wheels.len() {
                driving.wheels.remove(place);
            }
        }
    }
    set_wheels(this, &wheels);
}

/// A game's number, or 0 for what isn't one.
fn number(given: f64) -> f64 {
    if given.is_finite() {
        given
    } else {
        0.0
    }
}

extern "C" fn engine_force(this: Id, _: Sel, force: f64, wheel: isize) {
    change(this, wheel, |turning| turning.engine = number(force));
}

/// In radians.
extern "C" fn steering_angle(this: Id, _: Sel, angle: f64, wheel: isize) {
    change(this, wheel, |turning| turning.steering = number(angle));
}

extern "C" fn braking_force(this: Id, _: Sel, force: f64, wheel: isize) {
    change(this, wheel, |turning| turning.brake = force.max(0.0));
}
