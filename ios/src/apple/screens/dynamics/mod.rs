//! Screen elements that fall, bump, hang and snap by the rules of physics (`UIDynamicAnimator` and its behaviors).
//!
//! Used by `apple::register`. Uses `apple::{core_data, graphics, shared}`, `apple::graphics::sprite_kit::rigid_bodies`
//! for the physics itself, and `apple_objects::runtime`.
//!
//! Main parts, in order: `animator` (the clock, and what the game hears), `attachments`, `behaviors` (what all
//! behaviors share), `collisions`, `fields`, `forces` (gravity, pushes and snaps), `groups` (items moving as one),
//! `regions` (where fields reach), `traits` (how heavy or bouncy something is), `world` (screen elements as solid
//! bodies), and the helpers they share.

mod animator;
mod attachments;
mod behaviors;
mod collisions;
mod fields;
mod forces;
mod groups;
mod regions;
mod things;
mod traits;
mod world;

use crate::apple::graphics::geometry::Point;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;

/// Registers every class of the kit.
pub fn register(registry: &mut Registry) {
    behaviors::register();
    forces::register();
    collisions::register();
    attachments::register(registry);
    traits::register();
    regions::register();
    fields::register();
    groups::register();
    animator::register();
}

/// What `object` answers to a message without arguments; `None` when it doesn't know it.
fn ask<Value>(object: Id, name: &str) -> Option<Value> {
    let selector = runtime::sel(name);
    let implementation = runtime::imp_for(object, selector).filter(|_| object != 0)?;
    let method: extern "C" fn(Id, Sel) -> Value = unsafe { std::mem::transmute(implementation) };
    Some(method(object, selector))
}

/// A number a game gave, or 0 for one that would spoil the whole world.
fn sound(number: f64) -> f64 {
    if number.is_finite() {
        number
    } else {
        0.0
    }
}

fn sound_point(point: Point) -> Point {
    Point {
        x: sound(point.x),
        y: sound(point.y),
    }
}
