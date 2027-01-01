//! Additional iOS 6.1 `CALayer` selectors not already registered by sibling layer submodules.
//!
//! Used by `super::register` to fill remaining Core Animation selectors (`contentsRect`,
//! `contentsCenter`, `anchorPointZ`, `containsPoint:`, `hitTest:`, `display*`, `layout*`,
//! `preferredFrameSize`, filter/magnification properties, and `initWithLayer:`) without
//! overriding any existing method implementation.
//!
//! Uses `super::{appearance, geometry, hierarchy, state}`, `graphics::drawing`, `core_data::{collections, string}`,
//! `graphics::geometry`, `shared::{object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: default constants, `register`, safe missing-method attachment helpers,
//! and `CALayer` Objective-C handlers.

use super::appearance::contents_gravity;
use super::geometry as layer_geometry;
use super::hierarchy;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::Stretch;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const ALL_EDGES_ANTIALIASED: u32 = 0xF;

/// Attaches remaining missing iOS 6.1 class and instance selectors onto `CALayer`.
pub(super) fn register(layer: Class) {
    add_missing_class_methods(
        layer,
        &[
            ("defaultValueForKey:", layer_default_value as usize),
            ("needsDisplayForKey:", layer_needs_display_for_key as usize),
        ],
    );
    add_missing_methods(
        layer,
        &[
            ("initWithLayer:", layer_init_with_layer as usize),
            ("contentsRect", layer_contents_rect as usize),
            ("setContentsRect:", layer_set_contents_rect as usize),
            ("contentsCenter", layer_contents_center as usize),
            ("setContentsCenter:", layer_set_contents_center as usize),
            ("anchorPointZ", layer_anchor_point_z as usize),
            ("setAnchorPointZ:", layer_set_anchor_point_z as usize),
            ("containsPoint:", layer_contains_point as usize),
            ("hitTest:", layer_hit_test as usize),
            ("display", layer_display as usize),
            ("displayIfNeeded", layer_display_if_needed as usize),
            ("needsDisplay", layer_needs_display as usize),
            ("setNeedsDisplayInRect:", layer_set_needs_display_rect as usize),
            ("layoutSublayers", layer_layout_sublayers as usize),
            ("layoutIfNeeded", layer_layout_if_needed as usize),
            ("needsLayout", layer_needs_layout as usize),
            ("setNeedsLayout", layer_set_needs_layout as usize),
            ("preferredFrameSize", layer_preferred_frame_size as usize),
            ("scrollPoint:", layer_scroll_point as usize),
            ("scrollRectToVisible:", layer_scroll_rect as usize),
            ("filters", layer_filters as usize),
            ("setFilters:", layer_set_filters as usize),
            ("backgroundFilters", layer_background_filters as usize),
            ("setBackgroundFilters:", layer_set_background_filters as usize),
            ("compositingFilter", layer_compositing_filter as usize),
            ("setCompositingFilter:", layer_set_compositing_filter as usize),
            ("magnificationFilter", layer_magnification_filter as usize),
            ("setMagnificationFilter:", layer_set_magnification_filter as usize),
            ("minificationFilter", layer_minification_filter as usize),
            ("setMinificationFilter:", layer_set_minification_filter as usize),
            ("minificationFilterBias", layer_minification_bias as usize),
            ("setMinificationFilterBias:", layer_set_minification_bias as usize),
            ("drawsAsynchronously", layer_draws_async as usize),
            ("setDrawsAsynchronously:", layer_set_draws_async as usize),
            ("edgeAntialiasingMask", layer_edge_mask as usize),
            ("setEdgeAntialiasingMask:", layer_set_edge_mask as usize),
            ("shouldArchiveValueForKey:", layer_should_archive as usize),
        ],
    );
}

fn add_missing_methods(class: Class, list: &[(&str, usize)]) {
    let missing: Vec<(&str, usize)> = list
        .iter()
        .copied()
        .filter(|&(name, _)| {
            let selector = runtime::sel(name);
            runtime::lock().lookup(class, selector).is_none()
        })
        .collect();
    if !missing.is_empty() {
        methods(class, &missing);
    }
}

fn add_missing_class_methods(class: Class, list: &[(&str, usize)]) {
    let missing: Vec<(&str, usize)> = list
        .iter()
        .copied()
        .filter(|&(name, _)| !runtime::responds(class, name))
        .collect();
    if !missing.is_empty() {
        class_methods(class, &missing);
    }
}

define_property!(layer_anchor_point_z, layer_set_anchor_point_z, "anchorPointZ", f64, 0.0);
define_property!(layer_filters, layer_set_filters, "filters", copy, 0);
define_property!(
    layer_background_filters,
    layer_set_background_filters,
    "backgroundFilters",
    copy,
    0
);
define_property!(
    layer_compositing_filter,
    layer_set_compositing_filter,
    "compositingFilter",
    id,
    0
);
define_property!(
    layer_draws_async,
    layer_set_draws_async,
    "drawsAsynchronously",
    bool,
    false
);

fn unit_rect_get(this: Id, prefix: &str) -> Rect {
    let read = |suffix: &str, fallback: f64| {
        let key: &'static str = match (prefix, suffix) {
            ("contentsRect", "x") => "contentsRect.x",
            ("contentsRect", "y") => "contentsRect.y",
            ("contentsRect", "w") => "contentsRect.w",
            ("contentsRect", _) => "contentsRect.h",
            (_, "x") => "contentsCenter.x",
            (_, "y") => "contentsCenter.y",
            (_, "w") => "contentsCenter.w",
            _ => "contentsCenter.h",
        };
        property_get(this, key).map(f64::from_bits).unwrap_or(fallback)
    };
    Rect::new(read("x", 0.0), read("y", 0.0), read("w", 1.0), read("h", 1.0))
}

fn unit_rect_set(this: Id, prefix: &str, rect: Rect) {
    let keys = if prefix == "contentsRect" {
        ["contentsRect.x", "contentsRect.y", "contentsRect.w", "contentsRect.h"]
    } else {
        [
            "contentsCenter.x",
            "contentsCenter.y",
            "contentsCenter.w",
            "contentsCenter.h",
        ]
    };
    property_set(this, keys[0], rect.origin.x.to_bits());
    property_set(this, keys[1], rect.origin.y.to_bits());
    property_set(this, keys[2], rect.size.width.to_bits());
    property_set(this, keys[3], rect.size.height.to_bits());
}

extern "C" fn layer_default_value(_: Class, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    match string::get(key).as_str() {
        "opacity" | "speed" | "contentsScale" | "rasterizationScale" => {
            crate::apple::shared::counted::autorelease(collections::number_float(1.0))
        }
        "doubleSided" => crate::apple::shared::counted::autorelease(collections::number_bool(true)),
        "magnificationFilter" | "minificationFilter" => string::make("linear"),
        "contentsGravity" => string::make("resize"),
        "edgeAntialiasingMask" => {
            crate::apple::shared::counted::autorelease(collections::number_int(ALL_EDGES_ANTIALIASED as i64))
        }
        _ => 0,
    }
}

extern "C" fn layer_needs_display_for_key(_: Class, _: Sel, key: Id) -> bool {
    key != 0 && matches!(string::get(key).as_str(), "bounds" | "contents" | "contentsScale")
}

extern "C" fn layer_init_with_layer(this: Id, _: Sel, other: Id) -> Id {
    let this = runtime::send(this, "init", &[]);
    if this == 0 || other == 0 {
        return this;
    }
    unit_rect_set(this, "contentsRect", unit_rect_get(other, "contentsRect"));
    unit_rect_set(this, "contentsCenter", unit_rect_get(other, "contentsCenter"));
    property_set(
        this,
        "anchorPointZ",
        property_get(other, "anchorPointZ").unwrap_or(0.0_f64.to_bits()),
    );
    this
}

extern "C" fn layer_contents_rect(this: Id, _: Sel) -> Rect {
    unit_rect_get(this, "contentsRect")
}

extern "C" fn layer_set_contents_rect(this: Id, _: Sel, rect: Rect) {
    unit_rect_set(this, "contentsRect", rect);
}

extern "C" fn layer_contents_center(this: Id, _: Sel) -> Rect {
    unit_rect_get(this, "contentsCenter")
}

extern "C" fn layer_set_contents_center(this: Id, _: Sel, rect: Rect) {
    unit_rect_set(this, "contentsCenter", rect);
}

/// How the layer's `contentsCenter` cuts contents of `width` by `height` pixels; none when they stretch evenly.
///
/// Apple cuts only contents that fill the layer (`contentsGravity` "resize").
pub fn contents_stretch(layer: Id, width: usize, height: usize) -> Option<Stretch> {
    let center = unit_rect_get(layer, "contentsCenter");
    Stretch::new(center, unit_rect_get(layer, "contentsRect"), width, height)
        .filter(|_| contents_gravity(layer) == "resize")
}

extern "C" fn layer_contains_point(this: Id, _: Sel, point: Point) -> bool {
    let bounds = layer_geometry::bounds(this);
    point.x >= bounds.origin.x
        && point.y >= bounds.origin.y
        && point.x <= bounds.origin.x + bounds.size.width
        && point.y <= bounds.origin.y + bounds.size.height
}

fn superlayer_to_local(layer: Id, point: Point) -> Option<Point> {
    let affine_selector = runtime::sel("affineTransform");
    if let Some(affine_imp) = runtime::imp_for(layer, affine_selector) {
        let get_affine: extern "C" fn(Id, Sel) -> crate::apple::graphics::geometry::Transform =
            unsafe { std::mem::transmute(affine_imp) };
        let affine = get_affine(layer, affine_selector);
        let determinant = affine.a * affine.d - affine.b * affine.c;
        if !determinant.is_finite() || determinant.abs() <= 1e-12 {
            return None;
        }
    }
    let selector = runtime::sel("convertPoint:fromLayer:");
    let implementation = runtime::imp_for(layer, selector)?;
    let parent = runtime::send(layer, "superlayer", &[]);
    let convert: extern "C" fn(Id, Sel, Point, Id) -> Point = unsafe { std::mem::transmute(implementation) };
    let local = convert(layer, selector, point, parent);
    (local.x.is_finite() && local.y.is_finite()).then_some(local)
}

fn hit_test_recursive(layer: Id, point_in_superlayer: Point, depth: usize) -> Id {
    if layer == 0 || depth >= 64 || super::appearance::hidden(layer) {
        return 0;
    }
    let Some(local) = superlayer_to_local(layer, point_in_superlayer) else {
        return 0;
    };
    let children = hierarchy::children(layer);
    for child in children.into_iter().rev() {
        let child_id = match child {
            hierarchy::Child::Layer(layer_id) => layer_id,
            hierarchy::Child::View(view_id) => runtime::send(view_id, "layer", &[]),
        };
        if child_id == 0 {
            continue;
        }
        let hit = hit_test_recursive(child_id, local, depth + 1);
        if hit != 0 {
            return hit;
        }
    }
    if layer_contains_point(layer, 0, local) {
        layer
    } else {
        0
    }
}

extern "C" fn layer_hit_test(this: Id, _: Sel, point: Point) -> Id {
    hit_test_recursive(this, point, 0)
}

extern "C" fn layer_display(this: Id, _: Sel) {
    property_set(this, "layerNeedsDisplay", 0);
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "displayLayer:") {
        runtime::send(delegate, "displayLayer:", &[this]);
    }
}

extern "C" fn layer_display_if_needed(this: Id, _: Sel) {
    if layer_needs_display(this, 0) {
        runtime::send(this, "display", &[]);
    }
}

extern "C" fn layer_needs_display(this: Id, _: Sel) -> bool {
    property_get(this, "layerNeedsDisplay").unwrap_or(0) != 0
}

extern "C" fn layer_set_needs_display_rect(this: Id, _: Sel, _rect: Rect) {
    property_set(this, "layerNeedsDisplay", 1);
    runtime::send(this, "setNeedsDisplay", &[]);
}

extern "C" fn layer_layout_sublayers(this: Id, _: Sel) {
    property_set(this, "layerNeedsLayout", 0);
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, "layoutSublayersOfLayer:") {
        runtime::send(delegate, "layoutSublayersOfLayer:", &[this]);
    }
}

extern "C" fn layer_layout_if_needed(this: Id, _: Sel) {
    if layer_needs_layout(this, 0) {
        runtime::send(this, "layoutSublayers", &[]);
    }
}

extern "C" fn layer_needs_layout(this: Id, _: Sel) -> bool {
    property_get(this, "layerNeedsLayout").unwrap_or(0) != 0
}

extern "C" fn layer_set_needs_layout(this: Id, _: Sel) {
    property_set(this, "layerNeedsLayout", 1);
}

extern "C" fn layer_preferred_frame_size(this: Id, _: Sel) -> Size {
    layer_geometry::bounds(this).size
}

extern "C" fn layer_scroll_point(_this: Id, _: Sel, _point: Point) {}

extern "C" fn layer_scroll_rect(_this: Id, _: Sel, _rect: Rect) {}

extern "C" fn layer_magnification_filter(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "magnificationFilter").unwrap_or(0) as Id;
    if existing != 0 {
        existing
    } else {
        string::make("linear")
    }
}

extern "C" fn layer_set_magnification_filter(this: Id, _: Sel, value: Id) {
    property_set_object(this, "magnificationFilter", value);
}

extern "C" fn layer_minification_filter(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "minificationFilter").unwrap_or(0) as Id;
    if existing != 0 {
        existing
    } else {
        string::make("linear")
    }
}

extern "C" fn layer_set_minification_filter(this: Id, _: Sel, value: Id) {
    property_set_object(this, "minificationFilter", value);
}

extern "C" fn layer_minification_bias(this: Id, _: Sel) -> f32 {
    property_get(this, "minificationFilterBias")
        .map(|bits| f64::from_bits(bits) as f32)
        .unwrap_or(0.0)
}

extern "C" fn layer_set_minification_bias(this: Id, _: Sel, value: f32) {
    property_set(this, "minificationFilterBias", (value as f64).to_bits());
}

extern "C" fn layer_edge_mask(this: Id, _: Sel) -> u32 {
    property_get(this, "edgeAntialiasingMask").unwrap_or(ALL_EDGES_ANTIALIASED as u64) as u32
}

extern "C" fn layer_set_edge_mask(this: Id, _: Sel, mask: u32) {
    property_set(this, "edgeAntialiasingMask", mask as u64);
}

extern "C" fn layer_should_archive(_this: Id, _: Sel, _key: Id) -> bool {
    let _ = stubs::return_true;
    true
}
