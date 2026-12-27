//! The pictures of `SKShapeNode`s and `SKLabelNode`s, drawn once and kept until the node changes.
//!
//! Used by `super::pieces`; `super::state` forgets a node's picture with the node. Uses
//! `crate::apple::graphics::{drawing, geometry}` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: `NodePicture`, the kept pictures, `shape_picture`, and `label_picture`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::state::{LabelState, ShapeState};
use super::texture::texture_state;
use super::{
    LABEL_ALIGN_HORIZONTAL_LEFT, LABEL_ALIGN_HORIZONTAL_RIGHT, LABEL_ALIGN_VERTICAL_BOTTOM,
    LABEL_ALIGN_VERTICAL_CENTER, LABEL_ALIGN_VERTICAL_TOP,
};
use crate::apple::graphics::drawing::{self, Bitmap, StrokeStyle, TextLook};
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Longest side of a picture drawn for a shape or label.
const MOST_PIXELS: f64 = 4096.0;
/// Shapes are drawn anew when they grow past the next of these steps, so that they stay sharp.
const GROWTH_STEP: f64 = 1.25;
const LARGEST_GROWTH: f64 = 16.0;
/// Room around a shape for the soft edge of its line.
const EDGE_ROOM: f64 = 2.0;
/// The part of a label's height below its baseline.
const BELOW_BASELINE: f64 = 0.2;
/// Glowing lines are painted as at most so many lines over each other.
const MOST_GLOW_STEPS: f64 = 24.0;
/// `kCGBlendModeCopy`.
const COPY_BLEND: i32 = 17;
const ANY_WIDTH: f64 = 10_000.0;

/// A node's own picture and where it lies in the node's points.
#[derive(Clone)]
pub(super) struct NodePicture {
    pub(super) bitmap: Arc<Bitmap>,
    pub(super) rect: Rect,
    pub(super) part: [f64; 4],
}

/// A path that cannot go away, so that its address stands for it.
struct HeldPath(Id);

impl HeldPath {
    fn new(path: Id) -> Self {
        Self(counted::retain(path))
    }
}

impl Drop for HeldPath {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

/// What of a shape a picture shows.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ShapePart {
    Whole,
    Inside,
    Line,
}

#[derive(PartialEq)]
struct ShapeLook {
    path: Id,
    fill: [f64; 4],
    stroke: [f64; 4],
    line_width: f64,
    line_cap: i32,
    line_join: i32,
    miter_limit: f64,
    glow: f64,
    texture: Id,
    scale: f64,
}

#[derive(PartialEq)]
struct LabelLook {
    text: String,
    font: String,
    font_size: f64,
    color: [f64; 4],
    line_break: isize,
    lines: isize,
    most_width: f64,
    alignment: (isize, isize),
    scale: f64,
}

enum Look {
    Shape(ShapeLook, #[allow(dead_code)] HeldPath),
    Label(LabelLook),
}

/// Each node's picture and what it was drawn from; `None` when there is nothing to see.
static KEPT: Mutex<Kept> = Mutex::new(None);

type Kept = Option<HashMap<(Id, ShapePart), (Look, Option<NodePicture>)>>;

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn keep(key: (Id, ShapePart), look: Look, picture: Option<NodePicture>) -> Option<NodePicture> {
    let old = kept()
        .get_or_insert_with(HashMap::new)
        .insert(key, (look, picture.clone()));
    // Let go of outside the lock: it may be the last hold on a path.
    drop(old);
    picture
}

/// Lets go of `node`'s picture.
pub(super) fn forget_picture(node: Id) {
    let parts = [ShapePart::Whole, ShapePart::Inside, ShapePart::Line];
    let old = kept().as_mut().map(|kept| parts.map(|part| kept.remove(&(node, part))));
    drop(old);
}

/// How far a shape's picture goes beyond the shape.
pub(super) fn shape_room(line_width: f64, glow: f64) -> f64 {
    (line_width * 0.5 + glow + EDGE_ROOM).ceil()
}

/// The scale at which a picture of `size` stays within bounds, or `None` if it has no size.
fn picture_scale(size: Size, scale: f64) -> Option<f64> {
    let longest = size.width.max(size.height);
    let drawable = size.width > 0.0 && size.height > 0.0 && longest.is_finite();
    drawable.then(|| scale.min(MOST_PIXELS / longest))
}

/// How finely to draw a shape that `to_pixel` enlarges: in steps, so that slow growth redraws it seldom.
fn sharp_scale(to_pixel: Transform, scale: f64) -> f64 {
    let area = (to_pixel.a * to_pixel.d - to_pixel.b * to_pixel.c).abs();
    let growth = area.sqrt() / scale;
    if !growth.is_finite() || growth <= 1.0 {
        return scale;
    }
    let steps = (growth.min(LARGEST_GROWTH).ln() / GROWTH_STEP.ln() - 1e-6).ceil();
    scale * GROWTH_STEP.powf(steps)
}

/// The picture of an `SKShapeNode`, or of a part of it. An inside with a texture shows that texture, not its color.
pub(super) fn shape_picture(
    (node, part): (Id, ShapePart),
    shape: &ShapeState,
    to_pixel: Transform,
    scale: f64,
) -> Option<NodePicture> {
    if shape.path == 0 {
        return None;
    }
    let (inside, line) = (part != ShapePart::Line, part != ShapePart::Inside);
    let look = ShapeLook {
        path: shape.path,
        fill: if inside { shape.fill_color } else { [0.0; 4] },
        stroke: if line { shape.stroke_color } else { [0.0; 4] },
        line_width: if line { shape.line_width } else { 0.0 },
        line_cap: shape.line_cap,
        line_join: shape.line_join,
        miter_limit: shape.miter_limit,
        glow: if line { shape.glow_width } else { 0.0 },
        texture: if inside { shape.fill_texture } else { 0 },
        scale: sharp_scale(to_pixel, scale),
    };
    if let Some((Look::Shape(known, _), picture)) = kept().as_ref().and_then(|kept| kept.get(&(node, part))) {
        if *known == look {
            return picture.clone();
        }
    }
    let picture = draw_shape(&look);
    keep((node, part), Look::Shape(look, HeldPath::new(shape.path)), picture)
}

/// Paints the texture into the shape, over the box around it.
fn paint_texture(context: Id, look: &ShapeLook, bounds: Rect) -> Option<()> {
    let texture = texture_state(look.texture)?;
    let bitmap = texture.bitmap.as_ref()?;
    let own = texture.texture_rect;
    let (width, height) = (bounds.size.width / own.size.width, bounds.size.height / own.size.height);
    let whole = Rect::new(
        bounds.origin.x - own.origin.x * width,
        bounds.origin.y - own.origin.y * height,
        width,
        height,
    );
    let picture = drawing::make_image_shared(bitmap.clone());
    drawing::save_state(context);
    drawing::clip_path_in(context, look.path, false);
    drawing::draw_image_in(context, whole, picture);
    drawing::restore_state(context);
    counted::release(picture);
    Some(())
}

/// Lines from wide and faint to narrow and strong, each in place of what is under it.
fn paint_glow(context: Id, look: &ShapeLook, line: &StrokeStyle) {
    let steps = (look.glow * look.scale).ceil().clamp(1.0, MOST_GLOW_STEPS);
    drawing::save_state(context);
    drawing::set_alpha_and_blend(context, 1.0, COPY_BLEND);
    for step in 0..steps as usize {
        let share = (step as f64 + 0.5) / steps;
        let [red, green, blue, alpha] = look.stroke;
        drawing::set_stroke_in(context, [red, green, blue, alpha * share]);
        let wider = StrokeStyle {
            width: look.line_width + look.glow * 2.0 * (1.0 - share),
            dash: None,
            ..*line
        };
        drawing::stroke_path_in(context, look.path, &wider);
    }
    drawing::restore_state(context);
}

fn draw_shape(look: &ShapeLook) -> Option<NodePicture> {
    let bounds = drawing::path_bounds(look.path);
    let room = shape_room(look.line_width, look.glow);
    let rect = Rect::new(
        bounds.origin.x - room,
        bounds.origin.y - room,
        bounds.size.width + room * 2.0,
        bounds.size.height + room * 2.0,
    );
    let line = StrokeStyle {
        width: look.line_width,
        cap: look.line_cap,
        join: look.line_join,
        miter_limit: look.miter_limit,
        dash: None,
    };
    let bitmap = drawn(rect.size, look.scale, rect.origin, || {
        let context = drawing::current_ui_context();
        if context == 0 {
            return;
        }
        let textured = look.fill[3] > 0.0 && look.texture != 0 && paint_texture(context, look, bounds).is_some();
        if look.fill[3] > 0.0 && !textured {
            drawing::set_fill_in(context, look.fill);
            drawing::fill_path_in(context, look.path, false);
        }
        if look.stroke[3] > 0.0 && look.glow > 0.0 {
            paint_glow(context, look, &line);
        }
        if look.stroke[3] > 0.0 && line.width > 0.0 {
            drawing::set_stroke_in(context, look.stroke);
            drawing::stroke_path_in(context, look.path, &line);
        }
    })?;
    // Drawn with its lowest point first, so the picture's top row is the shape's bottom.
    Some(NodePicture {
        bitmap,
        rect,
        part: [0.0, 0.0, 1.0, 1.0],
    })
}

fn drawn(size: Size, scale: f64, origin: Point, draw: impl FnOnce()) -> Option<Arc<Bitmap>> {
    let picture = drawing::draw_picture(size, picture_scale(size, scale)?, origin, draw);
    if picture == 0 {
        return None;
    }
    let bitmap = drawing::image_bitmap(picture);
    counted::release(picture);
    bitmap
}

/// The picture of an `SKLabelNode`'s text.
pub(super) fn label_picture(node: Id, label: &LabelState, scale: f64) -> Option<NodePicture> {
    let text = label.text.as_deref().filter(|text| !text.is_empty())?;
    let blend = label.color_blend_factor.clamp(0.0, 1.0);
    let mixed = |channel: usize| label.font_color[channel] * (1.0 + (label.color[channel] - 1.0) * blend);
    let look = LabelLook {
        text: text.to_string(),
        font: label.font_name.clone(),
        font_size: label.font_size,
        color: [0, 1, 2, 3].map(mixed),
        line_break: label.line_break_mode,
        lines: label.number_of_lines,
        most_width: if label.preferred_max_layout_width > 0.0 {
            label.preferred_max_layout_width
        } else {
            ANY_WIDTH
        },
        alignment: (label.horizontal_alignment, label.vertical_alignment),
        scale,
    };
    if let Some((Look::Label(known), picture)) = kept().as_ref().and_then(|kept| kept.get(&(node, ShapePart::Whole))) {
        if *known == look {
            return picture.clone();
        }
    }
    let picture = draw_label(&look);
    keep((node, ShapePart::Whole), Look::Label(look), picture)
}

fn draw_label(look: &LabelLook) -> Option<NodePicture> {
    let font = (look.font.clone(), look.font_size);
    let (width, height) = drawing::text_box(&look.text, &font, look.most_width, look.lines, look.line_break);
    if !(width > 0.0 && height > 0.0) {
        return None;
    }
    let (width, height) = (width.ceil(), height.ceil());
    let (horizontal, vertical) = look.alignment;
    let text = TextLook {
        text: look.text.clone(),
        font,
        color: look.color,
        shadow: None,
        alignment: match horizontal {
            LABEL_ALIGN_HORIZONTAL_LEFT => 0,
            LABEL_ALIGN_HORIZONTAL_RIGHT => 2,
            _ => 1,
        },
        line_break: look.line_break,
        lines: look.lines,
        size: (width, height),
        minimum_font_size: None,
        rich: None,
    };
    let bitmap = drawn(Size { width, height }, look.scale, Point::default(), || {
        drawing::draw_text_here(&text, Rect::new(0.0, 0.0, width, height));
    })?;
    let left = match horizontal {
        LABEL_ALIGN_HORIZONTAL_LEFT => 0.0,
        LABEL_ALIGN_HORIZONTAL_RIGHT => -width,
        _ => -width * 0.5,
    };
    let bottom = match vertical {
        LABEL_ALIGN_VERTICAL_TOP => -height,
        LABEL_ALIGN_VERTICAL_BOTTOM => 0.0,
        LABEL_ALIGN_VERTICAL_CENTER => -height * 0.5,
        _ => -height * BELOW_BASELINE,
    };
    Some(NodePicture {
        bitmap,
        rect: Rect::new(left, bottom, width, height),
        part: [0.0, 1.0, 1.0, 0.0],
    })
}
