//! Paints a scene's pieces on the processor, for phones whose graphics chip cannot be used.
//!
//! Used by `super::{view, renderer}`. Uses `super::{node_query, pieces, scene, transition}` and
//! `crate::apple::graphics::{drawing, geometry}`.
//!
//! Main parts, in order: `FrameBuffer` with SpriteKit's blend modes, `render_scene`, `render_node_bitmap` and
//! `blend_transition`, the painting of pieces, and reading a picture between its pixels.

use std::sync::Arc;

use super::node_query::accumulated_frame;
use super::pieces::{flat_quad, node_pieces, scene_pieces, upright, Piece, Quad, Source};
use super::scene::scene_state;
use super::state::ActiveTransition;
use super::transition::{moves, Actor};
use super::{
    BLEND_MODE_ADD, BLEND_MODE_ALPHA, BLEND_MODE_MULTIPLY, BLEND_MODE_MULTIPLY_ALPHA, BLEND_MODE_MULTIPLY_X2,
    BLEND_MODE_REPLACE, BLEND_MODE_SCREEN, BLEND_MODE_SUBTRACT,
};
use crate::apple::graphics::drawing::{Bitmap, Layout, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{self, Rect, Size, Transform};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::Id;

/// A mask hides where it is not more opaque than this.
const LEAST_MASK: f32 = 0.05;
const MAX_RENDER_DIMENSION: usize = 2048;

/// Premultiplied RGBA8 framebuffer rendered top-down for `CGImage` / `CALayer.contents`.
pub(super) struct FrameBuffer {
    pub(super) width: usize,
    pub(super) height: usize,
    pixels: Vec<u8>,
}

impl FrameBuffer {
    /// Creates a top-down framebuffer filled with straight RGBA color `fill`.
    pub(super) fn new(width: usize, height: usize, fill: [f64; 4]) -> Self {
        let mut pixels = vec![0u8; width * height * 4];
        let alpha = fill[3].clamp(0.0, 1.0);
        let red = to_byte(fill[0].clamp(0.0, 1.0) * alpha);
        let green = to_byte(fill[1].clamp(0.0, 1.0) * alpha);
        let blue = to_byte(fill[2].clamp(0.0, 1.0) * alpha);
        let alpha_byte = to_byte(alpha);
        for chunk in pixels.chunks_exact_mut(4) {
            chunk[0] = red;
            chunk[1] = green;
            chunk[2] = blue;
            chunk[3] = alpha_byte;
        }
        Self { width, height, pixels }
    }

    /// Converts this framebuffer into a Core Graphics `Bitmap`.
    pub(super) fn into_bitmap(self) -> Bitmap {
        Bitmap {
            width: self.width,
            height: self.height,
            bits_per_pixel: 32,
            bytes_per_row: self.width * 4,
            info: PREMULTIPLIED_LAST,
            space: Space::Rgb,
            data: self.pixels,
        }
    }

    /// Blends straight RGBA `source` into `(x, y)` using SpriteKit `blend_mode`.
    fn blend_pixel(&mut self, x: usize, y: usize, source: [f32; 4], blend_mode: isize) {
        let offset = (y * self.width + x) * 4;
        let destination = [
            self.pixels[offset] as f32 / 255.0,
            self.pixels[offset + 1] as f32 / 255.0,
            self.pixels[offset + 2] as f32 / 255.0,
            self.pixels[offset + 3] as f32 / 255.0,
        ];
        let source_alpha = source[3].clamp(0.0, 1.0);
        let source_premultiplied = [
            source[0] * source_alpha,
            source[1] * source_alpha,
            source[2] * source_alpha,
        ];
        let inverse_alpha = 1.0 - source_alpha;
        let result = match blend_mode {
            BLEND_MODE_ADD => [
                (destination[0] + source_premultiplied[0]).min(1.0),
                (destination[1] + source_premultiplied[1]).min(1.0),
                (destination[2] + source_premultiplied[2]).min(1.0),
                (destination[3] + source_alpha * (1.0 - destination[3])).min(1.0),
            ],
            BLEND_MODE_SUBTRACT => [
                (destination[0] - source_premultiplied[0] * source_alpha).max(0.0),
                (destination[1] - source_premultiplied[1] * source_alpha).max(0.0),
                (destination[2] - source_premultiplied[2] * source_alpha).max(0.0),
                destination[3],
            ],
            BLEND_MODE_MULTIPLY => [
                destination[0] * source_premultiplied[0],
                destination[1] * source_premultiplied[1],
                destination[2] * source_premultiplied[2],
                source_alpha + destination[3] * inverse_alpha,
            ],
            BLEND_MODE_MULTIPLY_ALPHA => [
                destination[0] * (source_premultiplied[0] + inverse_alpha),
                destination[1] * (source_premultiplied[1] + inverse_alpha),
                destination[2] * (source_premultiplied[2] + inverse_alpha),
                source_alpha + destination[3] * inverse_alpha,
            ],
            BLEND_MODE_MULTIPLY_X2 => [
                (destination[0] * source_premultiplied[0] * 2.0).min(1.0),
                (destination[1] * source_premultiplied[1] * 2.0).min(1.0),
                (destination[2] * source_premultiplied[2] * 2.0).min(1.0),
                source_alpha + destination[3] * inverse_alpha,
            ],
            BLEND_MODE_SCREEN => [
                (source_premultiplied[0] + destination[0] - source_premultiplied[0] * destination[0]).clamp(0.0, 1.0),
                (source_premultiplied[1] + destination[1] - source_premultiplied[1] * destination[1]).clamp(0.0, 1.0),
                (source_premultiplied[2] + destination[2] - source_premultiplied[2] * destination[2]).clamp(0.0, 1.0),
                (source_alpha + destination[3] * inverse_alpha).clamp(0.0, 1.0),
            ],
            BLEND_MODE_REPLACE => [
                source_premultiplied[0],
                source_premultiplied[1],
                source_premultiplied[2],
                source_alpha,
            ],
            _ => [
                source_premultiplied[0] + destination[0] * inverse_alpha,
                source_premultiplied[1] + destination[1] * inverse_alpha,
                source_premultiplied[2] + destination[2] * inverse_alpha,
                source_alpha + destination[3] * inverse_alpha,
            ],
        };
        self.pixels[offset] = to_byte(result[0] as f64);
        self.pixels[offset + 1] = to_byte(result[1] as f64);
        self.pixels[offset + 2] = to_byte(result[2] as f64);
        self.pixels[offset + 3] = to_byte(result[3] as f64);
    }
}

/// The property of a view that draws over the camera, as an `ARSKView` does.
const OVER_CAMERA: &str = "skOverCamera";

/// Has a view leave its scenes' background color out, so that what lies behind it shows, or brings it back.
pub fn show_camera_through(view: Id, through: bool) {
    property_set(view, OVER_CAMERA, u64::from(through));
}

/// The color behind `scene` in `view`; only a see-through view lets its alpha count.
pub(super) fn background_of(view: Id, scene: Id, allows_transparency: bool) -> [f64; 4] {
    if property_get(view, OVER_CAMERA) == Some(1) {
        return [0.0; 4];
    }
    let [red, green, blue, alpha] = scene_state(scene).background_color;
    [red, green, blue, if allows_transparency { alpha } else { 1.0 }]
}

/// Renders `scene` into a `FrameBuffer` sized `view_size * scale` pixels.
pub(super) fn render_scene(view: Id, scene: Id, view_size: Size, scale: f64, allows_transparency: bool) -> FrameBuffer {
    let background = background_of(view, scene, allows_transparency);
    render_scene_over(scene, view_size, scale, background)
}

/// Renders `scene` over one color instead of its own background.
pub(super) fn render_scene_over(scene: Id, view_size: Size, scale: f64, background: [f64; 4]) -> FrameBuffer {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let width = ((view_size.width * scale).round() as usize).clamp(1, MAX_RENDER_DIMENSION);
    let height = ((view_size.height * scale).round() as usize).clamp(1, MAX_RENDER_DIMENSION);
    let mut framebuffer = FrameBuffer::new(width, height, background);
    let pieces = scene_pieces(scene, view_size, (width, height), scale);
    framebuffer.paint_all(&pieces);
    framebuffer
}

/// What a picture of one node and all below it shows, and how large it is in pixels.
pub(super) struct NodeView {
    pub(super) to_pixel: Transform,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) scale: f64,
}

impl NodeView {
    /// The view of `node`, or of the part `crop` in its parent's points; `None` when it is empty.
    pub(super) fn new(node: Id, crop: Option<Rect>, scale: f64) -> Option<Self> {
        let bounds = crop.unwrap_or_else(|| accumulated_frame(node));
        if !(bounds.size.width > 0.0 && bounds.size.height > 0.0) {
            return None;
        }
        let scale = if scale > 0.0 { scale } else { 1.0 };
        // One too large is drawn smaller, not cut off.
        let longest = bounds.size.width.max(bounds.size.height);
        let scale = scale.min(MAX_RENDER_DIMENSION as f64 / longest);
        Some(Self {
            to_pixel: Transform {
                a: scale,
                b: 0.0,
                c: 0.0,
                d: -scale,
                tx: -bounds.origin.x * scale,
                ty: (bounds.origin.y + bounds.size.height) * scale,
            },
            width: ((bounds.size.width * scale).ceil() as usize).clamp(1, MAX_RENDER_DIMENSION),
            height: ((bounds.size.height * scale).ceil() as usize).clamp(1, MAX_RENDER_DIMENSION),
            scale,
        })
    }
}

/// Renders a standalone `SKNode` subtree into a `Bitmap`.
pub(super) fn render_node_bitmap(node: Id, view: &NodeView) -> Bitmap {
    let mut framebuffer = FrameBuffer::new(view.width, view.height, [0.0; 4]);
    framebuffer.paint_all(&node_pieces(node, view.to_pixel, view.scale));
    framebuffer.into_bitmap()
}

/// Paints a list of pieces on an empty picture.
pub(super) fn paint_pieces(pieces: &[Piece], (width, height): (usize, usize)) -> Bitmap {
    let mut output = FrameBuffer::new(width, height, [0.0; 4]);
    output.paint_all(pieces);
    output.into_bitmap()
}

/// Composites `outgoing` and `incoming` according to `transition`'s progress.
pub(super) fn blend_transition(
    outgoing: FrameBuffer,
    incoming: FrameBuffer,
    transition: &ActiveTransition,
) -> FrameBuffer {
    let (width, height) = (incoming.width, incoming.height);
    let mut output = FrameBuffer::new(width, height, [0.0, 0.0, 0.0, 1.0]);
    let (outgoing, incoming) = (Arc::new(outgoing.into_bitmap()), Arc::new(incoming.into_bitmap()));
    let size = Size {
        width: width as f64,
        height: height as f64,
    };
    for step in moves(transition, size) {
        let quad = match step.actor {
            Actor::Outgoing => flat_quad(outgoing.clone(), step.rect, step.part, step.strength),
            Actor::Incoming => flat_quad(incoming.clone(), step.rect, step.part, step.strength),
            Actor::Color([red, green, blue]) => Quad {
                place: upright(step.rect),
                source: Source::Plain,
                part: step.part,
                tint: [red as f32, green as f32, blue as f32, step.strength as f32],
                nearest: false,
                blend_mode: BLEND_MODE_ALPHA,
                shade: None,
            },
        };
        output.paint(&quad);
    }
    output
}

impl FrameBuffer {
    fn paint_all(&mut self, pieces: &[Piece]) {
        for piece in pieces {
            match piece {
                Piece::Quad(quad) => self.paint(quad),
                Piece::Cropped { content, mask, soft } => self.paint_cropped(content, mask, *soft),
                // The processor runs no shaders.
                Piece::Shaded { content, .. } => self.paint_all(content),
            }
        }
    }

    fn paint_cropped(&mut self, content: &[Piece], mask: &[Piece], soft: bool) {
        let mut inside = FrameBuffer::new(self.width, self.height, [0.0; 4]);
        if !soft {
            inside.pixels.clone_from(&self.pixels);
        }
        inside.paint_all(content);
        let mut cut = FrameBuffer::new(self.width, self.height, [0.0; 4]);
        cut.paint_all(mask);
        if !soft {
            let shown = cut
                .pixels
                .chunks_exact(4)
                .map(|pixel| f32::from(pixel[3]) / 255.0 > LEAST_MASK);
            let pixels = self.pixels.chunks_exact_mut(4).zip(inside.pixels.chunks_exact(4));
            for ((pixel, new), _) in pixels.zip(shown).filter(|&(_, shown)| shown) {
                pixel.copy_from_slice(new);
            }
            return;
        }
        for y in 0..self.height {
            for x in 0..self.width {
                let offset = (y * self.width + x) * 4;
                let mask_alpha = f32::from(cut.pixels[offset + 3]) / 255.0;
                let alpha = f32::from(inside.pixels[offset + 3]) / 255.0;
                if mask_alpha <= 0.0 || alpha <= 0.0 {
                    continue;
                }
                let channel = |at: usize| f32::from(inside.pixels[offset + at]) / 255.0 / alpha;
                let straight = [channel(0), channel(1), channel(2), alpha * mask_alpha];
                self.blend_pixel(x, y, straight, BLEND_MODE_ALPHA);
            }
        }
    }

    fn paint(&mut self, quad: &Quad) {
        let Some(inverse) = geometry::invert(quad.place) else {
            return;
        };
        let (left, top, right, bottom) = quad.pixel_box();
        let columns = (left.floor().max(0.0) as usize)..(right.ceil().clamp(0.0, self.width as f64) as usize);
        let rows = (top.floor().max(0.0) as usize)..(bottom.ceil().clamp(0.0, self.height as f64) as usize);
        let picture = match &quad.source {
            Source::Picture(bitmap) => match bitmap.layout() {
                Some(layout) => Some((bitmap, layout)),
                None => return,
            },
            _ => None,
        };
        let [red, green, blue, strength] = quad.tint;
        let [first, low, last, high] = quad.part;
        for y in rows {
            for x in columns.clone() {
                let (across, upward) = geometry::apply(inverse, x as f64 + 0.5, y as f64 + 0.5);
                if !(0.0..=1.0).contains(&across) || !(0.0..=1.0).contains(&upward) {
                    continue;
                }
                let color = if let Some((bitmap, layout)) = &picture {
                    let (sample_across, sample_down) = (first + (last - first) * across, low + (high - low) * upward);
                    let found = sample_bitmap_straight(bitmap, layout, sample_across, sample_down, quad.nearest);
                    [found[0] * red, found[1] * green, found[2] * blue, found[3] * strength]
                } else {
                    [red, green, blue, strength]
                };
                if color[3] > 0.0 || quad.blend_mode == BLEND_MODE_REPLACE {
                    self.blend_pixel(x, y, color, quad.blend_mode);
                }
            }
        }
    }
}

/// Linearly interpolates two RGBA colors by `weight`.
fn mix_rgba(first: [f32; 4], second: [f32; 4], weight: f32) -> [f32; 4] {
    [0, 1, 2, 3].map(|channel| first[channel] + (second[channel] - first[channel]) * weight)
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

fn to_byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}
