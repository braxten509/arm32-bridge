//! What a body is made of: solid pieces, a mesh that never moves, or endless ground.
//!
//! Used by `super::{touches, solver, rays}` and by those who make bodies.
//!
//! Main parts, in order: `Solid`, `Shape`, and how heavy to turn a shape is.

use std::sync::Arc;

use super::pieces::Piece;
use super::triangles::Triangles;
use super::vectors::{Extent, Place, Vector};

#[derive(Clone, Debug)]
pub(crate) enum Solid {
    Piece(Arc<Piece>),
    Mesh(Arc<Triangles>),
    /// Everything below its own height 0.
    Ground,
}

impl Solid {
    /// The same solid, larger or smaller along each axis.
    pub(crate) fn scaled(&self, by: Vector) -> Solid {
        match self {
            Solid::Piece(piece) => Solid::Piece(Arc::new(piece.scaled(by))),
            Solid::Mesh(mesh) => Solid::Mesh(Arc::new(mesh.scaled(by))),
            Solid::Ground => Solid::Ground,
        }
    }

    pub(super) fn extent(&self, place: &Place) -> Extent {
        match self {
            Solid::Piece(piece) => {
                Extent::around(piece.points.iter().map(|&point| place.out(point))).wider(piece.rounding)
            }
            Solid::Mesh(mesh) => mesh.extent().placed(place),
            Solid::Ground => {
                let up = place.turn.of(super::vectors::UP);
                let mut extent = Extent::EVERYTHING;
                if up.y > 0.999_999 {
                    extent.high.y = place.at.y;
                }
                extent
            }
        }
    }
}

/// Parts of a body, each at its place from the middle of its mass.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shape {
    pub(crate) parts: Vec<(Place, Solid)>,
}

impl Shape {
    pub(crate) fn of(solid: Solid) -> Shape {
        Shape {
            parts: vec![(Place::default(), solid)],
        }
    }

    pub(crate) fn extent(&self, place: &Place) -> Extent {
        let extents = self
            .parts
            .iter()
            .map(|(part, solid)| solid.extent(&inside(place, part)));
        extents.fold(Extent::NOTHING, Extent::with)
    }

    /// The smallest of its three sizes, which says how far it may move at once; endless for ground and nothing.
    pub(crate) fn thinnest(&self) -> f64 {
        let of_part = |(_, solid): &(Place, Solid)| match solid {
            Solid::Piece(piece) => {
                let size = piece.extent().size();
                let least = size.x.min(size.y).min(size.z);
                // A thin plate is not so thin that nothing may ever sink into it.
                least.max(size.x.max(size.y).max(size.z) * 0.05)
            }
            Solid::Mesh(_) | Solid::Ground => f64::INFINITY,
        };
        self.parts.iter().map(of_part).fold(f64::INFINITY, f64::min)
    }

    /// Points around all of it, for making one piece of it.
    pub(crate) fn corners(&self) -> Vec<Vector> {
        let mut corners = Vec::new();
        for (place, solid) in &self.parts {
            match solid {
                Solid::Piece(piece) if piece.rounding > 0.0 => {
                    let extent = piece.extent();
                    for corner in Piece::block(extent.low, extent.high).points {
                        corners.push(place.out(corner));
                    }
                }
                Solid::Piece(piece) => corners.extend(piece.points.iter().map(|&point| place.out(point))),
                Solid::Mesh(mesh) => corners.extend(mesh.corners().into_iter().map(|point| place.out(point))),
                Solid::Ground => {}
            }
        }
        corners
    }

    /// How hard each axis is to turn for a mass of 1: balls and cylinders exactly, all else as the box around it.
    pub(crate) fn inertia(&self) -> Vector {
        if let [(place, Solid::Piece(piece))] = self.parts.as_slice() {
            if piece.points.len() == 1 && (place.at + piece.points[0]).length() < 1e-9 {
                let whole = 0.4 * piece.rounding * piece.rounding;
                return Vector::new(whole, whole, whole);
            }
        }
        if let [(place, Solid::Piece(piece))] = self.parts.as_slice() {
            let upright = place.turn.of(super::vectors::UP).y.abs() > 0.999_999;
            if let Some(wheel) = piece.wheel.filter(|_| upright) {
                let (thick, high) = (wheel.radius * wheel.radius, piece.extent().size().y);
                let across = (3.0 * thick + high * high) / 12.0;
                return Vector::new(across, thick / 2.0, across);
            }
        }
        let size = self.extent(&Place::default()).size();
        let squares = size.by_parts(size);
        if !squares.is_finite() {
            return Vector::new(1.0, 1.0, 1.0);
        }
        Vector::new(squares.y + squares.z, squares.x + squares.z, squares.x + squares.y) * (1.0 / 12.0)
    }
}

/// A place given from another place, as a place of the world.
pub(super) fn inside(outer: &Place, inner: &Place) -> Place {
    Place {
        at: outer.out(inner.at),
        turn: outer.turn.after(inner.turn),
    }
}
