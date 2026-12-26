//! `SKPhysicsWorld`'s questions: which bodies are at a point, in a box, or along a line.
//!
//! Used by `physics_world` (registering `bodyAtPoint:`, `bodyInRect:`, `bodyAlongRayStart:end:`, and
//! the block enumeration methods).
//!
//! Uses `super::{physics, physics_engine, physics_shapes, physics_world, rigid_bodies}`,
//! `crate::apple::graphics::geometry`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: the bodies of a world and where they are, the three questions, and the
//! Objective-C methods.

use std::sync::Arc;

use super::physics::{read_body, PIXELS_PER_METER};
use super::physics_engine::{nodes_with_bodies, place_of};
use super::physics_shapes::metres;
use super::physics_world::WORLDS;
use super::rigid_bodies::shapes::{Extent, Piece, SKIN};
use super::rigid_bodies::vectors::Place;
use super::Vector;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// How far around a body a rectangle still finds it, in metres (measured on Apple's side).
const AROUND: f64 = 0.1;

/// A body, where it is, and what it is made of.
struct Here {
    body: Id,
    place: Place,
    pieces: Arc<Vec<Piece>>,
}

fn bodies_in_world(world: Id) -> Vec<Here> {
    let scene = WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&world))
        .map_or(0, |state| state.scene);
    nodes_with_bodies(scene)
        .into_iter()
        .map(|(node, body)| Here {
            body,
            place: place_of(node).0,
            pieces: read_body(body, |state| state.shape.pieces.clone(), Arc::default()),
        })
        .collect()
}

// ----- The questions -----

fn at_point(world: Id, point: Point) -> impl Iterator<Item = Id> {
    let at = metres(point.x, point.y);
    bodies_in_world(world)
        .into_iter()
        .filter(move |here| here.pieces.iter().any(|piece| piece.holds(here.place.undo(at))))
        .map(|here| here.body)
}

/// Every body whose level box, and a little around it, meets the rectangle, as Apple's look-up does it.
fn in_rect(world: Id, rect: Rect) -> impl Iterator<Item = Id> {
    let (left, bottom) = (rect.origin.x, rect.origin.y);
    let (right, top) = (left + rect.size.width, bottom + rect.size.height);
    let sought = Extent {
        low: metres(left.min(right), bottom.min(top)),
        high: metres(left.max(right), bottom.max(top)),
    };
    let is_near = move |here: &Here, piece: &Piece| {
        let skin = match piece {
            Piece::Edge { .. } => SKIN,
            _ => 0.0,
        };
        piece.extent(&here.place).wider(AROUND + skin).meets(&sought)
    };
    bodies_in_world(world)
        .into_iter()
        .filter(move |here| here.pieces.iter().any(|piece| is_near(here, piece)))
        .map(|here| here.body)
}

/// Each body the line meets, the nearest first: how far along, the body, where, and the direction out
/// of its surface.
fn along_ray(world: Id, start: Point, end: Point) -> Vec<(f64, Id, Point, Vector)> {
    let (from, to) = (metres(start.x, start.y), metres(end.x, end.y));
    let mut hits: Vec<(f64, Id, Point, Vector)> = bodies_in_world(world)
        .into_iter()
        .filter_map(|here| {
            let (own_from, own_to) = (here.place.undo(from), here.place.undo(to));
            let (along, normal) = here
                .pieces
                .iter()
                .filter_map(|piece| piece.ray(own_from, own_to))
                .min_by(|one, other| one.0.total_cmp(&other.0))?;
            let at = (from + (to - from) * along) * PIXELS_PER_METER;
            // Apple gives the direction in points for each metre, not one long.
            let normal = here.place.turn.apply(normal) * PIXELS_PER_METER;
            Some((along, here.body, Point { x: at.x, y: at.y }, normal))
        })
        .collect();
    hits.sort_by(|one, other| one.0.total_cmp(&other.0));
    hits
}

// ----- Methods -----

/// The code of a block, if there is any.
fn code_of(block: usize) -> Option<usize> {
    if block == 0 {
        return None;
    }
    Some(unsafe { (*(block as *const BlockHeader)).invoke }).filter(|&code| code != 0)
}

/// Gives each body to the block until it says stop.
fn tell(block: usize, bodies: impl Iterator<Item = Id>) {
    let Some(code) = code_of(block) else { return };
    let function: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute(code) };
    let mut stop: u8 = 0;
    for body in bodies {
        function(block, body, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

pub(super) extern "C" fn world_body_at_point(this: Id, _selector: Sel, point: Point) -> Id {
    at_point(this, point).next().unwrap_or(0)
}

pub(super) extern "C" fn world_body_in_rect(this: Id, _selector: Sel, rect: Rect) -> Id {
    in_rect(this, rect).next().unwrap_or(0)
}

pub(super) extern "C" fn world_enumerate_point(this: Id, _selector: Sel, point: Point, block: usize) {
    tell(block, at_point(this, point));
}

pub(super) extern "C" fn world_enumerate_rect(this: Id, _selector: Sel, rect: Rect, block: usize) {
    tell(block, in_rect(this, rect));
}

pub(super) extern "C" fn world_body_along_ray(this: Id, _selector: Sel, start: Point, end: Point) -> Id {
    along_ray(this, start, end).first().map_or(0, |hit| hit.1)
}

pub(super) extern "C" fn world_enumerate_ray(this: Id, _selector: Sel, start: Point, end: Point, block: usize) {
    let Some(code) = code_of(block) else { return };
    let function: extern "C" fn(usize, Id, Point, Vector, *mut u8) = unsafe { std::mem::transmute(code) };
    let mut stop: u8 = 0;
    for (_, body, point, normal) in along_ray(this, start, end) {
        function(block, body, point, normal, &mut stop);
        if stop != 0 {
            break;
        }
    }
}
