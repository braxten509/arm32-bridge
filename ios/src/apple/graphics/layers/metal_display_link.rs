//! QuartzCore `CAMetalDisplayLink`, `CARenderer`, `CAConstraint`, and layer extras.
//!
//! Used by `super::register`. Implements `CAMetalDisplayLink` and `CAMetalDisplayLinkUpdate`
//! driven by our animation display-link timing, `CARenderer` offscreen Metal texture rendering
//! state, `CAConstraint` / `CAConstraintLayoutManager`, and missing `CALayer` /
//! `CAMediaTimingFunction` methods.
//!
//! Uses `super::timing`, `crate::apple::graphics::geometry`, `crate::apple::shared`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `CAMetalDisplayLink` / `CAMetalDisplayLinkUpdate`,
//! `CARenderer`, `CAConstraint`, and `CALayer` / `CAMediaTimingFunction` helpers.

use crate::apple::core_data::run_loop;
use crate::apple::graphics::drawing::{
    bitmap_context_create, context_scale_ctm, context_translate_ctm, render_layer, space_create_rgb, ORDER_32_LITTLE,
    PREMULTIPLIED_FIRST, PREMULTIPLIED_LAST,
};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::metal::{upload_texture_region, MetalOrigin, MetalRegion, MetalSize};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const DEFAULT_FRAME_INTERVAL: f64 = 1.0 / 60.0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FrameRateRange {
    minimum: f32,
    maximum: f32,
    preferred: f32,
}

/// Registers `CAMetalDisplayLink`, `CARenderer`, `CAConstraint`, and missing QuartzCore methods.
pub(super) fn register(layer: Class) {
    register_metal_display_link();
    register_renderer();
    register_constraints();
    register_layer_and_timing(layer);
}

fn register_metal_display_link() {
    let update = define_class("CAMetalDisplayLinkUpdate", "NSObject", INSTANCE_SIZE);
    methods(
        update,
        &[
            ("drawable", update_drawable as usize),
            ("targetTimestamp", update_target_timestamp as usize),
            ("targetPresentationTimestamp", update_presentation_timestamp as usize),
        ],
    );

    let link = define_class("CAMetalDisplayLink", "NSObject", INSTANCE_SIZE);
    methods(
        link,
        &[
            ("initWithMetalLayer:", link_init_metal_layer as usize),
            ("delegate", link_delegate as usize),
            ("setDelegate:", link_set_delegate as usize),
            ("preferredFrameLatency", link_frame_latency as usize),
            ("setPreferredFrameLatency:", link_set_frame_latency as usize),
            ("preferredFrameRateRange", link_frame_rate_range as usize),
            ("setPreferredFrameRateRange:", link_set_frame_rate_range as usize),
            ("isPaused", link_is_paused as usize),
            ("setPaused:", link_set_paused as usize),
            ("addToRunLoop:forMode:", link_add_to_run_loop as usize),
            ("removeFromRunLoop:forMode:", link_remove_from_run_loop as usize),
            ("invalidate", link_invalidate as usize),
        ],
    );
}

fn register_renderer() {
    let renderer = define_class("CARenderer", "NSObject", INSTANCE_SIZE);
    class_methods(
        renderer,
        &[("rendererWithMTLTexture:options:", renderer_with_texture as usize)],
    );
    methods(
        renderer,
        &[
            ("layer", renderer_layer as usize),
            ("setLayer:", renderer_set_layer as usize),
            ("bounds", renderer_bounds as usize),
            ("setBounds:", renderer_set_bounds as usize),
            ("beginFrameAtTime:timeStamp:", renderer_begin_frame as usize),
            ("updateBounds", renderer_update_bounds as usize),
            ("addUpdateRect:", renderer_add_update_rect as usize),
            ("render", renderer_render as usize),
            ("nextFrameTime", renderer_next_frame_time as usize),
            ("endFrame", renderer_end_frame as usize),
            ("setDestination:", renderer_set_destination as usize),
        ],
    );
}

fn register_constraints() {
    let constraint = runtime::class_named("CAConstraint");
    let target = if constraint != 0 {
        constraint
    } else {
        define_class("CAConstraint", "NSObject", INSTANCE_SIZE)
    };
    class_methods(
        target,
        &[
            (
                "constraintWithAttribute:relativeTo:attribute:scale:offset:",
                constraint_with_scale_offset as usize,
            ),
            (
                "constraintWithAttribute:relativeTo:attribute:offset:",
                constraint_with_offset as usize,
            ),
            (
                "constraintWithAttribute:relativeTo:attribute:",
                constraint_with_attribute as usize,
            ),
        ],
    );
    methods(
        target,
        &[
            (
                "initWithAttribute:relativeTo:attribute:scale:offset:",
                constraint_init as usize,
            ),
            ("attribute", constraint_attribute as usize),
            ("sourceName", constraint_source_name as usize),
            ("sourceAttribute", constraint_source_attribute as usize),
            ("scale", constraint_scale as usize),
            ("offset", constraint_offset as usize),
        ],
    );

    if runtime::class_named("CAConstraintLayoutManager") == 0 {
        let manager = define_class("CAConstraintLayoutManager", "NSObject", INSTANCE_SIZE);
        class_methods(manager, &[("layoutManager", layout_manager_shared as usize)]);
    }
}

fn register_layer_and_timing(layer: Class) {
    if layer != 0 {
        class_methods(
            layer,
            &[
                ("cornerCurveExpansionFactor:", layer_corner_curve_factor as usize),
                ("layerWithRemoteClientId:", layer_with_remote_client as usize),
            ],
        );
        methods(
            layer,
            &[
                ("contentsHeadroom", layer_contents_headroom as usize),
                ("setContentsHeadroom:", layer_set_contents_headroom as usize),
            ],
        );
    }

    let timing_function = runtime::class_named("CAMediaTimingFunction");
    if timing_function != 0 {
        class_methods(
            timing_function,
            &[(
                "functionWithControlPoints:c1x:c1y:c2x:",
                timing_function_points as usize,
            )],
        );
        methods(
            timing_function,
            &[(
                "initWithControlPoints:c1x:c1y:c2x:",
                timing_function_init_points as usize,
            )],
        );
    }
}

// ----- CAMetalDisplayLink -----

extern "C" fn update_drawable(this: Id, _: Sel) -> Id {
    property_get(this, "caUpdateDrawable").unwrap_or(0) as Id
}

extern "C" fn update_target_timestamp(this: Id, _: Sel) -> f64 {
    property_get(this, "caUpdateTargetTime").map_or_else(run_loop::media_time, f64::from_bits)
}

extern "C" fn update_presentation_timestamp(this: Id, _: Sel) -> f64 {
    property_get(this, "caUpdatePresentTime").map_or(
        update_target_timestamp(this, 0) + DEFAULT_FRAME_INTERVAL,
        f64::from_bits,
    )
}

extern "C" fn link_init_metal_layer(this: Id, _: Sel, metal_layer: Id) -> Id {
    property_set_object(this, "caMetalLinkLayer", metal_layer);
    property_set(this, "caMetalLinkLatency", 2.0f32.to_bits() as u64);
    property_set(this, "caMetalLinkPaused", 0);
    this
}

extern "C" fn link_delegate(this: Id, _: Sel) -> Id {
    property_get(this, "caMetalLinkDelegate").unwrap_or(0) as Id
}

extern "C" fn link_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "caMetalLinkDelegate", delegate as u64);
}

extern "C" fn link_frame_latency(this: Id, _: Sel) -> f32 {
    property_get(this, "caMetalLinkLatency").map_or(2.0, |raw| f32::from_bits(raw as u32))
}

extern "C" fn link_set_frame_latency(this: Id, _: Sel, latency: f32) {
    property_set(this, "caMetalLinkLatency", latency.clamp(1.0, 2.0).to_bits() as u64);
}

extern "C" fn link_frame_rate_range(this: Id, _: Sel) -> FrameRateRange {
    let minimum = property_get(this, "caMetalLinkFpsMin").map_or(0.0, |raw| f32::from_bits(raw as u32));
    let maximum = property_get(this, "caMetalLinkFpsMax").map_or(60.0, |raw| f32::from_bits(raw as u32));
    let preferred = property_get(this, "caMetalLinkFpsPref").map_or(60.0, |raw| f32::from_bits(raw as u32));
    FrameRateRange {
        minimum,
        maximum,
        preferred,
    }
}

extern "C" fn link_set_frame_rate_range(this: Id, _: Sel, range: FrameRateRange) {
    property_set(this, "caMetalLinkFpsMin", range.minimum.to_bits() as u64);
    property_set(this, "caMetalLinkFpsMax", range.maximum.to_bits() as u64);
    property_set(this, "caMetalLinkFpsPref", range.preferred.to_bits() as u64);
}

extern "C" fn link_is_paused(this: Id, _: Sel) -> bool {
    property_get(this, "caMetalLinkPaused").unwrap_or(0) != 0
}

extern "C" fn link_set_paused(this: Id, _: Sel, paused: bool) {
    property_set(this, "caMetalLinkPaused", u64::from(paused));
}

extern "C" fn link_add_to_run_loop(this: Id, _: Sel, run_loop: Id, mode: Id) {
    let inner = ensure_inner_display_link(this);
    if inner != 0 {
        runtime::send(inner, "addToRunLoop:forMode:", &[run_loop, mode]);
    }
}

extern "C" fn link_remove_from_run_loop(this: Id, _: Sel, run_loop: Id, mode: Id) {
    let inner = property_get(this, "caMetalInnerLink").unwrap_or(0) as Id;
    if inner != 0 {
        runtime::send(inner, "removeFromRunLoop:forMode:", &[run_loop, mode]);
    }
}

extern "C" fn link_invalidate(this: Id, _: Sel) {
    property_set(this, "caMetalLinkPaused", 1);
    let inner = property_get(this, "caMetalInnerLink").unwrap_or(0) as Id;
    if inner != 0 {
        runtime::send(inner, "invalidate", &[]);
        property_set_object(this, "caMetalInnerLink", 0);
    }
}

fn ensure_inner_display_link(this: Id) -> Id {
    let existing = property_get(this, "caMetalInnerLink").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let display_link_class = runtime::class_named("CADisplayLink");
    if display_link_class == 0 {
        return 0;
    }
    let tick_selector = runtime::sel("_gamebridgeMetalDisplayLinkTick:");
    let link_class = runtime::class_named("CAMetalDisplayLink");
    methods(link_class, &[("_gamebridgeMetalDisplayLinkTick:", link_tick as usize)]);
    let inner = runtime::send(
        display_link_class,
        "displayLinkWithTarget:selector:",
        &[this, tick_selector],
    );
    property_set_object(this, "caMetalInnerLink", inner);
    inner
}

extern "C" fn link_tick(this: Id, _: Sel, _display_link: Id) {
    if link_is_paused(this, 0) {
        return;
    }
    let delegate = link_delegate(this, 0);
    if delegate == 0 || !runtime::responds(delegate, "metalDisplayLink:needsUpdate:") {
        return;
    }
    let layer = property_get(this, "caMetalLinkLayer").unwrap_or(0) as Id;
    let drawable = if layer != 0 && runtime::responds(layer, "nextDrawable") {
        runtime::send(layer, "nextDrawable", &[])
    } else {
        0
    };
    let now = run_loop::media_time();
    let update = runtime::alloc_instance(runtime::class_named("CAMetalDisplayLinkUpdate"));
    property_set_object(update, "caUpdateDrawable", drawable);
    property_set(update, "caUpdateTargetTime", (now + DEFAULT_FRAME_INTERVAL).to_bits());
    property_set(
        update,
        "caUpdatePresentTime",
        (now + 2.0 * DEFAULT_FRAME_INTERVAL).to_bits(),
    );
    runtime::send(delegate, "metalDisplayLink:needsUpdate:", &[this, update]);
    counted::release(update);
}

// ----- CARenderer -----

extern "C" fn renderer_with_texture(class: Class, _: Sel, texture: Id, _options: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "caRendererTexture", texture);
    if texture != 0 && runtime::responds(texture, "width") && runtime::responds(texture, "height") {
        let width = runtime::send(texture, "width", &[]) as f64;
        let height = runtime::send(texture, "height", &[]) as f64;
        store_rect(instance, "caRendererBounds", Rect::new(0.0, 0.0, width, height));
    }
    counted::autorelease(instance)
}

fn store_rect(this: Id, prefix: &str, rect: Rect) {
    let (key_x, key_y, key_w, key_h) = match prefix {
        "caRendererUpdate" => ("caRenUpdX", "caRenUpdY", "caRenUpdW", "caRenUpdH"),
        _ => ("caRenBndX", "caRenBndY", "caRenBndW", "caRenBndH"),
    };
    property_set(this, key_x, rect.origin.x.to_bits());
    property_set(this, key_y, rect.origin.y.to_bits());
    property_set(this, key_w, rect.size.width.to_bits());
    property_set(this, key_h, rect.size.height.to_bits());
}

fn load_rect(this: Id, prefix: &str) -> Rect {
    let (key_x, key_y, key_w, key_h) = match prefix {
        "caRendererUpdate" => ("caRenUpdX", "caRenUpdY", "caRenUpdW", "caRenUpdH"),
        _ => ("caRenBndX", "caRenBndY", "caRenBndW", "caRenBndH"),
    };
    Rect::new(
        property_get(this, key_x).map_or(0.0, f64::from_bits),
        property_get(this, key_y).map_or(0.0, f64::from_bits),
        property_get(this, key_w).map_or(0.0, f64::from_bits),
        property_get(this, key_h).map_or(0.0, f64::from_bits),
    )
}

extern "C" fn renderer_layer(this: Id, _: Sel) -> Id {
    property_get(this, "caRendererLayer").unwrap_or(0) as Id
}

extern "C" fn renderer_set_layer(this: Id, _: Sel, layer: Id) {
    property_set_object(this, "caRendererLayer", layer);
}

extern "C" fn renderer_bounds(this: Id, _: Sel) -> Rect {
    load_rect(this, "caRendererBounds")
}

extern "C" fn renderer_set_bounds(this: Id, _: Sel, bounds: Rect) {
    store_rect(this, "caRendererBounds", bounds);
}

extern "C" fn renderer_begin_frame(this: Id, _: Sel, time: f64, _timestamp: usize) {
    property_set(this, "caRendererTime", time.to_bits());
    let bounds = renderer_bounds(this, 0);
    store_rect(this, "caRendererUpdate", bounds);
}

extern "C" fn renderer_update_bounds(this: Id, _: Sel) -> Rect {
    load_rect(this, "caRendererUpdate")
}

extern "C" fn renderer_add_update_rect(this: Id, _: Sel, rect: Rect) {
    let current = load_rect(this, "caRendererUpdate");
    if current.size.width <= 0.0 || current.size.height <= 0.0 {
        store_rect(this, "caRendererUpdate", rect);
        return;
    }
    let min_x = current.origin.x.min(rect.origin.x);
    let min_y = current.origin.y.min(rect.origin.y);
    let max_x = (current.origin.x + current.size.width).max(rect.origin.x + rect.size.width);
    let max_y = (current.origin.y + current.size.height).max(rect.origin.y + rect.size.height);
    store_rect(
        this,
        "caRendererUpdate",
        Rect::new(min_x, min_y, (max_x - min_x).max(0.0), (max_y - min_y).max(0.0)),
    );
}

extern "C" fn renderer_render(this: Id, _: Sel) {
    let layer = renderer_layer(this, 0);
    let texture = property_get(this, "caRendererTexture").unwrap_or(0) as Id;
    if layer == 0 || texture == 0 {
        return;
    }
    let width = if runtime::responds(texture, "width") {
        runtime::send(texture, "width", &[])
    } else {
        0
    };
    let height = if runtime::responds(texture, "height") {
        runtime::send(texture, "height", &[])
    } else {
        0
    };
    if width == 0 || height == 0 {
        return;
    }
    let pixel_format = if runtime::responds(texture, "pixelFormat") {
        runtime::send(texture, "pixelFormat", &[])
    } else {
        80
    };
    let is_bgra = matches!(pixel_format, 80 | 81);
    let bitmap_info = if is_bgra {
        PREMULTIPLIED_FIRST | ORDER_32_LITTLE
    } else {
        PREMULTIPLIED_LAST
    };
    let bytes_per_row = width.saturating_mul(4);
    let total_bytes = bytes_per_row.saturating_mul(height);
    let mut pixels = vec![0u8; total_bytes];
    let context = bitmap_context_create(
        pixels.as_mut_ptr(),
        width,
        height,
        8,
        bytes_per_row,
        space_create_rgb(),
        bitmap_info,
    );
    if context == 0 {
        return;
    }
    let bounds = renderer_bounds(this, 0);
    let scale_x = if bounds.size.width > 0.0 {
        width as f64 / bounds.size.width
    } else {
        1.0
    };
    let scale_y = if bounds.size.height > 0.0 {
        height as f64 / bounds.size.height
    } else {
        1.0
    };
    context_translate_ctm(context, 0.0, height as f64);
    context_scale_ctm(context, scale_x, -scale_y);
    if bounds.origin.x != 0.0 || bounds.origin.y != 0.0 {
        context_translate_ctm(context, -bounds.origin.x, -bounds.origin.y);
    }
    render_layer(context, layer);
    counted::release(context);
    upload_texture_region(
        texture,
        MetalRegion {
            origin: MetalOrigin { x: 0, y: 0, z: 0 },
            size: MetalSize {
                width,
                height,
                depth: 1,
            },
        },
        0,
        0,
        &pixels,
        bytes_per_row,
        total_bytes,
    );
}

extern "C" fn renderer_next_frame_time(_this: Id, _: Sel) -> f64 {
    f64::INFINITY
}

extern "C" fn renderer_end_frame(this: Id, _: Sel) {
    store_rect(this, "caRendererUpdate", Rect::default());
}

extern "C" fn renderer_set_destination(this: Id, _: Sel, texture: Id) {
    property_set_object(this, "caRendererTexture", texture);
}

// ----- CAConstraint & CALayer -----

extern "C" fn constraint_init(
    this: Id,
    _: Sel,
    attribute: i32,
    source_name: Id,
    source_attribute: i32,
    scale: f64,
    offset: f64,
) -> Id {
    property_set(this, "caConstraintAttr", attribute as u64);
    property_set_object(this, "caConstraintSrcName", source_name);
    property_set(this, "caConstraintSrcAttr", source_attribute as u64);
    property_set(this, "caConstraintScale", scale.to_bits());
    property_set(this, "caConstraintOffset", offset.to_bits());
    this
}

extern "C" fn constraint_with_scale_offset(
    class: Class,
    _: Sel,
    attribute: i32,
    source_name: Id,
    source_attribute: i32,
    scale: f64,
    offset: f64,
) -> Id {
    let instance = runtime::alloc_instance(class);
    counted::autorelease(constraint_init(
        instance,
        0,
        attribute,
        source_name,
        source_attribute,
        scale,
        offset,
    ))
}

extern "C" fn constraint_with_offset(
    class: Class,
    _: Sel,
    attribute: i32,
    source_name: Id,
    source_attribute: i32,
    offset: f64,
) -> Id {
    constraint_with_scale_offset(class, 0, attribute, source_name, source_attribute, 1.0, offset)
}

extern "C" fn constraint_with_attribute(
    class: Class,
    _: Sel,
    attribute: i32,
    source_name: Id,
    source_attribute: i32,
) -> Id {
    constraint_with_scale_offset(class, 0, attribute, source_name, source_attribute, 1.0, 0.0)
}

extern "C" fn constraint_attribute(this: Id, _: Sel) -> i32 {
    property_get(this, "caConstraintAttr").unwrap_or(0) as i32
}

extern "C" fn constraint_source_name(this: Id, _: Sel) -> Id {
    property_get(this, "caConstraintSrcName").unwrap_or(0) as Id
}

extern "C" fn constraint_source_attribute(this: Id, _: Sel) -> i32 {
    property_get(this, "caConstraintSrcAttr").unwrap_or(0) as i32
}

extern "C" fn constraint_scale(this: Id, _: Sel) -> f64 {
    property_get(this, "caConstraintScale").map_or(1.0, f64::from_bits)
}

extern "C" fn constraint_offset(this: Id, _: Sel) -> f64 {
    property_get(this, "caConstraintOffset").map_or(0.0, f64::from_bits)
}

extern "C" fn layout_manager_shared(class: Class, _: Sel) -> Id {
    counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn layer_contents_headroom(this: Id, _: Sel) -> f64 {
    property_get(this, "caContentsHeadroom").map_or(1.0, f64::from_bits)
}

extern "C" fn layer_set_contents_headroom(this: Id, _: Sel, headroom: f64) {
    property_set(this, "caContentsHeadroom", headroom.max(1.0).to_bits());
}

extern "C" fn layer_corner_curve_factor(_class: Class, _: Sel, curve: Id) -> f64 {
    if curve != 0 {
        let name = crate::apple::core_data::string::get(curve);
        if name == "continuous" {
            return 1.528665;
        }
    }
    1.0
}

extern "C" fn layer_with_remote_client(class: Class, _: Sel, client_identifier: u32) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    property_set(instance, "caRemoteClientId", client_identifier as u64);
    counted::autorelease(instance)
}

extern "C" fn timing_function_points(
    class: Class,
    _: Sel,
    first_x: f32,
    first_y: f32,
    second_x: f32,
    second_y: f32,
) -> Id {
    let selector = runtime::sel("functionWithControlPoints::::");
    match runtime::imp_for(class, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Class, Sel, f32, f32, f32, f32) -> Id =
                unsafe { std::mem::transmute(implementation) };
            method(class, selector, first_x, first_y, second_x, second_y)
        }
        None => counted::autorelease(runtime::send(runtime::alloc_instance(class), "init", &[])),
    }
}

extern "C" fn timing_function_init_points(
    this: Id,
    _: Sel,
    first_x: f32,
    first_y: f32,
    second_x: f32,
    second_y: f32,
) -> Id {
    let selector = runtime::sel("initWithControlPoints::::");
    match runtime::imp_for(this, selector) {
        Some(implementation) => {
            let method: extern "C" fn(Id, Sel, f32, f32, f32, f32) -> Id =
                unsafe { std::mem::transmute(implementation) };
            method(this, selector, first_x, first_y, second_x, second_y)
        }
        None => this,
    }
}
