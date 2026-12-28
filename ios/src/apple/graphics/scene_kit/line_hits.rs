//! What a straight line through a scene hits: finding what is under a finger.
//!
//! Used by `super::scene_view` for touches and by `super::node_world` for lines a game draws. Uses
//! `super::{bending, geometry, math, node, node_hierarchy, physics, scene_names, scene_queries}`.
//!
//! The shapes are taken as they are seen: bent by their bones, and leaving out hidden things. What
//! else counts is up to the options a game passes, as Apple's pages describe them. When a game names
//! no way of searching, every node gives its nearest hit, nearest node first.
//!
//! Main parts, in order: `Search` (the options), `hits_under`, `hits_between`, one node's hits, and
//! the line against a box and a triangle.

use super::bending::{bends, mesh_now};
use super::geometry::{geometry_bounds, geometry_effective_material_count, DecodedMesh};
use super::math::{
    matrix4_multiply, matrix4_transform_direction, matrix4_transform_point, matrix4_transpose, matrix4_try_invert,
    vector3_add, vector3_cross, vector3_dot, vector3_length, vector3_normalize, vector3_scale, vector3_sub, ScnMatrix4,
    ScnVector3,
};
use super::node::node_world_matrix;
use super::node_hierarchy::walk_subtree;
use super::physics::{make_hit_test_result, HitTestState};
use super::primitive_meshes::map_box_hit;
use super::scene_names::{bits_option, flag_option, option};
use super::scene_queries::{unproject_screen_point, CameraMatrices};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const CLOSEST: usize = 0;
const ALL: usize = 1;
const ANY: usize = 2;
/// How far a line goes on when the camera's far end doesn't stop it.
const VERY_FAR: f32 = 1.0e6;

/// Which hits a game wants.
struct Search {
    root: Id,
    mode: Option<usize>,
    front_only: bool,
    boxes_only: bool,
    with_children: bool,
    with_hidden: bool,
    categories: usize,
    within_depth: bool,
}

impl Search {
    fn from_options(options: Id, root: Id) -> Search {
        let mode = match option(options, "SCNHitTestOptionSearchMode") {
            0 if flag_option(options, "SCNHitTestFirstFoundOnlyKey", false) => Some(ANY),
            0 => Some(CLOSEST),
            mode => Some(collections::number_as_f64(mode) as usize),
        };
        Search {
            root: Some(option(options, "SCNHitTestRootNodeKey"))
                .filter(|&given| given != 0)
                .unwrap_or(root),
            mode,
            front_only: flag_option(options, "SCNHitTestBackFaceCullingKey", true),
            boxes_only: flag_option(options, "SCNHitTestBoundingBoxOnlyKey", false),
            with_children: !flag_option(options, "SCNHitTestIgnoreChildNodesKey", false),
            with_hidden: !flag_option(options, "SCNHitTestIgnoreHiddenNodesKey", true),
            categories: bits_option(options, "SCNHitTestOptionCategoryBitMask"),
            within_depth: flag_option(options, "SCNHitTestClipToZRangeKey", true),
        }
    }
}

/// What is under a point of the view, `size` being the view's.
pub(super) fn hits_under(
    root: Id,
    camera: &CameraMatrices,
    (x, y): (f32, f32),
    (width, height): (f32, f32),
    options: Id,
) -> Vec<Id> {
    if root == 0 || !(width > 0.0 && height > 0.0) {
        return Vec::new();
    }
    let at_depth = |z: f32| unproject_screen_point(camera, ScnVector3 { x, y, z }, width, height);
    let (mut from, mut to) = (at_depth(0.0), at_depth(1.0));
    let search = Search::from_options(options, root);
    if !search.within_depth {
        let ahead = vector3_normalize(vector3_sub(to, from));
        let to_near = vector3_dot(vector3_sub(from, camera.eye), ahead).max(0.0);
        to = vector3_add(from, vector3_scale(ahead, VERY_FAR));
        from = vector3_sub(from, vector3_scale(ahead, to_near));
    }
    search_line(&search, from, to)
}

/// What the straight line between two points of the scene goes through in the tree below `root`.
pub(super) fn hits_between(root: Id, from: ScnVector3, to: ScnVector3, options: Id) -> Vec<Id> {
    search_line(&Search::from_options(options, root), from, to)
}

fn search_line(search: &Search, from: ScnVector3, to: ScnVector3) -> Vec<Id> {
    let line = Line {
        from,
        to,
        length: vector3_length(vector3_sub(to, from)),
    };
    // Also leaves out lines that aren't numbers.
    if !(line.length > 0.0 && line.length.is_finite()) {
        return Vec::new();
    }
    let mut nodes = Vec::new();
    walk_subtree(search.root, (), |node, state, _| {
        // A hidden node cannot be hit, and neither can anything below it.
        if state.hidden && !search.with_hidden {
            return None;
        }
        if state.geometry != 0 && state.category_bit_mask & search.categories != 0 {
            nodes.push((node, state.geometry));
        }
        search.with_children.then_some(())
    });
    let mut hits = Vec::new();
    for (node, geometry) in nodes {
        let mut found = node_hits(search, &line, node, geometry);
        found.sort_by(|first, second| first.0.total_cmp(&second.0));
        if search.mode != Some(ALL) {
            found.truncate(1);
        }
        hits.append(&mut found);
        if search.mode == Some(ANY) && !hits.is_empty() {
            break;
        }
    }
    hits.sort_by(|first, second| first.0.total_cmp(&second.0));
    if search.mode == Some(CLOSEST) {
        hits.truncate(1);
    }
    hits.into_iter()
        .map(|(_, state)| counted::autorelease(make_hit_test_result(state)))
        .collect()
}

// ----- One node -----

struct Line {
    from: ScnVector3,
    to: ScnVector3,
    length: f32,
}

/// Where a line met a surface, as a share of the line's length.
struct Met {
    share: f32,
    normal: ScnVector3,
    part: usize,
    face: usize,
    /// Its spots in pictures, by the first and by the second set.
    picture_place: [f32; 4],
}

/// A node's hits, each with its distance from the line's start.
fn node_hits(search: &Search, line: &Line, node: Id, geometry: Id) -> Vec<(f32, HitTestState)> {
    let world = node_world_matrix(node);
    // A node scaled to nothing has no inverse and shows nothing to hit.
    let Some(into_node) = matrix4_try_invert(world) else {
        return Vec::new();
    };
    let ends = |into: ScnMatrix4| [line.from, line.to].map(|point| matrix4_transform_point(into, point));
    let bent = bends(node);
    let bounds = geometry_bounds(geometry);
    let through_box = bounds.and_then(|bounds| {
        let [from, to] = ends(into_node);
        met_box(from, vector3_sub(to, from), bounds.minimum, bounds.maximum)
    });
    // What bends can reach out of the box of its resting shape.
    if through_box.is_none() && bounds.is_some() && (search.boxes_only || !bent) {
        return Vec::new();
    }
    let (met, into_mesh) = if search.boxes_only {
        (through_box.into_iter().collect(), into_node)
    } else {
        let (mesh, own_standing) = mesh_now(node, geometry, world, line.from);
        let standing = own_standing.unwrap_or(world);
        let Some(into_mesh) = matrix4_try_invert(standing) else {
            return Vec::new();
        };
        let [from, to] = ends(into_mesh);
        // Told in the mesh's own space, so a mirrored node keeps its front sides, as when it is drawn.
        let mut hits = met_mesh(&mesh, from, vector3_sub(to, from), search.front_only);
        if runtime::is_kind_of(geometry, runtime::class_named("SCNBox")) {
            let material_count = geometry_effective_material_count(geometry);
            for hit in &mut hits {
                (hit.part, hit.face) = map_box_hit(&mesh.element_triangles, material_count, hit.part, hit.face);
            }
        }
        (hits, into_mesh)
    };
    // A direction square to a surface stays square to it when turned the other way round.
    let [normal_out, normal_in] = [into_mesh, matrix4_multiply(world, into_mesh)].map(matrix4_transpose);
    met.into_iter()
        .map(|met| {
            let place = vector3_add(line.from, vector3_scale(vector3_sub(line.to, line.from), met.share));
            let local_normal = vector3_normalize(matrix4_transform_direction(normal_in, met.normal));
            let state = HitTestState {
                node,
                geometry_index: met.part as isize,
                face_index: met.face as isize,
                local_coordinates: matrix4_transform_point(into_node, place),
                world_coordinates: place,
                local_normal,
                world_normal: vector3_normalize(matrix4_transform_direction(normal_out, met.normal)),
                model_transform: world,
                texture_coordinates: met.picture_place,
            };
            (met.share * line.length, state)
        })
        .collect()
}

/// Every triangle of a mesh the line goes through.
fn met_mesh(mesh: &DecodedMesh, from: ScnVector3, along: ScnVector3, front_only: bool) -> Vec<Met> {
    let side = |to: ScnVector3, from: ScnVector3| vector3_normalize(vector3_sub(to, from));
    let mut met = Vec::new();
    for (part, triangles) in mesh.element_triangles.iter().enumerate() {
        for (face, corners) in triangles.iter().enumerate() {
            let places = corners.map(|corner| mesh.positions[corner]);
            let Some((share, second, third)) = met_triangle(from, along, places, front_only) else {
                continue;
            };
            let [first, middle, last] = places;
            let on_picture = corners.map(|corner| mesh.spots(corner));
            let weights = [1.0 - second - third, second, third];
            let mixed = |part: usize| (0..3).map(|corner| on_picture[corner][part] * weights[corner]).sum();
            met.push(Met {
                share,
                // Of sides made one long first, since the triangles of a small model are tiny.
                normal: vector3_cross(side(middle, first), side(last, first)),
                part,
                face,
                picture_place: [0, 1, 2, 3].map(mixed),
            });
        }
    }
    met
}

/// Where a line enters a box; at its very start when it starts inside.
fn met_box(from: ScnVector3, along: ScnVector3, low: ScnVector3, high: ScnVector3) -> Option<Met> {
    let axes = [
        (from.x, along.x, low.x, high.x, [1.0, 0.0, 0.0]),
        (from.y, along.y, low.y, high.y, [0.0, 1.0, 0.0]),
        (from.z, along.z, low.z, high.z, [0.0, 0.0, 1.0]),
    ];
    let (mut enters, mut leaves, mut normal) = (0.0f32, 1.0f32, vector3_scale(along, -1.0));
    for (start, slope, low, high, axis) in axes {
        if !low.is_finite() || !high.is_finite() || low > high {
            return None;
        }
        if slope == 0.0 {
            if start < low || start > high {
                return None;
            }
            continue;
        }
        let sides = [(low - start) / slope, (high - start) / slope];
        let first = sides[0].min(sides[1]);
        if first > enters {
            enters = first;
            let [x, y, z] = axis.map(|part: f32| -part * slope.signum());
            normal = ScnVector3 { x, y, z };
        }
        leaves = leaves.min(sides[0].max(sides[1]));
    }
    (enters <= leaves).then_some(Met {
        share: enters,
        normal,
        part: 0,
        face: 0,
        picture_place: [0.0; 4],
    })
}

/// Where along the line a triangle is met, and the weights of its second and third corners there.
///
/// Counted in `f64`, with no smallest size: a model may be built from very small triangles.
fn met_triangle(
    from: ScnVector3,
    along: ScnVector3,
    corners: [ScnVector3; 3],
    front_only: bool,
) -> Option<(f32, f32, f32)> {
    if !corners
        .iter()
        .all(|point| point.x.is_finite() && point.y.is_finite() && point.z.is_finite())
    {
        return None;
    }
    let wide = |vector: ScnVector3| [vector.x, vector.y, vector.z].map(f64::from);
    let minus = |one: [f64; 3], other: [f64; 3]| [0, 1, 2].map(|axis| one[axis] - other[axis]);
    let dot = |one: [f64; 3], other: [f64; 3]| (0..3).map(|axis| one[axis] * other[axis]).sum::<f64>();
    let cross = |one: [f64; 3], other: [f64; 3]| {
        [(1, 2), (2, 0), (0, 1)].map(|(next, last)| one[next] * other[last] - one[last] * other[next])
    };
    let [first, second, third] = corners.map(wide);
    let along = wide(along);
    let (to_second, to_third) = (minus(second, first), minus(third, first));
    let across = cross(along, to_third);
    // Above 0 when the line comes from the front: the side its corners go around against the clock.
    let facing = dot(to_second, across);
    if facing == 0.0 || !facing.is_finite() || (front_only && facing < 0.0) {
        return None;
    }
    let offset = minus(wide(from), first);
    let second_weight = dot(offset, across) / facing;
    let beside = cross(offset, to_second);
    let third_weight = dot(along, beside) / facing;
    let share = dot(to_third, beside) / facing;
    let inside = second_weight >= 0.0 && third_weight >= 0.0 && second_weight + third_weight <= 1.0;
    (inside && (0.0..=1.0).contains(&share)).then_some((share as f32, second_weight as f32, third_weight as f32))
}
