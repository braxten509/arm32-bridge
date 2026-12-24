//! `SKNode` scene-graph transforms, frames, hit testing, and name pattern search.
//!
//! Used by `node`, `sprites`, `action_engine`, `physics_engine`, `scene`, `render`, and `view`
//! to compute local/world affine transforms, bounding frames, wildcard/`//` name lookups, and
//! front-to-back point hit tests.
//!
//! Uses `super::{bridge, scene, state}`, `crate::apple::graphics::{drawing, geometry}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: tree-depth constant, transform and frame helpers, name pattern matching
//! (`find_child_by_name`, `matching_nodes`), hit testing (`nodes_at_point_in`), and geometry math.

use super::bridge::class_is;
use super::state::{NodeState, LABELS, NODES, SHAPES, SPRITES};
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{self, Point, Rect, Transform, IDENTITY};
use crate::apple_objects::runtime::Id;

pub(super) const MAX_TREE_DEPTH: usize = 256;

/// Returns `node`'s parent node, or `0`.
pub(super) fn parent_of(node: Id) -> Id {
    NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node))
        .map_or(0, |state| state.parent)
}

/// Returns a cloned snapshot of `node`'s direct children.
pub(super) fn children_of(node: Id) -> Vec<Id> {
    NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node))
        .map(|state| state.children.clone())
        .unwrap_or_default()
}

/// Returns the enclosing `SKScene` for `node` (or `node` itself if it is an `SKScene`), else `0`.
pub(super) fn scene_of(node: Id) -> Id {
    if node == 0 {
        return 0;
    }
    let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut current = node;
    for _ in 0..MAX_TREE_DEPTH {
        if current == 0 {
            return 0;
        }
        if class_is(current, "SKScene") {
            return current;
        }
        current = guard
            .as_ref()
            .and_then(|map| map.get(&current))
            .map_or(0, |state| state.parent);
    }
    0
}

/// Builds the local 2D affine transform from `state`'s position, rotation, and scale.
pub(super) fn local_transform(state: &NodeState) -> Transform {
    let cosine = state.z_rotation.cos();
    let sine = state.z_rotation.sin();
    Transform {
        a: cosine * state.x_scale,
        b: sine * state.x_scale,
        c: -sine * state.y_scale,
        d: cosine * state.y_scale,
        tx: state.position.x,
        ty: state.position.y,
    }
}

/// Computes `node`'s transform into root/scene coordinates.
pub(super) fn world_transform(node: Id) -> Transform {
    if node == 0 {
        return IDENTITY;
    }
    let chain = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut list = Vec::new();
        let mut current = node;
        for _ in 0..MAX_TREE_DEPTH {
            if current == 0 {
                break;
            }
            if let Some(state) = guard.as_ref().and_then(|map| map.get(&current)) {
                list.push(local_transform(state));
                current = state.parent;
            } else {
                break;
            }
        }
        list
    };
    let mut combined = IDENTITY;
    for transform in chain.into_iter().rev() {
        combined = geometry::concat(transform, combined);
    }
    combined
}

/// Returns `node`'s unrotated local content rectangle in `node`'s own coordinate space.
pub(super) fn local_content_rect(node: Id) -> Rect {
    if let Some(sprite) = SPRITES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node).cloned())
    {
        return Rect::new(
            -sprite.size.width * sprite.anchor_point.x,
            -sprite.size.height * sprite.anchor_point.y,
            sprite.size.width,
            sprite.size.height,
        );
    }
    if let Some(shape) = SHAPES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node).cloned())
    {
        if shape.path != 0 {
            return drawing::path_bounds(shape.path);
        }
    }
    if let Some(label) = LABELS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node).cloned())
    {
        if let Some(text) = label.text.as_deref().filter(|value| !value.is_empty()) {
            let max_width = if label.preferred_max_layout_width > 0.0 {
                label.preferred_max_layout_width
            } else {
                10_000.0
            };
            let (width, height) = drawing::text_box(
                text,
                &(label.font_name.clone(), label.font_size),
                max_width,
                label.number_of_lines,
                label.line_break_mode,
            );
            let origin_x = match label.horizontal_alignment {
                super::LABEL_ALIGN_HORIZONTAL_LEFT => 0.0,
                super::LABEL_ALIGN_HORIZONTAL_RIGHT => -width,
                _ => -width * 0.5,
            };
            let origin_y = match label.vertical_alignment {
                super::LABEL_ALIGN_VERTICAL_TOP => -height,
                super::LABEL_ALIGN_VERTICAL_BOTTOM => 0.0,
                super::LABEL_ALIGN_VERTICAL_CENTER => -height * 0.5,
                _ => -height * 0.2,
            };
            return Rect::new(origin_x, origin_y, width, height);
        }
    }
    if class_is(node, "SKScene") {
        return super::scene::scene_local_rect(node);
    }
    Rect::default()
}

/// Returns `node`'s frame rectangle expressed in its parent's coordinate space.
pub(super) fn node_frame(node: Id) -> Rect {
    let local = local_content_rect(node);
    let transform = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .as_ref()
            .and_then(|map| map.get(&node))
            .map(local_transform)
            .unwrap_or(IDENTITY)
    };
    transform_rect(local, transform)
}

/// Computes the union of `node`'s own frame and all descendants' frames in `node`'s parent space.
pub(super) fn accumulated_frame(node: Id) -> Rect {
    let self_transform = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard
            .as_ref()
            .and_then(|map| map.get(&node))
            .map(local_transform)
            .unwrap_or(IDENTITY)
    };
    accumulated_in_transform(node, self_transform).unwrap_or(Rect::new(self_transform.tx, self_transform.ty, 0.0, 0.0))
}

/// Finds the first node matching SpriteKit search expression `pattern` starting at `root`.
pub(super) fn find_child_by_name(root: Id, pattern: &str) -> Id {
    matching_nodes(root, pattern).into_iter().next().unwrap_or(0)
}

/// Finds all nodes matching SpriteKit search expression `pattern` (supports `*`, `//`, `/`, `..`).
pub(super) fn matching_nodes(root: Id, pattern: &str) -> Vec<Id> {
    if root == 0 || pattern.is_empty() {
        return Vec::new();
    }
    if let Some(recursive) = pattern.strip_prefix("//") {
        let search_root = scene_of(root);
        let start = if search_root != 0 { search_root } else { root };
        let mut results = Vec::new();
        collect_recursive_matches(start, recursive, &mut results, 0);
        return results;
    }
    let (start_node, trimmed) = if let Some(from_root) = pattern.strip_prefix('/') {
        let scene = scene_of(root);
        (if scene != 0 { scene } else { root }, from_root)
    } else {
        (root, pattern)
    };
    let segments: Vec<&str> = trimmed.split('/').filter(|segment| !segment.is_empty()).collect();
    if segments.is_empty() {
        return Vec::new();
    }
    let mut current_set = vec![start_node];
    for segment in segments {
        let mut next_set = Vec::new();
        for candidate in current_set {
            if segment == "." {
                next_set.push(candidate);
            } else if segment == ".." {
                let parent = parent_of(candidate);
                if parent != 0 {
                    next_set.push(parent);
                }
            } else {
                for child in children_of(candidate) {
                    if node_name_matches(child, segment) {
                        next_set.push(child);
                    }
                }
            }
        }
        current_set = next_set;
    }
    current_set
}

/// Returns all nodes in `root`'s visible subtree containing `point` (front-to-back order).
pub(super) fn nodes_at_point_in(root: Id, point: Point) -> Vec<Id> {
    let mut ordered = Vec::new();
    collect_hit_candidates(root, IDENTITY, &mut ordered, 0);
    ordered.sort_by(|left, right| left.1.total_cmp(&right.1).then_with(|| left.2.cmp(&right.2)));
    let mut hits = Vec::new();
    for (candidate, _z, _order, to_root) in ordered.into_iter().rev() {
        let Some(inverse) = geometry::invert(to_root) else {
            continue;
        };
        let (local_x, local_y) = geometry::apply(inverse, point.x, point.y);
        let bounds = local_content_rect(candidate);
        if point_in_rect(Point { x: local_x, y: local_y }, bounds) {
            hits.push(candidate);
        }
    }
    hits
}

/// Transforms `rect`'s four corners by `transform` and returns the enclosing axis-aligned rectangle.
pub(super) fn transform_rect(rect: Rect, transform: Transform) -> Rect {
    let corners = [
        (rect.origin.x, rect.origin.y),
        (rect.origin.x + rect.size.width, rect.origin.y),
        (rect.origin.x, rect.origin.y + rect.size.height),
        (rect.origin.x + rect.size.width, rect.origin.y + rect.size.height),
    ];
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (x, y) in corners {
        let (mapped_x, mapped_y) = geometry::apply(transform, x, y);
        min_x = min_x.min(mapped_x);
        max_x = max_x.max(mapped_x);
        min_y = min_y.min(mapped_y);
        max_y = max_y.max(mapped_y);
    }
    Rect::new(min_x, min_y, max_x - min_x, max_y - min_y)
}

/// Reports whether `point` lies inside non-empty `rect`.
pub(super) fn point_in_rect(point: Point, rect: Rect) -> bool {
    rect.size.width > 0.0
        && rect.size.height > 0.0
        && point.x >= rect.origin.x
        && point.x <= rect.origin.x + rect.size.width
        && point.y >= rect.origin.y
        && point.y <= rect.origin.y + rect.size.height
}

/// Reports whether two axis-aligned rectangles overlap.
pub(super) fn rects_intersect(first: Rect, second: Rect) -> bool {
    first.origin.x < second.origin.x + second.size.width
        && first.origin.x + first.size.width > second.origin.x
        && first.origin.y < second.origin.y + second.size.height
        && first.origin.y + first.size.height > second.origin.y
}

fn node_name_matches(node: Id, pattern: &str) -> bool {
    let name = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node))
        .and_then(|state| state.name.clone());
    match name {
        Some(text) => wildcard_matches(pattern, &text),
        None => pattern == "*",
    }
}

fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let pattern_chars: Vec<char> = pattern.chars().collect();
    let text_chars: Vec<char> = text.chars().collect();
    let mut pattern_index = 0;
    let mut text_index = 0;
    let mut star_pattern = None;
    let mut star_text = 0;
    while text_index < text_chars.len() {
        if pattern_index < pattern_chars.len() && pattern_chars[pattern_index] == text_chars[text_index] {
            pattern_index += 1;
            text_index += 1;
        } else if pattern_index < pattern_chars.len() && pattern_chars[pattern_index] == '*' {
            star_pattern = Some(pattern_index);
            star_text = text_index;
            pattern_index += 1;
        } else if let Some(star) = star_pattern {
            pattern_index = star + 1;
            star_text += 1;
            text_index = star_text;
        } else {
            return false;
        }
    }
    while pattern_index < pattern_chars.len() && pattern_chars[pattern_index] == '*' {
        pattern_index += 1;
    }
    pattern_index == pattern_chars.len()
}

fn collect_recursive_matches(node: Id, pattern: &str, results: &mut Vec<Id>, depth: usize) {
    if depth >= MAX_TREE_DEPTH {
        return;
    }
    for child in children_of(node) {
        if node_name_matches(child, pattern) {
            results.push(child);
        }
        collect_recursive_matches(child, pattern, results, depth + 1);
    }
}

fn collect_hit_candidates(
    node: Id,
    parent_transform: Transform,
    collected: &mut Vec<(Id, f64, usize, Transform)>,
    depth: usize,
) {
    if node == 0 || depth >= MAX_TREE_DEPTH {
        return;
    }
    let snapshot = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node).cloned())
        .unwrap_or_default();
    if snapshot.hidden || snapshot.alpha <= 0.0 {
        return;
    }
    let to_root = if depth == 0 {
        IDENTITY
    } else {
        geometry::concat(local_transform(&snapshot), parent_transform)
    };
    let order = collected.len();
    collected.push((node, snapshot.z_position, order, to_root));
    for child in snapshot.children {
        collect_hit_candidates(child, to_root, collected, depth + 1);
    }
}

fn union_rect(first: Option<Rect>, second: Option<Rect>) -> Option<Rect> {
    match (first, second) {
        (None, other) => other,
        (other, None) => other,
        (Some(left), Some(right)) => {
            let min_x = left.origin.x.min(right.origin.x);
            let min_y = left.origin.y.min(right.origin.y);
            let max_x = (left.origin.x + left.size.width).max(right.origin.x + right.size.width);
            let max_y = (left.origin.y + left.size.height).max(right.origin.y + right.size.height);
            Some(Rect::new(min_x, min_y, max_x - min_x, max_y - min_y))
        }
    }
}

fn accumulated_in_transform(node: Id, to_target: Transform) -> Option<Rect> {
    let local = local_content_rect(node);
    let mut combined = if local.size.width > 0.0 || local.size.height > 0.0 {
        Some(transform_rect(local, to_target))
    } else {
        None
    };
    for child in children_of(node) {
        let child_transform = {
            let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            guard
                .as_ref()
                .and_then(|map| map.get(&child))
                .map(local_transform)
                .unwrap_or(IDENTITY)
        };
        let child_to_target = geometry::concat(child_transform, to_target);
        combined = union_rect(combined, accumulated_in_transform(child, child_to_target));
    }
    combined
}
