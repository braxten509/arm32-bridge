//! The frames of `SCNView` and `SCNRenderer`: what they show, who draws them, and the 2D scene over them.
//!
//! Used by `super::{scene_passes, scene_view}`. Uses `super::{chip, node_animations, renderer, scene, scene_view,
//! shading}`, `crate::apple::graphics::{drawing, geometry, metal, sprite_kit}`, `crate::apple::shared` and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register` with the 2D scene's methods, `frame_image`, `frame_in_pass` and
//! `present_view_frame`, and the options a frame is drawn with.
//!
//! The graphics chip draws them. Without one the processor does, smaller and without the 2D scene.

use super::chip;
use super::light_space::color_in_light;
use super::node_animations::presenting;
use super::renderer::{render_scene_to_bitmap, RenderOptions};
use super::scene::{ensure_scene_children, read_scene_fog};
use super::scene_view::{scene_of, viewport_dimensions, ANTIALIASING, AUTO_LIGHTING, POINT_OF_VIEW};
use super::shading::FogSettings;
use crate::apple::graphics::drawing::{self, Bitmap};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::metal::{self, ChipPicture, Targets, ViewFrame};
use crate::apple::graphics::sprite_kit;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Longest side, in pixels, of a frame the processor draws and of one the chip draws for a renderer.
const MOST_PAINTED_PIXELS: usize = 768;
const MOST_PIXELS: usize = 4096;
const OVERLAY: &str = "scnOverlayScene";

/// Gives a view or renderer class the 2D scene shown over its frames.
pub(super) fn register(class: &str) {
    methods(
        runtime::class_named(class),
        &[
            ("overlaySKScene", overlay_scene as usize),
            ("setOverlaySKScene:", set_overlay_scene as usize),
        ],
    );
    if class == "SCNView" {
        methods(
            runtime::class_named(class),
            &[
                ("touchesBegan:withEvent:", touches_began as usize),
                ("touchesMoved:withEvent:", touches_moved as usize),
                ("touchesEnded:withEvent:", touches_ended as usize),
                ("touchesCancelled:withEvent:", touches_cancelled as usize),
            ],
        );
    }
}

/// The 2D scene over a view's or renderer's frames, or 0.
pub(super) extern "C" fn overlay_scene(this: Id, _: Sel) -> Id {
    property_get(this, OVERLAY).unwrap_or(0) as Id
}

extern "C" fn set_overlay_scene(this: Id, _: Sel, scene: Id) {
    let old = overlay_scene(this, 0);
    if old == scene {
        return;
    }
    property_set_object(this, OVERLAY, scene);
    sprite_kit::change_overlay(this, old, scene);
}

extern "C" fn touches_began(this: Id, _: Sel, touches: Id, event: Id) {
    sprite_kit::touch_overlay(this, overlay_scene(this, 0), "touchesBegan:withEvent:", touches, event);
}

extern "C" fn touches_moved(this: Id, _: Sel, touches: Id, event: Id) {
    sprite_kit::touch_overlay(this, overlay_scene(this, 0), "touchesMoved:withEvent:", touches, event);
}

extern "C" fn touches_ended(this: Id, _: Sel, touches: Id, event: Id) {
    sprite_kit::touch_overlay(this, overlay_scene(this, 0), "touchesEnded:withEvent:", touches, event);
}

extern "C" fn touches_cancelled(this: Id, _: Sel, touches: Id, event: Id) {
    sprite_kit::touch_overlay(
        this,
        overlay_scene(this, 0),
        "touchesCancelled:withEvent:",
        touches,
        event,
    );
}

/// Draws the scene as it stands into a new `CGImage` that the caller releases, `size` in pixels.
pub(super) fn frame_image(renderer: Id, size: Option<(f64, f64)>) -> Id {
    let (width, height) = size.unwrap_or_else(|| {
        let (width, height, scale) = viewport_dimensions(renderer);
        (f64::from(width) * scale, f64::from(height) * scale)
    });
    let points = match size {
        Some((width, height)) => Size { width, height },
        None => {
            let (width, height, _) = viewport_dimensions(renderer);
            Size {
                width: f64::from(width),
                height: f64::from(height),
            }
        }
    };
    let bitmap = match chip_frame(renderer, (width, height), points, false) {
        Some(picture) => picture.bitmap(),
        None => painted_frame(renderer, (width, height), false),
    };
    drawing::make_image(bitmap)
}

/// Draws the scene as it stands, without its background, into the part `place` of a game's own pass.
pub(super) fn frame_in_pass(renderer: Id, encoder: Id, place: Rect) {
    let size = (place.size.width, place.size.height);
    match chip_frame(renderer, size, place.size, true) {
        Some(picture) => metal::draw_chip_picture(encoder, &picture, place),
        None => metal::draw_picture(encoder, &painted_frame(renderer, size, true), place),
    }
}

/// Shows the scene as it stands in its view.
pub(super) fn present_view_frame(view: Id) {
    let layer = runtime::send(view, "layer", &[]);
    if layer == 0 || (chip::is_allowed() && present_from_chip(view, layer)) {
        return;
    }
    let (width, height, scale) = viewport_dimensions(view);
    let bitmap = painted_frame(view, (f64::from(width) * scale, f64::from(height) * scale), false);
    let image = drawing::make_image(bitmap);
    runtime::send(layer, "setContents:", &[image]);
    counted::release(image);
}

fn present_from_chip(view: Id, layer: Id) -> bool {
    let (width, height, scale) = viewport_dimensions(view);
    let frame = ViewFrame {
        view,
        layer,
        size: Size {
            width: f64::from(width),
            height: f64::from(height),
        },
        scale,
        see_through: read_clear_color(view)[3] < 1.0,
    };
    metal::present_view(&frame, |target, targets| {
        draw_on_chip(view, false, target, targets, frame.size)
    })
}

/// Draws a frame `width` by `height` pixels large, on which the 2D scene takes up `points`.
fn chip_frame(renderer: Id, (width, height): (f64, f64), points: Size, clear: bool) -> Option<ChipPicture> {
    if !chip::is_allowed() {
        return None;
    }
    metal::owned_picture(renderer, fit_within(width, height, MOST_PIXELS), |target, targets| {
        draw_on_chip(renderer, clear, target, targets, points)
    })
}

/// Draws the scene and the 2D scene over it, for which the target is `size` points large.
fn draw_on_chip(renderer: Id, clear: bool, target: &ChipPicture, targets: &mut Targets, size: Size) -> bool {
    /// `SCNAntialiasingModeMultisampling4X`; more is not asked of any chip.
    const MOST_SAMPLES_MODE: usize = 2;
    let smoothing = property_get(renderer, ANTIALIASING).unwrap_or(0) as usize;
    let samples = 1 << smoothing.min(MOST_SAMPLES_MODE);
    let options = render_options(renderer, (target.width(), target.height()), clear);
    let drawn = presenting(|| chip::draw_scene(&options, samples, target, targets));
    let overlay = overlay_scene(renderer, 0);
    drawn && (overlay == 0 || sprite_kit::draw_overlay(overlay, size, target, targets))
}

fn painted_frame(renderer: Id, (width, height): (f64, f64), clear: bool) -> Bitmap {
    let options = render_options(renderer, fit_within(width, height, MOST_PAINTED_PIXELS), clear);
    presenting(|| render_scene_to_bitmap(&options))
}

/// Shrinks a pixel size to `limit` on its longer side, keeping its shape.
fn fit_within(width: f64, height: f64, limit: usize) -> (usize, usize) {
    let shrink = (limit as f64 / width.max(height).max(1.0)).min(1.0);
    (
        (width * shrink).round().max(1.0) as usize,
        (height * shrink).round().max(1.0) as usize,
    )
}

/// What to draw; `clear` leaves out the scene's background.
fn render_options(renderer: Id, (width, height): (usize, usize), clear: bool) -> RenderOptions {
    let scene = scene_of(renderer);
    let root_node = if scene != 0 { ensure_scene_children(scene).0 } else { 0 };
    let background_property = if scene != 0 && !clear {
        property_get(scene, "scnSceneBackground").unwrap_or(0) as Id
    } else {
        0
    };
    let surroundings = match scene {
        0 => 0,
        _ => property_get(scene, "scnSceneLightingEnv").unwrap_or(0) as Id,
    };
    let fog = if scene != 0 {
        read_scene_fog(scene)
    } else {
        FogSettings::default()
    };
    let time = property_get(renderer, "scnUpdateTime").map_or(0.0, f64::from_bits);
    let technique = property_get(renderer, "technique").unwrap_or(0) as Id;
    RenderOptions {
        renderer,
        root_node,
        point_of_view: property_get(renderer, POINT_OF_VIEW).unwrap_or(0) as Id,
        background_property,
        surroundings,
        fallback_clear_color: if clear { [0.0; 4] } else { read_clear_color(renderer) },
        auto_default_lighting: property_get(renderer, AUTO_LIGHTING).is_some_and(|value| value != 0),
        fog,
        time,
        technique,
        width,
        height,
    }
}

fn read_clear_color(renderer: Id) -> [f32; 4] {
    if runtime::is_kind_of(renderer, runtime::class_named("UIView")) {
        let background = property_get(renderer, "background").unwrap_or(0) as Id;
        if background != 0 {
            if let Some(rgba) = drawing::color_rgba(background) {
                return color_in_light(rgba.map(|part| part as f32));
            }
        }
    }
    [0.0, 0.0, 0.0, 1.0]
}
