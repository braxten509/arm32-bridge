//! Paints a gathered `CALayer` tree into a Core Graphics context.
//!
//! Used by `super::render_layer` to rasterize backgrounds, borders, shadows, transparency
//! groups, gradients, shapes, image views, labels, and sublayers, and by `super::super::compose`
//! (via `content_rect`) to place images according to `UIViewContentMode`.
//!
//! Uses `super::gather`, `super::super` canvas/context/shape helpers, `crate::apple::graphics::geometry`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `content_rect` placement helper, recursive `draw_layer`, and private
//! helpers for rounded clipping, own contents, and overlay drawing.

use super::super::{
    canvas, context_concat_ctm, context_get_ctm, context_restore_gstate, context_save_gstate, draw_shown,
    draw_text_look, orient, set_color, shapes, shown_image, Gradient,
};
use super::gather::{gather, gather_after, placement, After, Look, Own};
use crate::apple::graphics::drawing::render::pieces::{self, Piece};
use crate::apple::graphics::drawing::stretched_contents::cut;
use crate::apple::graphics::geometry::{self, Rect, IDENTITY};
use crate::apple_objects::runtime::{self, Id};

/// Maximum sublayer recursion depth to stop cyclic or runaway layer trees.
const MAX_LAYER_DEPTH: usize = 64;

/// Places a picture of `size` inside `bounds` according to `UIViewContentMode`.
///
/// Modes 0 (scale to fill) and 3 (redraw) stretch over `bounds`; modes 1 (aspect fit) and
/// 2 (aspect fill) scale keeping aspect ratio.
///
/// Modes 4 through 12 keep native size anchored at center (4), top (5), bottom (6), left (7),
/// right (8), top-left (9), top-right (10), bottom-left (11), or bottom-right (12).
pub(in crate::apple::graphics::drawing) fn content_rect(bounds: Rect, size: (f64, f64), mode: i64) -> Rect {
    let (w, h) = (bounds.size.width, bounds.size.height);
    if mode == 0 || mode == 3 || size.0 <= 0.0 || size.1 <= 0.0 {
        return bounds;
    }
    let scale = match mode {
        1 => (w / size.0).min(h / size.1),
        2 => (w / size.0).max(h / size.1),
        _ => 1.0,
    };
    let (scaled_width, scaled_height) = (size.0 * scale, size.1 * scale);
    let x = match mode {
        7 | 9 | 11 => 0.0,
        8 | 10 | 12 => w - scaled_width,
        _ => (w - scaled_width) / 2.0,
    };
    let y = match mode {
        5 | 9 | 10 => 0.0,
        6 | 11 | 12 => h - scaled_height,
        _ => (h - scaled_height) / 2.0,
    };
    Rect::new(bounds.origin.x + x, bounds.origin.y + y, scaled_width, scaled_height)
}

/// Recursively paints `layer` and its sublayers into `context` in the layer's own space.
pub(super) fn draw_layer(context: Id, layer: Id, depth: usize) {
    if depth > MAX_LAYER_DEPTH {
        return;
    }
    let Some(look) = gather(layer) else { return };
    let (opacity, bounds) = (look.opacity, look.bounds);
    context_save_gstate(context);
    // Translucent or shadowed layers render into a transparency layer first so parts
    // do not bleed through each other and the shadow wraps the whole group.
    let grouped = opacity < 1.0 || look.shadow.is_some();
    if grouped {
        let ctm = context_get_ctm(context);
        let scale = (ctm.a * ctm.d - ctm.b * ctm.c).abs().sqrt();
        let (offset, blur, color) = match look.shadow {
            // Core Animation asks Quartz for a blur of twice the radius (renderInContext: +0x36e).
            Some((color, radius, (x, y))) => (
                (ctm.a * x + ctm.c * y, ctm.b * x + ctm.d * y),
                2.0 * radius * scale,
                Some(color),
            ),
            None => ((0.0, 0.0), 0.0, None),
        };
        shapes::set_shadow_and_alpha_in(context, offset, blur, color, (opacity < 1.0).then_some(opacity));
        shapes::begin_layer_in(context);
    }
    // A layer that masks to its bounds clips its own contents as well as its sublayers.
    if look.masks {
        clip_to_corners_in(context, &look);
    }
    draw_own(context, layer, &look);
    let after = gather_after(layer, bounds);
    draw_over(context, &after, bounds);
    for &child in &after.children {
        let mut offset = IDENTITY;
        for _ in 0..after.copies {
            context_save_gstate(context);
            context_concat_ctm(
                context,
                geometry::concat(geometry::concat(placement(child), offset), after.inner),
            );
            draw_layer(context, child, depth + 1);
            context_restore_gstate(context);
            offset = geometry::concat(offset, after.step);
        }
    }
    // Draw the border on top of everything inside, inset from the outer edge.
    if let Some((color, width)) = look.border {
        if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
            let to_device = canvas_guard.to_device();
            let mut outline = shapes::Outline::default();
            outline.partly_rounded_rect(bounds, look.corner_radius, look.square_corners, &to_device);
            let inner = Rect::new(
                bounds.origin.x + width,
                bounds.origin.y + width,
                bounds.size.width - 2.0 * width,
                bounds.size.height - 2.0 * width,
            );
            if inner.size.width > 0.0 && inner.size.height > 0.0 {
                let radius = (look.corner_radius - width).max(0.0);
                outline.partly_rounded_rect(inner, radius, look.square_corners, &to_device);
            }
            let saved = canvas_guard.state.fill;
            canvas_guard.state.fill = color;
            canvas_guard.fill_outline(&outline, true);
            canvas_guard.state.fill = saved;
        }
    }
    if grouped {
        shapes::end_layer_in(context);
    }
    context_restore_gstate(context);
}

fn clip_to_corners_in(context: Id, look: &Look) {
    if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
        let mut outline = shapes::Outline::default();
        let to_device = canvas_guard.to_device();
        outline.partly_rounded_rect(look.bounds, look.corner_radius, look.square_corners, &to_device);
        canvas_guard.clip_to(&outline, false);
    }
}

/// Fills a box, with round corners when `radius` says so.
fn fill_box(context: Id, bounds: Rect, radius: f64, square_corners: u8, color: [f64; 4]) {
    if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
        let saved = canvas_guard.state.fill;
        canvas_guard.state.fill = color;
        if radius > 0.0 {
            let mut outline = shapes::Outline::default();
            outline.partly_rounded_rect(bounds, radius, square_corners, &canvas_guard.to_device());
            canvas_guard.fill_outline(&outline, false);
        } else {
            canvas_guard.fill_rect(bounds);
        }
        canvas_guard.state.fill = saved;
    }
}

/// Paints the layer's own background (rounded by `corner_radius`) and contents or `-drawInContext:`.
fn draw_own(context: Id, layer: Id, look: &Look) {
    let (bounds, radius) = (look.bounds, look.corner_radius);
    if look.pattern != 0 {
        context_save_gstate(context);
        set_color(context, look.pattern, false, "-[CALayer renderInContext:]");
        let tiled = canvas("-[CALayer renderInContext:]", context).map(|surface| surface.state.fill);
        if let Some(tiled) = tiled {
            fill_box(context, bounds, radius, look.square_corners, tiled);
        }
        context_restore_gstate(context);
    } else if let Some(color) = look.background {
        fill_box(context, bounds, radius, look.square_corners, color);
    }
    match &look.own {
        Own::Picture(Some(bitmap)) => {
            // Drawn upright in UIKit's coordinate space (y increases downward).
            if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
                canvas_guard.draw_bitmap(bounds, bitmap, &|across, down| orient(0, across, 1.0 - down));
            }
        }
        Own::Picture(None) => {}
        Own::Stretched(bitmap, parts) => {
            if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
                for &(into, from) in parts {
                    if let Some(part) = cut(bitmap, from) {
                        canvas_guard.draw_bitmap(into, &part, &|across, down| orient(0, across, 1.0 - down));
                    }
                }
            }
        }
        Own::Itself { .. } => {
            // No backing picture: the layer draws itself straight into the context.
            context_save_gstate(context);
            runtime::send(layer, "drawInContext:", &[context]);
            context_restore_gstate(context);
        }
    }
}

/// Paints layer-subclass overlays (gradient, shape, image view, label) underneath sublayers.
fn draw_over(context: Id, after: &After, bounds: Rect) {
    if let Some(gradient) = &after.gradient {
        if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
            let saved = canvas_guard.state.clip.clone();
            let mut outline = shapes::Outline::default();
            let to_device = canvas_guard.to_device();
            outline.rect(bounds, &to_device);
            canvas_guard.clip_to(&outline, false);
            canvas_guard.draw_linear_gradient(
                &Gradient {
                    stops: gradient.stops.clone(),
                },
                gradient.start,
                gradient.end,
                3,
            );
            canvas_guard.state.clip = saved;
        }
    }
    if let Some(shape) = &after.shape {
        if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
            shapes::draw_path_on(
                &mut canvas_guard,
                shape.path,
                shape.fill,
                shape.stroke.map(|stroke_color| (stroke_color, &shape.style)),
                shape.even_odd,
            );
        }
    }
    // Draw a UIImage over its content rect as `-drawInRect:` draws it (9-part if stretchable).
    if let Some((shown, rect)) = &after.picture {
        if let Some(mut canvas_guard) = canvas("-[CALayer renderInContext:]", context) {
            draw_shown(&mut canvas_guard, shown, *rect);
        }
    }
    if let Some((look, rect)) = &after.label {
        draw_text_look("-[CALayer renderInContext:]", context, look, *rect);
    }
    for piece in &after.pieces {
        let (color, rect, radius) = match piece {
            Piece::Text(look, rect) => {
                draw_text_look("-[CALayer renderInContext:]", context, look, *rect);
                continue;
            }
            Piece::Picture(picture, rect) => {
                let shown = shown_image(*picture);
                if let (Some(shown), Some(mut canvas_guard)) = (shown, canvas("-[CALayer renderInContext:]", context)) {
                    draw_shown(&mut canvas_guard, &shown, *rect);
                }
                continue;
            }
            Piece::File(path, rect) => {
                let shown = shown_image(pieces::picture_of(path));
                if let (Some(shown), Some(mut canvas_guard)) = (shown, canvas("-[CALayer renderInContext:]", context)) {
                    draw_shown(&mut canvas_guard, &shown, *rect);
                }
                continue;
            }
            Piece::Color(color, rect) => (color, rect, 0.0),
            Piece::Dot(color, rect) => (color, rect, rect.size.width.min(rect.size.height) / 2.0),
        };
        fill_box(context, *rect, radius, 0, *color);
    }
}
