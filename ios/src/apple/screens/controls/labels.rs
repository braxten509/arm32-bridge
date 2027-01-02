//! `UILabel` state, layout, drawing snapshots, and shared text properties.
//!
//! Used by `graphics::{drawing, pictures}` (`label_look`), `screens::views`
//! (`label_draws_plainly`), and sibling modules (`button_layout`, `control`, `text_inputs`,
//! `tables`, `collections`).
//!
//! Uses `super::{fonts, helpers}`, `core_data::{attributed, string}`, `graphics::{drawing,
//! geometry}`, `screens::views`, `shared::{object, properties, stubs}`, and `apple_objects`.
//!
//! Main parts, in order: default style constants, public `label_look` and `label_draws_plainly`,
//! sibling registration/property helpers, shared text properties, and `UILabel` methods.

use std::sync::Arc;

use super::auto_layout::own_size_changed;
use super::fonts::{font, font_name_and_size, SYSTEM_FONT};
use super::helpers::{
    class_is, copied, frame_of, get_flag, get_float, get_id, not_drawn, set_float, super_init_frame, text_of,
    view_class,
};
use crate::apple::core_data::{attributed, string};
use crate::apple::graphics::drawing::{color_rgba, draw_text_here, rich_box, Paragraph, Rich, Style, TextLook};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::screens::views::{built_for_ios6, screen_points, send_rect, view_state, view_state_mut};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const DEFAULT_LABEL_FONT_SIZE: f64 = 17.0;
const DEFAULT_SHADOW_OFFSET_Y: f64 = -1.0;
const DEFAULT_LINE_BREAK_MODE: isize = 4;
const DEFAULT_TEXT_COLOR: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
const ALIGNMENT_CENTER: isize = 1;
const ALIGNMENT_RIGHT: isize = 2;

/// Returns the text visual description a `UILabel` displays, or `None` if it has no text.
pub fn label_look(label: Id) -> Option<TextLook> {
    let text = shown_text(label);
    if text.is_empty() {
        return None;
    }
    let size = frame_of(label).size;
    let highlighted = get_flag(label, "highlighted", false);
    let color = match get_id(label, "highlightedTextColor") {
        highlight_color if highlighted && highlight_color != 0 => highlight_color,
        _ => get_id(label, "textColor"),
    };
    let offset = (
        get_float(label, "shadowOffset.w", 0.0),
        get_float(label, "shadowOffset.h", DEFAULT_SHADOW_OFFSET_Y),
    );
    let lines = property_get(label, "numberOfLines").map_or(1, |value| value as isize);
    let minimum = get_float(label, "minimumFontSize", 0.0);
    // Attributed text is drawn in its own font and colour, where it gives them. Its colour is
    // the one at its start, else the default black, as iOS 6's -[UILabel textColor] reads it.
    let in_force = attributed_in_force(label, &text);
    let own_color = in_force.map_or(0, |attributed_object| {
        attributed::attribute(attributed_object, "NSColor")
    });
    let label_font = shown_font(label, in_force);
    let alignment = property_get(label, "textAlignment").map_or(0, |value| value as isize);
    let rich = in_force.map(|attributed_object| {
        let usual = Style {
            font: font_name_and_size(text_font(label, 0)),
            color: Some(color_parts(get_id(label, "textColor")).unwrap_or(shade(DEFAULT_TEXT_COLOR))),
            paragraph: Arc::new(Paragraph {
                alignment,
                ..Paragraph::default()
            }),
            ..Style::default()
        };
        let rich = Rich::of_attributed(attributed_object, usual);
        let lit = Some(get_id(label, "highlightedTextColor")).filter(|color| highlighted && *color != 0);
        let rich = match lit.and_then(color_parts) {
            Some(lit) => rich.changed(|style| style.color = Some(lit)),
            None => rich,
        };
        Arc::new(rich.stamped())
    });
    let color = match (in_force.is_some(), own_color) {
        (true, own) if !(highlighted && get_id(label, "highlightedTextColor") != 0) => own,
        _ => color,
    };
    Some(TextLook {
        text,
        font: font_name_and_size(label_font),
        color: color_parts(color).unwrap_or(shade(DEFAULT_TEXT_COLOR)),
        shadow: color_parts(get_id(label, "shadowColor")).map(|shadow| (shadow, offset)),
        alignment,
        line_break: line_break(label),
        lines,
        size: (size.width, size.height),
        minimum_font_size: get_flag(label, "adjustsFontSizeToFitWidth", false).then_some(minimum),
        rich,
    })
}

/// The label's attributed string, if `text` is what it says.
fn attributed_in_force(label: Id, text: &str) -> Option<Id> {
    let attributed_object = get_id(label, "attributedText");
    (attributed_object != 0 && attributed::text(attributed_object) == text).then_some(attributed_object)
}

/// The font the label's text is drawn in: the attributed string's where it gives one.
fn shown_font(label: Id, in_force: Option<Id>) -> Id {
    match in_force.map_or(0, |attributed_object| {
        attributed::attribute(attributed_object, "NSFont")
    }) {
        0 => text_font(label, 0),
        attributed_font => attributed_font,
    }
}

fn line_break(label: Id) -> isize {
    property_get(label, "lineBreakMode").map_or(DEFAULT_LINE_BREAK_MODE, |value| value as isize)
}

/// Reports whether `view` uses `UILabel`'s unmodified drawing methods.
///
/// Plain labels are rendered directly as text pictures rather than rasterized into their layer.
pub(crate) fn label_draws_plainly(view: Id) -> bool {
    let own = |name: &str| runtime::imp_for(view, runtime::sel(name));
    own("drawRect:") == Some(label_draw_rect as usize)
        && own("drawTextInRect:") == Some(label_draw_text_in_rect as usize)
}

/// Registers the `UILabel` class and all label methods.
pub(super) fn register() {
    let label = view_class("UILabel", "UIView");
    install_text_common(label);
    install_adjusts_font_methods(label);
    methods(
        label,
        &[
            ("initWithFrame:", label_init_with_frame as usize),
            ("font", text_font as usize),
            ("numberOfLines", text_lines as usize),
            ("setNumberOfLines:", label_set_lines as usize),
            ("lineBreakMode", text_line_break as usize),
            ("setLineBreakMode:", text_set_line_break as usize),
            ("shadowColor", text_shadow_color as usize),
            ("setShadowColor:", text_set_shadow_color as usize),
            ("shadowOffset", label_shadow_offset as usize),
            ("setShadowOffset:", label_set_shadow_offset as usize),
            ("highlightedTextColor", text_highlighted_color as usize),
            ("setHighlightedTextColor:", text_set_highlighted_color as usize),
            ("isHighlighted", text_highlighted as usize),
            ("setHighlighted:", text_set_highlighted as usize),
            ("isEnabled", text_enabled as usize),
            ("setEnabled:", text_set_enabled as usize),
            ("minimumScaleFactor", text_minimum_font as usize),
            ("setMinimumScaleFactor:", text_set_minimum_font as usize),
            ("baselineAdjustment", label_baseline as usize),
            ("setBaselineAdjustment:", label_set_baseline as usize),
            ("sizeThatFits:", label_size_that_fits as usize),
            ("sizeToFit", label_size_to_fit as usize),
            ("textRectForBounds:limitedToNumberOfLines:", label_text_rect as usize),
            ("drawRect:", label_draw_rect as usize),
            ("drawTextInRect:", label_draw_text_in_rect as usize),
        ],
    );
}

/// Installs the common text getters and setters shared by labels, text fields, and text views.
pub(super) fn install_text_common(class: Class) {
    methods(
        class,
        &[
            ("text", text_get as usize),
            ("setText:", text_set as usize),
            ("setFont:", text_font_set as usize),
            ("textColor", text_color as usize),
            ("setTextColor:", text_set_color as usize),
            ("textAlignment", text_alignment as usize),
            ("setTextAlignment:", text_set_alignment as usize),
            ("attributedText", text_attributed as usize),
            ("setAttributedText:", text_take_attributed as usize),
        ],
    );
}

/// Installs auto-shrinking font accessors shared by `UILabel` and `UITextField`.
pub(super) fn install_adjusts_font_methods(class: Class) {
    methods(
        class,
        &[
            ("adjustsFontSizeToFitWidth", text_adjusts as usize),
            ("setAdjustsFontSizeToFitWidth:", text_set_adjusts as usize),
            ("minimumFontSize", text_minimum_font as usize),
            ("setMinimumFontSize:", text_set_minimum_font as usize),
        ],
    );
}

/// Returns the shared `isEnabled` getter function pointer for `UIControl`.
pub(super) fn enabled_getter() -> usize {
    text_enabled as usize
}

/// Returns the shared `isHighlighted` getter function pointer for controls and cells.
pub(super) fn highlighted_getter() -> usize {
    text_highlighted as usize
}

/// Returns the shared `setHighlighted:` setter function pointer for controls and cells.
pub(super) fn highlighted_setter() -> usize {
    text_set_highlighted as usize
}

/// Returns a label's font, defaulting to the 17-point system font.
pub(super) extern "C" fn text_font(this: Id, _: Sel) -> Id {
    match get_id(this, "font") {
        0 => font(SYSTEM_FONT, DEFAULT_LABEL_FONT_SIZE),
        label_font => label_font,
    }
}

/// Sets a label's shadow offset width and height in points.
pub(super) extern "C" fn label_set_shadow_offset(this: Id, _: Sel, size: Size) {
    set_float(this, "shadowOffset.w", size.width);
    set_float(this, "shadowOffset.h", size.height);
}

/// Computes `-textRectForBounds:limitedToNumberOfLines:` matching iOS 6's `UILabel`.
///
/// Measures the text size plus shadow offset, clamps to `bounds`, places the box at the top of
/// `bounds`, and aligns it horizontally according to `textAlignment`.
pub(super) extern "C" fn label_text_rect(this: Id, _: Sel, bounds: Rect, lines: isize) -> Rect {
    let mut size = fitting(this, bounds.size.width, lines);
    if get_id(this, "shadowColor") != 0 && size.width > 0.0 && size.height > 0.0 {
        let offset = label_shadow_offset(this, 0);
        size.width += offset.width.abs();
        size.height += offset.height.abs();
    }
    let size = Size {
        width: size.width.ceil().min(bounds.size.width),
        height: size.height.ceil().min(bounds.size.height),
    };
    let x = match text_alignment(this, 0) {
        ALIGNMENT_CENTER => (bounds.origin.x + (bounds.size.width - size.width) * 0.5).round(),
        ALIGNMENT_RIGHT => (bounds.origin.x + bounds.size.width - size.width).round(),
        _ => bounds.origin.x,
    };
    Rect {
        origin: Point { x, y: bounds.origin.y },
        size,
    }
}

define_property!(text_color, text_set_color, "textColor", id, 0);
define_property!(text_alignment, text_set_alignment, "textAlignment", isize, 0);
define_property!(text_adjusts, text_set_adjusts, "adjustsFontSizeToFitWidth", bool, false);
define_property!(text_minimum_font, text_set_minimum_font, "minimumFontSize", f64, 0.0);
define_property!(text_lines, text_set_lines, "numberOfLines", isize, 1);
define_property!(
    text_line_break,
    text_set_line_break,
    "lineBreakMode",
    isize,
    DEFAULT_LINE_BREAK_MODE
);
define_property!(label_baseline, label_set_baseline, "baselineAdjustment", isize, 0);
define_property!(text_shadow_color, text_set_shadow_color, "shadowColor", id, 0);
define_property!(
    text_highlighted_color,
    text_set_highlighted_color,
    "highlightedTextColor",
    id,
    0
);
define_property!(text_highlighted, text_set_highlighted, "highlighted", bool, false);
define_property!(text_enabled, text_set_enabled, "enabled", bool, true);
define_property!(text_attributed, text_set_attributed, "attributedText", copy, 0);

extern "C" fn text_get(this: Id, _: Sel) -> Id {
    get_id(this, "text")
}

pub(super) extern "C" fn text_set(this: Id, _: Sel, text: Id) {
    property_set(this, "text", copied(text) as u64);
    runtime::send(this, "setNeedsDisplay", &[]);
    own_size_changed(this);
    if text != 0 && !class_is(this, "UILabel") && !class_is(this, "UITextField") && !class_is(this, "UITextView") {
        not_drawn(&format!(
            "{} text \"{}\"",
            string::describe_class_of(this),
            text_of(text)
        ));
    }
}

extern "C" fn label_set_lines(this: Id, selector: Sel, lines: isize) {
    text_set_lines(this, selector, lines);
    own_size_changed(this);
}

extern "C" fn text_take_attributed(this: Id, selector: Sel, text: Id) {
    text_set_attributed(this, selector, text);
    own_size_changed(this);
}

extern "C" fn text_font_set(this: Id, _: Sel, label_font: Id) {
    property_set_held(this, "font", label_font);
    runtime::send(this, "setNeedsDisplay", &[]);
    own_size_changed(this);
}

extern "C" fn label_shadow_offset(this: Id, _: Sel) -> Size {
    Size {
        width: get_float(this, "shadowOffset.w", 0.0),
        height: get_float(this, "shadowOffset.h", DEFAULT_SHADOW_OFFSET_Y),
    }
}

extern "C" fn label_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    property_set(this, "userInteraction", 0);
    this
}

/// Extracts RGBA components from a `UIColor`, or returns `None` for non-color objects.
fn color_parts(color: Id) -> Option<[f64; 4]> {
    if class_is(color, "UIColor") {
        color_rgba(color)
    } else {
        None
    }
}

/// Returns the plain or attributed text held by a label.
fn shown_text(this: Id) -> String {
    let text = text_of(get_id(this, "text"));
    let attributed_object = get_id(this, "attributedText");
    if text.is_empty() && attributed_object != 0 {
        text_of(runtime::send(attributed_object, "string", &[]))
    } else {
        text
    }
}

/// The size a label's text takes in its own font, as it is drawn.
fn fitting(label: Id, width: f64, lines: isize) -> Size {
    let text = shown_text(label);
    if text.is_empty() {
        return Size::default();
    }
    let usual = Style {
        font: font_name_and_size(text_font(label, 0)),
        ..Style::default()
    };
    let rich = match attributed_in_force(label, &text) {
        Some(attributed_object) => Rich::of_attributed(attributed_object, usual),
        None => Rich::plain(&text, usual),
    };
    let (width, height) = rich_box(&rich, width, lines.max(0), line_break(label));
    // Up to whole pixels; before iOS 7 to whole points.
    let scale = if built_for_ios6() { 1.0 } else { screen_points().2 };
    Size {
        width: (width * scale).ceil() / scale,
        height: (height * scale).ceil() / scale,
    }
}

fn label_fitting_size(this: Id, bounds: Size) -> Size {
    let lines = property_get(this, "numberOfLines")
        .map(|value| value as isize)
        .unwrap_or(1);
    let width = if lines != 1 && bounds.width > 0.0 {
        bounds.width
    } else {
        f64::INFINITY
    };
    super::selection::roomier(this, fitting(this, width, lines))
}

extern "C" fn label_size_that_fits(this: Id, _: Sel, size: Size) -> Size {
    label_fitting_size(this, size)
}

extern "C" fn label_size_to_fit(this: Id, _: Sel) {
    let size = label_fitting_size(this, view_state(this).frame.size);
    let layer = view_state(this).layer;
    crate::apple::graphics::layers::notify_change(layer, &["bounds", "position", "frame"], || {
        view_state_mut(this).frame.size = size;
    });
}

/// Invokes `-drawTextInRect:` across the label's bounds.
extern "C" fn label_draw_rect(this: Id, _: Sel, _: Rect) {
    send_rect(
        this,
        "drawTextInRect:",
        Rect {
            origin: Point::default(),
            size: view_state(this).frame.size,
        },
    );
}

extern "C" fn label_draw_text_in_rect(this: Id, _: Sel, rect: Rect) {
    if let Some(mut look) = label_look(this) {
        look.size = (rect.size.width, rect.size.height);
        draw_text_here(&look, rect);
    }
}
