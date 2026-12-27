//! SpriteKit warp-mesh geometry rendering, warp animations, and 2D IK reach joint solver.
//!
//! Used by `super::{missing_methods, more_actions, newer_calls, newer_nodes, piece_makers}`.
//! Stores `SKWarpGeometryGrid` vertex arrays, tessellates warped `SKSpriteNode` meshes into
//! textured quads, interpolates `SKAction` warp sequences, and solves 2D inverse-kinematics
//! chains honoring `SKReachConstraints`.
//!
//! Uses `super::{action, bridge, node_query, piece_makers, pieces, state}`,
//! `crate::apple::core_data::collections`, `crate::apple::graphics::{drawing, geometry}`,
//! `crate::apple::shared::{counted, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `WarpGridData` table, mesh tessellation for `add_sprite`, warp-action
//! interpolation, and cyclic-coordinate-descent IK reach solver with angle limits.

use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::sync::{Arc, Mutex, OnceLock};

use super::action::{make_action, ActionKind, ActionSpec};
use super::bridge::RetainedObject;
use super::more_actions::{MoreKind, Progress};
use super::node_query::world_transform;
use super::piece_makers::{part_of, shade_on, tint_of};
use super::pieces::{Item, Piece, Quad, Source};
use super::shading::Edge;
use super::state::{SpriteState, TextureState, NODES};
use super::FILTERING_NEAREST;
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::Bitmap;
use crate::apple::graphics::geometry::{self, Point, Transform};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const MAX_GRID_SIDE: isize = 256;
const MAX_SUBDIVISION: usize = 4;
const MAX_IK_CHAIN: usize = 64;
const IK_ITERATIONS: usize = 12;

/// Stored source and destination vertex positions for an `SKWarpGeometryGrid`.
#[derive(Clone, Default)]
pub(super) struct WarpGridData {
    pub(super) columns: isize,
    pub(super) rows: isize,
    pub(super) sources: Vec<[f32; 2]>,
    pub(super) destinations: Vec<[f32; 2]>,
}

fn grid_table() -> &'static Mutex<HashMap<Id, WarpGridData>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, WarpGridData>>> = OnceLock::new();
    TABLE.get_or_init(|| {
        runtime::on_object_finished(forget_warp_grid);
        Mutex::new(HashMap::new())
    })
}

fn forget_warp_grid(object: Id) {
    if let Some(table) = Some(grid_table()) {
        table
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&object);
    }
}

/// Builds uniform `(columns + 1) * (rows + 1)` grid positions in `[0, 1]^2`.
pub(super) fn default_grid_vertices(columns: isize, rows: isize) -> Vec<[f32; 2]> {
    let cols = columns.clamp(1, MAX_GRID_SIDE) as usize;
    let rws = rows.clamp(1, MAX_GRID_SIDE) as usize;
    let mut points = Vec::with_capacity((cols + 1) * (rws + 1));
    for row in 0..=rws {
        for column in 0..=cols {
            points.push([column as f32 / cols as f32, row as f32 / rws as f32]);
        }
    }
    points
}

/// Stores explicit source and destination vertex arrays for `grid`.
pub(super) fn store_warp_grid(
    grid: Id,
    columns: isize,
    rows: isize,
    sources: Vec<[f32; 2]>,
    destinations: Vec<[f32; 2]>,
) {
    let cols = columns.clamp(1, MAX_GRID_SIDE);
    let rws = rows.clamp(1, MAX_GRID_SIDE);
    property_set(grid, "columns", cols as u64);
    property_set(grid, "rows", rws as u64);
    property_set(grid, "numberOfColumns", cols as u64);
    property_set(grid, "numberOfRows", rws as u64);
    grid_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            grid,
            WarpGridData {
                columns: cols,
                rows: rws,
                sources,
                destinations,
            },
        );
}

/// Returns the vertex data for `grid`, synthesising a uniform grid if only dimensions were set.
pub(super) fn read_warp_grid(grid: Id) -> Option<WarpGridData> {
    if grid == 0 {
        return None;
    }
    if let Some(found) = grid_table()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&grid)
        .cloned()
    {
        return Some(found);
    }
    let columns = property_get(grid, "columns")
        .or_else(|| property_get(grid, "numberOfColumns"))
        .unwrap_or(1) as isize;
    let rows = property_get(grid, "rows")
        .or_else(|| property_get(grid, "numberOfRows"))
        .unwrap_or(1) as isize;
    let defaults = default_grid_vertices(columns, rows);
    Some(WarpGridData {
        columns: columns.clamp(1, MAX_GRID_SIDE),
        rows: rows.clamp(1, MAX_GRID_SIDE),
        sources: defaults.clone(),
        destinations: defaults,
    })
}

fn sample_grid(
    vertices: &[[f32; 2]],
    stride: usize,
    column: usize,
    row: usize,
    horizontal: f64,
    vertical: f64,
) -> [f64; 2] {
    let bottom_left_index = row * stride + column;
    let bottom_right_index = bottom_left_index + 1;
    let top_left_index = (row + 1) * stride + column;
    let top_right_index = top_left_index + 1;
    let bottom_left = vertices.get(bottom_left_index).copied().unwrap_or([0.0, 0.0]);
    let bottom_right = vertices.get(bottom_right_index).copied().unwrap_or(bottom_left);
    let top_left = vertices.get(top_left_index).copied().unwrap_or(bottom_left);
    let top_right = vertices.get(top_right_index).copied().unwrap_or(bottom_left);
    let blend = |axis: usize| {
        let bottom = f64::from(bottom_left[axis]) * (1.0 - horizontal) + f64::from(bottom_right[axis]) * horizontal;
        let top = f64::from(top_left[axis]) * (1.0 - horizontal) + f64::from(top_right[axis]) * horizontal;
        bottom * (1.0 - vertical) + top * vertical
    };
    [blend(0), blend(1)]
}

/// Emits warped mesh quads for `sprite` when `item.node` has an `SKWarpGeometryGrid`.
pub(super) fn try_emit_warped_sprite(
    pieces: &mut Vec<Piece>,
    sprite: &SpriteState,
    item: &Item,
    texture: &TextureState,
    bitmap: &Arc<Bitmap>,
) -> bool {
    let warp_id = property_get(item.node, "warpGeometry").unwrap_or(0) as Id;
    let Some(grid) = read_warp_grid(warp_id) else {
        return false;
    };
    let columns = grid.columns.max(1) as usize;
    let rows = grid.rows.max(1) as usize;
    let stride = columns + 1;
    if grid.sources.len() < stride * (rows + 1) || grid.destinations.len() < stride * (rows + 1) {
        return false;
    }
    let width = sprite.size.width;
    let height = sprite.size.height;
    let left = -width * sprite.anchor_point.x;
    let bottom = -height * sprite.anchor_point.y;
    let subdivisions = (property_get(item.node, "subdivisionLevels").unwrap_or(1) as usize).clamp(1, MAX_SUBDIVISION);
    let step = 1.0 / subdivisions as f64;
    let tint = tint_of(sprite.color, sprite.color_blend_factor, item.alpha);
    let nearest = texture.filtering_mode == FILTERING_NEAREST;

    for row in 0..rows {
        for column in 0..columns {
            for sub_y in 0..subdivisions {
                let vertical_start = sub_y as f64 * step;
                let vertical_end = (sub_y + 1) as f64 * step;
                for sub_x in 0..subdivisions {
                    let horizontal_start = sub_x as f64 * step;
                    let horizontal_end = (sub_x + 1) as f64 * step;
                    let dest_bottom_left = sample_grid(
                        &grid.destinations,
                        stride,
                        column,
                        row,
                        horizontal_start,
                        vertical_start,
                    );
                    let dest_bottom_right =
                        sample_grid(&grid.destinations, stride, column, row, horizontal_end, vertical_start);
                    let dest_top_left =
                        sample_grid(&grid.destinations, stride, column, row, horizontal_start, vertical_end);
                    let source_bottom_left =
                        sample_grid(&grid.sources, stride, column, row, horizontal_start, vertical_start);
                    let source_top_right =
                        sample_grid(&grid.sources, stride, column, row, horizontal_end, vertical_end);

                    let point_bottom_left = (
                        left + dest_bottom_left[0] * width,
                        bottom + dest_bottom_left[1] * height,
                    );
                    let point_bottom_right = (
                        left + dest_bottom_right[0] * width,
                        bottom + dest_bottom_right[1] * height,
                    );
                    let point_top_left = (left + dest_top_left[0] * width, bottom + dest_top_left[1] * height);
                    // Unit square: (0,0) = top-left, (1,0) = top-right, (0,1) = bottom-left.
                    let local_quad = Transform {
                        a: point_bottom_right.0 - point_bottom_left.0,
                        b: point_bottom_right.1 - point_bottom_left.1,
                        c: point_bottom_left.0 - point_top_left.0,
                        d: point_bottom_left.1 - point_top_left.1,
                        tx: point_top_left.0,
                        ty: point_top_left.1,
                    };
                    let place = geometry::concat(local_quad, item.to_pixel);
                    let shade = shade_on(&place, sprite.shader, sprite.attribute_values, Edge::Free);
                    pieces.push(Piece::Quad(Quad {
                        place,
                        source: Source::Picture(bitmap.clone()),
                        part: part_of(
                            texture,
                            (
                                source_bottom_left[0],
                                source_bottom_left[1],
                                source_top_right[0],
                                source_top_right[1],
                            ),
                        ),
                        tint,
                        nearest,
                        blend_mode: sprite.blend_mode,
                        shade,
                    }));
                }
            }
        }
    }
    true
}

// ----- SKAction warp animation -----

/// Creates an `SKAction` interpolating `node.warpGeometry` from its current warp to `target`.
pub(super) fn make_warp_to(target: Id, duration: f64) -> Id {
    let warps = if target != 0 {
        vec![RetainedObject::keep(target)]
    } else {
        Vec::new()
    };
    let times = vec![duration.max(0.0)];
    make_action(ActionSpec::new(
        ActionKind::More(MoreKind::Warp {
            warps,
            times,
            restore: false,
        }),
        duration.max(0.0),
    ))
}

/// Creates an `SKAction` animating through `warps_array` at cumulative `times_array`.
pub(super) fn make_animate_warps(warps_array: Id, times_array: Id, restore: bool) -> Id {
    let warp_ids = collections::array_items(warps_array);
    let time_ids = collections::array_items(times_array);
    let count = warp_ids.len().min(time_ids.len());
    let mut warps = Vec::with_capacity(count);
    let mut times = Vec::with_capacity(count);
    for index in 0..count {
        warps.push(RetainedObject::keep(warp_ids[index]));
        let seconds = if collections::is_number(time_ids[index]) {
            collections::number_as_f64(time_ids[index]).max(0.0)
        } else {
            0.0
        };
        times.push(seconds);
    }
    let duration = times.last().copied().unwrap_or(0.0);
    make_action(ActionSpec::new(
        ActionKind::More(MoreKind::Warp { warps, times, restore }),
        duration,
    ))
}

fn interpolate_grid(from: &WarpGridData, to: &WarpGridData, fraction: f64) -> Id {
    let clamped = fraction.clamp(0.0, 1.0) as f32;
    let inverse = 1.0 - clamped;
    let count = to.destinations.len();
    let mut sources = Vec::with_capacity(count);
    let mut destinations = Vec::with_capacity(count);
    for index in 0..count {
        let source_start = from.sources.get(index).copied().unwrap_or(to.sources[index]);
        let source_end = to.sources[index];
        sources.push([
            source_start[0] * inverse + source_end[0] * clamped,
            source_start[1] * inverse + source_end[1] * clamped,
        ]);
        let dest_start = from.destinations.get(index).copied().unwrap_or(to.destinations[index]);
        let dest_end = to.destinations[index];
        destinations.push([
            dest_start[0] * inverse + dest_end[0] * clamped,
            dest_start[1] * inverse + dest_end[1] * clamped,
        ]);
    }
    let class = runtime::class_named("SKWarpGeometryGrid");
    let instance = runtime::alloc_instance(class);
    store_warp_grid(instance, to.columns, to.rows, sources, destinations);
    counted::autorelease(instance)
}

/// Applies one frame of a warp action onto `node`.
pub(super) fn apply_warp(
    node: Id,
    initial_warp: Id,
    warps: &[Arc<RetainedObject>],
    times: &[f64],
    restore: bool,
    progress: Progress,
) {
    if warps.is_empty() {
        return;
    }
    if progress.share >= 1.0 && restore {
        runtime::send(node, "setWarpGeometry:", &[initial_warp]);
        return;
    }
    let total = times.last().copied().unwrap_or(0.0);
    let elapsed = total * progress.share.clamp(0.0, 1.0);

    let first_data = read_warp_grid(warps[0].object()).unwrap_or_default();
    let start_data = read_warp_grid(initial_warp).unwrap_or_else(|| {
        let defaults = default_grid_vertices(first_data.columns, first_data.rows);
        WarpGridData {
            columns: first_data.columns,
            rows: first_data.rows,
            sources: defaults.clone(),
            destinations: defaults,
        }
    });

    if warps.len() == 1 {
        let blended = interpolate_grid(&start_data, &first_data, progress.share);
        runtime::send(node, "setWarpGeometry:", &[blended]);
        return;
    }

    let mut segment = 0usize;
    while segment + 1 < times.len() && elapsed > times[segment + 1] {
        segment += 1;
    }
    if elapsed <= times[0] {
        let fraction = if times[0] > 0.0 { elapsed / times[0] } else { 1.0 };
        let blended = interpolate_grid(&start_data, &first_data, fraction);
        runtime::send(node, "setWarpGeometry:", &[blended]);
        return;
    }
    let next = (segment + 1).min(warps.len() - 1);
    let from_data = read_warp_grid(warps[segment].object()).unwrap_or_else(|| start_data.clone());
    let to_data = read_warp_grid(warps[next].object()).unwrap_or_else(|| from_data.clone());
    let span = (times[next] - times[segment]).max(1e-9);
    let fraction = if next == segment {
        1.0
    } else {
        ((elapsed - times[segment]) / span).clamp(0.0, 1.0)
    };
    let blended = interpolate_grid(&from_data, &to_data, fraction);
    runtime::send(node, "setWarpGeometry:", &[blended]);
}

// ----- 2D Inverse Kinematics (CCD) Reach Solver -----

/// Target of a reach action: either a fixed scene point or a live `SKNode`.
#[derive(Clone)]
pub(super) enum ReachTarget {
    Point(Point),
    Node(Arc<RetainedObject>),
}

/// Creates a duration- or velocity-driven `SKAction` solving IK from `node` up to `root`.
pub(super) fn make_reach(target: ReachTarget, root: Id, duration: f64, velocity: f64) -> Id {
    let effective_duration = if duration > 0.0 {
        duration
    } else if velocity > 0.0 {
        // Velocity-based reach runs until convergence (bounded cleanly for finite action duration).
        (1000.0 / velocity).clamp(0.1, 4.0)
    } else {
        0.0
    };
    make_action(ActionSpec::new(
        ActionKind::More(MoreKind::Reach {
            target,
            root: (root != 0).then(|| RetainedObject::keep(root)),
            velocity,
        }),
        effective_duration,
    ))
}

fn normalize_angle(mut angle: f64) -> f64 {
    while angle > PI {
        angle -= TAU;
    }
    while angle < -PI {
        angle += TAU;
    }
    angle
}

fn clamp_joint_constraints(joint: Id, angle: f64) -> f64 {
    let constraints = runtime::send(joint, "reachConstraints", &[]);
    if constraints == 0 {
        return angle;
    }
    let read_f64 = |selector_name: &str, fallback: f64| -> f64 {
        let selector = runtime::sel(selector_name);
        match runtime::imp_for(constraints, selector) {
            Some(imp) => {
                let func: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(imp) };
                func(constraints, selector)
            }
            None => fallback,
        }
    };
    let lower = read_f64("lowerAngleLimit", -TAU);
    let upper = read_f64("upperAngleLimit", TAU);
    if lower <= upper {
        angle.clamp(lower, upper)
    } else {
        angle
    }
}

fn parent_of(node: Id) -> Id {
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&node))
        .map_or(0, |state| state.parent)
}

fn world_origin(node: Id) -> Point {
    let transform = world_transform(node);
    let (x, y) = geometry::apply(transform, 0.0, 0.0);
    Point { x, y }
}

/// Runs Cyclic Coordinate Descent along the parent chain from `node` up to `root`.
pub(super) fn apply_reach(
    node: Id,
    root: Option<&Arc<RetainedObject>>,
    target: &ReachTarget,
    velocity: f64,
    progress: Progress,
) {
    let target_point = match target {
        ReachTarget::Point(point) => *point,
        ReachTarget::Node(target_node) => world_origin(target_node.object()),
    };
    let root_id = root.map_or(0, |held| held.object());

    // Build joint chain starting at node's parent and walking up to root (inclusive).
    let mut chain = Vec::new();
    let mut current = parent_of(node);
    while current != 0 && chain.len() < MAX_IK_CHAIN {
        chain.push(current);
        if current == root_id {
            break;
        }
        current = parent_of(current);
    }
    if chain.is_empty() {
        return;
    }

    let step_gain = if progress.share >= 1.0 || velocity > 0.0 {
        1.0
    } else {
        progress.share.clamp(0.15, 1.0)
    };
    let max_step_distance = if velocity > 0.0 && progress.seconds_added > 0.0 {
        velocity * progress.seconds_added
    } else {
        f64::INFINITY
    };

    for _ in 0..IK_ITERATIONS {
        let end_now = world_origin(node);
        let dist = (target_point.x - end_now.x).hypot(target_point.y - end_now.y);
        if dist < 1e-3 {
            break;
        }
        let step_target = if dist > max_step_distance && max_step_distance.is_finite() {
            let ratio = max_step_distance / dist;
            Point {
                x: end_now.x + (target_point.x - end_now.x) * ratio,
                y: end_now.y + (target_point.y - end_now.y) * ratio,
            }
        } else {
            target_point
        };
        for &joint in &chain {
            let pivot = world_origin(joint);
            let effector = world_origin(node);
            let to_end_x = effector.x - pivot.x;
            let to_end_y = effector.y - pivot.y;
            let to_goal_x = step_target.x - pivot.x;
            let to_goal_y = step_target.y - pivot.y;
            if to_end_x.hypot(to_end_y) < 1e-6 || to_goal_x.hypot(to_goal_y) < 1e-6 {
                continue;
            }
            let current_angle = to_end_y.atan2(to_end_x);
            let goal_angle = to_goal_y.atan2(to_goal_x);
            let delta = normalize_angle(goal_angle - current_angle) * step_gain;
            let mut updated = {
                let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                guard
                    .as_ref()
                    .and_then(|map| map.get(&joint))
                    .map_or(0.0, |state| state.z_rotation)
            };
            updated = clamp_joint_constraints(joint, updated + delta);
            let mut guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(state) = guard.as_mut().and_then(|map| map.get_mut(&joint)) {
                state.z_rotation = updated;
            }
        }
    }
}
