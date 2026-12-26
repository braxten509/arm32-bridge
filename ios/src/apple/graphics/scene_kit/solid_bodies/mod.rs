//! Solid bodies that fall, bump, roll and topple: the physics behind `SCNPhysicsWorld`, without any of Apple's objects.
//!
//! Used by `super::{body_shapes, world_step, physics_queries}`. Uses only its own parts.
//!
//! Main parts, in order: vectors, solid shapes, how shapes touch, joints, moving bodies, the solver, and rays.

mod hulls;
mod links;
mod moving;
mod nearest;
mod pieces;
mod rays;
mod shapes;
mod solver;
mod touches;
mod triangles;
mod vectors;

pub(crate) use links::{Link, LinkKind};
pub(crate) use moving::Body;
pub(crate) use pieces::Piece;
pub(crate) use rays::{ray, sweep, Strike};
pub(crate) use shapes::{Shape, Solid};
pub(crate) use solver::{step, Memory, Pairing};
pub(crate) use touches::touching;
pub(crate) use triangles::Triangles;
pub(crate) use vectors::{Place, Turn, Vector};
