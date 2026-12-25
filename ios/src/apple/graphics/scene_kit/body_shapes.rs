//! The solid shape behind an `SCNPhysicsShape`, or behind a body that was given none.
//!
//! Used by `super::{physics, world_step, physics_queries}`. Uses `super::{geometry, math, node, node_hierarchy}` and
//! `super::solid_bodies`.
//!
//! As Apple's documentation says: a shape never changes once it is made; the basic geometries have an ideal form; the
//! scale of a node only counts for a shape that is made for a body without one.
//!
//! Main parts, in order: what a game may ask for, shapes that are kept, geometries as solids, and nodes as solids.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::geometry::{decoded_mesh, geometry_bounds};
use super::math::{matrix4_decompose, matrix4_invert, matrix4_multiply, ScnMatrix4, ScnVector3, ScnVector4};
use super::node::{node_state_snapshot, node_world_matrix};
use super::node_hierarchy::collect_subtree_nodes;
use super::scene_names::option;
use super::scene_names::{matrix_in, vector_in};
use super::solid_bodies::{Piece, Place, Shape, Solid, Triangles, Turn, Vector};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};

/// How closely a shape follows its geometry.
#[derive(Clone, Copy, PartialEq)]
enum Detail {
    Box,
    /// The smallest solid without hollows around it.
    Hull,
    /// Every triangle. Only something that never falls can be so; anything else gets the solid around it.
    Mesh,
}

struct Wishes {
    detail: Detail,
    /// Whether the parts of a node stay apart.
    in_parts: bool,
    scale: Vector,
}

const NO_SCALE: Vector = Vector::new(1.0, 1.0, 1.0);

impl Wishes {
    fn read(options: Id) -> Wishes {
        let detail = match option(options, "SCNPhysicsShapeTypeKey") {
            0 => Detail::Hull,
            kind => match string::get(kind).as_str() {
                "SCNPhysicsShapeTypeBoundingBox" => Detail::Box,
                "SCNPhysicsShapeTypeConcavePolyhedron" => Detail::Mesh,
                _ => Detail::Hull,
            },
        };
        let in_parts = match option(options, "SCNPhysicsShapeKeepAsCompoundKey") {
            0 => true,
            answer => collections::number_as_f64(answer) != 0.0,
        };
        let scale = match option(options, "SCNPhysicsShapeScaleKey") {
            0 => NO_SCALE,
            scale if collections::is_number(scale) => NO_SCALE * collections::number_as_f64(scale),
            scale => vector_in(scale).map_or(NO_SCALE, wide),
        };
        Wishes {
            detail,
            in_parts,
            scale,
        }
    }
}

// ----- Vectors -----

pub(super) fn wide(vector: ScnVector3) -> Vector {
    Vector::new(f64::from(vector.x), f64::from(vector.y), f64::from(vector.z))
}

pub(super) fn narrow(vector: Vector) -> ScnVector3 {
    ScnVector3 {
        x: vector.x as f32,
        y: vector.y as f32,
        z: vector.z as f32,
    }
}

/// Where a matrix puts things and how it turns them, and by how much it stretches them first.
pub(super) fn place_and_scale(matrix: ScnMatrix4) -> (Place, Vector) {
    let (at, turn, scale) = matrix4_decompose(matrix);
    let place = Place {
        at: wide(at),
        turn: turn_of(turn),
    };
    (place, wide(scale))
}

pub(super) fn turn_of(turn: ScnVector4) -> Turn {
    Turn {
        way: Vector::new(f64::from(turn.x), f64::from(turn.y), f64::from(turn.z)),
        w: f64::from(turn.w),
    }
}

// ----- Shapes that are kept -----

/// The shapes of the game's `SCNPhysicsShape` objects.
static GIVEN: Mutex<Option<HashMap<Id, Arc<Shape>>>> = Mutex::new(None);

/// What a body's shape was made from.
#[derive(Clone, Copy)]
struct Source {
    node: Id,
    shape: Id,
    /// The mesh, for a body without a shape of its own.
    mesh: usize,
    falls: bool,
    offset: ScnVector3,
    /// The node's scale, for a body without a shape of its own.
    scale: Vector,
}

impl Source {
    /// Whether both give the same shape. A scale read from a turned matrix is never quite the same.
    fn is_like(&self, other: &Source) -> bool {
        let away = (self.scale - other.scale).length();
        let rest = |source: &Source| (source.node, source.shape, source.mesh, source.falls, source.offset);
        rest(self) == rest(other) && away <= 1e-4 * self.scale.length()
    }
}

static OF_BODIES: Mutex<Option<HashMap<Id, (Source, Arc<Shape>)>>> = Mutex::new(None);

fn open<Value>(table: &'static Mutex<Value>) -> MutexGuard<'static, Value> {
    table.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn given_shape(shape: Id) -> Option<Arc<Shape>> {
    open(&GIVEN).as_ref()?.get(&shape).cloned()
}

fn keep(object: Id, shape: Shape) {
    open(&GIVEN)
        .get_or_insert_with(HashMap::new)
        .insert(object, Arc::new(shape));
}

pub(super) fn forget(object: Id) {
    if let Some(given) = open(&GIVEN).as_mut() {
        given.remove(&object);
    }
    if let Some(bodies) = open(&OF_BODIES).as_mut() {
        bodies.remove(&object);
    }
}

pub(super) fn keep_geometry(object: Id, geometry: Id, options: Id) {
    let wishes = Wishes::read(options);
    let parts = solid_of(geometry, wishes.detail, wishes.scale).into_iter();
    let parts = parts.map(|solid| (Place::default(), solid)).collect();
    keep(object, Shape { parts });
}

pub(super) fn keep_node(object: Id, node: Id, options: Id) {
    keep(object, shape_of_node(node, &Wishes::read(options)));
}

/// Several shapes as one, each moved by the matrix at its place in the other list.
pub(super) fn keep_several(object: Id, shapes: Id, transforms: Id) {
    let transforms = collections::array_items(transforms);
    let mut parts = Vec::new();
    for (number, shape) in collections::array_items(shapes).into_iter().enumerate() {
        let matrix = transforms.get(number).and_then(|value| matrix_in(*value));
        let one = Vector::new(1.0, 1.0, 1.0);
        let (outer, scale) = matrix.map_or((Place::default(), one), place_and_scale);
        if let Some(shape) = given_shape(shape) {
            let is_scaled = (scale - one).length() > 1e-4;
            parts.extend(shape.parts.iter().map(|(place, solid)| {
                let place = Place {
                    at: place.at.by_parts(scale),
                    ..*place
                };
                let solid = if is_scaled { solid.scaled(scale) } else { solid.clone() };
                (inside(&outer, &place), solid)
            }));
        }
    }
    keep(object, Shape { parts });
}

fn inside(outer: &Place, inner: &Place) -> Place {
    Place {
        at: outer.out(inner.at),
        turn: outer.turn.after(inner.turn),
    }
}

/// The shape of a node's body, seen from the middle of its mass.
pub(super) fn shape_of_body(node: Id, body: Id, shape: Id, falls: bool, offset: ScnVector3) -> Arc<Shape> {
    let geometry = match shape {
        0 => node_state_snapshot(node).geometry,
        _ => 0,
    };
    let mesh = match geometry {
        0 => 0,
        geometry => Arc::as_ptr(&decoded_mesh(geometry)) as usize,
    };
    let scale = match shape {
        0 => place_and_scale(node_world_matrix(node)).1,
        _ => Vector::default(),
    };
    let source = Source {
        node,
        shape,
        mesh,
        falls,
        offset,
        scale,
    };
    let known = open(&OF_BODIES).as_ref().and_then(|bodies| bodies.get(&body).cloned());
    if let Some((_, made)) = known.filter(|(known, _)| known.is_like(&source)) {
        return made;
    }
    let whole = match shape {
        0 => {
            let wishes = Wishes {
                detail: Detail::Hull,
                in_parts: true,
                scale,
            };
            match geometry {
                0 => shape_of_node(node, &wishes),
                geometry => solid_of(geometry, wishes.detail, wishes.scale).map_or_else(Shape::default, Shape::of),
            }
        }
        shape => given_shape(shape).map_or_else(Shape::default, |shape| (*shape).clone()),
    };
    let offset = wide(offset);
    let parts = whole.parts.into_iter().map(|(place, solid)| {
        let place = Place {
            at: place.at - offset,
            ..place
        };
        (place, if falls { without_hollows(solid) } else { solid })
    });
    let made = Arc::new(Shape { parts: parts.collect() });
    let mut bodies = open(&OF_BODIES);
    bodies
        .get_or_insert_with(HashMap::new)
        .insert(body, (source, made.clone()));
    made
}

fn without_hollows(solid: Solid) -> Solid {
    match solid {
        Solid::Mesh(mesh) => Solid::Piece(Arc::new(Piece::around(&mesh.corners()))),
        solid => solid,
    }
}

// ----- Geometries -----

/// A size of a geometry, by the name of its getter.
fn size(geometry: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    runtime::imp_for(geometry, selector).map_or(0.0, |function| {
        let read: extern "C" fn(Id, usize) -> f64 = unsafe { std::mem::transmute(function) };
        let size = read(geometry, selector);
        if size.is_finite() {
            size.max(0.0)
        } else {
            0.0
        }
    })
}

fn solid_of(geometry: Id, detail: Detail, scale: Vector) -> Option<Solid> {
    if geometry == 0 {
        return None;
    }
    let is = |class: &str| runtime::is_kind_of(geometry, runtime::class_named(class));
    if is("SCNFloor") {
        return Some(Solid::Ground);
    }
    let piece = |piece: Piece| Some(Solid::Piece(Arc::new(piece)));
    let block = |x: f64, y: f64, z: f64| {
        let half = Vector::new(x, y, z).by_parts(scale) * 0.5;
        Piece::block(-half, half)
    };
    let even = |one: f64, other: f64| (one - other).abs() < 1e-4 * one.abs().max(other.abs());
    let (round, all) = (even(scale.x, scale.z), even(scale.x, scale.y) && even(scale.x, scale.z));
    if detail == Detail::Box {
        let bounds = geometry_bounds(geometry)?;
        let [one, other] = [bounds.minimum, bounds.maximum].map(|corner| wide(corner).by_parts(scale));
        return piece(Piece::block(one.least(other), one.most(other)));
    }
    if is("SCNBox") {
        return piece(block(
            size(geometry, "width"),
            size(geometry, "height"),
            size(geometry, "length"),
        ));
    }
    if is("SCNSphere") && all {
        return piece(Piece::ball(Vector::default(), size(geometry, "radius") * scale.x.abs()));
    }
    if is("SCNCylinder") && round {
        let half = size(geometry, "height") * scale.y.abs() * 0.5;
        return piece(Piece::cylinder(-half, half, size(geometry, "radius") * scale.x.abs()));
    }
    if is("SCNCapsule") && all {
        let radius = size(geometry, "capRadius") * scale.x.abs();
        let half = Vector::new(
            0.0,
            (size(geometry, "height") * scale.y.abs() * 0.5 - radius).max(0.0),
            0.0,
        );
        return piece(Piece::rod(-half, half, radius));
    }
    let mesh = decoded_mesh(geometry);
    let point = |corner: &ScnVector3| wide(*corner).by_parts(scale);
    let triangles = || {
        let all = mesh.element_triangles.iter().flatten();
        all.filter_map(|corners| {
            let [a, b, c] = corners.map(|corner| mesh.positions.get(corner).map(point));
            Some([a?, b?, c?])
        })
    };
    if detail == Detail::Mesh && triangles().next().is_some() {
        return Some(Solid::Mesh(Arc::new(Triangles::new(triangles()))));
    }
    // Only corners that are seen count, not those a file has left over.
    let mut corners: Vec<Vector> = triangles().flatten().collect();
    if corners.is_empty() {
        corners = mesh.positions.iter().map(point).collect();
    }
    if corners.is_empty() {
        return None;
    }
    piece(Piece::around(&corners))
}

// ----- Nodes -----

/// All geometries of a node and those below it, as they stand from it.
fn shape_of_node(node: Id, wishes: &Wishes) -> Shape {
    let back = matrix4_invert(node_world_matrix(node));
    let mut parts = Vec::new();
    for below in collect_subtree_nodes(node) {
        let geometry = node_state_snapshot(below).geometry;
        let (mut place, mut scale) = (Place::default(), NO_SCALE);
        if below != node {
            (place, scale) = place_and_scale(matrix4_multiply(node_world_matrix(below), back));
        }
        place.at = place.at.by_parts(wishes.scale);
        let solid = solid_of(geometry, wishes.detail, scale.by_parts(wishes.scale));
        parts.extend(solid.map(|solid| (place, solid)));
    }
    let shape = Shape { parts };
    if wishes.in_parts || shape.parts.len() < 2 {
        return shape;
    }
    let extent = shape.extent(&Place::default());
    let whole = match wishes.detail {
        Detail::Box => Piece::block(extent.low, extent.high),
        _ => Piece::around(&shape.corners()),
    };
    Shape::of(Solid::Piece(Arc::new(whole)))
}
