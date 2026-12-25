//! The shapes of `SKPhysicsBody`: `BodyShape` and the class methods that make bodies.
//!
//! Used by `super::physics` (bodies hold a shape), `physics_engine`, `physics_queries` and
//! `pushes`, and by `apple::screens::dynamics`. Uses `super::{physics, rigid_bodies, texture}`, `crate::apple::core_data::collections`,
//! `crate::apple::graphics::{drawing, geometry}` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `BodyShape`, `register`, circles and boxes, shapes from paths, edges,
//! bodies made of bodies, and bodies shaped like a picture.

use std::sync::Arc;

use super::physics::{make_body, read_body, PIXELS_PER_METER};
use super::rigid_bodies::outlines::{convex_parts, tidy, traced};
use super::rigid_bodies::shapes::{Extent, Piece, Weight};
use super::rigid_bodies::vectors::{vector, Place, Turn};
use super::texture::texture_state;
use super::Vector;
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::class_methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Corners of an outline closer together than this many metres are one.
const NEAR: f64 = 0.25 / PIXELS_PER_METER;
/// A picture's outline is looked for in at most this many cells each way.
const MOST_CELLS: usize = 96;
/// How many cells its outline may be off, and the least area (in cells) of a part that counts.
const OFF_CELLS: f64 = 0.9;
const LEAST_CELLS: f64 = 4.0;

/// What a body looks like to the physics, in metres from its node.
#[derive(Clone)]
pub(crate) struct BodyShape {
    pub(crate) pieces: Arc<Vec<Piece>>,
    pub(crate) weight: Weight,
}

impl BodyShape {
    fn of(pieces: Vec<Piece>) -> BodyShape {
        BodyShape {
            weight: Weight::of(&pieces),
            pieces: Arc::new(pieces),
        }
    }

    /// A box of `size` points around `center`.
    pub(crate) fn rectangle(size: Size, center: Point) -> BodyShape {
        let half = metres(size.width.abs() / 2.0, size.height.abs() / 2.0);
        if half.x == 0.0 || half.y == 0.0 {
            return BodyShape::of(Vec::new());
        }
        let middle = metres(center.x, center.y);
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| middle + vector(half.x * x, half.y * y))
            .to_vec();
        BodyShape::of(vec![Piece::Polygon { corners }])
    }

    pub(crate) fn circle(radius: f64, center: Point) -> BodyShape {
        BodyShape::of(vec![Piece::Circle {
            center: metres(center.x, center.y),
            radius: metres(radius.abs(), 0.0).x,
        }])
    }

    /// Edges from each point to the next, in a loop when the last is the first again.
    pub(crate) fn chain(points: &[Point]) -> BodyShape {
        let mut corners: Vec<Vector> = points.iter().map(|point| metres(point.x, point.y)).collect();
        corners.dedup_by(|later, earlier| {
            let apart = *later - *earlier;
            apart.x.abs().max(apart.y.abs()) < NEAR
        });
        let last = corners.len().saturating_sub(1);
        // A loop ends exactly where it began, also when its last corners were near each other.
        let closed = corners.len() > 3 && points.first() == points.last();
        if closed {
            corners[last] = corners[0];
        }
        let pieces = (0..last)
            .map(|index| Piece::Edge {
                from: corners[index],
                to: corners[index + 1],
                before: match index {
                    0 => closed.then(|| corners[last - 1]),
                    _ => Some(corners[index - 1]),
                },
                after: match corners.get(index + 2) {
                    Some(&next) => Some(next),
                    None => closed.then(|| corners[1]),
                },
            })
            .collect();
        BodyShape::of(pieces)
    }

    /// The box around it in its node's points.
    pub(super) fn local_bounds(&self) -> Rect {
        let still = Place {
            turn: Turn::by(0.0),
            origin: Vector::default(),
        };
        let extent = self
            .pieces
            .iter()
            .fold(Extent::NOTHING, |extent, piece| extent.with(piece.extent(&still)));
        if self.pieces.is_empty() {
            return Rect::default();
        }
        let (low, size) = (
            extent.low * PIXELS_PER_METER,
            (extent.high - extent.low) * PIXELS_PER_METER,
        );
        Rect::new(low.x, low.y, size.x, size.y)
    }

    /// Its centre of mass in its node's points.
    pub(super) fn center(&self) -> Point {
        if self.weight.area > 0.0 {
            let middle = self.weight.middle * PIXELS_PER_METER;
            return Point {
                x: middle.x,
                y: middle.y,
            };
        }
        let bounds = self.local_bounds();
        Point {
            x: bounds.origin.x + bounds.size.width / 2.0,
            y: bounds.origin.y + bounds.size.height / 2.0,
        }
    }
}

/// A place in points as metres. What isn't a number would spread through the whole world, so it is 0.
pub(crate) fn metres(x: f64, y: f64) -> Vector {
    let [x, y] = [x, y].map(|number| if number.is_finite() { number } else { 0.0 });
    vector(x / PIXELS_PER_METER, y / PIXELS_PER_METER)
}

pub(super) fn register(body_class: Class) {
    class_methods(
        body_class,
        &[
            ("bodyWithCircleOfRadius:", body_circle as usize),
            ("bodyWithCircleOfRadius:center:", body_circle_center as usize),
            ("bodyWithRectangleOfSize:", body_rect as usize),
            ("bodyWithRectangleOfSize:center:", body_rect_center as usize),
            ("bodyWithPolygonFromPath:", polygon_body as usize),
            ("bodyWithEdgeFromPoint:toPoint:", body_edge_segment as usize),
            ("bodyWithEdgeLoopFromRect:", body_edge_loop_rect as usize),
            ("bodyWithEdgeLoopFromPath:", body_edge_loop_path as usize),
            ("bodyWithEdgeChainFromPath:", body_edge_chain_path as usize),
            ("bodyWithBodies:", body_with_bodies as usize),
            ("bodyWithTexture:size:", body_texture_size as usize),
            (
                "bodyWithTexture:alphaThreshold:size:",
                body_texture_threshold_size as usize,
            ),
        ],
    );
}

// ----- Circles and boxes -----

extern "C" fn body_circle(class: Class, selector: Sel, radius: f64) -> Id {
    body_circle_center(class, selector, radius, Point::default())
}

extern "C" fn body_circle_center(_class: Class, _selector: Sel, radius: f64, center: Point) -> Id {
    make_body(BodyShape::circle(radius, center), false)
}

extern "C" fn body_rect(class: Class, selector: Sel, size: Size) -> Id {
    body_rect_center(class, selector, size, Point::default())
}

extern "C" fn body_rect_center(_class: Class, _selector: Sel, size: Size, center: Point) -> Id {
    make_body(BodyShape::rectangle(size, center), false)
}

// ----- Paths -----

fn figures_of(path: Id) -> Vec<Vec<Point>> {
    match path {
        0 => Vec::new(),
        path => drawing::path_points(path),
    }
}

/// Apple asks for a convex shape; one that isn't is made of convex pieces here.
pub(crate) fn solid_of(figures: Vec<Vec<Point>>) -> BodyShape {
    let pieces = figures
        .into_iter()
        .flat_map(|figure| {
            let corners: Vec<Vector> = figure.iter().map(|point| metres(point.x, point.y)).collect();
            convex_parts(&tidy(&corners, NEAR))
        })
        .map(|corners| Piece::Polygon { corners })
        .collect();
    BodyShape::of(pieces)
}

pub(super) extern "C" fn polygon_body(_class: Class, _selector: Sel, path: Id) -> Id {
    make_body(solid_of(figures_of(path)), false)
}

extern "C" fn body_edge_segment(_class: Class, _selector: Sel, start: Point, end: Point) -> Id {
    make_body(BodyShape::chain(&[start, end]), true)
}

extern "C" fn body_edge_loop_rect(_class: Class, _selector: Sel, rect: Rect) -> Id {
    let (left, bottom) = (rect.origin.x, rect.origin.y);
    let (right, top) = (left + rect.size.width, bottom + rect.size.height);
    let corners = [
        (left, bottom),
        (right, bottom),
        (right, top),
        (left, top),
        (left, bottom),
    ];
    make_body(BodyShape::chain(&corners.map(|(x, y)| Point { x, y })), true)
}

extern "C" fn body_edge_loop_path(_class: Class, _selector: Sel, path: Id) -> Id {
    make_body(edges_of(path, true), true)
}

extern "C" fn body_edge_chain_path(_class: Class, _selector: Sel, path: Id) -> Id {
    make_body(edges_of(path, false), true)
}

/// The lines of a path as walls.
pub(crate) fn edges_of(path: Id, closed: bool) -> BodyShape {
    let pieces = figures_of(path)
        .into_iter()
        .flat_map(|mut figure| {
            if closed && figure.first() != figure.last() {
                figure.extend(figure.first().copied());
            }
            BodyShape::chain(&figure).pieces.to_vec()
        })
        .collect();
    BodyShape::of(pieces)
}

// ----- Other bodies and pictures -----

pub(super) extern "C" fn body_with_bodies(_class: Class, _selector: Sel, bodies: Id) -> Id {
    let mut pieces = Vec::new();
    for body in collections::array_items(bodies) {
        pieces.extend(read_body(body, |state| state.shape.pieces.to_vec(), Vec::new()));
    }
    let only_edges = pieces.iter().all(|piece| matches!(piece, Piece::Edge { .. }));
    make_body(BodyShape::of(pieces), only_edges)
}

extern "C" fn body_texture_size(class: Class, selector: Sel, texture: Id, size: Size) -> Id {
    body_texture_threshold_size(class, selector, texture, 0.0, size)
}

/// The outline of what is more solid than `threshold` in the picture, stretched to `size`; a box
/// when the picture can't be read.
extern "C" fn body_texture_threshold_size(
    _class: Class,
    _selector: Sel,
    texture: Id,
    threshold: f32,
    size: Size,
) -> Id {
    let pieces = solid_parts(texture, f64::from(threshold), size).unwrap_or_default();
    make_body(
        match pieces.is_empty() {
            true => BodyShape::rectangle(size, Point::default()),
            false => BodyShape::of(pieces),
        },
        false,
    )
}

fn solid_parts(texture: Id, threshold: f64, size: Size) -> Option<Vec<Piece>> {
    let state = texture_state(texture)?;
    let bitmap = state.bitmap.filter(|bitmap| bitmap.width > 0 && bitmap.height > 0)?;
    let part = state.texture_rect;
    // The part of the picture that is the texture's, in pixels from the top left.
    let (left, across) = (
        part.origin.x * bitmap.width as f64,
        part.size.width * bitmap.width as f64,
    );
    let top = (1.0 - part.origin.y - part.size.height) * bitmap.height as f64;
    let down = part.size.height * bitmap.height as f64;
    let cells = |pixels: f64| (pixels.round() as usize).clamp(1, MOST_CELLS);
    let (wide, high) = (cells(across), cells(down));
    let rgba = bitmap.straight_rgba()?;
    let solid: Vec<bool> = (0..wide * high)
        .map(|cell| {
            let (x, y) = ((cell % wide) as f64 + 0.5, (cell / wide) as f64 + 0.5);
            let column = (left + x / wide as f64 * across) as usize;
            let row = (top + y / high as f64 * down) as usize;
            let at = (row.min(bitmap.height - 1) * bitmap.width + column.min(bitmap.width - 1)) * 4 + 3;
            rgba.get(at).is_some_and(|&alpha| f64::from(alpha) / 255.0 > threshold)
        })
        .collect();
    let outlines = traced(wide, high, &|x, y| solid[y * wide + x], OFF_CELLS);
    let place = |cell: Vector| {
        metres(
            (cell.x / wide as f64 - 0.5) * size.width.abs(),
            (0.5 - cell.y / high as f64) * size.height.abs(),
        )
    };
    let least_area =
        LEAST_CELLS * (size.width * size.height).abs() / ((wide * high) as f64 * PIXELS_PER_METER * PIXELS_PER_METER);
    let pieces: Vec<Vec<Piece>> = outlines
        .into_iter()
        .map(|outline| {
            let corners: Vec<Vector> = outline.into_iter().map(place).collect();
            convex_parts(&tidy(&corners, NEAR))
                .into_iter()
                .map(|corners| Piece::Polygon { corners })
                .collect()
        })
        .collect();
    let largest = pieces.iter().map(|part| Weight::of(part).area).fold(0.0, f64::max);
    Some(
        pieces
            .into_iter()
            .filter(|part| Weight::of(part).area >= least_area.min(largest))
            .flatten()
            .collect(),
    )
}
