//! 2D collision detection geometry and `SKPhysicsWorld` point, rect, and raycast queries.
//!
//! Used by `physics_engine` (`detect_collision`) and `physics_world` (registering `bodyAtPoint:`,
//! `bodyInRect:`, `bodyAlongRayStart:end:`, and block enumeration methods).
//!
//! Uses `super::{node_query, physics, physics_engine, physics_world, state}`,
//! `crate::apple::graphics::geometry`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! Main parts, in order: `detect_collision` narrow-phase geometry solvers, ray-box intersection,
//! and `SKPhysicsWorld` Objective-C query methods.

use super::node_query::world_transform;
use super::physics::{BodyShape, BODIES};
use super::physics_engine::{CollisionHit, SimBody};
use super::physics_world::WORLDS;
use super::state::NODES;
use super::{bounded, Vector};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// Detects overlap between two simulated physics bodies and computes contact normal and depth.
pub(super) fn detect_collision(first: &SimBody, second: &SimBody) -> Option<CollisionHit> {
    match (&first.shape, &second.shape) {
        (
            BodyShape::Circle {
                radius: first_radius,
                center: first_center,
            },
            BodyShape::Circle {
                radius: second_radius,
                center: second_center,
            },
        ) => {
            let first_x = first.world_x + first_center.x;
            let first_y = first.world_y + first_center.y;
            let second_x = second.world_x + second_center.x;
            let second_y = second.world_y + second_center.y;
            let delta_x = second_x - first_x;
            let delta_y = second_y - first_y;
            let sum_radius = first_radius + second_radius;
            let distance_squared = delta_x * delta_x + delta_y * delta_y;
            if distance_squared >= sum_radius * sum_radius {
                return None;
            }
            let distance = distance_squared.sqrt();
            let (normal_x, normal_y) = if distance > 1e-6 {
                (delta_x / distance, delta_y / distance)
            } else {
                (1.0, 0.0)
            };
            Some(CollisionHit {
                normal_x,
                normal_y,
                penetration: sum_radius - distance,
                contact_point: Point {
                    x: first_x + normal_x * *first_radius,
                    y: first_y + normal_y * *first_radius,
                },
            })
        }
        (BodyShape::Circle { radius, center }, BodyShape::EdgeLoopRect { rect }) => collide_circle_inside_edge_rect(
            first.world_x + center.x,
            first.world_y + center.y,
            *radius,
            Rect::new(
                second.world_x + rect.origin.x,
                second.world_y + rect.origin.y,
                rect.size.width,
                rect.size.height,
            ),
            false,
        ),
        (BodyShape::EdgeLoopRect { rect }, BodyShape::Circle { radius, center }) => collide_circle_inside_edge_rect(
            second.world_x + center.x,
            second.world_y + center.y,
            *radius,
            Rect::new(
                first.world_x + rect.origin.x,
                first.world_y + rect.origin.y,
                rect.size.width,
                rect.size.height,
            ),
            true,
        ),
        (_, BodyShape::EdgeLoopRect { rect }) => collide_box_inside_edge_rect(
            world_bounds(first),
            Rect::new(
                second.world_x + rect.origin.x,
                second.world_y + rect.origin.y,
                rect.size.width,
                rect.size.height,
            ),
            false,
        ),
        (BodyShape::EdgeLoopRect { rect }, _) => collide_box_inside_edge_rect(
            world_bounds(second),
            Rect::new(
                first.world_x + rect.origin.x,
                first.world_y + rect.origin.y,
                rect.size.width,
                rect.size.height,
            ),
            true,
        ),
        (BodyShape::Circle { radius, center }, _) => collide_circle_vs_box(
            first.world_x + center.x,
            first.world_y + center.y,
            *radius,
            world_bounds(second),
            false,
        ),
        (_, BodyShape::Circle { radius, center }) => collide_circle_vs_box(
            second.world_x + center.x,
            second.world_y + center.y,
            *radius,
            world_bounds(first),
            true,
        ),
        _ => collide_box_vs_box(world_bounds(first), world_bounds(second)),
    }
}

pub(super) extern "C" fn world_body_at_point(this: Id, _selector: Sel, point: Point) -> Id {
    bodies_in_world(this)
        .into_iter()
        .find(|(_, bounds)| {
            point.x >= bounds.origin.x
                && point.x <= bounds.origin.x + bounds.size.width
                && point.y >= bounds.origin.y
                && point.y <= bounds.origin.y + bounds.size.height
        })
        .map_or(0, |(body, _)| body)
}

pub(super) extern "C" fn world_body_in_rect(this: Id, _selector: Sel, rect: Rect) -> Id {
    bodies_in_world(this)
        .into_iter()
        .find(|(_, bounds)| {
            rect.origin.x < bounds.origin.x + bounds.size.width
                && rect.origin.x + rect.size.width > bounds.origin.x
                && rect.origin.y < bounds.origin.y + bounds.size.height
                && rect.origin.y + rect.size.height > bounds.origin.y
        })
        .map_or(0, |(body, _)| body)
}

pub(super) extern "C" fn world_enumerate_point(this: Id, _selector: Sel, point: Point, block: usize) {
    if block == 0 {
        return;
    }
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let function: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop: u8 = 0;
    for (body, bounds) in bodies_in_world(this) {
        if point.x >= bounds.origin.x
            && point.x <= bounds.origin.x + bounds.size.width
            && point.y >= bounds.origin.y
            && point.y <= bounds.origin.y + bounds.size.height
        {
            function(block, body, &mut stop);
            if stop != 0 {
                break;
            }
        }
    }
}

pub(super) extern "C" fn world_enumerate_rect(this: Id, _selector: Sel, rect: Rect, block: usize) {
    if block == 0 {
        return;
    }
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let function: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut stop: u8 = 0;
    for (body, bounds) in bodies_in_world(this) {
        if rect.origin.x < bounds.origin.x + bounds.size.width
            && rect.origin.x + rect.size.width > bounds.origin.x
            && rect.origin.y < bounds.origin.y + bounds.size.height
            && rect.origin.y + rect.size.height > bounds.origin.y
        {
            function(block, body, &mut stop);
            if stop != 0 {
                break;
            }
        }
    }
}

pub(super) extern "C" fn world_body_along_ray(this: Id, _selector: Sel, start: Point, end: Point) -> Id {
    bodies_in_world(this)
        .into_iter()
        .filter_map(|(body, bounds)| ray_box_hit(start, end, bounds).map(|(time, _, _)| (time, body)))
        .min_by(|left, right| left.0.total_cmp(&right.0))
        .map_or(0, |(_, body)| body)
}

pub(super) extern "C" fn world_enumerate_ray(this: Id, _selector: Sel, start: Point, end: Point, block: usize) {
    if block == 0 {
        return;
    }
    let invoke = unsafe { (*(block as *const BlockHeader)).invoke };
    if invoke == 0 {
        return;
    }
    let function: extern "C" fn(usize, Id, Point, Vector, *mut u8) = unsafe { std::mem::transmute(invoke) };
    let mut hits: Vec<(f64, Id, Point, Vector)> = bodies_in_world(this)
        .into_iter()
        .filter_map(|(body, bounds)| {
            ray_box_hit(start, end, bounds).map(|(time, point, normal)| (time, body, point, normal))
        })
        .collect();
    hits.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut stop: u8 = 0;
    for (_, body, point, normal) in hits {
        function(block, body, point, normal, &mut stop);
        if stop != 0 {
            break;
        }
    }
}

fn world_bounds(body: &SimBody) -> Rect {
    let local = body.shape.local_bounds();
    Rect::new(
        body.world_x + local.origin.x,
        body.world_y + local.origin.y,
        local.size.width,
        local.size.height,
    )
}

fn collide_circle_vs_box(
    circle_x: f64,
    circle_y: f64,
    radius: f64,
    box_rect: Rect,
    flip_normal: bool,
) -> Option<CollisionHit> {
    let closest_x = bounded(circle_x, box_rect.origin.x, box_rect.origin.x + box_rect.size.width);
    let closest_y = bounded(circle_y, box_rect.origin.y, box_rect.origin.y + box_rect.size.height);
    let delta_x = closest_x - circle_x;
    let delta_y = closest_y - circle_y;
    let distance_squared = delta_x * delta_x + delta_y * delta_y;
    if distance_squared >= radius * radius {
        return None;
    }
    let distance = distance_squared.sqrt();
    let (mut normal_x, mut normal_y, penetration) = if distance > 1e-6 {
        (delta_x / distance, delta_y / distance, radius - distance)
    } else {
        (0.0, -1.0, radius)
    };
    if flip_normal {
        normal_x = -normal_x;
        normal_y = -normal_y;
    }
    Some(CollisionHit {
        normal_x,
        normal_y,
        penetration,
        contact_point: Point {
            x: closest_x,
            y: closest_y,
        },
    })
}

fn collide_circle_inside_edge_rect(
    circle_x: f64,
    circle_y: f64,
    radius: f64,
    frame: Rect,
    flip_normal: bool,
) -> Option<CollisionHit> {
    let candidates = [
        (
            (frame.origin.x + radius) - circle_x,
            -1.0,
            0.0,
            Point {
                x: frame.origin.x,
                y: circle_y,
            },
        ),
        (
            (circle_x + radius) - (frame.origin.x + frame.size.width),
            1.0,
            0.0,
            Point {
                x: frame.origin.x + frame.size.width,
                y: circle_y,
            },
        ),
        (
            (frame.origin.y + radius) - circle_y,
            0.0,
            -1.0,
            Point {
                x: circle_x,
                y: frame.origin.y,
            },
        ),
        (
            (circle_y + radius) - (frame.origin.y + frame.size.height),
            0.0,
            1.0,
            Point {
                x: circle_x,
                y: frame.origin.y + frame.size.height,
            },
        ),
    ];
    deepest_edge_hit(&candidates, flip_normal)
}

fn collide_box_inside_edge_rect(body_box: Rect, frame: Rect, flip_normal: bool) -> Option<CollisionHit> {
    let center_x = body_box.origin.x + body_box.size.width * 0.5;
    let center_y = body_box.origin.y + body_box.size.height * 0.5;
    let candidates = [
        (
            frame.origin.x - body_box.origin.x,
            -1.0,
            0.0,
            Point {
                x: frame.origin.x,
                y: center_y,
            },
        ),
        (
            (body_box.origin.x + body_box.size.width) - (frame.origin.x + frame.size.width),
            1.0,
            0.0,
            Point {
                x: frame.origin.x + frame.size.width,
                y: center_y,
            },
        ),
        (
            frame.origin.y - body_box.origin.y,
            0.0,
            -1.0,
            Point {
                x: center_x,
                y: frame.origin.y,
            },
        ),
        (
            (body_box.origin.y + body_box.size.height) - (frame.origin.y + frame.size.height),
            0.0,
            1.0,
            Point {
                x: center_x,
                y: frame.origin.y + frame.size.height,
            },
        ),
    ];
    deepest_edge_hit(&candidates, flip_normal)
}

fn deepest_edge_hit(candidates: &[(f64, f64, f64, Point)], flip_normal: bool) -> Option<CollisionHit> {
    let sign = if flip_normal { -1.0 } else { 1.0 };
    let mut best: Option<CollisionHit> = None;
    for &(penetration, normal_x, normal_y, contact_point) in candidates {
        if penetration > 0.0 && best.as_ref().is_none_or(|current| penetration > current.penetration) {
            best = Some(CollisionHit {
                normal_x: normal_x * sign,
                normal_y: normal_y * sign,
                penetration,
                contact_point,
            });
        }
    }
    best
}

fn collide_box_vs_box(first: Rect, second: Rect) -> Option<CollisionHit> {
    let first_half_w = first.size.width * 0.5;
    let first_half_h = first.size.height * 0.5;
    let second_half_w = second.size.width * 0.5;
    let second_half_h = second.size.height * 0.5;
    let first_center_x = first.origin.x + first_half_w;
    let first_center_y = first.origin.y + first_half_h;
    let second_center_x = second.origin.x + second_half_w;
    let second_center_y = second.origin.y + second_half_h;
    let delta_x = second_center_x - first_center_x;
    let delta_y = second_center_y - first_center_y;
    let overlap_x = first_half_w + second_half_w - delta_x.abs();
    if overlap_x <= 0.0 {
        return None;
    }
    let overlap_y = first_half_h + second_half_h - delta_y.abs();
    if overlap_y <= 0.0 {
        return None;
    }
    if overlap_x < overlap_y {
        let sign = if delta_x < 0.0 { -1.0 } else { 1.0 };
        Some(CollisionHit {
            normal_x: sign,
            normal_y: 0.0,
            penetration: overlap_x,
            contact_point: Point {
                x: first_center_x + sign * first_half_w,
                y: (first_center_y + second_center_y) * 0.5,
            },
        })
    } else {
        let sign = if delta_y < 0.0 { -1.0 } else { 1.0 };
        Some(CollisionHit {
            normal_x: 0.0,
            normal_y: sign,
            penetration: overlap_y,
            contact_point: Point {
                x: (first_center_x + second_center_x) * 0.5,
                y: first_center_y + sign * first_half_h,
            },
        })
    }
}

fn bodies_in_world(world: Id) -> Vec<(Id, Rect)> {
    let Some(scene) = WORLDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&world))
        .map(|state| state.scene)
    else {
        return Vec::new();
    };
    let pairs: Vec<(Id, Id)> = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stack = vec![scene];
        let mut found = Vec::new();
        while let Some(current) = stack.pop() {
            let Some(state) = guard.as_ref().and_then(|map| map.get(&current)) else {
                continue;
            };
            if state.physics_body != 0 {
                found.push((current, state.physics_body));
            }
            for &child in &state.children {
                stack.push(child);
            }
        }
        found
    };
    let mut boxes = Vec::new();
    for (node, body) in pairs {
        let transform = world_transform(node);
        let local = BODIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|map| map.get(&body))
            .map(|state| state.shape.local_bounds())
            .unwrap_or_default();
        boxes.push((
            body,
            Rect::new(
                transform.tx + local.origin.x,
                transform.ty + local.origin.y,
                local.size.width,
                local.size.height,
            ),
        ));
    }
    boxes
}

fn ray_box_hit(start: Point, end: Point, bounds: Rect) -> Option<(f64, Point, Vector)> {
    let delta_x = end.x - start.x;
    let delta_y = end.y - start.y;
    let mut time_min = 0.0f64;
    let mut time_max = 1.0f64;
    let mut hit_normal = Vector::default();

    for (axis_start, axis_delta, min_bound, max_bound, axis_normal) in [
        (
            start.x,
            delta_x,
            bounds.origin.x,
            bounds.origin.x + bounds.size.width,
            Vector { x: 1.0, y: 0.0 },
        ),
        (
            start.y,
            delta_y,
            bounds.origin.y,
            bounds.origin.y + bounds.size.height,
            Vector { x: 0.0, y: 1.0 },
        ),
    ] {
        if axis_delta.abs() < 1e-9 {
            if axis_start < min_bound || axis_start > max_bound {
                return None;
            }
        } else {
            let inverse = 1.0 / axis_delta;
            let mut enter = (min_bound - axis_start) * inverse;
            let mut exit = (max_bound - axis_start) * inverse;
            let mut sign = -1.0;
            if enter > exit {
                std::mem::swap(&mut enter, &mut exit);
                sign = 1.0;
            }
            if enter > time_min {
                time_min = enter;
                hit_normal = Vector {
                    x: axis_normal.x * sign,
                    y: axis_normal.y * sign,
                };
            }
            time_max = time_max.min(exit);
            if time_min > time_max {
                return None;
            }
        }
    }
    Some((
        time_min,
        Point {
            x: start.x + delta_x * time_min,
            y: start.y + delta_y * time_min,
        },
        hit_normal,
    ))
}
