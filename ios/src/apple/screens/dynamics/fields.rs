//! `UIFieldBehavior`: fields that pull, slow, whirl or shake the screen elements in their reach.
//!
//! Used by `super::{behaviors, world, animator}`. Uses `super::{behaviors, regions}`,
//! `graphics::sprite_kit`, `shared`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! Main parts, in order: the kinds and `Field`, what a field does, `register`, the makers, and properties.
//!
//! The kinds act as SpriteKit's fields of the same names do: a strength of 1 is one metre a second
//! faster in a second, or that for each kilogram.

use super::behaviors::{add_item_methods, change, read, Kind};
use super::{regions, sound, sound_point};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::sprite_kit::{Vector, PIXELS_PER_METER};
use crate::apple::shared::noise_field::plane_swirl_at;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// Points in a metre.
const POINTS: f64 = PIXELS_PER_METER;
const BLOCK: &str = "fieldBlock";

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Way {
    #[default]
    Drag,
    Vortex,
    RadialGravity,
    LinearGravity,
    Velocity,
    Noise,
    Turbulence,
    Spring,
    Electric,
    Magnetic,
    /// The program's own block says.
    Asked,
}

/// A field's settings. Places are in points; directions in metres, as the world counts.
#[derive(Clone)]
pub(super) struct Field {
    way: Way,
    pub(super) strength: f64,
    falloff: f64,
    least_radius: f64,
    position: Point,
    direction: Point,
    smoothness: f64,
    animation_speed: f64,
    pub(super) region: Id,
    /// What the program's block said for each item this frame.
    pub(super) said: Vec<(Id, Vector)>,
}

impl Default for Field {
    fn default() -> Field {
        Field {
            way: Way::Drag,
            strength: 1.0,
            falloff: 0.0,
            least_radius: 0.000_001 * POINTS,
            position: Point::default(),
            direction: Point::default(),
            smoothness: 0.0,
            animation_speed: 0.0,
            region: 0,
            said: Vec::new(),
        }
    }
}

/// What a field has to know of an element, in metres.
pub(super) struct Pulled {
    pub(super) item: Id,
    pub(super) at: Vector,
    pub(super) velocity: Vector,
    pub(super) mass: f64,
    pub(super) charge: f64,
    /// How long the pull lasts: the length of a small step.
    pub(super) seconds: f64,
}

impl Field {
    /// How much faster the element gets in a second.
    pub(super) fn pull(&self, body: &Pulled, time: f64) -> Vector {
        let none = Vector::default();
        let centre = Vector {
            x: self.position.x / POINTS,
            y: self.position.y / POINTS,
        };
        let out = body.at - centre;
        let reach = Point {
            x: out.x * POINTS,
            y: out.y * POINTS,
        };
        if !regions::holds(self.region, reach) {
            return none;
        }
        if !(body.at.x.is_finite() && body.at.y.is_finite()) {
            return none;
        }
        let far = out.x.hypot(out.y);
        let unit = if far > 0.0 { out * (1.0 / far) } else { none };
        let strength = if !self.strength.is_finite() || self.strength == 0.0 {
            0.0
        } else if self.falloff == 0.0 {
            self.strength
        } else {
            self.strength * far.max(self.least_radius / POINTS).powf(-self.falloff)
        };
        let lighter = if body.mass > 0.0 { 1.0 / body.mass } else { 0.0 };
        let velocity = body.velocity;
        let speed = velocity.x.hypot(velocity.y);
        let direction = Vector {
            x: self.direction.x,
            y: self.direction.y,
        };
        let swirl = || {
            let (force_x, force_y) = plane_swirl_at(out.x, out.y, self.smoothness, time * self.animation_speed);
            Vector { x: force_x, y: force_y }
        };
        match self.way {
            Way::Drag => velocity * -(strength * speed * lighter).min(1.0 / body.seconds),
            Way::Vortex => Vector { x: -unit.y, y: unit.x } * (strength * lighter * lighter),
            Way::RadialGravity => unit * -strength,
            Way::LinearGravity => direction * strength,
            Way::Velocity => (direction - velocity) * (1.0 / body.seconds),
            Way::Noise => {
                if strength == 0.0 {
                    none
                } else {
                    swirl() * (strength * lighter)
                }
            }
            Way::Turbulence => {
                if strength == 0.0 || speed == 0.0 {
                    none
                } else {
                    swirl() * (strength * speed * speed)
                }
            }
            Way::Spring => unit * (-strength * far * lighter),
            Way::Electric => unit * (strength * body.charge * lighter),
            Way::Magnetic => {
                Vector {
                    x: velocity.y,
                    y: -velocity.x,
                } * (strength * body.charge * lighter)
            }
            Way::Asked => {
                let said = self.said.iter().find(|(item, _)| *item == body.item);
                said.map_or(none, |(_, force)| *force * (self.strength * lighter))
            }
        }
    }

    pub(super) fn is_asked(&self) -> bool {
        self.way == Way::Asked
    }
}

/// Asks the program's block what force it wants on an element.
pub(super) fn ask_block(behavior: Id, body: &Pulled) -> Vector {
    let block = crate::apple::shared::handler_blocks::copy_for_call(behavior, BLOCK);
    if block == 0 {
        return Vector::default();
    }
    let header = block as *const BlockHeader;
    // `CGVector (^)(UIFieldBehavior *, CGPoint, CGVector, CGFloat, CGFloat, NSTimeInterval)`.
    let invoke: extern "C" fn(usize, Id, Point, Point, f64, f64, f64) -> Point =
        unsafe { std::mem::transmute((*header).invoke) };
    let position = Point {
        x: body.at.x * POINTS,
        y: body.at.y * POINTS,
    };
    let velocity = Point {
        x: body.velocity.x * POINTS,
        y: body.velocity.y * POINTS,
    };
    let force = invoke(
        block,
        behavior,
        position,
        velocity,
        body.mass,
        body.charge,
        body.seconds,
    );
    crate::apple::shared::handler_blocks::release(block);
    let force = sound_point(force);
    Vector { x: force.x, y: force.y }
}

pub(super) fn register() {
    let class = define_class("UIFieldBehavior", "UIDynamicBehavior", super::INSTANCE_SIZE);
    add_item_methods(class);
    class_methods(
        class,
        &[
            ("dragField", drag as usize),
            ("vortexField", vortex as usize),
            ("radialGravityFieldWithPosition:", radial as usize),
            ("linearGravityFieldWithVector:", linear as usize),
            ("velocityFieldWithVector:", velocity as usize),
            ("noiseFieldWithSmoothness:animationSpeed:", noise as usize),
            ("turbulenceFieldWithSmoothness:animationSpeed:", turbulence as usize),
            ("springField", spring as usize),
            ("electricField", electric as usize),
            ("magneticField", magnetic as usize),
            ("fieldWithEvaluationBlock:", evaluated as usize),
        ],
    );
    methods(
        class,
        &[
            ("position", position as usize),
            ("setPosition:", set_position as usize),
            ("region", region as usize),
            ("setRegion:", set_region as usize),
            ("strength", strength as usize),
            ("setStrength:", set_strength as usize),
            ("falloff", falloff as usize),
            ("setFalloff:", set_falloff as usize),
            ("minimumRadius", least_radius as usize),
            ("setMinimumRadius:", set_least_radius as usize),
            ("direction", direction as usize),
            ("setDirection:", set_direction as usize),
            ("smoothness", smoothness as usize),
            ("setSmoothness:", set_smoothness as usize),
            ("animationSpeed", animation_speed as usize),
            ("setAnimationSpeed:", set_animation_speed as usize),
        ],
    );
}

// ----- The makers -----

fn made(class: Class, way: Way, set: impl FnOnce(&mut Field)) -> Id {
    let behavior = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    change_field(behavior, |field| {
        field.way = way;
        set(field);
    });
    runtime::send(behavior, "autorelease", &[])
}

extern "C" fn drag(class: Class, _: Sel) -> Id {
    made(class, Way::Drag, |_| {})
}

extern "C" fn vortex(class: Class, _: Sel) -> Id {
    made(class, Way::Vortex, |_| {})
}

extern "C" fn radial(class: Class, _: Sel, at: Point) -> Id {
    made(class, Way::RadialGravity, |field| field.position = sound_point(at))
}

extern "C" fn linear(class: Class, _: Sel, vector: Point) -> Id {
    made(class, Way::LinearGravity, |field| field.direction = sound_point(vector))
}

extern "C" fn velocity(class: Class, _: Sel, vector: Point) -> Id {
    made(class, Way::Velocity, |field| field.direction = sound_point(vector))
}

fn changing(class: Class, way: Way, smoothness: f64, speed: f64) -> Id {
    made(class, way, |field| {
        field.smoothness = sound(smoothness);
        field.animation_speed = sound(speed);
    })
}

extern "C" fn noise(class: Class, _: Sel, smoothness: f64, speed: f64) -> Id {
    changing(class, Way::Noise, smoothness, speed)
}

extern "C" fn turbulence(class: Class, _: Sel, smoothness: f64, speed: f64) -> Id {
    changing(class, Way::Turbulence, smoothness, speed)
}

extern "C" fn spring(class: Class, _: Sel) -> Id {
    made(class, Way::Spring, |_| {})
}

extern "C" fn electric(class: Class, _: Sel) -> Id {
    made(class, Way::Electric, |_| {})
}

extern "C" fn magnetic(class: Class, _: Sel) -> Id {
    made(class, Way::Magnetic, |_| {})
}

extern "C" fn evaluated(class: Class, _: Sel, block: usize) -> Id {
    let behavior = made(class, Way::Asked, |_| {});
    crate::apple::shared::handler_blocks::set(behavior, BLOCK, block);
    behavior
}

// ----- Properties -----

fn field(behavior: Id) -> Field {
    read(behavior, |state| match &state.kind {
        Kind::Field(field) => field.clone(),
        _ => Field::default(),
    })
}

fn change_field(behavior: Id, action: impl FnOnce(&mut Field)) {
    change(behavior, |state| {
        if let Kind::Field(field) = &mut state.kind {
            action(field);
        }
    });
}

extern "C" fn position(this: Id, _: Sel) -> Point {
    field(this).position
}

extern "C" fn set_position(this: Id, _: Sel, value: Point) {
    change_field(this, |field| field.position = sound_point(value));
}

extern "C" fn direction(this: Id, _: Sel) -> Point {
    field(this).direction
}

extern "C" fn set_direction(this: Id, _: Sel, value: Point) {
    change_field(this, |field| field.direction = sound_point(value));
}

extern "C" fn region(this: Id, _: Sel) -> Id {
    let current = field(this).region;
    if current != 0 {
        return current;
    }
    let infinite = runtime::send(runtime::class_named("UIRegion"), "infiniteRegion", &[]);
    if infinite != 0 {
        set_region(this, 0, infinite);
    }
    infinite
}

extern "C" fn set_region(this: Id, _: Sel, value: Id) {
    let old = field(this).region;
    runtime::send(value, "retain", &[]);
    change_field(this, |field| field.region = value);
    runtime::send(old, "release", &[]);
}

macro_rules! number {
    ($get:ident, $set:ident, $member:ident) => {
        extern "C" fn $get(this: Id, _: Sel) -> f64 {
            field(this).$member
        }

        extern "C" fn $set(this: Id, _: Sel, value: f64) {
            change_field(this, |field| field.$member = sound(value));
        }
    };
}

number!(strength, set_strength, strength);
number!(falloff, set_falloff, falloff);
number!(least_radius, set_least_radius, least_radius);
number!(smoothness, set_smoothness, smoothness);
number!(animation_speed, set_animation_speed, animation_speed);
