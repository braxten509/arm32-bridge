//! The pictures of `SKShapeNode`s and `SKLabelNode`s, drawn once and kept until the node changes.
//!
//! Used by `super::pieces`; `super::state` forgets a node's picture with the node. Uses
//! `crate::apple::graphics::{drawing, geometry}` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: `NodePicture`, the kept pictures, `shape_picture`, and `label_picture`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use super::state::{LabelState, ShapeState};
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

#[derive(PartialEq)]
struct ShapeLook {
    path: Id,
    fill: [f64; 4],
    stroke: [f64; 4],
    line_width: f64,
    line_cap: i32,
    line_join: i32,
    miter_limit: f64,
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
static KEPT: Mutex<Option<HashMap<Id, (Look, Option<NodePicture>)>>> = Mutex::new(None);

type Kept = Option<HashMap<Id, (Look, Option<NodePicture>)>>;

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn keep(node: Id, look: Look, picture: Option<NodePicture>) -> Option<NodePicture> {
    let old = kept()
        .get_or_insert_with(HashMap::new)
        .insert(node, (look, picture.clone()));
    // Let go of outside the lock: it may be the last hold on a path.
    drop(old);
    picture
}

/// Lets go of `node`'s picture.
pub(super) fn forget_picture(node: Id) {
    let old = kept().as_mut().and_then(|kept| kept.remove(&node));
    drop(old);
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

/// The picture of an `SKShapeNode`: its path, filled and stroked.
pub(super) fn shape_picture(node: Id, shape: &ShapeState, to_pixel: Transform, scale: f64) -> Option<NodePicture> {
    if shape.path == 0 {
        return None;
    }
    let look = ShapeLook {
        path: shape.path,
        fill: shape.fill_color,
        stroke: shape.stroke_color,
        line_width: shape.line_width,
        line_cap: shape.line_cap,
        line_join: shape.line_join,
        miter_limit: shape.miter_limit,
        scale: sharp_scale(to_pixel, scale),
    };
    if let Some((Look::Shape(known, _), picture)) = kept().as_ref().and_then(|kept| kept.get(&node)) {
        if *known == look {
            return picture.clone();
        }
    }
    let picture = draw_shape(&look);
    keep(node, Look::Shape(look, HeldPath::new(shape.path)), picture)
}

fn draw_shape(look: &ShapeLook) -> Option<NodePicture> {
    let bounds = drawing::path_bounds(look.path);
    let room = (look.line_width * 0.5 + EDGE_ROOM).ceil();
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
        if look.fill[3] > 0.0 {
            drawing::set_fill_in(context, look.fill);
            drawing::fill_path_in(context, look.path, false);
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
    let mixed = |channel: usize| label.font_color[channel] * (1.0 - blend) + label.color[channel] * blend;
    let look = LabelLook {
        text: text.to_string(),
        font: label.font_name.clone(),
        font_size: label.font_size,
        color: [mixed(0), mixed(1), mixed(2), label.font_color[3]],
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
    if let Some((Look::Label(known), picture)) = kept().as_ref().and_then(|kept| kept.get(&node)) {
        if *known == look {
            return picture.clone();
        }
    }
    let picture = draw_label(&look);
    keep(node, Look::Label(look), picture)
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
