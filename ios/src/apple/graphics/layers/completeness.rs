//! `CALayer` dynamic range, tone mapping, content format, layout manager, and `CAEDRMetadata`.
//!
//! Used by `super::register` to complete modern Core Animation properties on `CALayer` and
//! `CAMetalLayer` without duplicating existing handlers.
//!
//! Uses `super::{geometry, hierarchy}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry::{Point, Rect}`, and `crate::apple::shared`.
//!
//! Main parts, in order: default constants and `CAEDRMetadata` table, `register`, `CAEDRMetadata`
//! factory handlers, and `CALayer` / `CAMetalLayer` handlers.

use super::{geometry as layer_geometry, hierarchy};
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Text};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DYNAMIC_RANGE_AUTOMATIC: &str = "automatic";
const TONE_MAP_AUTOMATIC: &str = "automatic";
const CONTENTS_FORMAT_RGBA8: &str = "RGBA8";

const EDR_CLASSES: &[Described] = &[Described {
    name: "CAEDRMetadata",
    properties: &[
        ("displayInfo", Copied),
        ("contentInfo", Copied),
        ("opticalOutputScale", Real(1.0)),
        ("minLuminance", Real(0.0)),
        ("maxLuminance", Real(1000.0)),
        ("ambientViewingEnvironment", Copied),
        ("isHLG", Flag(false)),
    ],
    ..BARE
}];

const LAYER_EXTRAS: &[Described] = &[Described {
    name: "CALayer",
    properties: &[
        ("preferredDynamicRange", Text(DYNAMIC_RANGE_AUTOMATIC)),
        ("toneMapMode", Text(TONE_MAP_AUTOMATIC)),
        ("wantsExtendedDynamicRangeContent", Flag(false)),
        ("contentsFormat", Text(CONTENTS_FORMAT_RGBA8)),
        ("allowsEdgeAntialiasing", Flag(false)),
        ("allowsGroupOpacity", Flag(true)),
        ("opaque", Flag(false)),
        ("layoutManager", Strong),
        ("style", Copied),
        ("developerHUDProperties", Copied),
        ("EDRMetadata", Strong),
    ],
    ..BARE
}];

/// Registers `CAEDRMetadata` and modern `CALayer` dynamic range, tone map, and layout properties.
pub(super) fn register(layer: Class) {
    describe(EDR_CLASSES);
    let edr = runtime::class_named("CAEDRMetadata");
    class_methods(
        edr,
        &[
            (
                "HDR10MetadataWithDisplayInfo:contentInfo:opticalOutputScale:",
                edr_hdr10_info as usize,
            ),
            (
                "HDR10MetadataWithMinLuminance:maxLuminance:opticalOutputScale:",
                edr_hdr10_luminance as usize,
            ),
            ("HLGMetadata", edr_hlg as usize),
            ("HLGMetadataWithAmbientViewingEnvironment:", edr_hlg_ambient as usize),
            ("isAvailable", edr_available as usize),
        ],
    );
    methods(edr, &[("copyWithZone:", edr_copy as usize)]);

    extend(LAYER_EXTRAS);
    methods(
        layer,
        &[
            ("visibleRect", layer_visible_rect as usize),
            ("scrollPoint:", layer_scroll_point as usize),
            ("scrollRectToVisible:", layer_scroll_rect as usize),
            ("setContentsFormat:", layer_set_contents_format as usize),
            ("preferredDynamicRange", layer_preferred_dynamic_range as usize),
            ("setPreferredDynamicRange:", layer_set_preferred_dynamic_range as usize),
            ("toneMapMode", layer_tone_map_mode as usize),
            ("setToneMapMode:", layer_set_tone_map_mode as usize),
        ],
    );
}

fn find_scroll_ancestor(mut layer: Id) -> Id {
    let scroll_class = runtime::class_named("CAScrollLayer");
    if scroll_class == 0 {
        return 0;
    }
    for _ in 0..64 {
        let parent = hierarchy::parent_of(layer);
        if parent == 0 {
            return 0;
        }
        if runtime::is_kind_of(parent, scroll_class) {
            return parent;
        }
        layer = parent;
    }
    0
}

extern "C" fn edr_hdr10_info(class: Class, _: Sel, display_info: Id, content_info: Id, scale: f32) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    runtime::send(instance, "setDisplayInfo:", &[display_info]);
    runtime::send(instance, "setContentInfo:", &[content_info]);
    property_set(instance, "opticalOutputScale", f64::from(scale).to_bits());
    counted::autorelease(instance)
}

extern "C" fn edr_hdr10_luminance(class: Class, _: Sel, min_nits: f32, max_nits: f32, scale: f32) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    property_set(instance, "minLuminance", f64::from(min_nits).to_bits());
    property_set(instance, "maxLuminance", f64::from(max_nits).to_bits());
    property_set(instance, "opticalOutputScale", f64::from(scale).to_bits());
    counted::autorelease(instance)
}

extern "C" fn edr_hlg(class: Class, _: Sel) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    runtime::send(instance, "setIsHLG:", &[1]);
    counted::autorelease(instance)
}

extern "C" fn edr_hlg_ambient(class: Class, _: Sel, ambient: Id) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    runtime::send(instance, "setIsHLG:", &[1]);
    runtime::send(instance, "setAmbientViewingEnvironment:", &[ambient]);
    counted::autorelease(instance)
}

extern "C" fn edr_available(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn edr_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn layer_visible_rect(this: Id, _: Sel) -> Rect {
    let bounds = layer_geometry::bounds(this);
    let ancestor = find_scroll_ancestor(this);
    if ancestor == 0 {
        return bounds;
    }
    let scroll_bounds = layer_geometry::bounds(ancestor);
    let origin_x = bounds.origin.x.max(scroll_bounds.origin.x);
    let origin_y = bounds.origin.y.max(scroll_bounds.origin.y);
    let right = (bounds.origin.x + bounds.size.width).min(scroll_bounds.origin.x + scroll_bounds.size.width);
    let bottom = (bounds.origin.y + bounds.size.height).min(scroll_bounds.origin.y + scroll_bounds.size.height);
    Rect::new(
        origin_x,
        origin_y,
        (right - origin_x).max(0.0),
        (bottom - origin_y).max(0.0),
    )
}

extern "C" fn layer_scroll_point(this: Id, _: Sel, point: Point) {
    let ancestor = find_scroll_ancestor(this);
    if ancestor == 0 {
        return;
    }
    let selector = runtime::sel("scrollToPoint:");
    if let Some(implementation) = runtime::imp_for(ancestor, selector) {
        let scroll: extern "C" fn(Id, Sel, Point) = unsafe { std::mem::transmute(implementation) };
        scroll(ancestor, selector, point);
    }
}

extern "C" fn layer_scroll_rect(this: Id, _: Sel, rect: Rect) {
    let ancestor = find_scroll_ancestor(this);
    if ancestor == 0 {
        return;
    }
    let selector = runtime::sel("scrollToRect:");
    if let Some(implementation) = runtime::imp_for(ancestor, selector) {
        let scroll: extern "C" fn(Id, Sel, Rect) = unsafe { std::mem::transmute(implementation) };
        scroll(ancestor, selector, rect);
    }
}

extern "C" fn layer_set_contents_format(this: Id, _: Sel, format: Id) {
    let copied = if format != 0 {
        runtime::send(format, "copy", &[])
    } else {
        string::make(CONTENTS_FORMAT_RGBA8)
    };
    property_set_object(this, "contentsFormat", copied);
    counted::release(copied);
}

extern "C" fn layer_preferred_dynamic_range(this: Id, _: Sel) -> Id {
    match property_get(this, "preferredDynamicRange") {
        Some(value) if value != 0 => value as Id,
        _ => counted::autorelease(string::make(DYNAMIC_RANGE_AUTOMATIC)),
    }
}

extern "C" fn layer_set_preferred_dynamic_range(this: Id, _: Sel, range: Id) {
    let copied = if range != 0 {
        runtime::send(range, "copy", &[])
    } else {
        string::make(DYNAMIC_RANGE_AUTOMATIC)
    };
    property_set_object(this, "preferredDynamicRange", copied);
    counted::release(copied);
}

extern "C" fn layer_tone_map_mode(this: Id, _: Sel) -> Id {
    match property_get(this, "toneMapMode") {
        Some(value) if value != 0 => value as Id,
        _ => counted::autorelease(string::make(TONE_MAP_AUTOMATIC)),
    }
}

extern "C" fn layer_set_tone_map_mode(this: Id, _: Sel, mode: Id) {
    let copied = if mode != 0 {
        runtime::send(mode, "copy", &[])
    } else {
        string::make(TONE_MAP_AUTOMATIC)
    };
    property_set_object(this, "toneMapMode", copied);
    counted::release(copied);
}
