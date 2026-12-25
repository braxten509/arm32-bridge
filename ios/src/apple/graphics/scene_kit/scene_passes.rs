//! `SCNRenderer` inside a game's own Metal pass.
//!
//! Used by `super::register`, after `super::scene_view` has made the class. Uses `super::scene_view`
//! (moving the scene on, telling the delegate, drawing), `crate::apple::graphics::{geometry, metal}`,
//! `crate::apple::shared` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, drawing into an encoder, and the methods.
//!
//! As on Apple's system the scene's background is left out: the pass clears itself. What the pass
//! drew before is always covered by the scene, for the scene does not look at the pass's depth.

use super::scene_view::{
    fit_within, notify_did_render, notify_will_render, render_frame, scene_of, set_viewport_size, step_scene,
    viewport_size, MAX_SNAPSHOT_PIXELS,
};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::metal;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MTLPixelFormatDepth32Float`.
const DEPTH_FLOAT: isize = 252;
const ENCODER: &str = "scnCurrentEncoder";
const TIME: &str = "scnUpdateTime";
const VIEWPORT_ORIGIN: [&str; 2] = ["scnViewportX", "scnViewportY"];

/// Gives `SCNRenderer` its Metal methods.
pub(super) fn register() {
    let class = runtime::class_named("SCNRenderer");
    methods(
        class,
        &[
            (
                "renderAtTime:viewport:commandBuffer:passDescriptor:",
                render_at_time as usize,
            ),
            ("updateAtTime:", update_at_time as usize),
            ("renderWithViewport:commandBuffer:passDescriptor:", render_pass as usize),
            (
                "renderWithViewport:renderCommandEncoder:passDescriptor:commandQueue:",
                render_in_encoder as usize,
            ),
            ("currentRenderCommandEncoder", current_encoder as usize),
            ("currentViewport", current_viewport as usize),
            ("device", device as usize),
        ],
    );
    stored_settings(
        class,
        &[
            // Metal, not OpenGL ES.
            ("renderingAPI", Setting::Integer(0)),
            ("colorPixelFormat", Setting::Integer(0)),
            ("depthPixelFormat", Setting::Integer(DEPTH_FLOAT)),
            ("stencilPixelFormat", Setting::Integer(0)),
        ],
    );
}

/// Draws the scene as it stands, letting the delegate draw before and after it.
fn draw_scene(renderer: Id, viewport: Rect, encoder: Id) {
    let time = property_get(renderer, TIME).map_or(0.0, f64::from_bits);
    set_viewport_size(renderer, viewport.size);
    for (key, place) in VIEWPORT_ORIGIN.into_iter().zip([viewport.origin.x, viewport.origin.y]) {
        property_set(renderer, key, place.to_bits());
    }
    property_set(renderer, ENCODER, encoder as u64);
    notify_will_render(renderer, time);
    if viewport.size.width >= 1.0 && viewport.size.height >= 1.0 {
        let size = fit_within(viewport.size.width, viewport.size.height, MAX_SNAPSHOT_PIXELS);
        metal::draw_picture(encoder, &render_frame(renderer, size, true), viewport);
    }
    notify_did_render(renderer, time);
    property_set(renderer, ENCODER, 0);
}

extern "C" fn update_at_time(this: Id, _: Sel, time: f64) {
    property_set(this, TIME, time.to_bits());
    step_scene(this, time, f64::INFINITY);
}

extern "C" fn render_pass(this: Id, _: Sel, viewport: Rect, command_buffer: Id, descriptor: Id) {
    // Without a scene the pass does not even start.
    if scene_of(this) == 0 {
        return;
    }
    let encoder = metal::begin_pass(command_buffer, descriptor);
    draw_scene(this, viewport, encoder);
    metal::end_pass(encoder);
}

extern "C" fn render_at_time(this: Id, selector: Sel, time: f64, viewport: Rect, command_buffer: Id, descriptor: Id) {
    update_at_time(this, selector, time);
    render_pass(this, selector, viewport, command_buffer, descriptor);
}

extern "C" fn render_in_encoder(this: Id, _: Sel, viewport: Rect, encoder: Id, _descriptor: Id, _command_queue: Id) {
    if scene_of(this) != 0 {
        draw_scene(this, viewport, encoder);
    }
}

extern "C" fn current_encoder(this: Id, _: Sel) -> Id {
    property_get(this, ENCODER).unwrap_or(0) as Id
}

extern "C" fn current_viewport(this: Id, _: Sel) -> Rect {
    let size = viewport_size(this).unwrap_or_default();
    let [x, y] = VIEWPORT_ORIGIN.map(|key| property_get(this, key).map_or(0.0, f64::from_bits));
    Rect::new(x, y, size.width, size.height)
}

extern "C" fn device(this: Id, _: Sel) -> Id {
    property_get(this, "scnRendererDevice").unwrap_or(0) as Id
}
