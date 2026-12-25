//! Software 2D scene framebuffer, z-order tree traversal, crop masking, and transition blending.
//!
//! Used by `view` and `renderer` to draw an `SKScene` or standalone `SKNode` subtree into a
//! premultiplied RGBA `Bitmap` for `CALayer.contents` and `textureFromNode:`.
//!
//! Uses `super::{extra_nodes, node_query, render_nodes, scene, state, transition}`,
//! `crate::apple::graphics::{drawing, geometry}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `FrameBuffer` pixel surface and blend modes, public `render_scene`,
//! `render_node_bitmap`, and `blend_transition`, z-sorted tree collection, and crop compositing.

use std::collections::HashMap;
use std::sync::Mutex;

use super::extra_nodes::crop_mask_node;
use super::node_query::{accumulated_frame, local_transform};
use super::render_nodes::{draw_emitter, draw_label, draw_shape, draw_sprite};
use super::scene::{scene_state, scene_to_view_transform};
use super::state::{ActiveTransition, EMITTERS, LABELS, NODES, SHAPES, SPRITES};
use super::transition::TransitionKind;
use super::{
    BLEND_MODE_ADD, BLEND_MODE_ALPHA, BLEND_MODE_MULTIPLY, BLEND_MODE_MULTIPLY_X2, BLEND_MODE_REPLACE,
    BLEND_MODE_SCREEN, BLEND_MODE_SUBTRACT,
};
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::{self, Rect, Size, Transform};
use crate::apple_objects::runtime::Id;

const MAX_RENDER_DIMENSION: usize = 2048;
const MAX_RENDER_DEPTH: usize = 128;

/// Premultiplied RGBA8 framebuffer rendered top-down for `CGImage` / `CALayer.contents`.
pub(super) struct FrameBuffer {
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) pixels: Vec<u8>,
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
    pub(super) fn blend_pixel(&mut self, x: usize, y: usize, source: [f32; 4], blend_mode: isize) {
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
                (destination[0] - source_premultiplied[0]).max(0.0),
                (destination[1] - source_premultiplied[1]).max(0.0),
                (destination[2] - source_premultiplied[2]).max(0.0),
                destination[3],
            ],
            BLEND_MODE_MULTIPLY => [
                destination[0] * (source_premultiplied[0] + inverse_alpha),
                destination[1] * (source_premultiplied[1] + inverse_alpha),
                destination[2] * (source_premultiplied[2] + inverse_alpha),
                source_alpha + destination[3] * inverse_alpha,
            ],
            BLEND_MODE_MULTIPLY_X2 => [
                (destination[0] * (source_premultiplied[0] * 2.0 + inverse_alpha)).min(1.0),
                (destination[1] * (source_premultiplied[1] * 2.0 + inverse_alpha)).min(1.0),
                (destination[2] * (source_premultiplied[2] * 2.0 + inverse_alpha)).min(1.0),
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

struct DrawItem {
    node: Id,
    to_pixel: Transform,
    alpha: f64,
    z_position: f64,
    order: usize,
    crop_mask: Option<Id>,
}

/// Renders `scene` into a `FrameBuffer` sized `view_size * scale` pixels.
pub(super) fn render_scene(scene: Id, view_size: Size, scale: f64, allows_transparency: bool) -> Option<FrameBuffer> {
    let [red, green, blue, alpha] = scene_state(scene).background_color;
    let background = [red, green, blue, if allows_transparency { alpha } else { 1.0 }];
    render_scene_over(scene, view_size, scale, background)
}

/// Renders `scene` over one color instead of its own background.
pub(super) fn render_scene_over(scene: Id, view_size: Size, scale: f64, background: [f64; 4]) -> Option<FrameBuffer> {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let width = ((view_size.width * scale).round() as usize).clamp(1, MAX_RENDER_DIMENSION);
    let height = ((view_size.height * scale).round() as usize).clamp(1, MAX_RENDER_DIMENSION);
    let mut framebuffer = FrameBuffer::new(width, height, background);
    let view_to_pixel = Transform {
        a: width as f64 / view_size.width.max(1.0),
        b: 0.0,
        c: 0.0,
        d: height as f64 / view_size.height.max(1.0),
        tx: 0.0,
        ty: 0.0,
    };
    let scene_to_pixel = geometry::concat(scene_to_view_transform(scene, view_size), view_to_pixel);
    let mut items = Vec::new();
    collect_draw_items(scene, scene_to_pixel, 1.0, 0.0, true, &mut items, 0);
    items.sort_by(|left, right| {
        left.z_position
            .total_cmp(&right.z_position)
            .then_with(|| left.order.cmp(&right.order))
    });
    for item in items {
        draw_item(&mut framebuffer, &item, scale);
    }
    Some(framebuffer)
}

/// Renders a standalone `SKNode` subtree (with optional crop rectangle) into a `Bitmap`.
pub(super) fn render_node_bitmap(node: Id, crop: Option<Rect>, scale: f64) -> Option<Bitmap> {
    let bounds = crop.unwrap_or_else(|| accumulated_frame(node));
    if bounds.size.width <= 0.0 || bounds.size.height <= 0.0 {
        return None;
    }
    let scale = if scale > 0.0 { scale } else { 1.0 };
    let width = ((bounds.size.width * scale).ceil() as usize).clamp(1, MAX_RENDER_DIMENSION);
    let height = ((bounds.size.height * scale).ceil() as usize).clamp(1, MAX_RENDER_DIMENSION);
    let mut framebuffer = FrameBuffer::new(width, height, [0.0, 0.0, 0.0, 0.0]);
    let root_to_pixel = Transform {
        a: scale,
        b: 0.0,
        c: 0.0,
        d: -scale,
        tx: -bounds.origin.x * scale,
        ty: (bounds.origin.y + bounds.size.height) * scale,
    };
    let mut items = Vec::new();
    collect_draw_items(node, root_to_pixel, 1.0, 0.0, false, &mut items, 0);
    items.sort_by(|left, right| {
        left.z_position
            .total_cmp(&right.z_position)
            .then_with(|| left.order.cmp(&right.order))
    });
    for item in items {
        draw_item(&mut framebuffer, &item, scale);
    }
    Some(framebuffer.into_bitmap())
}

/// Composites `outgoing` and `incoming` framebuffers according to `transition`'s progress.
pub(super) fn blend_transition(
    outgoing: &FrameBuffer,
    incoming: &FrameBuffer,
    transition: &ActiveTransition,
) -> FrameBuffer {
    let width = incoming.width;
    let height = incoming.height;
    let progress = if transition.duration > 0.0 {
        (transition.elapsed / transition.duration).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let mut output = FrameBuffer::new(width, height, [0.0, 0.0, 0.0, 1.0]);
    for y in 0..height {
        for x in 0..width {
            let index = (y * width + x) * 4;
            let outgoing_pixel = sample_buffer(outgoing, x as isize, y as isize);
            let incoming_pixel = sample_buffer(incoming, x as isize, y as isize);
            let blended = match transition.kind {
                TransitionKind::Fade | TransitionKind::FadeWithColor => {
                    let fade = [
                        transition.fade_color[0] as f32,
                        transition.fade_color[1] as f32,
                        transition.fade_color[2] as f32,
                        1.0,
                    ];
                    if progress < 0.5 {
                        mix_rgba(outgoing_pixel, fade, (progress * 2.0) as f32)
                    } else {
                        mix_rgba(fade, incoming_pixel, ((progress - 0.5) * 2.0) as f32)
                    }
                }
                TransitionKind::MoveIn(direction) => {
                    let (shift_x, shift_y) = direction_shift(direction, width, height, 1.0 - progress);
                    let sample_x = x as isize - shift_x;
                    let sample_y = y as isize - shift_y;
                    if sample_x >= 0 && sample_x < width as isize && sample_y >= 0 && sample_y < height as isize {
                        sample_buffer(incoming, sample_x, sample_y)
                    } else {
                        outgoing_pixel
                    }
                }
                TransitionKind::Push(direction) => {
                    let (incoming_shift_x, incoming_shift_y) =
                        direction_shift(direction, width, height, 1.0 - progress);
                    let (outgoing_shift_x, outgoing_shift_y) = direction_shift(direction, width, height, -progress);
                    let sample_x = x as isize - incoming_shift_x;
                    let sample_y = y as isize - incoming_shift_y;
                    if sample_x >= 0 && sample_x < width as isize && sample_y >= 0 && sample_y < height as isize {
                        sample_buffer(incoming, sample_x, sample_y)
                    } else {
                        sample_buffer(outgoing, x as isize - outgoing_shift_x, y as isize - outgoing_shift_y)
                    }
                }
                TransitionKind::Reveal(direction) => {
                    let (outgoing_shift_x, outgoing_shift_y) = direction_shift(direction, width, height, -progress);
                    let sample_x = x as isize - outgoing_shift_x;
                    let sample_y = y as isize - outgoing_shift_y;
                    if sample_x >= 0 && sample_x < width as isize && sample_y >= 0 && sample_y < height as isize {
                        sample_buffer(outgoing, sample_x, sample_y)
                    } else {
                        incoming_pixel
                    }
                }
                _ => mix_rgba(outgoing_pixel, incoming_pixel, progress as f32),
            };
            output.pixels[index] = to_byte(blended[0] as f64);
            output.pixels[index + 1] = to_byte(blended[1] as f64);
            output.pixels[index + 2] = to_byte(blended[2] as f64);
            output.pixels[index + 3] = to_byte(blended[3] as f64);
        }
    }
    output
}

/// Linearly interpolates two RGBA colors by `weight`.
pub(super) fn mix_rgba(first: [f32; 4], second: [f32; 4], weight: f32) -> [f32; 4] {
    [
        first[0] + (second[0] - first[0]) * weight,
        first[1] + (second[1] - first[1]) * weight,
        first[2] + (second[2] - first[2]) * weight,
        first[3] + (second[3] - first[3]) * weight,
    ]
}

fn collect_draw_items(
    node: Id,
    parent_to_pixel: Transform,
    parent_alpha: f64,
    parent_z: f64,
    is_scene_root: bool,
    items: &mut Vec<DrawItem>,
    depth: usize,
) {
    if node == 0 || depth >= MAX_RENDER_DEPTH {
        return;
    }
    let snapshot = {
        let guard = NODES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.as_ref().and_then(|map| map.get(&node).cloned())
    };
    let Some(state) = snapshot else {
        return;
    };
    if state.hidden || state.alpha <= 0.0 {
        return;
    }
    let to_pixel = if is_scene_root {
        parent_to_pixel
    } else {
        geometry::concat(local_transform(&state), parent_to_pixel)
    };
    let alpha = (parent_alpha * state.alpha).clamp(0.0, 1.0);
    let z_position = parent_z + state.z_position;
    let mask_node = crop_mask_node(node);
    if mask_node != 0 && mask_node != node {
        let order = items.len();
        items.push(DrawItem {
            node,
            to_pixel,
            alpha,
            z_position,
            order,
            crop_mask: Some(mask_node),
        });
        return;
    }
    let order = items.len();
    items.push(DrawItem {
        node,
        to_pixel,
        alpha,
        z_position,
        order,
        crop_mask: None,
    });
    for child in state.children {
        collect_draw_items(child, to_pixel, alpha, z_position, false, items, depth + 1);
    }
}

fn draw_item(framebuffer: &mut FrameBuffer, item: &DrawItem, scale: f64) {
    if let Some(mask_node) = item.crop_mask {
        draw_cropped_subtree(framebuffer, item.node, mask_node, item.to_pixel, item.alpha, scale);
        return;
    }
    if let Some(sprite) = row(&SPRITES, item.node) {
        draw_sprite(framebuffer, &sprite, item.to_pixel, item.alpha);
        return;
    }
    if let Some(shape) = row(&SHAPES, item.node) {
        draw_shape(framebuffer, &shape, item.to_pixel, item.alpha, scale);
        return;
    }
    if let Some(label) = row(&LABELS, item.node) {
        draw_label(framebuffer, &label, item.to_pixel, item.alpha, scale);
        return;
    }
    if let Some(emitter) = row(&EMITTERS, item.node) {
        draw_emitter(framebuffer, &emitter, item.to_pixel, item.alpha);
    }
}

/// Copies `node`'s row out of `table`, so that no lock is held while it is drawn.
fn row<Row: Clone>(table: &Mutex<Option<HashMap<Id, Row>>>, node: Id) -> Option<Row> {
    table
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&node).cloned())
}

fn draw_cropped_subtree(
    framebuffer: &mut FrameBuffer,
    crop_node: Id,
    mask_node: Id,
    to_pixel: Transform,
    alpha: f64,
    scale: f64,
) {
    let mut content_buffer = FrameBuffer::new(framebuffer.width, framebuffer.height, [0.0, 0.0, 0.0, 0.0]);
    let children = NODES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|map| map.get(&crop_node))
        .map(|state| state.children.clone())
        .unwrap_or_default();
    let mut content_items = Vec::new();
    for child in children {
        collect_draw_items(child, to_pixel, alpha, 0.0, false, &mut content_items, 0);
    }
    content_items.sort_by(|left, right| {
        left.z_position
            .total_cmp(&right.z_position)
            .then_with(|| left.order.cmp(&right.order))
    });
    for item in content_items {
        draw_item(&mut content_buffer, &item, scale);
    }

    let mut mask_buffer = FrameBuffer::new(framebuffer.width, framebuffer.height, [0.0, 0.0, 0.0, 0.0]);
    let mut mask_items = Vec::new();
    collect_draw_items(mask_node, to_pixel, 1.0, 0.0, false, &mut mask_items, 0);
    for item in mask_items {
        draw_item(&mut mask_buffer, &item, scale);
    }

    for y in 0..framebuffer.height {
        for x in 0..framebuffer.width {
            let offset = (y * framebuffer.width + x) * 4;
            let mask_alpha = mask_buffer.pixels[offset + 3] as f32 / 255.0;
            let content_alpha = content_buffer.pixels[offset + 3] as f32 / 255.0;
            if mask_alpha <= 0.0 || content_alpha <= 0.0 {
                continue;
            }
            let straight = [
                (content_buffer.pixels[offset] as f32 / 255.0) / content_alpha,
                (content_buffer.pixels[offset + 1] as f32 / 255.0) / content_alpha,
                (content_buffer.pixels[offset + 2] as f32 / 255.0) / content_alpha,
                content_alpha * mask_alpha,
            ];
            framebuffer.blend_pixel(x, y, straight, BLEND_MODE_ALPHA);
        }
    }
}

fn sample_buffer(buffer: &FrameBuffer, x: isize, y: isize) -> [f32; 4] {
    if x < 0 || y < 0 || x >= buffer.width as isize || y >= buffer.height as isize {
        return [0.0, 0.0, 0.0, 0.0];
    }
    let offset = (y as usize * buffer.width + x as usize) * 4;
    [
        buffer.pixels[offset] as f32 / 255.0,
        buffer.pixels[offset + 1] as f32 / 255.0,
        buffer.pixels[offset + 2] as f32 / 255.0,
        buffer.pixels[offset + 3] as f32 / 255.0,
    ]
}

fn direction_shift(direction: isize, width: usize, height: usize, fraction: f64) -> (isize, isize) {
    match direction {
        0 => (0, (height as f64 * fraction).round() as isize),
        1 => (0, -(height as f64 * fraction).round() as isize),
        2 => (-(width as f64 * fraction).round() as isize, 0),
        _ => ((width as f64 * fraction).round() as isize, 0),
    }
}

fn to_byte(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}
