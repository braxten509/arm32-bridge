//! Per-node SpriteKit rasterizers for sprites, vector shapes, labels, and particle emitters.
//!
//! Used by `render` to draw each z-sorted node onto a `FrameBuffer` with full 2D affine
//! transforms, texture sampling, color blending, Core Graphics path rendering, and text drawing.
//!
//! Uses `super::{render, state, texture}`, `crate::apple::graphics::{drawing, geometry}`, and
//! `crate::apple::shared::counted`.
//!
//! Main parts, in order: `draw_sprite`, `draw_shape`, `draw_label`, `draw_emitter`, transformed
//! quad blitting (`blit_transformed_rect`), and bilinear/nearest bitmap sampling.

use super::render::{mix_rgba, FrameBuffer};
use super::state::{EmitterState, LabelState, ShapeState, SpriteState};
use super::texture::texture_state;
use super::{
    BLEND_MODE_REPLACE, FILTERING_NEAREST, LABEL_ALIGN_HORIZONTAL_LEFT, LABEL_ALIGN_HORIZONTAL_RIGHT,
    LABEL_ALIGN_VERTICAL_BOTTOM, LABEL_ALIGN_VERTICAL_CENTER, LABEL_ALIGN_VERTICAL_TOP,
};
use crate::apple::graphics::drawing::{self, Bitmap, Layout, StrokeStyle, TextLook};
use crate::apple::graphics::geometry::{self, Point, Rect, Size, Transform};
use crate::apple::shared::counted;

/// Longest side of an off-screen picture drawn for a shape or label.
const MAX_PICTURE_PIXELS: f64 = 4096.0;

/// Rasterizes an `SKSpriteNode` (textured or solid-colored, tinted by `colorBlendFactor`).
pub(super) fn draw_sprite(framebuffer: &mut FrameBuffer, sprite: &SpriteState, to_pixel: Transform, alpha: f64) {
    if sprite.size.width <= 0.0 || sprite.size.height <= 0.0 {
        return;
    }
    let local_rect = Rect::new(
        -sprite.size.width * sprite.anchor_point.x,
        -sprite.size.height * sprite.anchor_point.y,
        sprite.size.width,
        sprite.size.height,
    );
    let texture = texture_state(sprite.texture);
    let bitmap_and_layout = texture.as_ref().and_then(|state| {
        state
            .bitmap
            .as_ref()
            .and_then(|bitmap| bitmap.layout().map(|layout| (bitmap, layout, state)))
    });
    let blend_factor = sprite.color_blend_factor.clamp(0.0, 1.0) as f32;
    let tint = [
        sprite.color[0] as f32,
        sprite.color[1] as f32,
        sprite.color[2] as f32,
        sprite.color[3] as f32,
    ];
    let node_alpha = alpha as f32;

    blit_transformed_rect(
        framebuffer,
        local_rect,
        to_pixel,
        sprite.blend_mode,
        |across, upward| {
            if let Some((bitmap, layout, texture_info)) = &bitmap_and_layout {
                let sample_across = texture_info.texture_rect.origin.x + across * texture_info.texture_rect.size.width;
                let sample_upward = texture_info.texture_rect.origin.y + upward * texture_info.texture_rect.size.height;
                let sample_downward = 1.0 - sample_upward;
                let nearest = texture_info.filtering_mode == FILTERING_NEAREST;
                let sampled = sample_bitmap_straight(bitmap, layout, sample_across, sample_downward, nearest);
                let red = sampled[0] * (1.0 - blend_factor) + tint[0] * blend_factor;
                let green = sampled[1] * (1.0 - blend_factor) + tint[1] * blend_factor;
                let blue = sampled[2] * (1.0 - blend_factor) + tint[2] * blend_factor;
                [red, green, blue, sampled[3] * node_alpha]
            } else {
                [tint[0], tint[1], tint[2], tint[3] * node_alpha]
            }
        },
    );
}

/// Rasterizes an `SKShapeNode` via Core Graphics path filling and stroking.
pub(super) fn draw_shape(
    framebuffer: &mut FrameBuffer,
    shape: &ShapeState,
    to_pixel: Transform,
    alpha: f64,
    scale: f64,
) {
    if shape.path == 0 {
        return;
    }
    let bounds = drawing::path_bounds(shape.path);
    let pad = (shape.line_width * 0.5 + shape.glow_width + 2.0).ceil();
    let padded = Rect::new(
        bounds.origin.x - pad,
        bounds.origin.y - pad,
        bounds.size.width + pad * 2.0,
        bounds.size.height + pad * 2.0,
    );
    let Some(scale) = picture_scale(padded.size, scale) else {
        return;
    };
    let stroke_style = StrokeStyle {
        width: shape.line_width,
        cap: shape.line_cap,
        join: shape.line_join,
        miter_limit: shape.miter_limit,
        dash: None,
    };
    let path = shape.path;
    let fill = shape.fill_color;
    let stroke = shape.stroke_color;
    let cg_image = drawing::draw_picture(padded.size, scale, padded.origin, || {
        let context = drawing::current_ui_context();
        if context == 0 {
            return;
        }
        if fill[3] > 0.0 {
            drawing::set_fill_in(context, fill);
            drawing::fill_path_in(context, path, false);
        }
        if stroke[3] > 0.0 && stroke_style.width > 0.0 {
            drawing::set_stroke_in(context, stroke);
            drawing::stroke_path_in(context, path, &stroke_style);
        }
    });
    if cg_image == 0 {
        return;
    }
    if let Some(bitmap) = drawing::image_bitmap(cg_image) {
        if let Some(layout) = bitmap.layout() {
            let node_alpha = alpha as f32;
            blit_transformed_rect(framebuffer, padded, to_pixel, shape.blend_mode, |across, upward| {
                let sampled = sample_bitmap_straight(&bitmap, &layout, across, upward, false);
                [sampled[0], sampled[1], sampled[2], sampled[3] * node_alpha]
            });
        }
    }
    counted::release(cg_image);
}

/// Rasterizes an `SKLabelNode` using Game Bridge's TrueType text renderer.
pub(super) fn draw_label(
    framebuffer: &mut FrameBuffer,
    label: &LabelState,
    to_pixel: Transform,
    alpha: f64,
    scale: f64,
) {
    let Some(text) = label.text.as_deref().filter(|value| !value.is_empty()) else {
        return;
    };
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
    let Some(scale) = picture_scale(Size { width, height }, scale) else {
        return;
    };
    let blend = label.color_blend_factor.clamp(0.0, 1.0);
    let effective_color = [
        label.font_color[0] * (1.0 - blend) + label.color[0] * blend,
        label.font_color[1] * (1.0 - blend) + label.color[1] * blend,
        label.font_color[2] * (1.0 - blend) + label.color[2] * blend,
        label.font_color[3],
    ];
    let alignment = match label.horizontal_alignment {
        LABEL_ALIGN_HORIZONTAL_LEFT => 0,
        LABEL_ALIGN_HORIZONTAL_RIGHT => 2,
        _ => 1,
    };
    let look = TextLook {
        text: text.to_string(),
        font: (label.font_name.clone(), label.font_size),
        color: effective_color,
        shadow: None,
        alignment,
        line_break: label.line_break_mode,
        lines: label.number_of_lines,
        size: (width.ceil(), height.ceil()),
        minimum_font_size: None,
    };
    let draw_size = Size {
        width: width.ceil(),
        height: height.ceil(),
    };
    let cg_image = drawing::draw_picture(draw_size, scale, Point::default(), || {
        drawing::draw_text_here(&look, Rect::new(0.0, 0.0, draw_size.width, draw_size.height));
    });
    if cg_image == 0 {
        return;
    }
    let origin_x = match label.horizontal_alignment {
        LABEL_ALIGN_HORIZONTAL_LEFT => 0.0,
        LABEL_ALIGN_HORIZONTAL_RIGHT => -draw_size.width,
        _ => -draw_size.width * 0.5,
    };
    let origin_y = match label.vertical_alignment {
        LABEL_ALIGN_VERTICAL_TOP => -draw_size.height,
        LABEL_ALIGN_VERTICAL_BOTTOM => 0.0,
        LABEL_ALIGN_VERTICAL_CENTER => -draw_size.height * 0.5,
        _ => -draw_size.height * 0.2,
    };
    let local_rect = Rect::new(origin_x, origin_y, draw_size.width, draw_size.height);
    if let Some(bitmap) = drawing::image_bitmap(cg_image) {
        if let Some(layout) = bitmap.layout() {
            let node_alpha = alpha as f32;
            blit_transformed_rect(framebuffer, local_rect, to_pixel, label.blend_mode, |across, upward| {
                let sampled = sample_bitmap_straight(&bitmap, &layout, across, 1.0 - upward, false);
                [sampled[0], sampled[1], sampled[2], sampled[3] * node_alpha]
            });
        }
    }
    counted::release(cg_image);
}

/// Rasterizes every active particle owned by an `SKEmitterNode`.
pub(super) fn draw_emitter(framebuffer: &mut FrameBuffer, emitter: &EmitterState, to_pixel: Transform, alpha: f64) {
    if emitter.particles.is_empty() {
        return;
    }
    let texture = texture_state(emitter.particle_texture);
    let bitmap_and_layout = texture.as_ref().and_then(|state| {
        state
            .bitmap
            .as_ref()
            .and_then(|bitmap| bitmap.layout().map(|layout| (bitmap, layout, state)))
    });
    let blend_factor = emitter.particle_color_blend_factor.clamp(0.0, 1.0) as f32;

    for particle in &emitter.particles {
        let width = emitter.particle_size.width * particle.scale;
        let height = emitter.particle_size.height * particle.scale;
        if width <= 0.0 || height <= 0.0 {
            continue;
        }
        let cosine = particle.rotation.cos();
        let sine = particle.rotation.sin();
        let particle_local = Transform {
            a: cosine,
            b: sine,
            c: -sine,
            d: cosine,
            tx: particle.x,
            ty: particle.y,
        };
        let particle_to_pixel = geometry::concat(particle_local, to_pixel);
        let local_rect = Rect::new(-width * 0.5, -height * 0.5, width, height);
        let effective_alpha = (alpha * particle.alpha) as f32;
        let tint = [
            particle.color[0] as f32,
            particle.color[1] as f32,
            particle.color[2] as f32,
            particle.color[3] as f32,
        ];
        blit_transformed_rect(
            framebuffer,
            local_rect,
            particle_to_pixel,
            emitter.particle_blend_mode,
            |across, upward| {
                if let Some((bitmap, layout, texture_info)) = &bitmap_and_layout {
                    let sample_across =
                        texture_info.texture_rect.origin.x + across * texture_info.texture_rect.size.width;
                    let sample_downward =
                        1.0 - (texture_info.texture_rect.origin.y + upward * texture_info.texture_rect.size.height);
                    let sampled = sample_bitmap_straight(bitmap, layout, sample_across, sample_downward, false);
                    let red = sampled[0] * (1.0 - blend_factor) + tint[0] * blend_factor;
                    let green = sampled[1] * (1.0 - blend_factor) + tint[1] * blend_factor;
                    let blue = sampled[2] * (1.0 - blend_factor) + tint[2] * blend_factor;
                    [red, green, blue, sampled[3] * effective_alpha]
                } else {
                    let offset_x = (across - 0.5) * 2.0;
                    let offset_y = (upward - 0.5) * 2.0;
                    let radius_squared = offset_x * offset_x + offset_y * offset_y;
                    if radius_squared > 1.0 {
                        [0.0, 0.0, 0.0, 0.0]
                    } else {
                        let soft = (1.0 - radius_squared).sqrt() as f32;
                        [tint[0], tint[1], tint[2], tint[3] * effective_alpha * soft]
                    }
                }
            },
        );
    }
}

/// The scale at which a picture of `size` stays within bounds, or `None` if it has no size.
fn picture_scale(size: Size, scale: f64) -> Option<f64> {
    let longest = size.width.max(size.height);
    let drawable = size.width > 0.0 && size.height > 0.0 && longest.is_finite();
    drawable.then(|| scale.min(MAX_PICTURE_PIXELS / longest))
}

fn blit_transformed_rect(
    framebuffer: &mut FrameBuffer,
    local_rect: Rect,
    to_pixel: Transform,
    blend_mode: isize,
    sample_straight: impl Fn(f64, f64) -> [f32; 4],
) {
    let Some(inverse) = geometry::invert(to_pixel) else {
        return;
    };
    let corners = [
        (local_rect.origin.x, local_rect.origin.y),
        (local_rect.origin.x + local_rect.size.width, local_rect.origin.y),
        (local_rect.origin.x, local_rect.origin.y + local_rect.size.height),
        (
            local_rect.origin.x + local_rect.size.width,
            local_rect.origin.y + local_rect.size.height,
        ),
    ];
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for (x, y) in corners {
        let (pixel_x, pixel_y) = geometry::apply(to_pixel, x, y);
        min_x = min_x.min(pixel_x);
        max_x = max_x.max(pixel_x);
        min_y = min_y.min(pixel_y);
        max_y = max_y.max(pixel_y);
    }
    let start_x = (min_x.floor() as isize).max(0) as usize;
    let end_x = (max_x.ceil() as isize).min(framebuffer.width as isize).max(0) as usize;
    let start_y = (min_y.floor() as isize).max(0) as usize;
    let end_y = (max_y.ceil() as isize).min(framebuffer.height as isize).max(0) as usize;
    if start_x >= end_x || start_y >= end_y {
        return;
    }
    for y in start_y..end_y {
        for x in start_x..end_x {
            let (local_x, local_y) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
            let across = (local_x - local_rect.origin.x) / local_rect.size.width;
            let upward = (local_y - local_rect.origin.y) / local_rect.size.height;
            if !(0.0..=1.0).contains(&across) || !(0.0..=1.0).contains(&upward) {
                continue;
            }
            let color = sample_straight(across, upward);
            if color[3] <= 0.0 && blend_mode != BLEND_MODE_REPLACE {
                continue;
            }
            framebuffer.blend_pixel(x, y, color, blend_mode);
        }
    }
}

fn sample_bitmap_straight(bitmap: &Bitmap, layout: &Layout, across: f64, down: f64, nearest: bool) -> [f32; 4] {
    if bitmap.width == 0 || bitmap.height == 0 {
        return [0.0; 4];
    }
    // The layout knows the channel order: UIKit pictures are BGRA, decoded files RGBA.
    let read_straight_at = |x: usize, y: usize| -> [f32; 4] {
        let offset = y * bitmap.bytes_per_row + x * layout.bytes;
        bitmap
            .data
            .get(offset..offset + layout.bytes)
            .map_or([0.0; 4], |pixel| layout.read_straight(pixel))
    };
    if nearest {
        let x = ((across * bitmap.width as f64).floor() as isize).clamp(0, bitmap.width as isize - 1) as usize;
        let y = ((down * bitmap.height as f64).floor() as isize).clamp(0, bitmap.height as isize - 1) as usize;
        return read_straight_at(x, y);
    }
    let sample_x = (across * bitmap.width as f64 - 0.5).clamp(0.0, (bitmap.width - 1) as f64);
    let sample_y = (down * bitmap.height as f64 - 0.5).clamp(0.0, (bitmap.height - 1) as f64);
    let x0 = sample_x.floor() as usize;
    let y0 = sample_y.floor() as usize;
    let x1 = (x0 + 1).min(bitmap.width - 1);
    let y1 = (y0 + 1).min(bitmap.height - 1);
    let fraction_x = (sample_x - x0 as f64) as f32;
    let fraction_y = (sample_y - y0 as f64) as f32;
    let top = mix_rgba(read_straight_at(x0, y0), read_straight_at(x1, y0), fraction_x);
    let bottom = mix_rgba(read_straight_at(x0, y1), read_straight_at(x1, y1), fraction_x);
    mix_rgba(top, bottom, fraction_y)
}
