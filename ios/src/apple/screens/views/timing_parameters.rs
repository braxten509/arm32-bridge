//! `UICubicTimingParameters` and `UISpringTimingParameters`: how an animator's changes gather and lose speed.
//!
//! Used by `super::register` and `super::property_animator` (`Pace`). Uses `super::animations`,
//! `crate::apple::graphics::{animation, geometry}`, `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Pace`, `register`, `pace_of`, and the methods of both classes.

use super::animations::view_curve;
use crate::apple::graphics::animation::{Curve, Spring};
use crate::apple::graphics::geometry::Point;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const CURVE_POINTS: [&str; 4] = ["curveX1", "curveY1", "curveX2", "curveY2"];
const NAMED_CURVE: &str = "animationCurve";
const RATIO: &str = "dampingRatio";
const VELOCITY: [&str; 2] = ["velocityX", "velocityY"];
const WEIGHT: [&str; 3] = ["springMass", "springStiffness", "springDamping"];
/// `UITimingCurveType`.
const BUILT_IN: isize = 0;
const CUBIC: isize = 1;
const SPRING: isize = 2;
/// The spring of parameters made without a word about it: critically damped, at rest after its duration.
const PLAIN_RATIO: f64 = 1.0;

/// How a change goes from its start to its end.
#[derive(Clone, Copy, Debug)]
pub(super) enum Pace {
    Curve(Curve),
    /// A damping ratio and a speed at the start; the duration comes from the animator.
    Bouncy {
        ratio: f64,
        velocity: f64,
    },
    /// A spring that takes the time it takes.
    Spring(Spring),
}

impl Pace {
    /// The spring for a change that lasts `duration` seconds, if it is one.
    pub(super) fn spring(self, duration: f64) -> Option<Spring> {
        match self {
            Self::Curve(_) => None,
            Self::Bouncy { ratio, velocity } => Some(Spring::lasting(duration, ratio, velocity)),
            Self::Spring(spring) => Some(spring),
        }
    }

    pub(super) fn curve(self) -> Curve {
        match self {
            Self::Curve(curve) => curve,
            _ => Curve::LINEAR,
        }
    }

    /// How long the change takes when `asked` seconds were asked for.
    pub(super) fn duration(self, asked: f64) -> f64 {
        match self {
            Self::Spring(spring) => spring.settling_duration(),
            _ => asked,
        }
    }

    /// How far a change of `duration` seconds is after `seconds`.
    pub(super) fn at(self, seconds: f64, duration: f64) -> f64 {
        if seconds >= duration {
            return 1.0;
        }
        match self.spring(duration) {
            Some(spring) => spring.value(seconds),
            None => self.curve().at(seconds / duration),
        }
    }
}

pub(super) fn register() {
    let cubic = define_class("UICubicTimingParameters", "NSObject", INSTANCE_SIZE);
    methods(
        cubic,
        &[
            ("initWithAnimationCurve:", init_with_curve as usize),
            ("initWithControlPoint1:controlPoint2:", init_with_points as usize),
            ("animationCurve", named_curve as usize),
            ("controlPoint1", first_point as usize),
            ("controlPoint2", second_point as usize),
            ("timingCurveType", curve_type as usize),
            ("cubicTimingParameters", itself as usize),
            ("springTimingParameters", none as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    let spring = define_class("UISpringTimingParameters", "NSObject", INSTANCE_SIZE);
    methods(
        spring,
        &[
            ("initWithDampingRatio:", init_with_ratio as usize),
            ("initWithDampingRatio:initialVelocity:", init_with_velocity as usize),
            (
                "initWithMass:stiffness:damping:initialVelocity:",
                init_with_weight as usize,
            ),
            ("initialVelocity", initial_velocity as usize),
            ("timingCurveType", spring_type as usize),
            ("cubicTimingParameters", none as usize),
            ("springTimingParameters", itself as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
}

fn read(object: Id, key: &'static str) -> Option<f64> {
    property_get(object, key).map(f64::from_bits)
}

fn write(object: Id, key: &'static str, value: f64) {
    property_set(object, key, value.to_bits());
}

/// The pace that a timing parameters object describes; a game's own kind is asked for one of ours.
pub(super) fn pace_of(parameters: Id) -> Pace {
    let is = |object: Id, class: &str| object != 0 && runtime::is_kind_of(object, runtime::class_named(class));
    let asked = |question: &str| {
        if parameters != 0 && runtime::responds(parameters, question) {
            runtime::send(parameters, question, &[])
        } else {
            0
        }
    };
    let spring = if is(parameters, "UISpringTimingParameters") {
        parameters
    } else {
        asked("springTimingParameters")
    };
    if is(spring, "UISpringTimingParameters") {
        let along = VELOCITY.map(|key| read(spring, key).unwrap_or(0.0));
        let velocity = if along[0] == 0.0 { along[1] } else { along[0] };
        if let [Some(mass), Some(stiffness), Some(damping)] = WEIGHT.map(|key| read(spring, key)) {
            return Pace::Spring(Spring {
                mass,
                stiffness,
                damping,
                initial_velocity: velocity,
                allows_overdamping: false,
            });
        }
        let ratio = read(spring, RATIO).unwrap_or(PLAIN_RATIO);
        return Pace::Bouncy { ratio, velocity };
    }
    let cubic = if is(parameters, "UICubicTimingParameters") {
        parameters
    } else {
        asked("cubicTimingParameters")
    };
    Pace::Curve(points_of(cubic))
}

fn points_of(cubic: Id) -> Curve {
    let points = CURVE_POINTS.map(|key| if cubic == 0 { None } else { read(cubic, key) });
    if let [Some(x1), Some(y1), Some(x2), Some(y2)] = points {
        return Curve([x1, y1, x2, y2]);
    }
    Curve::named("default").unwrap_or(Curve::LINEAR)
}

pub(super) fn make_cubic(curve: Curve) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UICubicTimingParameters"));
    set_points(made, curve);
    made
}

pub(super) fn make_spring(ratio: f64) -> Id {
    let made = runtime::alloc_instance(runtime::class_named("UISpringTimingParameters"));
    init_with_ratio(made, 0, ratio)
}

fn set_points(this: Id, curve: Curve) {
    for (key, value) in CURVE_POINTS.into_iter().zip(curve.0) {
        write(this, key, value);
    }
}

extern "C" fn init_with_curve(this: Id, _: Sel, curve: isize) -> Id {
    property_set(this, NAMED_CURVE, curve as u64);
    set_points(this, view_curve(curve as usize));
    this
}

extern "C" fn init_with_points(this: Id, _: Sel, first: Point, second: Point) -> Id {
    set_points(this, Curve([first.x, first.y, second.x, second.y]));
    this
}

extern "C" fn named_curve(this: Id, _: Sel) -> isize {
    property_get(this, NAMED_CURVE).unwrap_or(0) as isize
}

extern "C" fn first_point(this: Id, _: Sel) -> Point {
    let Curve([x, y, _, _]) = points_of(this);
    Point { x, y }
}

extern "C" fn second_point(this: Id, _: Sel) -> Point {
    let Curve([_, _, x, y]) = points_of(this);
    Point { x, y }
}

extern "C" fn curve_type(this: Id, _: Sel) -> isize {
    if read(this, CURVE_POINTS[0]).is_some() && property_get(this, NAMED_CURVE).is_none() {
        CUBIC
    } else {
        BUILT_IN
    }
}

extern "C" fn spring_type(_this: Id, _: Sel) -> isize {
    SPRING
}

extern "C" fn itself(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn none(_this: Id, _: Sel) -> Id {
    0
}

/// Parameters never change, so a copy is the same object.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn init_with_ratio(this: Id, _: Sel, ratio: f64) -> Id {
    write(this, RATIO, ratio);
    this
}

extern "C" fn init_with_velocity(this: Id, _: Sel, ratio: f64, velocity: Point) -> Id {
    write(this, RATIO, ratio);
    set_velocity(this, velocity);
    this
}

extern "C" fn init_with_weight(this: Id, _: Sel, mass: f64, stiffness: f64, damping: f64, velocity: Point) -> Id {
    for (key, value) in WEIGHT.into_iter().zip([mass, stiffness, damping]) {
        write(this, key, value);
    }
    set_velocity(this, velocity);
    this
}

fn set_velocity(this: Id, velocity: Point) {
    for (key, value) in VELOCITY.into_iter().zip([velocity.x, velocity.y]) {
        write(this, key, value);
    }
}

/// A `CGVector`, which looks like a point.
extern "C" fn initial_velocity(this: Id, _: Sel) -> Point {
    let [x, y] = VELOCITY.map(|key| read(this, key).unwrap_or(0.0));
    Point { x, y }
}
