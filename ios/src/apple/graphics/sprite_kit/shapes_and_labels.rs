//! `SKLabelNode` text nodes and `SKShapeNode` vector path nodes.
//!
//! Used by `sprite_kit::register` to create and style SpriteKit text labels and Core Graphics
//! path shapes rendered by `render_nodes`.
//!
//! Uses `super::{bridge, node, state}`, `crate::apple::core_data::string`,
//! `crate::apple::graphics::{drawing, geometry}`, `crate::apple::shared::{counted, object}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `SKLabelNode` methods, and `SKShapeNode` methods.

use std::collections::HashMap;

use super::bridge::{color_object_or_make, read_color};
use super::node::ensure_node;
use super::state::{
    LabelState, ShapeState, DEFAULT_CLEAR, DEFAULT_LABEL_FONT_SIZE, DEFAULT_MITER_LIMIT, DEFAULT_WHITE, LABELS, SHAPES,
};
use super::OBJECT_INSTANCE_SIZE;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing;
use crate::apple::graphics::geometry::{Point, Rect, Size, Transform, IDENTITY};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Larger point counts can only be a bad argument, and would read past the caller's buffer.
const MAX_SHAPE_POINTS: usize = 1 << 20;

/// Registers `SKLabelNode` and `SKShapeNode`.
pub(super) fn register() {
    register_label_node();
    register_shape_node();
}

fn register_label_node() {
    let label_class = define_class("SKLabelNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        label_class,
        &[
            ("labelNodeWithFontNamed:", label_with_font_named as usize),
            ("labelNodeWithText:", label_with_text as usize),
            ("labelNodeWithAttributedText:", label_with_attributed_text as usize),
        ],
    );
    methods(
        label_class,
        &[
            ("init", label_init as usize),
            ("initWithFontNamed:", label_init_font_named as usize),
            ("text", label_text as usize),
            ("setText:", label_set_text as usize),
            ("attributedText", label_attributed_text as usize),
            ("setAttributedText:", label_set_attributed_text as usize),
            ("fontName", label_font_name as usize),
            ("setFontName:", label_set_font_name as usize),
            ("fontSize", label_font_size as usize),
            ("setFontSize:", label_set_font_size as usize),
            ("fontColor", label_font_color as usize),
            ("setFontColor:", label_set_font_color as usize),
            ("color", label_color as usize),
            ("setColor:", label_set_color as usize),
            ("colorBlendFactor", label_color_blend as usize),
            ("setColorBlendFactor:", label_set_color_blend as usize),
            ("horizontalAlignmentMode", label_horizontal_alignment as usize),
            ("setHorizontalAlignmentMode:", label_set_horizontal_alignment as usize),
            ("verticalAlignmentMode", label_vertical_alignment as usize),
            ("setVerticalAlignmentMode:", label_set_vertical_alignment as usize),
            ("lineBreakMode", label_line_break_mode as usize),
            ("setLineBreakMode:", label_set_line_break_mode as usize),
            ("numberOfLines", label_number_of_lines as usize),
            ("setNumberOfLines:", label_set_number_of_lines as usize),
            ("preferredMaxLayoutWidth", label_preferred_width as usize),
            ("setPreferredMaxLayoutWidth:", label_set_preferred_width as usize),
            ("blendMode", label_blend_mode as usize),
            ("setBlendMode:", label_set_blend_mode as usize),
        ],
    );
}

fn register_shape_node() {
    let shape_class = define_class("SKShapeNode", "SKNode", OBJECT_INSTANCE_SIZE);
    class_methods(
        shape_class,
        &[
            ("shapeNodeWithPath:", shape_with_path as usize),
            ("shapeNodeWithPath:centered:", shape_with_path_centered as usize),
            ("shapeNodeWithRect:", shape_with_rect as usize),
            ("shapeNodeWithRectOfSize:", shape_with_rect_of_size as usize),
            ("shapeNodeWithRect:cornerRadius:", shape_with_rect_corner as usize),
            (
                "shapeNodeWithRectOfSize:cornerRadius:",
                shape_with_rect_of_size_corner as usize,
            ),
            ("shapeNodeWithCircleOfRadius:", shape_with_circle as usize),
            ("shapeNodeWithEllipseInRect:", shape_with_ellipse_in_rect as usize),
            ("shapeNodeWithEllipseOfSize:", shape_with_ellipse_of_size as usize),
            ("shapeNodeWithPoints:count:", shape_with_points_count as usize),
        ],
    );
    methods(
        shape_class,
        &[
            ("init", shape_init as usize),
            ("path", shape_path as usize),
            ("setPath:", shape_set_path as usize),
            ("strokeColor", shape_stroke_color as usize),
            ("setStrokeColor:", shape_set_stroke_color as usize),
            ("fillColor", shape_fill_color as usize),
            ("setFillColor:", shape_set_fill_color as usize),
            ("lineWidth", shape_line_width as usize),
            ("setLineWidth:", shape_set_line_width as usize),
            ("glowWidth", shape_glow_width as usize),
            ("setGlowWidth:", shape_set_glow_width as usize),
            ("lineCap", shape_line_cap as usize),
            ("setLineCap:", shape_set_line_cap as usize),
            ("lineJoin", shape_line_join as usize),
            ("setLineJoin:", shape_set_line_join as usize),
            ("miterLimit", shape_miter_limit as usize),
            ("setMiterLimit:", shape_set_miter_limit as usize),
            ("isAntialiased", shape_is_antialiased as usize),
            ("setAntialiased:", shape_set_antialiased as usize),
            ("fillTexture", shape_fill_texture as usize),
            ("setFillTexture:", shape_set_fill_texture as usize),
            ("strokeTexture", shape_stroke_texture as usize),
            ("setStrokeTexture:", shape_set_stroke_texture as usize),
            ("blendMode", shape_blend_mode as usize),
            ("setBlendMode:", shape_set_blend_mode as usize),
        ],
    );
}

fn with_label_mut(node: Id, update: impl FnOnce(&mut LabelState)) {
    let mut guard = LABELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(node).or_default();
    update(state);
}

fn read_label<ResultType>(node: Id, read: impl FnOnce(&LabelState) -> ResultType, fallback: ResultType) -> ResultType {
    let guard = LABELS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&node))
        .map(read)
        .unwrap_or(fallback)
}

fn with_shape_mut(node: Id, update: impl FnOnce(&mut ShapeState)) {
    let mut guard = SHAPES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let state = guard.get_or_insert_with(HashMap::new).entry(node).or_default();
    update(state);
}

fn read_shape<ResultType>(node: Id, read: impl FnOnce(&ShapeState) -> ResultType, fallback: ResultType) -> ResultType {
    let guard = SHAPES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
        .as_ref()
        .and_then(|map| map.get(&node))
        .map(read)
        .unwrap_or(fallback)
}

extern "C" fn label_init(this: Id, _selector: Sel) -> Id {
    ensure_node(this);
    with_label_mut(this, |_| {});
    this
}

extern "C" fn label_init_font_named(this: Id, _selector: Sel, font_name: Id) -> Id {
    ensure_node(this);
    let name = if font_name != 0 {
        string::get(font_name)
    } else {
        "HelveticaNeue-UltraLight".to_string()
    };
    with_label_mut(this, |state| state.font_name = name);
    this
}

extern "C" fn label_with_font_named(class: Class, _selector: Sel, font_name: Id) -> Id {
    runtime::send(runtime::alloc_instance(class), "initWithFontNamed:", &[font_name])
}

extern "C" fn label_with_text(class: Class, _selector: Sel, text: Id) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    label_set_text(instance, 0, text);
    instance
}

extern "C" fn label_with_attributed_text(class: Class, _selector: Sel, attributed: Id) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    label_set_attributed_text(instance, 0, attributed);
    instance
}

extern "C" fn label_text(this: Id, _selector: Sel) -> Id {
    match read_label(this, |state| state.text.clone(), None) {
        Some(text) => string::make(&text),
        None => 0,
    }
}

extern "C" fn label_set_text(this: Id, _selector: Sel, text: Id) {
    let value = if text == 0 { None } else { Some(string::get(text)) };
    with_label_mut(this, |state| {
        state.text = value;
        state.attributed_text = 0;
    });
}

extern "C" fn label_attributed_text(this: Id, _selector: Sel) -> Id {
    read_label(this, |state| state.attributed_text, 0)
}

extern "C" fn label_set_attributed_text(this: Id, _selector: Sel, attributed: Id) {
    let plain = if attributed != 0 && runtime::responds(attributed, "string") {
        let string_object = runtime::send(attributed, "string", &[]);
        if string_object != 0 {
            Some(string::get(string_object))
        } else {
            None
        }
    } else {
        None
    };
    with_label_mut(this, |state| {
        state.attributed_text = attributed;
        state.text = plain;
    });
}

extern "C" fn label_font_name(this: Id, _selector: Sel) -> Id {
    let name = read_label(
        this,
        |state| state.font_name.clone(),
        "HelveticaNeue-UltraLight".to_string(),
    );
    string::make(&name)
}

extern "C" fn label_set_font_name(this: Id, _selector: Sel, name: Id) {
    if name != 0 {
        let font_name = string::get(name);
        with_label_mut(this, |state| state.font_name = font_name);
    }
}

extern "C" fn label_font_size(this: Id, _selector: Sel) -> f64 {
    read_label(this, |state| state.font_size, DEFAULT_LABEL_FONT_SIZE)
}

extern "C" fn label_set_font_size(this: Id, _selector: Sel, size: f64) {
    with_label_mut(this, |state| state.font_size = size.max(1.0));
}

extern "C" fn label_font_color(this: Id, _selector: Sel) -> Id {
    let (cached, rgba) = read_label(
        this,
        |state| (state.font_color_object, state.font_color),
        (0, DEFAULT_WHITE),
    );
    color_object_or_make(cached, rgba)
}

extern "C" fn label_set_font_color(this: Id, _selector: Sel, color: Id) {
    let rgba = read_color(color, DEFAULT_WHITE);
    with_label_mut(this, |state| {
        state.font_color = rgba;
        state.font_color_object = color;
    });
}

extern "C" fn label_color(this: Id, _selector: Sel) -> Id {
    let (cached, rgba) = read_label(this, |state| (state.color_object, state.color), (0, DEFAULT_WHITE));
    color_object_or_make(cached, rgba)
}

extern "C" fn label_set_color(this: Id, _selector: Sel, color: Id) {
    let rgba = read_color(color, DEFAULT_WHITE);
    with_label_mut(this, |state| {
        state.color = rgba;
        state.color_object = color;
    });
}

extern "C" fn label_color_blend(this: Id, _selector: Sel) -> f64 {
    read_label(this, |state| state.color_blend_factor, 0.0)
}

extern "C" fn label_set_color_blend(this: Id, _selector: Sel, factor: f64) {
    with_label_mut(this, |state| state.color_blend_factor = factor.clamp(0.0, 1.0));
}

extern "C" fn label_horizontal_alignment(this: Id, _selector: Sel) -> isize {
    read_label(
        this,
        |state| state.horizontal_alignment,
        super::LABEL_ALIGN_HORIZONTAL_CENTER,
    )
}

extern "C" fn label_set_horizontal_alignment(this: Id, _selector: Sel, mode: isize) {
    with_label_mut(this, |state| state.horizontal_alignment = mode);
}

extern "C" fn label_vertical_alignment(this: Id, _selector: Sel) -> isize {
    read_label(
        this,
        |state| state.vertical_alignment,
        super::LABEL_ALIGN_VERTICAL_BASELINE,
    )
}

extern "C" fn label_set_vertical_alignment(this: Id, _selector: Sel, mode: isize) {
    with_label_mut(this, |state| state.vertical_alignment = mode);
}

extern "C" fn label_line_break_mode(this: Id, _selector: Sel) -> isize {
    read_label(this, |state| state.line_break_mode, 4)
}

extern "C" fn label_set_line_break_mode(this: Id, _selector: Sel, mode: isize) {
    with_label_mut(this, |state| state.line_break_mode = mode);
}

extern "C" fn label_number_of_lines(this: Id, _selector: Sel) -> isize {
    read_label(this, |state| state.number_of_lines, 1)
}

extern "C" fn label_set_number_of_lines(this: Id, _selector: Sel, lines: isize) {
    with_label_mut(this, |state| state.number_of_lines = lines.max(0));
}

extern "C" fn label_preferred_width(this: Id, _selector: Sel) -> f64 {
    read_label(this, |state| state.preferred_max_layout_width, 0.0)
}

extern "C" fn label_set_preferred_width(this: Id, _selector: Sel, width: f64) {
    with_label_mut(this, |state| state.preferred_max_layout_width = width.max(0.0));
}

extern "C" fn label_blend_mode(this: Id, _selector: Sel) -> isize {
    read_label(this, |state| state.blend_mode, super::BLEND_MODE_ALPHA)
}

extern "C" fn label_set_blend_mode(this: Id, _selector: Sel, mode: isize) {
    with_label_mut(this, |state| state.blend_mode = mode);
}

pub(super) fn make_shape_with_path(class: Class, path: Id) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    with_shape_mut(instance, |state| state.path = path);
    instance
}

extern "C" fn shape_init(this: Id, _selector: Sel) -> Id {
    ensure_node(this);
    with_shape_mut(this, |_| {});
    this
}

extern "C" fn shape_with_path(class: Class, _selector: Sel, path: Id) -> Id {
    let copied = if path != 0 { drawing::path_copy(path) } else { 0 };
    make_shape_with_path(class, copied)
}

extern "C" fn shape_with_path_centered(class: Class, _selector: Sel, path: Id, centered: u8) -> Id {
    let copied = if path != 0 { drawing::path_copy(path) } else { 0 };
    if copied != 0 && centered != 0 {
        let bounds = drawing::path_bounds(copied);
        let shift = Transform {
            tx: -(bounds.origin.x + bounds.size.width * 0.5),
            ty: -(bounds.origin.y + bounds.size.height * 0.5),
            ..IDENTITY
        };
        drawing::path_apply(copied, shift);
    }
    make_shape_with_path(class, copied)
}

extern "C" fn shape_with_rect(class: Class, _selector: Sel, rect: Rect) -> Id {
    let path = drawing::new_path();
    drawing::path_rect(path, rect);
    make_shape_with_path(class, path)
}

extern "C" fn shape_with_rect_of_size(class: Class, _selector: Sel, size: Size) -> Id {
    shape_with_rect(
        class,
        0,
        Rect::new(-size.width * 0.5, -size.height * 0.5, size.width, size.height),
    )
}

extern "C" fn shape_with_rect_corner(class: Class, _selector: Sel, rect: Rect, corner_radius: f64) -> Id {
    let path = drawing::new_path();
    drawing::path_rounded_rect(path, rect, corner_radius.max(0.0));
    make_shape_with_path(class, path)
}

extern "C" fn shape_with_rect_of_size_corner(class: Class, _selector: Sel, size: Size, corner_radius: f64) -> Id {
    shape_with_rect_corner(
        class,
        0,
        Rect::new(-size.width * 0.5, -size.height * 0.5, size.width, size.height),
        corner_radius,
    )
}

extern "C" fn shape_with_circle(class: Class, _selector: Sel, radius: f64) -> Id {
    let diameter = radius.abs() * 2.0;
    shape_with_ellipse_of_size(
        class,
        0,
        Size {
            width: diameter,
            height: diameter,
        },
    )
}

extern "C" fn shape_with_ellipse_in_rect(class: Class, _selector: Sel, rect: Rect) -> Id {
    let path = drawing::new_path();
    drawing::path_oval(path, rect);
    make_shape_with_path(class, path)
}

extern "C" fn shape_with_ellipse_of_size(class: Class, _selector: Sel, size: Size) -> Id {
    shape_with_ellipse_in_rect(
        class,
        0,
        Rect::new(-size.width * 0.5, -size.height * 0.5, size.width, size.height),
    )
}

extern "C" fn shape_with_points_count(class: Class, _selector: Sel, points: *const Point, count: usize) -> Id {
    let path = drawing::new_path();
    if !points.is_null() && count > 0 && count <= MAX_SHAPE_POINTS {
        let slice = unsafe { std::slice::from_raw_parts(points, count) };
        drawing::path_move(path, slice[0]);
        for &point in &slice[1..] {
            drawing::path_line(path, point);
        }
    }
    make_shape_with_path(class, path)
}

extern "C" fn shape_path(this: Id, _selector: Sel) -> Id {
    read_shape(this, |state| state.path, 0)
}

extern "C" fn shape_set_path(this: Id, _selector: Sel, path: Id) {
    let copied = if path != 0 { drawing::path_copy(path) } else { 0 };
    let previous = read_shape(this, |state| state.path, 0);
    with_shape_mut(this, |state| state.path = copied);
    // Games rebuild line paths every frame; without this each one stays in memory.
    counted::release(previous);
}

extern "C" fn shape_stroke_color(this: Id, _selector: Sel) -> Id {
    let (cached, rgba) = read_shape(
        this,
        |state| (state.stroke_color_object, state.stroke_color),
        (0, DEFAULT_WHITE),
    );
    color_object_or_make(cached, rgba)
}

extern "C" fn shape_set_stroke_color(this: Id, _selector: Sel, color: Id) {
    let rgba = read_color(color, DEFAULT_CLEAR);
    with_shape_mut(this, |state| {
        state.stroke_color = rgba;
        state.stroke_color_object = color;
    });
}

extern "C" fn shape_fill_color(this: Id, _selector: Sel) -> Id {
    let (cached, rgba) = read_shape(
        this,
        |state| (state.fill_color_object, state.fill_color),
        (0, DEFAULT_CLEAR),
    );
    color_object_or_make(cached, rgba)
}

extern "C" fn shape_set_fill_color(this: Id, _selector: Sel, color: Id) {
    let rgba = read_color(color, DEFAULT_CLEAR);
    with_shape_mut(this, |state| {
        state.fill_color = rgba;
        state.fill_color_object = color;
    });
}

extern "C" fn shape_line_width(this: Id, _selector: Sel) -> f64 {
    read_shape(this, |state| state.line_width, 1.0)
}

extern "C" fn shape_set_line_width(this: Id, _selector: Sel, width: f64) {
    with_shape_mut(this, |state| state.line_width = width.max(0.0));
}

extern "C" fn shape_glow_width(this: Id, _selector: Sel) -> f64 {
    read_shape(this, |state| state.glow_width, 0.0)
}

extern "C" fn shape_set_glow_width(this: Id, _selector: Sel, width: f64) {
    with_shape_mut(this, |state| state.glow_width = width.max(0.0));
}

extern "C" fn shape_line_cap(this: Id, _selector: Sel) -> i32 {
    read_shape(this, |state| state.line_cap, 0)
}

extern "C" fn shape_set_line_cap(this: Id, _selector: Sel, cap: i32) {
    with_shape_mut(this, |state| state.line_cap = cap);
}

extern "C" fn shape_line_join(this: Id, _selector: Sel) -> i32 {
    read_shape(this, |state| state.line_join, 0)
}

extern "C" fn shape_set_line_join(this: Id, _selector: Sel, join: i32) {
    with_shape_mut(this, |state| state.line_join = join);
}

extern "C" fn shape_miter_limit(this: Id, _selector: Sel) -> f64 {
    read_shape(this, |state| state.miter_limit, DEFAULT_MITER_LIMIT)
}

extern "C" fn shape_set_miter_limit(this: Id, _selector: Sel, limit: f64) {
    with_shape_mut(this, |state| state.miter_limit = limit);
}

extern "C" fn shape_is_antialiased(this: Id, _selector: Sel) -> bool {
    read_shape(this, |state| state.antialiased, true)
}

extern "C" fn shape_set_antialiased(this: Id, _selector: Sel, enabled: u8) {
    with_shape_mut(this, |state| state.antialiased = enabled != 0);
}

extern "C" fn shape_fill_texture(this: Id, _selector: Sel) -> Id {
    read_shape(this, |state| state.fill_texture, 0)
}

extern "C" fn shape_set_fill_texture(this: Id, _selector: Sel, texture: Id) {
    with_shape_mut(this, |state| state.fill_texture = texture);
}

extern "C" fn shape_stroke_texture(this: Id, _selector: Sel) -> Id {
    read_shape(this, |state| state.stroke_texture, 0)
}

extern "C" fn shape_set_stroke_texture(this: Id, _selector: Sel, texture: Id) {
    with_shape_mut(this, |state| state.stroke_texture = texture);
}

extern "C" fn shape_blend_mode(this: Id, _selector: Sel) -> isize {
    read_shape(this, |state| state.blend_mode, super::BLEND_MODE_ALPHA)
}

extern "C" fn shape_set_blend_mode(this: Id, _selector: Sel, mode: isize) {
    with_shape_mut(this, |state| state.blend_mode = mode);
}
