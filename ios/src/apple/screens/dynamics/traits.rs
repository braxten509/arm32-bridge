//! `UIDynamicItemBehavior`: how heavy, bouncy, slippery and fast screen elements are.
//!
//! Used by `super::{behaviors, world}`. Uses `super::{animator, behaviors}`, `crate::apple::shared::object` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Traits`, `register`, its settings, and the speeds of its items.

use super::animator;
use super::behaviors::{add_item_methods, change, read, Kind};
use super::{sound, INSTANCE_SIZE};
use crate::apple::graphics::geometry::Point;
use crate::apple::graphics::sprite_kit::Vector;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{Id, Sel};

/// Speeds and spins to add to items, in points and turns a second.
type Added = Vec<(Id, Vector, f64)>;

#[derive(Clone)]
pub(super) struct Traits {
    pub(super) elasticity: f64,
    pub(super) friction: f64,
    pub(super) density: f64,
    pub(super) resistance: f64,
    pub(super) angular_resistance: f64,
    charge: f64,
    pub(super) is_anchored: bool,
    pub(super) turns: bool,
    /// What the game added since the last frame.
    added: Added,
    /// What the game set, in the order of `Said`.
    said: [bool; 8],
}

/// The settings of a behavior, to know which of them the game made.
#[derive(Clone, Copy)]
enum Said {
    Elasticity,
    Friction,
    Density,
    Resistance,
    AngularResistance,
    Charge,
    Anchored,
    Turns,
}

impl Traits {
    /// Takes over what the game set in `other`, as when several behaviors have the same item.
    pub(super) fn take_over(&mut self, other: &Traits) {
        let said = |what: Said| other.said[what as usize];
        let numbers = [
            (Said::Elasticity, &mut self.elasticity, other.elasticity),
            (Said::Friction, &mut self.friction, other.friction),
            (Said::Density, &mut self.density, other.density),
            (Said::Resistance, &mut self.resistance, other.resistance),
            (
                Said::AngularResistance,
                &mut self.angular_resistance,
                other.angular_resistance,
            ),
            (Said::Charge, &mut self.charge, other.charge),
        ];
        for (what, own, theirs) in numbers {
            if said(what) {
                *own = theirs;
            }
        }
        if said(Said::Anchored) {
            self.is_anchored = other.is_anchored;
        }
        if said(Said::Turns) {
            self.turns = other.turns;
        }
    }
}

/// The first values of a behavior the game makes, as Apple's documentation has them.
impl Default for Traits {
    fn default() -> Traits {
        Traits {
            elasticity: 0.0,
            friction: 0.0,
            density: 1.0,
            resistance: 0.0,
            angular_resistance: 0.0,
            charge: 0.0,
            is_anchored: false,
            turns: true,
            added: Vec::new(),
            said: [false; 8],
        }
    }
}

/// An item without such a behavior is like a body of SpriteKit, which the same physics moves.
pub(super) const USUAL: Traits = Traits {
    elasticity: 0.2,
    friction: 0.2,
    density: 1.0,
    resistance: 0.1,
    angular_resistance: 0.1,
    charge: 0.0,
    is_anchored: false,
    turns: true,
    added: Vec::new(),
    said: [false; 8],
};

/// The speeds a behavior's items got since the last frame; they are given only once.
pub(super) fn take_added(behavior: Id) -> Added {
    traits_of(behavior, |traits| std::mem::take(&mut traits.added))
}

fn traits_of<Output: Default>(this: Id, action: impl FnOnce(&mut Traits) -> Output) -> Output {
    read(this, |state| match &mut state.kind {
        Kind::Traits(traits) => action(traits),
        _ => Output::default(),
    })
}

fn change_traits(this: Id, action: impl FnOnce(&mut Traits)) {
    change(this, |state| {
        if let Kind::Traits(traits) = &mut state.kind {
            action(traits);
        }
    });
}

macro_rules! trait_number {
    ($get:ident, $set:ident, $field:ident, $said:ident, $least:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> f64 {
            traits_of(this, |traits| traits.$field)
        }
        extern "C" fn $set(this: Id, _: Sel, value: f64) {
            change_traits(this, |traits| {
                traits.$field = sound(value).max($least);
                traits.said[Said::$said as usize] = true;
            });
        }
    };
}

macro_rules! trait_flag {
    ($get:ident, $set:ident, $field:ident, $said:ident) => {
        extern "C" fn $get(this: Id, _: Sel) -> bool {
            traits_of(this, |traits| traits.$field)
        }
        extern "C" fn $set(this: Id, _: Sel, value: u8) {
            change_traits(this, |traits| {
                traits.$field = value != 0;
                traits.said[Said::$said as usize] = true;
            });
        }
    };
}

trait_number!(elasticity, set_elasticity, elasticity, Elasticity, 0.0);
trait_number!(friction, set_friction, friction, Friction, 0.0);
trait_number!(density, set_density, density, Density, 0.0);
trait_number!(resistance, set_resistance, resistance, Resistance, 0.0);
trait_number!(
    angular_resistance,
    set_angular_resistance,
    angular_resistance,
    AngularResistance,
    0.0
);
trait_number!(charge, set_charge, charge, Charge, f64::MIN);
trait_flag!(is_anchored, set_anchored, is_anchored, Anchored);
trait_flag!(turns, set_turns, turns, Turns);

pub(super) fn register() {
    let class = define_class("UIDynamicItemBehavior", "UIDynamicBehavior", INSTANCE_SIZE);
    add_item_methods(class);
    methods(
        class,
        &[
            ("elasticity", elasticity as usize),
            ("setElasticity:", set_elasticity as usize),
            ("friction", friction as usize),
            ("setFriction:", set_friction as usize),
            ("density", density as usize),
            ("setDensity:", set_density as usize),
            ("resistance", resistance as usize),
            ("setResistance:", set_resistance as usize),
            ("angularResistance", angular_resistance as usize),
            ("setAngularResistance:", set_angular_resistance as usize),
            ("charge", charge as usize),
            ("setCharge:", set_charge as usize),
            ("anchored", is_anchored as usize),
            ("isAnchored", is_anchored as usize),
            ("setAnchored:", set_anchored as usize),
            ("allowsRotation", turns as usize),
            ("setAllowsRotation:", set_turns as usize),
            ("addLinearVelocity:forItem:", add_speed as usize),
            ("linearVelocityForItem:", speed as usize),
            ("addAngularVelocity:forItem:", add_spin as usize),
            ("angularVelocityForItem:", spin as usize),
        ],
    );
}

// ----- Speeds -----

extern "C" fn add_speed(this: Id, _: Sel, value: Point, item: Id) {
    let speed = Vector {
        x: sound(value.x),
        y: sound(value.y),
    };
    change_traits(this, |traits| traits.added.push((item, speed, 0.0)));
}

extern "C" fn add_spin(this: Id, _: Sel, value: f64, item: Id) {
    change_traits(this, |traits| {
        traits.added.push((item, Vector::default(), sound(value)));
    });
}

/// How fast an item moves and spins, with what it was just given.
fn speeds(this: Id, item: Id) -> (Vector, f64) {
    let (animator, added) = read(this, |state| {
        let added = match &state.kind {
            Kind::Traits(traits) => traits.added.clone(),
            _ => Vec::new(),
        };
        (state.animator, added)
    });
    let now = animator::speeds_of(animator, item);
    let added = added.into_iter().filter(|(known, ..)| *known == item);
    added.fold(now, |(speed, spin), (_, more, spun)| (speed + more, spin + spun))
}

extern "C" fn speed(this: Id, _: Sel, item: Id) -> Point {
    let speed = speeds(this, item).0;
    Point { x: speed.x, y: speed.y }
}

extern "C" fn spin(this: Id, _: Sel, item: Id) -> f64 {
    speeds(this, item).1
}
