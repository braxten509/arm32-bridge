//! `SCNParticleSystem` and `SCNParticlePropertyController`: what a game sets, and reading it for a step.
//!
//! Used by `super::register` and `super::particles`. Uses `super::math`, `crate::apple::core_data::{collections,
//! string}`, `crate::apple::graphics::drawing`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `Settings` and reading them, values over a particle's life, and the vectors.

use std::collections::HashMap;
use std::sync::Mutex;

use super::math::{ScnVector3, ScnVector4, VECTOR3_ZERO};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const UPWARD: ScnVector3 = ScnVector3 { x: 0.0, y: 1.0, z: 0.0 };

/// The names of the values a controller can change over a particle's life.
const VALUES: [(&str, &str); 16] = [
    ("SCNParticlePropertyPosition", "Position"),
    ("SCNParticlePropertyAngle", "Angle"),
    ("SCNParticlePropertyRotationAxis", "RotationAxis"),
    ("SCNParticlePropertyVelocity", "Velocity"),
    ("SCNParticlePropertyAngularVelocity", "AngularVelocity"),
    ("SCNParticlePropertyLife", "Life"),
    ("SCNParticlePropertyColor", "Color"),
    ("SCNParticlePropertyOpacity", "Opacity"),
    ("SCNParticlePropertySize", "Size"),
    ("SCNParticlePropertyFrame", "Frame"),
    ("SCNParticlePropertyFrameRate", "FrameRate"),
    ("SCNParticlePropertyBounce", "Bounce"),
    ("SCNParticlePropertyCharge", "Charge"),
    ("SCNParticlePropertyFriction", "Friction"),
    ("SCNParticlePropertyContactPoint", "ContactPoint"),
    ("SCNParticlePropertyContactNormal", "ContactNormal"),
];

const CLASSES: &[Described] = &[
    Described {
        name: "SCNParticleSystem",
        properties: &[
            ("emissionDuration", Real(1.0)),
            ("emissionDurationVariation", Real(0.0)),
            ("idleDuration", Real(0.0)),
            ("idleDurationVariation", Real(0.0)),
            ("loops", Flag(true)),
            ("birthRate", Real(0.0)),
            ("birthRateVariation", Real(0.0)),
            ("warmupDuration", Real(0.0)),
            ("emitterShape", Strong),
            ("birthLocation", Whole(0)),
            ("birthDirection", Whole(0)),
            ("spreadingAngle", Real(0.0)),
            ("local", Flag(false)),
            ("particleAngle", Real(0.0)),
            ("particleAngleVariation", Real(0.0)),
            ("particleVelocity", Real(0.0)),
            ("particleVelocityVariation", Real(0.0)),
            ("particleAngularVelocity", Real(0.0)),
            ("particleAngularVelocityVariation", Real(0.0)),
            ("particleLifeSpan", Real(1.0)),
            ("particleLifeSpanVariation", Real(0.0)),
            ("systemSpawnedOnDying", Strong),
            ("systemSpawnedOnCollision", Strong),
            ("systemSpawnedOnLiving", Strong),
            ("particleImage", Strong),
            ("imageSequenceColumnCount", Whole(1)),
            ("imageSequenceRowCount", Whole(1)),
            ("imageSequenceInitialFrame", Real(0.0)),
            ("imageSequenceInitialFrameVariation", Real(0.0)),
            ("imageSequenceFrameRate", Real(0.0)),
            ("imageSequenceFrameRateVariation", Real(0.0)),
            ("imageSequenceAnimationMode", Whole(0)),
            ("particleColor", Strong),
            ("particleSize", Real(1.0)),
            ("particleSizeVariation", Real(0.0)),
            ("particleIntensity", Real(1.0)),
            ("particleIntensityVariation", Real(0.0)),
            ("blendMode", Whole(0)),
            ("blackPassEnabled", Flag(false)),
            ("orientationMode", Whole(0)),
            ("sortingMode", Whole(0)),
            ("lightingEnabled", Flag(false)),
            ("affectedByGravity", Flag(false)),
            ("affectedByPhysicsFields", Flag(false)),
            ("colliderNodes", Copied),
            ("particleDiesOnCollision", Flag(false)),
            ("particleMass", Real(1.0)),
            ("particleMassVariation", Real(0.0)),
            ("particleBounce", Real(0.7)),
            ("particleBounceVariation", Real(0.0)),
            ("particleFriction", Real(1.0)),
            ("particleFrictionVariation", Real(0.0)),
            ("particleCharge", Real(0.0)),
            ("particleChargeVariation", Real(0.0)),
            ("dampingFactor", Real(0.0)),
            ("speedFactor", Real(1.0)),
            ("stretchFactor", Real(0.0)),
            ("fresnelExponent", Real(1.0)),
            ("writesToDepthBuffer", Flag(false)),
            ("propertyControllers", Copied),
        ],
        of_class: &[("particleSystem", Make(&[]))],
        ..BARE
    },
    Described {
        name: "SCNParticlePropertyController",
        properties: &[
            ("animation", Strong),
            ("inputMode", Whole(0)),
            ("inputScale", Real(1.0)),
            ("inputBias", Real(0.0)),
            ("inputOrigin", Strong),
            ("inputProperty", Copied),
        ],
        of_class: &[("controllerWithAnimation:", Make(&["animation"]))],
        ..BARE
    },
];

pub(super) fn register(registry: &mut Registry) {
    describe(CLASSES);
    for (symbol, value) in VALUES {
        registry.data(symbol, leak(string::make(value)));
    }
    methods(
        runtime::class_named("SCNParticleSystem"),
        &[
            ("emittingDirection", direction as usize),
            ("setEmittingDirection:", set_direction as usize),
            ("acceleration", acceleration as usize),
            ("setAcceleration:", set_acceleration as usize),
            ("particleColorVariation", color_variation as usize),
            ("setParticleColorVariation:", set_color_variation as usize),
        ],
    );
}

// ----- Reading them -----

/// The settings that a step of a system reads.
pub(super) struct Settings {
    pub(super) emission: (f64, f64),
    pub(super) idle: (f64, f64),
    pub(super) loops: bool,
    pub(super) rate: (f64, f64),
    pub(super) shape: Id,
    pub(super) location: isize,
    pub(super) way: isize,
    pub(super) spread: f64,
    pub(super) direction: ScnVector3,
    pub(super) acceleration: ScnVector3,
    pub(super) falls: bool,
    pub(super) local: bool,
    pub(super) angle: (f64, f64),
    pub(super) velocity: (f64, f64),
    pub(super) spin: (f64, f64),
    pub(super) life: (f64, f64),
    pub(super) size: (f64, f64),
    pub(super) color: [f32; 4],
    pub(super) color_variation: ScnVector4,
    pub(super) first_frame: (f64, f64),
    pub(super) frame_rate: (f64, f64),
    pub(super) damping: f64,
    pub(super) speed: f64,
    pub(super) bounce: (f64, f64),
    pub(super) friction: (f64, f64),
    pub(super) mass: (f64, f64),
    pub(super) charge: (f64, f64),
    pub(super) feels_fields: bool,
    /// A list of nodes.
    pub(super) colliders: Id,
    pub(super) dies_there: bool,
    /// The systems that begin where a particle dies, bumps into something, and all along its way.
    pub(super) after: Id,
    pub(super) at_bumps: Id,
    pub(super) along: Id,
}

/// Keeps referenced Objective-C objects from `Settings` alive for one frame step.
pub(super) struct HeldSettings([Id; 5]);

impl Drop for HeldSettings {
    fn drop(&mut self) {
        for object in self.0 {
            if object != 0 {
                counted::release(object);
            }
        }
    }
}

impl Settings {
    /// Retains all external Objective-C objects referenced by these settings until the returned guard is dropped.
    pub(super) fn hold(&self) -> HeldSettings {
        let objects = [self.shape, self.colliders, self.after, self.at_bumps, self.along];
        for object in objects {
            if object != 0 {
                counted::retain(object);
            }
        }
        HeldSettings(objects)
    }
}

pub(super) fn real(system: Id, key: &'static str, usual: f64) -> f64 {
    property_get(system, key).map_or(usual, f64::from_bits)
}

pub(super) fn whole(system: Id, key: &'static str, usual: isize) -> isize {
    property_get(system, key).map_or(usual, |value| value as isize)
}

pub(super) fn held(system: Id, key: &'static str) -> Id {
    property_get(system, key).unwrap_or(0) as Id
}

pub(super) fn settings_of(system: Id) -> Settings {
    let vectors = vectors_of(system);
    let varied = |key, usual, by| (real(system, key, usual), real(system, by, 0.0));
    let flag = |key, usual: bool| property_get(system, key).map_or(usual, |value| value != 0);
    let color = drawing::color_rgba(held(system, "particleColor")).unwrap_or([1.0; 4]);
    Settings {
        emission: varied("emissionDuration", 1.0, "emissionDurationVariation"),
        idle: varied("idleDuration", 0.0, "idleDurationVariation"),
        loops: flag("loops", true),
        rate: varied("birthRate", 0.0, "birthRateVariation"),
        shape: held(system, "emitterShape"),
        location: whole(system, "birthLocation", 0),
        way: whole(system, "birthDirection", 0),
        spread: real(system, "spreadingAngle", 0.0).to_radians(),
        direction: vectors.direction,
        acceleration: vectors.acceleration,
        falls: flag("affectedByGravity", false),
        local: flag("local", false),
        angle: varied("particleAngle", 0.0, "particleAngleVariation"),
        velocity: varied("particleVelocity", 0.0, "particleVelocityVariation"),
        spin: varied("particleAngularVelocity", 0.0, "particleAngularVelocityVariation"),
        life: varied("particleLifeSpan", 1.0, "particleLifeSpanVariation"),
        size: varied("particleSize", 1.0, "particleSizeVariation"),
        color: color.map(|part| part as f32),
        color_variation: vectors.color,
        first_frame: varied("imageSequenceInitialFrame", 0.0, "imageSequenceInitialFrameVariation"),
        frame_rate: varied("imageSequenceFrameRate", 0.0, "imageSequenceFrameRateVariation"),
        damping: real(system, "dampingFactor", 0.0),
        speed: real(system, "speedFactor", 1.0),
        bounce: varied("particleBounce", 0.7, "particleBounceVariation"),
        friction: varied("particleFriction", 1.0, "particleFrictionVariation"),
        mass: varied("particleMass", 1.0, "particleMassVariation"),
        charge: varied("particleCharge", 0.0, "particleChargeVariation"),
        feels_fields: flag("affectedByPhysicsFields", false),
        colliders: held(system, "colliderNodes"),
        dies_there: flag("particleDiesOnCollision", false),
        after: held(system, "systemSpawnedOnDying"),
        at_bumps: held(system, "systemSpawnedOnCollision"),
        along: held(system, "systemSpawnedOnLiving"),
    }
}

// ----- Values over a particle's life -----

/// What an animation says of a value from the beginning (0) of a life to its end (1).
#[derive(Default)]
pub(super) struct Course(Vec<(f64, [f64; 4])>);

impl Course {
    pub(super) fn at(&self, part: f64) -> Option<[f64; 4]> {
        let first = self.0.first()?;
        let next = self.0.iter().position(|(time, _)| *time > part);
        let (from, to) = match next {
            None => return self.0.last().map(|(_, value)| *value),
            Some(0) => return Some(first.1),
            Some(next) => (self.0[next - 1], self.0[next]),
        };
        let along = (part - from.0) / (to.0 - from.0).max(1e-9);
        Some([0, 1, 2, 3].map(|index| from.1[index] + (to.1[index] - from.1[index]) * along))
    }
}

/// The controllers of a system for a particle's opacity, size and color.
#[derive(Default)]
pub(super) struct Courses {
    pub(super) opacity: Course,
    pub(super) size: Course,
    pub(super) color: Course,
}

pub(super) fn courses_of(system: Id) -> Courses {
    let list = held(system, "propertyControllers");
    if list == 0 {
        return Courses::default();
    }
    let course = |name: &str| {
        course_of(collections::dictionary_get(
            list,
            counted::autorelease(string::make(name)),
        ))
    };
    Courses {
        opacity: course("Opacity"),
        size: course("Size"),
        color: course("Color"),
    }
}

fn course_of(controller: Id) -> Course {
    let animation = if controller == 0 {
        0
    } else {
        held(controller, "animation")
    };
    if animation == 0 {
        return Course::default();
    }
    let ask = |name: &str| match runtime::responds(animation, name) {
        true => runtime::send(animation, name, &[]),
        false => 0,
    };
    let values = collections::array_items(ask("values"));
    if values.is_empty() {
        let ends = [ask("fromValue"), ask("toValue")];
        let ends = ends.into_iter().zip([0.0, 1.0]).filter(|(value, _)| *value != 0);
        return Course(ends.map(|(value, time)| (time, parts_of(value))).collect());
    }
    let times = collections::array_items(ask("keyTimes"));
    let last = (values.len() - 1).max(1) as f64;
    let frames = values.into_iter().enumerate().map(|(place, value)| {
        let time = times.get(place).map(|time| collections::number_as_f64(*time));
        (time.unwrap_or(place as f64 / last), parts_of(value))
    });
    Course(frames.collect())
}

/// A number or a color.
fn parts_of(value: Id) -> [f64; 4] {
    if collections::is_number(value) {
        return [collections::number_as_f64(value); 4];
    }
    drawing::rgba_if_color(value).unwrap_or([1.0; 4])
}

// ----- Vectors -----

#[derive(Clone, Copy)]
struct Vectors {
    direction: ScnVector3,
    acceleration: ScnVector3,
    color: ScnVector4,
}

const USUAL: Vectors = Vectors {
    direction: UPWARD,
    acceleration: VECTOR3_ZERO,
    color: ScnVector4 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 0.0,
    },
};

static VECTORS: Mutex<Option<HashMap<Id, Vectors>>> = Mutex::new(None);

fn vectors_of(system: Id) -> Vectors {
    let all = VECTORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    all.as_ref().and_then(|all| all.get(&system).copied()).unwrap_or(USUAL)
}

fn change(system: Id, work: impl FnOnce(&mut Vectors)) {
    let mut all = VECTORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(all.get_or_insert_with(HashMap::new).entry(system).or_insert(USUAL));
}

pub(super) fn forget(object: Id) {
    if let Some(all) = VECTORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        all.remove(&object);
    }
}

extern "C" fn direction(this: Id, _: Sel) -> ScnVector3 {
    vectors_of(this).direction
}

extern "C" fn set_direction(this: Id, _: Sel, way: ScnVector3) {
    change(this, |vectors| vectors.direction = way);
}

extern "C" fn acceleration(this: Id, _: Sel) -> ScnVector3 {
    vectors_of(this).acceleration
}

extern "C" fn set_acceleration(this: Id, _: Sel, pull: ScnVector3) {
    change(this, |vectors| vectors.acceleration = pull);
}

extern "C" fn color_variation(this: Id, _: Sel) -> ScnVector4 {
    vectors_of(this).color
}

extern "C" fn set_color_variation(this: Id, _: Sel, variation: ScnVector4) {
    vary_color(this, variation);
}

pub(super) fn vary_color(system: Id, variation: ScnVector4) {
    change(system, |vectors| vectors.color = variation);
}
