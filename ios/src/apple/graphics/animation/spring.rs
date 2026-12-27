//! `CASpringAnimation`: a `CABasicAnimation` that follows a damped spring instead of a fixed curve.
//!
//! Used by `super::register` (`register`) and `super::program` (`spring_of`, `Spring::value`).
//! Uses `super::objects` for the property store, `super::super::layers` for class checks,
//! `crate::apple::shared::object`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default and limit constants, the `Spring` model (position over time and
//! settling time), `spring_of`, `register`, and the Objective-C methods.
//!
//! As Core Animation does by default, a spring damped more than critically moves like a critically
//! damped one unless `allowsOverdamping` is set.

use std::f64::consts::PI;

use super::super::layers;
use super::objects::{number, set_number};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const DEFAULT_MASS: f64 = 1.0;
const DEFAULT_STIFFNESS: f64 = 100.0;
const DEFAULT_DAMPING: f64 = 10.0;
const DEFAULT_PERCEPTUAL_DURATION: f64 = 0.5;
/// How close to its end (as a part of the whole way) a spring counts as at rest.
const REST_THRESHOLD: f64 = 0.001;
/// Damping ratios this close to 1 are treated as critical, where the other formulas divide by zero.
const CRITICAL_BAND: f64 = 1e-6;
/// Longest settling time reported (a spring without damping never rests).
const LONGEST_SETTLING_SECONDS: f64 = 3600.0;
/// How much of the swing may be left when a spring made for a set duration ends.
const LEFT_AT_THE_END: f64 = 0.001;
/// Below this a spring would swing dozens of times.
const LEAST_DAMPING: f64 = 0.05;
/// The search for a spring's frequency: in steps of this factor from this many radians on, then by halving.
const SEARCH_FACTOR: f64 = 0.9;
const SEARCH_START: f64 = 1000.0;
const SEARCH_HALVINGS: usize = 40;
/// How far apart the times are at which a spring without swings is looked at.
const SETTLING_STEP_SECONDS: f64 = 0.1;

/// A spring's settings, as plain data so the render thread can evaluate it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    pub mass: f64,
    pub stiffness: f64,
    pub damping: f64,
    /// Speed at the start, in whole ways to the target per second (positive: towards it).
    pub initial_velocity: f64,
    pub allows_overdamping: bool,
}

impl Spring {
    /// Returns how far along the way the spring is `seconds` after its start (0 start, 1 end; it may
    /// pass 1 and come back).
    pub fn value(&self, seconds: f64) -> f64 {
        1.0 - self.displacement(seconds.max(0.0))
    }

    /// The spring of a `UIView` animation, which has to come to rest within `duration` seconds.
    ///
    /// How fast it swings follows from that: the part of its swing that is left when the time is over is
    /// `LEFT_AT_THE_END`. `velocity` is in whole ways to the target per second.
    pub fn lasting(duration: f64, ratio: f64, velocity: f64) -> Self {
        let duration = duration.max(f64::MIN_POSITIVE);
        let ratio = ratio.clamp(LEAST_DAMPING, 1.0);
        let made = |natural: f64| Spring {
            mass: DEFAULT_MASS,
            stiffness: natural * natural,
            damping: 2.0 * ratio * natural,
            initial_velocity: velocity,
            allows_overdamping: false,
        };
        let left = |turns: f64| {
            let natural = turns / duration;
            let size = if ratio < 1.0 - CRITICAL_BAND {
                (ratio * natural - velocity) / (natural * (1.0 - ratio * ratio).sqrt())
            } else {
                1.0 + (natural - velocity) * duration
            };
            size.abs() * (-ratio * turns).exp()
        };
        let mut high = SEARCH_START;
        let mut low = high * SEARCH_FACTOR;
        while left(low) < LEFT_AT_THE_END {
            (high, low) = (low, low * SEARCH_FACTOR);
            if low < 1.0 {
                // Hardly damped at all: one swing in the time there is.
                return made(2.0 * PI / duration);
            }
        }
        for _ in 0..SEARCH_HALVINGS {
            let middle = f64::midpoint(low, high);
            if left(middle) < LEFT_AT_THE_END {
                high = middle;
            } else {
                low = middle;
            }
        }
        made(high / duration)
    }

    /// Returns the time after which the spring counts as at rest, as Core Animation works it out.
    pub fn settling_duration(&self) -> f64 {
        let (natural, ratio) = self.frequency_and_ratio();
        if ratio <= 0.0 {
            return f64::from(f32::MAX);
        }
        if ratio < 1.0 - CRITICAL_BAND {
            // The swings stay under the decaying envelope.
            let decay = ratio * natural;
            let damped = natural * (1.0 - ratio * ratio).sqrt();
            let sine = (decay - self.initial_velocity) / damped;
            return (((1.0 + sine.abs()) / REST_THRESHOLD).ln() / decay).max(0.0);
        }
        // Without swings: the first tenth of a second at which it is close enough, and not only on its
        // way past the end, which a fast start can carry it over once. Core Animation's overdamped
        // settling estimate scales the critical decay by up to 2x.
        let sample = |seconds: f64| {
            if ratio > 1.0 + CRITICAL_BAND {
                let effective = natural / ratio.min(2.0);
                (-effective * seconds).exp() * (1.0 + (effective - self.initial_velocity) * seconds)
            } else {
                self.displacement(seconds)
            }
        };
        let moving = |seconds: f64| {
            let left = sample(seconds).abs();
            left >= REST_THRESHOLD || sample(seconds + SETTLING_STEP_SECONDS).abs() > left
        };
        let mut seconds = 0.0;
        while seconds < LONGEST_SETTLING_SECONDS && moving(seconds) {
            seconds += SETTLING_STEP_SECONDS;
        }
        seconds
    }

    /// The undamped angular frequency and the damping ratio, with unusable settings replaced.
    fn frequency_and_ratio(&self) -> (f64, f64) {
        let positive = |value: f64, fallback: f64| if value > 0.0 { value } else { fallback };
        let mass = positive(self.mass, DEFAULT_MASS);
        let stiffness = positive(self.stiffness, DEFAULT_STIFFNESS);
        let ratio = self.damping.max(0.0) / (2.0 * (stiffness * mass).sqrt());
        let ratio = if self.allows_overdamping { ratio } else { ratio.min(1.0) };
        ((stiffness / mass).sqrt(), ratio)
    }

    /// What is left of the way at time `seconds` (1 at the start, 0 at rest).
    fn displacement(&self, seconds: f64) -> f64 {
        let (natural, ratio) = self.frequency_and_ratio();
        let velocity = self.initial_velocity;
        if (ratio - 1.0).abs() <= CRITICAL_BAND {
            (-natural * seconds).exp() * (1.0 + (natural - velocity) * seconds)
        } else if ratio < 1.0 {
            let decay = ratio * natural;
            let damped = natural * (1.0 - ratio * ratio).sqrt();
            let sine = (decay - velocity) / damped;
            (-decay * seconds).exp() * ((damped * seconds).cos() + sine * (damped * seconds).sin())
        } else {
            let root = (ratio * ratio - 1.0).sqrt();
            let (slow, fast) = (-natural * (ratio - root), -natural * (ratio + root));
            let first = (-velocity - fast) / (slow - fast);
            first * (slow * seconds).exp() + (1.0 - first) * (fast * seconds).exp()
        }
    }
}

impl Spring {
    /// Gives a `CASpringAnimation` these settings.
    pub(super) fn set_on(&self, animation: Id) {
        for (name, value) in [
            ("mass", self.mass),
            ("stiffness", self.stiffness),
            ("damping", self.damping),
            ("initialVelocity", self.initial_velocity),
        ] {
            set_number(animation, name, value);
        }
    }
}

/// Reads the spring of `animation`, or `None` when it is not a `CASpringAnimation`.
pub(super) fn spring_of(animation: Id) -> Option<Spring> {
    layers::is_kind(animation, "CASpringAnimation").then(|| Spring {
        mass: number(animation, "mass", DEFAULT_MASS),
        stiffness: number(animation, "stiffness", DEFAULT_STIFFNESS),
        damping: number(animation, "damping", DEFAULT_DAMPING),
        initial_velocity: number(animation, "initialVelocity", 0.0),
        allows_overdamping: number(animation, "allowsOverdamping", 0.0) != 0.0,
    })
}

/// Defines `CASpringAnimation` and registers its properties.
pub(super) fn register() {
    let spring = define_class("CASpringAnimation", "CABasicAnimation", INSTANCE_SIZE);
    methods(
        spring,
        &[
            ("mass", mass as usize),
            ("setMass:", set_mass as usize),
            ("stiffness", stiffness as usize),
            ("setStiffness:", set_stiffness as usize),
            ("damping", damping as usize),
            ("setDamping:", set_damping as usize),
            ("initialVelocity", initial_velocity as usize),
            ("setInitialVelocity:", set_initial_velocity as usize),
            ("allowsOverdamping", allows_overdamping as usize),
            ("setAllowsOverdamping:", set_allows_overdamping as usize),
            ("settlingDuration", settling_duration as usize),
            ("perceptualDuration", perceptual_duration as usize),
            ("bounce", bounce as usize),
            (
                "initWithPerceptualDuration:bounce:",
                init_with_perceptual_duration as usize,
            ),
        ],
    );
}

extern "C" fn mass(this: Id, _: Sel) -> f64 {
    number(this, "mass", DEFAULT_MASS)
}

extern "C" fn set_mass(this: Id, _: Sel, value: f64) {
    set_number(this, "mass", value);
}

extern "C" fn stiffness(this: Id, _: Sel) -> f64 {
    number(this, "stiffness", DEFAULT_STIFFNESS)
}

extern "C" fn set_stiffness(this: Id, _: Sel, value: f64) {
    set_number(this, "stiffness", value);
}

extern "C" fn damping(this: Id, _: Sel) -> f64 {
    number(this, "damping", DEFAULT_DAMPING)
}

extern "C" fn set_damping(this: Id, _: Sel, value: f64) {
    set_number(this, "damping", value);
}

extern "C" fn initial_velocity(this: Id, _: Sel) -> f64 {
    number(this, "initialVelocity", 0.0)
}

extern "C" fn set_initial_velocity(this: Id, _: Sel, value: f64) {
    set_number(this, "initialVelocity", value);
}

extern "C" fn allows_overdamping(this: Id, _: Sel) -> bool {
    number(this, "allowsOverdamping", 0.0) != 0.0
}

extern "C" fn set_allows_overdamping(this: Id, _: Sel, value: u8) {
    set_number(this, "allowsOverdamping", f64::from(value != 0));
}

extern "C" fn settling_duration(this: Id, _: Sel) -> f64 {
    spring_of(this).map_or(0.0, |spring| spring.settling_duration())
}

/// The period an undamped spring of this stiffness and mass would have.
extern "C" fn perceptual_duration(this: Id, _: Sel) -> f64 {
    let stiffness = number(this, "stiffness", DEFAULT_STIFFNESS);
    if stiffness <= 0.0 {
        return 0.0;
    }
    2.0 * PI * (number(this, "mass", DEFAULT_MASS) / stiffness).sqrt()
}

/// How springy it is: 0 critically damped, towards 1 more swings, negative slower than critical.
extern "C" fn bounce(this: Id, _: Sel) -> f64 {
    let Some(spring) = spring_of(this) else { return 0.0 };
    let ratio = spring.damping / (2.0 * (spring.stiffness * spring.mass).sqrt()).max(f64::MIN_POSITIVE);
    if ratio <= 1.0 {
        1.0 - ratio
    } else {
        1.0 / ratio - 1.0
    }
}

/// `-initWithPerceptualDuration:bounce:` (iOS 17): a unit mass with the stiffness and damping that
/// give this period and bounce.
extern "C" fn init_with_perceptual_duration(this: Id, _: Sel, duration: f64, bounce: f64) -> Id {
    let this = runtime::send(this, "init", &[]);
    let duration = if duration > 0.0 {
        duration
    } else {
        DEFAULT_PERCEPTUAL_DURATION
    };
    let bounce = bounce.clamp(-0.999, 1.0);
    let critical = 4.0 * PI / duration;
    let damping = if bounce >= 0.0 {
        critical * (1.0 - bounce)
    } else {
        critical / (1.0 + bounce)
    };
    set_number(this, "mass", DEFAULT_MASS);
    set_number(this, "stiffness", (2.0 * PI / duration).powi(2));
    set_number(this, "damping", damping);
    set_number(this, "allowsOverdamping", f64::from(bounce < 0.0));
    this
}
