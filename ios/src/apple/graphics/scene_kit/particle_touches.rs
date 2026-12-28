//! What moves and stops a 3D scene's particles: forces, damping, death compaction, and collider bounces.
//!
//! Used by `super::particles`. Uses `super::{body_shapes, force_fields, geometry, math, node, particle_settings,
//! particles, physics, physics_world, solid_bodies, world_step}`, `crate::apple::core_data::collections` and
//! `crate::apple_objects::runtime`.
//!
//! Measured on Apple's: floors and spheres use analytic outward normals, while box and mesh colliders test both
//! triangle faces with inward normals. Friction scales tangential velocity and bounce reverses normal velocity.
//!
//! Main parts, in order: `Around` and integration, `Wall` and `walls_of`, `Touch`, `bounce`, and shape ray tests.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use super::body_shapes::{narrow, place_and_scale, shape_of_body, wide};
use super::force_fields::{fields_among, pull_of_fields, Field, Pulled};
use super::geometry::decoded_mesh;
use super::geometry_buffers::DecodedMesh;
use super::math::{
    matrix4_transform_direction, matrix4_transform_point, matrix4_try_invert, vector3_add, vector3_scale, ScnMatrix4,
    ScnVector3, VECTOR3_ZERO,
};
use super::node::{node_state_snapshot, node_world_matrix, with_node};
use super::particle_settings::Settings;
use super::particles::Particle;
use super::physics::body_snapshot;
use super::physics_world::gravity_of;
use super::solid_bodies::{ray, Place, Shape, Strike, Vector};
use super::world_step::world_time;
use crate::apple::core_data::collections;
use crate::apple_objects::runtime::{self, Id};

/// How far along the contact normal a bounced particle is nudged before stepping by its new velocity.
const GAP: f64 = 1e-3;
/// Relative tolerance for treating a node's scale as uniform on spheres.
const UNIFORM_TOLERANCE: f64 = 1e-4;
/// Upward ground normal in a floor node's local space.
const FLOOR_NORMAL: Vector = Vector::new(0.0, 1.0, 0.0);
/// Most cached prepared mesh colliders kept at once.
const MOST_CACHED_WALLS: usize = 256;

struct MeshWall {
    triangles: Vec<[Vector; 3]>,
    low: Vector,
    high: Vector,
}

struct CachedWall {
    source: Weak<DecodedMesh>,
    wall: Arc<MeshWall>,
}

type MeshKey = (usize, [u64; 3]);

static MESH_CACHE: Mutex<Option<HashMap<MeshKey, CachedWall>>> = Mutex::new(None);

enum WallShape {
    Floor,
    Sphere { radius: f64 },
    Mesh(Arc<MeshWall>),
    Solid(Arc<Shape>),
}

pub(super) struct Wall {
    shape: WallShape,
    place: Place,
}

/// What moves particles besides themselves: scene gravity and physics fields.
pub(super) struct Around {
    gravity: ScnVector3,
    fields: Vec<Field>,
    /// How long the world has run, for fields that change with time.
    time: f64,
}

/// The first thing a particle bumped into: where, and the contact normal, in simulation space.
#[derive(Clone, Copy)]
pub(super) struct Touch {
    /// In simulation space.
    pub(super) at: ScnVector3,
    pub(super) point: ScnVector3,
    pub(super) normal: ScnVector3,
}

/// Snapshots gravity and physics fields for the scene under `root`.
pub(super) fn around_of(root: Id, world: Id) -> Around {
    Around {
        gravity: gravity_of(world),
        fields: fields_among(root),
        time: world_time(world),
    }
}

/// Removes dead particles by two-pointer swap compaction and records every dying world position.
pub(super) fn compact_dead(particles: &mut Vec<Particle>, place: ScnMatrix4, died: &mut Vec<ScnVector3>) {
    if particles.is_empty() {
        return;
    }
    let mut index = 0;
    let mut last = particles.len() - 1;
    while index <= last {
        if particles[index].is_dead() {
            died.push(matrix4_transform_point(place, particles[index].at));
            while last > index && particles[last].is_dead() {
                died.push(matrix4_transform_point(place, particles[last].at));
                last -= 1;
            }
            if last > index {
                particles.swap(index, last);
                last -= 1;
            } else {
                particles.truncate(index);
                return;
            }
        }
        index += 1;
    }
    particles.truncate(last + 1);
}

/// Advances position, angle, frame, damping, and forces for `particles`, returning pre-move positions.
pub(super) fn move_and_pull(
    particles: &mut [Particle],
    settings: &Settings,
    around: &Around,
    step_seconds: f32,
    place: ScnMatrix4,
) -> Vec<ScnVector3> {
    let starts: Vec<ScnVector3> = particles.iter().map(|particle| particle.at).collect();
    let mut base_pull = settings.acceleration;
    if settings.falls {
        base_pull = vector3_add(base_pull, around.gravity);
    }
    let back = matrix4_try_invert(place).filter(|_| settings.feels_fields && !around.fields.is_empty());
    let slower = (1.0 - settings.damping as f32 * step_seconds).max(0.0);
    for particle in particles {
        particle.at = vector3_add(particle.at, vector3_scale(particle.velocity, step_seconds));
        particle.angle += particle.spin * step_seconds;
        particle.frame += particle.frame_rate * step_seconds;
        let mut pull = base_pull;
        if let Some(back) = back {
            let pulled = Pulled {
                velocity: matrix4_transform_direction(place, particle.velocity),
                mass: f64::from(particle.mass),
                charge: f64::from(particle.charge),
                category: usize::MAX,
            };
            let more = pull_of_fields(
                &around.fields,
                &pulled,
                matrix4_transform_point(place, particle.at),
                around.time,
            );
            pull = vector3_add(pull, matrix4_transform_direction(back, more));
        }
        let damped = vector3_scale(particle.velocity, slower);
        particle.velocity = vector3_add(damped, vector3_scale(pull, step_seconds));
    }
    starts
}

/// Drops cached mesh colliders whose source meshes have been freed.
pub(super) fn forget_unused() {
    let mut cache = MESH_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(table) = cache.as_mut() {
        table.retain(|_, cached| cached.source.strong_count() > 0);
    }
}

/// The colliders of a system, from its list of nodes.
pub(super) fn walls_of(nodes: Id) -> Vec<Wall> {
    if nodes == 0 {
        return Vec::new();
    }
    collections::array_items(nodes).into_iter().map(wall_of_node).collect()
}

/// Collides every particle that moved from `starts` against `walls`, returning the bumped indices and world hits.
pub(super) fn bounce_all(
    particles: &mut [Particle],
    starts: &[ScnVector3],
    walls: &[Wall],
    seconds: f32,
    ends: bool,
    hits: &mut Vec<ScnVector3>,
) -> Vec<u32> {
    let mut bumped = Vec::new();
    for (index, (particle, start)) in particles.iter_mut().zip(starts).enumerate() {
        if let Some(touch) = bounce(particle, *start, walls, seconds, ends) {
            particle.touch = Some(touch);
            bumped.push(index as u32);
            hits.push(touch.at);
        }
    }
    bumped
}

/// Lets a particle that moved from `start` bounce off the first wall in its way. One that `ends` there has its life
/// set to zero and keeps its post-move position.
pub(super) fn bounce(
    particle: &mut Particle,
    start: ScnVector3,
    walls: &[Wall],
    seconds: f32,
    ends: bool,
) -> Option<Touch> {
    let from = wide(start);
    let to = wide(particle.at);
    let hit = walls
        .iter()
        .filter_map(|wall| strike_wall(wall, from, to))
        .min_by(|one, other| one.part.total_cmp(&other.part))?;
    let normal = hit.normal;
    if ends {
        particle.life = 0.0;
    } else {
        let velocity = wide(particle.velocity);
        let into = normal * velocity.dot(normal);
        let friction = f64::from(particle.friction);
        let bounce_factor = f64::from(particle.bounce);
        let velocity = (velocity - into) * friction - into * bounce_factor;
        let position = hit.at + normal * GAP + velocity * f64::from(seconds);
        particle.velocity = narrow(velocity);
        particle.at = narrow(position);
    }
    let point = narrow(hit.at);
    Some(Touch {
        at: point,
        point,
        normal: narrow(normal),
    })
}

fn wall_of_node(node: Id) -> Wall {
    let body = with_node(node, |state| state.physics_body);
    let physics_shape = if body == 0 { 0 } else { body_snapshot(body).shape };
    let (place, scale) = place_and_scale(node_world_matrix(node));
    if physics_shape != 0 {
        return Wall {
            shape: WallShape::Solid(shape_of_body(node, node, physics_shape, false, VECTOR3_ZERO)),
            place,
        };
    }
    let geometry = node_state_snapshot(node).geometry;
    if geometry != 0 {
        let is_kind = |name: &str| runtime::is_kind_of(geometry, runtime::class_named(name));
        if is_kind("SCNFloor") {
            return Wall {
                shape: WallShape::Floor,
                place,
            };
        }
        if is_kind("SCNSphere") && is_uniform_scale(scale) {
            let radius = geometry_real(geometry, "radius") * scale.x.abs();
            if radius > 0.0 {
                return Wall {
                    shape: WallShape::Sphere { radius },
                    place,
                };
            }
        }
        let mesh = decoded_mesh(geometry);
        if let Some(wall) = mesh_wall(&mesh, scale) {
            return Wall {
                shape: WallShape::Mesh(wall),
                place,
            };
        }
    }
    Wall {
        shape: WallShape::Solid(shape_of_body(node, node, 0, false, VECTOR3_ZERO)),
        place,
    }
}

fn mesh_wall(mesh: &Arc<DecodedMesh>, scale: Vector) -> Option<Arc<MeshWall>> {
    let key = (
        Arc::as_ptr(mesh) as usize,
        [scale.x.to_bits(), scale.y.to_bits(), scale.z.to_bits()],
    );
    {
        let cache = MESH_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = cache.as_ref().and_then(|table| table.get(&key)) {
            if cached.source.upgrade().is_some_and(|alive| Arc::ptr_eq(&alive, mesh)) {
                return Some(cached.wall.clone());
            }
        }
    }
    let mut triangles = Vec::new();
    let mut low = Vector::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut high = Vector::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for corners in mesh.element_triangles.iter().flatten() {
        let [first, second, third] = corners.map(|corner| wide(mesh.positions[corner]).by_parts(scale));
        for corner in [first, second, third] {
            low = low.least(corner);
            high = high.most(corner);
        }
        triangles.push([first, second, third]);
    }
    if triangles.is_empty() {
        return None;
    }
    let built = Arc::new(MeshWall { triangles, low, high });
    let mut cache = MESH_CACHE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let table = cache.get_or_insert_with(HashMap::new);
    table.retain(|_, cached| cached.source.strong_count() > 0);
    if table.len() >= MOST_CACHED_WALLS {
        table.clear();
    }
    table.insert(
        key,
        CachedWall {
            source: Arc::downgrade(mesh),
            wall: built.clone(),
        },
    );
    Some(built)
}

fn is_uniform_scale(scale: Vector) -> bool {
    let close = |one: f64, other: f64| (one - other).abs() < UNIFORM_TOLERANCE * one.abs().max(other.abs()).max(1.0);
    close(scale.x, scale.y) && close(scale.x, scale.z)
}

fn geometry_real(geometry: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    runtime::imp_for(geometry, selector).map_or(0.0, |function| {
        let read: extern "C" fn(Id, usize) -> f64 = unsafe { std::mem::transmute(function) };
        let value = read(geometry, selector);
        if value.is_finite() {
            value.max(0.0)
        } else {
            0.0
        }
    })
}

fn strike_wall(wall: &Wall, from: Vector, to: Vector) -> Option<Strike> {
    let start = wall.place.own_point(from);
    let end = wall.place.own_point(to);
    match &wall.shape {
        WallShape::Floor => strike_floor(start, end).map(|hit| outward(hit, &wall.place)),
        WallShape::Sphere { radius } => strike_sphere(start, end, *radius).map(|hit| outward(hit, &wall.place)),
        WallShape::Mesh(mesh) => {
            let line_low = start.least(end);
            let line_high = start.most(end);
            if line_high.x + GAP < mesh.low.x
                || line_low.x - GAP > mesh.high.x
                || line_high.y + GAP < mesh.low.y
                || line_low.y - GAP > mesh.high.y
                || line_high.z + GAP < mesh.low.z
                || line_low.z - GAP > mesh.high.z
            {
                return None;
            }
            let mut best: Option<Strike> = None;
            for corners in &mesh.triangles {
                if let Some(hit) = strike_triangle(corners, start, end) {
                    if best.is_none_or(|previous| hit.part < previous.part) {
                        best = Some(hit);
                    }
                }
            }
            best.map(|hit| outward(hit, &wall.place))
        }
        WallShape::Solid(shape) => ray(shape, &wall.place, from, to, true),
    }
}

fn outward(hit: Strike, place: &Place) -> Strike {
    Strike {
        part: hit.part,
        at: place.out(hit.at),
        normal: place.turn.of(hit.normal),
    }
}

/// Analytic floor plane at `y = 0`, hitting inclusively when `end.y <= 0`.
fn strike_floor(start: Vector, end: Vector) -> Option<Strike> {
    if start.y >= 0.0 && end.y <= 0.0 && start.y > end.y {
        let part = start.y / (start.y - end.y);
        let mut at = start + (end - start) * part;
        at.y = 0.0;
        return Some(Strike {
            part,
            at,
            normal: FLOOR_NORMAL,
        });
    }
    None
}

/// Analytic sphere centered at the origin with outward normal.
fn strike_sphere(start: Vector, end: Vector, radius: f64) -> Option<Strike> {
    let travel = end - start;
    let length_squared = travel.dot(travel);
    if length_squared <= 1e-18 {
        return None;
    }
    let half_projection = start.dot(travel);
    let outside = start.dot(start) - radius * radius;
    let discriminant = half_projection * half_projection - length_squared * outside;
    if discriminant < 0.0 {
        return None;
    }
    let root = discriminant.sqrt();
    let enter = (-half_projection - root) / length_squared;
    let leave = (-half_projection + root) / length_squared;
    let part = if (0.0..=1.0).contains(&enter) {
        enter
    } else if (0.0..=1.0).contains(&leave) {
        leave
    } else {
        return None;
    };
    let at = start + travel * part;
    let normal = at.unit()?;
    Some(Strike { part, at, normal })
}

/// Two-sided triangle intersection whose normal follows Apple's inward cross-product convention `(third - first) x (second - first)`.
fn strike_triangle(corners: &[Vector; 3], start: Vector, end: Vector) -> Option<Strike> {
    let edge_one = corners[1] - corners[0];
    let edge_two = corners[2] - corners[0];
    let outward_normal = edge_one.cross(edge_two).unit()?;
    let travel = end - start;
    let along = travel.dot(outward_normal);
    if along.abs() <= 1e-18 {
        return None;
    }
    let part = (corners[0] - start).dot(outward_normal) / along;
    if !(0.0..=1.0).contains(&part) {
        return None;
    }
    let at = start + travel * part;
    let inside = (0..3).all(|side| {
        let edge = corners[(side + 1) % 3] - corners[side];
        edge.cross(at - corners[side]).dot(outward_normal) >= -1e-9 * edge.dot(edge)
    });
    inside.then_some(Strike {
        part,
        at,
        normal: outward_normal * -1.0,
    })
}
