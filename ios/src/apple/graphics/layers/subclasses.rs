//! `CAGradientLayer`, `CAReplicatorLayer`, and `CAShapeLayer` subclasses of `CALayer`.
//!
//! Used by `super::register`, `graphics::drawing::render`, and `graphics::pictures` to query gradient
//! stops, replicator steps, and shape fill/stroke styles. Uses `super::{appearance, key_value, state}`,
//! `super::super::{drawing, geometry}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::shared::{object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default constants, public query helpers (`gradient_stops`, `gradient_points`,
//! `replication`, `shape_fill`, `shape_look`, `shape_line`), `register`, and subclass Objective-C
//! property accessors.

use super::super::drawing::{self, StrokeStyle};
use super::super::geometry::{Point, Transform3D, IDENTITY_3D};
use super::appearance::hold_path;
use super::key_value::number_value;
use super::state::{get_point, is_kind, read, set_point, with};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{Id, Sel};

const INSTANCE_SIZE: usize = 8;
const MAX_REPLICATOR_INSTANCES: isize = 1024;
const DEFAULT_MITER_LIMIT: f64 = 10.0;
const OPAQUE_BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

/// Returns the gradient's colours (straight RGBA) and stop positions in `0.0..=1.0`.
///
/// Stops spread evenly across `[0.0, 1.0]` when `locations` is unset or does not match `colors`.
pub fn gradient_stops(layer: Id) -> Vec<([f64; 4], f64)> {
    let colors = gradient_colors(layer, 0);
    let colors: Vec<[f64; 4]> = if colors == 0 {
        Vec::new()
    } else {
        collections::array_items(colors)
    }
    .into_iter()
    .filter_map(drawing::color_rgba)
    .collect();
    let locations = gradient_locations(layer, 0);
    let locations: Vec<f64> = if locations == 0 {
        Vec::new()
    } else {
        collections::array_items(locations)
            .into_iter()
            .map(number_value)
            .collect()
    };
    let count = colors.len();
    colors
        .into_iter()
        .enumerate()
        .map(|(i, color)| {
            (
                color,
                if locations.len() == count {
                    locations[i]
                } else if count > 1 {
                    i as f64 / (count - 1) as f64
                } else {
                    0.0
                },
            )
        })
        .collect()
}

/// Returns a gradient layer's `(startPoint, endPoint)` in unit-square coordinates.
pub fn gradient_points(layer: Id) -> (Point, Point) {
    (gradient_start(layer, 0), gradient_end(layer, 0))
}

/// Returns `(instance_count, instance_transform, instance_delay)` for a `CAReplicatorLayer`.
///
/// Non-replicator layers report `(1, IDENTITY_3D, 0.0)`.
pub fn replication(layer: Id) -> (usize, Transform3D, f64) {
    if !is_kind(layer, "CAReplicatorLayer") {
        return (1, IDENTITY_3D, 0.0);
    }
    (
        replicator_count(layer, 0).clamp(0, MAX_REPLICATOR_INSTANCES) as usize,
        read(layer, |state| state.instance_transform),
        replicator_delay(layer, 0),
    )
}

/// Returns a shape layer's fill colour, defaulting to opaque black until explicitly set (`nil` clears fill).
pub fn shape_fill(layer: Id) -> Id {
    match property_get(layer, "fillColor") {
        Some(color) => color as Id,
        None => drawing::make_color(OPAQUE_BLACK),
    }
}

/// Returns `(path, fill_color, stroke_color, even_odd)` for a `CAShapeLayer`.
pub fn shape_look(layer: Id) -> (Id, Id, Id, bool) {
    let rule = shape_fill_rule(layer, 0);
    let even_odd = rule != 0 && string::get(rule) == "even-odd";
    (
        shape_path(layer, 0),
        shape_fill(layer),
        shape_stroke_color(layer, 0),
        even_odd,
    )
}

/// Returns the stroke width, cap, join, miter limit, and dash pattern for a `CAShapeLayer`.
pub fn shape_line(layer: Id) -> StrokeStyle {
    let named = |value: Id, names: [&str; 3]| {
        if value == 0 {
            0
        } else {
            names.iter().position(|&name| name == string::get(value)).unwrap_or(0) as i32
        }
    };
    let pattern = shape_dash(layer, 0);
    let lengths: Vec<f64> = if pattern == 0 {
        Vec::new()
    } else {
        collections::array_items(pattern)
            .into_iter()
            .map(number_value)
            .collect()
    };
    StrokeStyle {
        width: shape_line_width(layer, 0),
        cap: named(shape_line_cap(layer, 0), ["butt", "round", "square"]),
        join: named(shape_line_join(layer, 0), ["miter", "round", "bevel"]),
        miter_limit: shape_miter(layer, 0),
        dash: (!lengths.is_empty()).then(|| (shape_dash_phase(layer, 0), lengths)),
    }
}

/// Defines `CAGradientLayer`, `CAReplicatorLayer`, and `CAShapeLayer` and registers their methods.
pub(super) fn register() {
    let gradient = define_class("CAGradientLayer", "CALayer", INSTANCE_SIZE);
    methods(
        gradient,
        &[
            ("colors", gradient_colors as usize),
            ("setColors:", gradient_set_colors as usize),
            ("locations", gradient_locations as usize),
            ("setLocations:", gradient_set_locations as usize),
            ("startPoint", gradient_start as usize),
            ("setStartPoint:", gradient_set_start as usize),
            ("endPoint", gradient_end as usize),
            ("setEndPoint:", gradient_set_end as usize),
            ("type", gradient_type as usize),
            ("setType:", gradient_set_type as usize),
        ],
    );

    let replicator = define_class("CAReplicatorLayer", "CALayer", INSTANCE_SIZE);
    methods(
        replicator,
        &[
            ("instanceCount", replicator_count as usize),
            ("setInstanceCount:", replicator_set_count as usize),
            ("instanceDelay", replicator_delay as usize),
            ("setInstanceDelay:", replicator_set_delay as usize),
            ("instanceTransform", replicator_transform as usize),
            ("setInstanceTransform:", replicator_set_transform as usize),
            ("instanceColor", replicator_color as usize),
            ("setInstanceColor:", replicator_set_color as usize),
            ("preservesDepth", replicator_preserves_depth as usize),
            ("setPreservesDepth:", replicator_set_preserves_depth as usize),
            ("instanceRedOffset", replicator_red as usize),
            ("setInstanceRedOffset:", replicator_set_red as usize),
            ("instanceGreenOffset", replicator_green as usize),
            ("setInstanceGreenOffset:", replicator_set_green as usize),
            ("instanceBlueOffset", replicator_blue as usize),
            ("setInstanceBlueOffset:", replicator_set_blue as usize),
            ("instanceAlphaOffset", replicator_alpha as usize),
            ("setInstanceAlphaOffset:", replicator_set_alpha as usize),
        ],
    );

    let shape = define_class("CAShapeLayer", "CALayer", INSTANCE_SIZE);
    methods(
        shape,
        &[
            ("path", shape_path as usize),
            ("setPath:", shape_set_path as usize),
            ("fillColor", shape_fill_color as usize),
            ("setFillColor:", shape_set_fill_color as usize),
            ("strokeColor", shape_stroke_color as usize),
            ("setStrokeColor:", shape_set_stroke_color as usize),
            ("lineWidth", shape_line_width as usize),
            ("setLineWidth:", shape_set_line_width as usize),
            ("strokeStart", shape_stroke_start as usize),
            ("setStrokeStart:", shape_set_stroke_start as usize),
            ("strokeEnd", shape_stroke_end as usize),
            ("setStrokeEnd:", shape_set_stroke_end as usize),
            ("lineCap", shape_line_cap as usize),
            ("setLineCap:", shape_set_line_cap as usize),
            ("lineJoin", shape_line_join as usize),
            ("setLineJoin:", shape_set_line_join as usize),
            ("lineDashPattern", shape_dash as usize),
            ("setLineDashPattern:", shape_set_dash as usize),
            ("lineDashPhase", shape_dash_phase as usize),
            ("setLineDashPhase:", shape_set_dash_phase as usize),
            ("fillRule", shape_fill_rule as usize),
            ("setFillRule:", shape_set_fill_rule as usize),
            ("miterLimit", shape_miter as usize),
            ("setMiterLimit:", shape_set_miter as usize),
        ],
    );
}

// ----- CAGradientLayer -----

define_property!(gradient_colors, gradient_store_colors, "colors", copy, 0);
define_property!(gradient_locations, gradient_set_locations, "locations", copy, 0);
define_property!(gradient_type, gradient_set_type, "gradientType", id, 0);

pub(super) extern "C" fn gradient_set_colors(this: Id, selector: Sel, value: Id) {
    gradient_store_colors(this, selector, value);
}

extern "C" fn gradient_start(this: Id, _: Sel) -> Point {
    get_point(this, ("startX", "startY"), Point { x: 0.5, y: 0.0 })
}

extern "C" fn gradient_set_start(this: Id, _: Sel, point: Point) {
    set_point(this, ("startX", "startY"), point);
}

extern "C" fn gradient_end(this: Id, _: Sel) -> Point {
    get_point(this, ("endX", "endY"), Point { x: 0.5, y: 1.0 })
}

extern "C" fn gradient_set_end(this: Id, _: Sel, point: Point) {
    set_point(this, ("endX", "endY"), point);
}

// ----- CAReplicatorLayer -----

define_property!(replicator_count, replicator_set_count, "instanceCount", isize, 1);
define_property!(replicator_delay, replicator_set_delay, "instanceDelay", f64, 0.0);
define_property!(replicator_color, replicator_set_color, "instanceColor", id, 0);
define_property!(
    replicator_preserves_depth,
    replicator_set_preserves_depth,
    "preservesDepth",
    bool,
    false
);
define_property!(replicator_red, replicator_set_red, "instanceRedOffset", f32, 0.0);
define_property!(replicator_green, replicator_set_green, "instanceGreenOffset", f32, 0.0);
define_property!(replicator_blue, replicator_set_blue, "instanceBlueOffset", f32, 0.0);
define_property!(replicator_alpha, replicator_set_alpha, "instanceAlphaOffset", f32, 0.0);

extern "C" fn replicator_transform(this: Id, _: Sel) -> Transform3D {
    read(this, |state| state.instance_transform)
}

extern "C" fn replicator_set_transform(this: Id, _: Sel, transform: Transform3D) {
    with(this, |state| state.instance_transform = transform);
}

// ----- CAShapeLayer -----

define_property!(shape_path, shape_store_path, "path", id, 0);
define_property!(shape_stroke_color, shape_set_stroke_color, "strokeColor", id, 0);
define_property!(shape_line_width, shape_set_line_width, "lineWidth", f64, 1.0);
define_property!(shape_stroke_start, shape_set_stroke_start, "strokeStart", f64, 0.0);
define_property!(shape_stroke_end, shape_set_stroke_end, "strokeEnd", f64, 1.0);
define_property!(shape_line_cap, shape_set_line_cap, "lineCap", id, 0);
define_property!(shape_line_join, shape_set_line_join, "lineJoin", id, 0);
// Copied (matching Core Animation's `copy`): mutating the caller's array later marks nothing.
define_property!(shape_dash, shape_set_dash, "lineDashPattern", copy, 0);
define_property!(shape_dash_phase, shape_set_dash_phase, "lineDashPhase", f64, 0.0);
define_property!(shape_fill_rule, shape_set_fill_rule, "fillRule", id, 0);
define_property!(shape_miter, shape_set_miter, "miterLimit", f64, DEFAULT_MITER_LIMIT);

extern "C" fn shape_set_path(this: Id, selector: Sel, path: Id) {
    hold_path(this, "path", path);
    shape_store_path(this, selector, path);
}

extern "C" fn shape_fill_color(this: Id, _: Sel) -> Id {
    shape_fill(this)
}

extern "C" fn shape_set_fill_color(this: Id, _: Sel, color: Id) {
    property_set_object(this, "fillColor", color);
}
