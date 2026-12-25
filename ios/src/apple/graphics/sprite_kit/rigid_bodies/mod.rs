//! A 2D physics world of solid bodies, as Box2D's published method has it: no Apple objects here.
//!
//! Used by `super::{physics, physics_engine, physics_joints, physics_queries, pushes}`. Everything
//! is in metres; the callers turn points into metres.
//!
//! Main parts, in order: `bodies`, `contacts` (where pieces touch), `joints`, `outlines` (shapes from
//! drawn paths and pictures), `pressing` (pushing apart, bouncing, rubbing), `shapes`, `solver` (a
//! step of the world), `sweeps` (fast bodies) and `vectors`.

pub(super) mod bodies;
mod contacts;
pub(super) mod joints;
pub(super) mod outlines;
mod pressing;
pub(super) mod shapes;
pub(super) mod solver;
mod sweeps;
pub(super) mod vectors;
