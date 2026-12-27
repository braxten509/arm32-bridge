//! `UIButton` subview construction, part geometry, layout pass, and press-image preloading.
//!
//! Used by `graphics::pictures` (`button_press_pictures`), `screens::storyboard`
//! (`button_title_view`), and sibling `buttons` for layout and sizing methods.
//!
//! Uses `super::{buttons, control, fonts, helpers, labels}`, `core_data::{attributed, string}`,
//! `graphics::{drawing, geometry, layers}`, `screens::views`, `shared::{counted, properties}`,
//! `apple_objects::runtime`, and `loader::linked_sdk`.
//!
//! Main parts, in order: layout constants, public `button_press_pictures`, crate-internal
//! `button_title_view`, sibling layout/sizing methods, and internal part-placement helpers.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::buttons::{center_glow, GLOW_TAG};
use super::control::{control_state, has_own, state_get};
use super::fonts::{font, font_name_and_size, SYSTEM_FONT};
use super::helpers::{colored, get_flag, get_float, get_id, new_view_named, set_float, text_of, Insets};
use super::labels::text_font;
use super::modern::button_contents::configured_symbols;
use super::modern::configured_button::lay_out_configured;
use super::modern::symbols::{resolved_with_preferred, symbol_configuration_with_scale};
use super::tint::{disabled_tint, tint_of};
use crate::apple::core_data::{attributed, string};
use crate::apple::graphics::drawing::{darker_image, rich_box, text_box, Rich, Style};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::views::{image_points, screen_points, send_rect, view_frame, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, lock, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

/// Letters of the system's button kinds, and of plain ones (`UIButtonTypeCustom`).
const BUTTON_TITLE_FONT_SIZE: f64 = 15.0;
const CUSTOM_BUTTON_FONT_SIZE: f64 = 18.0;
const BUTTON_TITLE_LINE_BREAK_MIDDLE: isize = 5;
const DRAW_MODE_NORMAL: usize = 0;
const DRAW_MODE_DISABLED: usize = 1;
const DRAW_MODE_HIGHLIGHTED: usize = 2;
const ALIGNMENT_RIGHT: isize = 2;
const CONTENT_ALIGNMENT_START: u64 = 1;
const CONTENT_ALIGNMENT_END: u64 = 2;
const CONTENT_ALIGNMENT_FILL: u64 = 3;
const STATE_HIGHLIGHTED: usize = 1;
const STATE_DISABLED: usize = 2;
const STATE_SELECTED: usize = 4;
const STATE_SELECTED_AND_HIGHLIGHTED: usize = 5;
/// `UIButtonTypeSystem`.
const SYSTEM_BUTTON: isize = 1;
/// `UIImageSymbolScaleLarge`.
const LARGE_SYMBOL_SCALE: isize = 3;
/// The SDK whose system buttons draw their pictures as templates.
const TEMPLATES_SDK: u32 = 7;

/// Returns pictures a press of `button` would display that are not currently displayed.
///
/// Includes the pressed state's own image/background or a darkened copy of its fallback, plus
/// the selected picture if a tap could select the button while still highlighted.
pub fn button_press_pictures(button: Id) -> Vec<Id> {
    const KEYS: [&str; 2] = ["backgroundImage", "image"];
    let state = control_state(button);
    if state & STATE_HIGHLIGHTED != 0 {
        return Vec::new();
    }
    let mut pressed = vec![state | STATE_HIGHLIGHTED];
    if state & STATE_SELECTED == 0 && KEYS.iter().any(|key| has_own(button, key, STATE_SELECTED)) {
        pressed.push(state | STATE_SELECTED_AND_HIGHLIGHTED);
    }
    let mut pictures = Vec::new();
    for &press in &pressed {
        for key in KEYS {
            let press = shown_state(button, key, press);
            let picture = match (has_own(button, key, press), state_get(button, key, press)) {
                (_, 0) => continue,
                (true, own) => own,
                (false, shown) if draw_mode(button, key, press) == DRAW_MODE_HIGHLIGHTED => darker_image(shown),
                (false, _) => continue,
            };
            if picture != 0 && !pictures.contains(&picture) {
                pictures.push(picture);
            }
        }
    }
    pictures
}

/// Returns how `button`'s `UIButtonConfiguration` wants its symbols, if it has one.
pub(super) fn configured_symbol_configuration(button: Id, _state: usize) -> Id {
    let configuration = get_id(button, "configuration");
    if configuration == 0 {
        return 0;
    }
    configured_symbols(button, configuration)
}

/// Returns the effective `UIImageSymbolConfiguration` a button applies to its symbol image in `state`.
pub(super) fn symbol_configuration_for(button: Id, state: usize) -> Id {
    let own = state_get(button, "preferredSymbolConfiguration", state);
    if own != 0 {
        return own;
    }
    let from_configuration = configured_symbol_configuration(button, state);
    if from_configuration != 0 {
        return from_configuration;
    }
    if get_id(button, "buttonType") as isize == SYSTEM_BUTTON {
        return symbol_configuration_with_scale(LARGE_SYMBOL_SCALE);
    }
    0
}

/// Returns `button`'s image for `state`, resolved with the button's effective symbol configuration.
pub(super) fn button_shown_image(button: Id, state: usize) -> Id {
    let image = state_get(button, "image", state);
    if image == 0 {
        return 0;
    }
    resolve_button_image(button, state, image)
}

fn resolve_button_image(button: Id, state: usize, image: Id) -> Id {
    resolved_with_preferred(image, symbol_configuration_for(button, state))
}

/// The font a button's title has until the game picks one.
pub(super) fn usual_font(button: Id) -> Id {
    let is_custom = get_id(button, "buttonType") == 0;
    let size = if is_custom {
        CUSTOM_BUTTON_FONT_SIZE
    } else {
        BUTTON_TITLE_FONT_SIZE
    };
    font(SYSTEM_FONT, size)
}

/// Creates and attaches `button`'s `UIButtonLabel` once, matching UIKit's `-_setupTitleView`.
///
/// Configured transparent, clipped, system font, middle-truncated, and zero shadow
/// offset, added on top of the button's subviews.
pub(crate) fn button_title_view(this: Id) -> Id {
    if let Some(label) = property_get(this, "titleLabel") {
        return label as Id;
    }
    let frame = rect_for(this, "titleRectForContentRect:", content_rect(this));
    let label = new_view_named("UIButtonLabel", frame);
    runtime::send(label, "setOpaque:", &[0]);
    runtime::send(label, "setClipsToBounds:", &[1]);
    property_set(label, "font", usual_font(this) as u64);
    property_set(label, "lineBreakMode", BUTTON_TITLE_LINE_BREAK_MIDDLE as u64);
    set_float(label, "shadowOffset.h", 0.0);
    property_set(
        label,
        "textAlignment",
        title_alignment(property_get(this, "contentHorizontalAlignment").unwrap_or(0) as isize),
    );
    property_set(this, "titleLabel", label as u64);
    runtime::send(this, "addSubview:", &[label]);
    runtime::send(this, "setNeedsLayout", &[]);
    label
}

/// Maps content horizontal alignment to the title label's text alignment (right or left).
pub(super) fn title_alignment(horizontal: isize) -> u64 {
    if horizontal == ALIGNMENT_RIGHT {
        ALIGNMENT_RIGHT as u64
    } else {
        0
    }
}

/// Returns `-titleLabel`, laying the button out first so the label matches current state.
pub(super) extern "C" fn button_title_label(this: Id, _: Sel) -> Id {
    let label = button_title_view(this);
    runtime::send(this, "layoutIfNeeded", &[]);
    label
}

/// Returns `-imageView`, laying the button out first so the view matches current state.
pub(super) extern "C" fn button_image_view(this: Id, _: Sel) -> Id {
    let view = button_picture_view(this);
    runtime::send(this, "layoutIfNeeded", &[]);
    view
}

/// Returns `-contentRectForBounds:`: the button's bounds inset by `contentEdgeInsets`.
pub(super) extern "C" fn button_content_rect(this: Id, _: Sel, bounds: Rect) -> Rect {
    inset(bounds, insets_of(this, "contentEdgeInsets"))
}

/// Returns `-backgroundRectForBounds:`: the full button bounds.
pub(super) extern "C" fn button_background_rect(_this: Id, _: Sel, bounds: Rect) -> Rect {
    bounds
}

/// Returns `-imageRectForContentRect:` computed alongside the title rectangle.
pub(super) extern "C" fn button_image_rect(this: Id, _: Sel, content: Rect) -> Rect {
    place_parts(this, content).0
}

/// Returns `-titleRectForContentRect:` computed alongside the image rectangle.
pub(super) extern "C" fn button_title_rect(this: Id, _: Sel, content: Rect) -> Rect {
    place_parts(this, content).1
}

/// Lays out `UIButton`'s background, foreground image, title label, and pressed glow subviews.
///
/// Each part is lazily created when needed, updated to the active state's content and draw mode,
/// positioned using the button's rect methods, or hidden when empty.
pub(super) extern "C" fn button_layout_subviews(this: Id, _: Sel) {
    if lay_out_configured(this) {
        return;
    }
    let bounds = bounds_of(this);
    let content = rect_for(this, "contentRectForBounds:", bounds);
    let state = control_state(this);
    // With UIButton's own rect methods the title is measured once for both.
    let own = |name: &str, imp: usize| runtime::imp_for(this, runtime::sel(name)) == Some(imp);
    let placed = (own("imageRectForContentRect:", button_image_rect as usize)
        && own("titleRectForContentRect:", button_title_rect as usize))
    .then(|| place_parts(this, content));
    let image_rect = || placed.map_or_else(|| rect_for(this, "imageRectForContentRect:", content), |pair| pair.0);
    let title_rect = || placed.map_or_else(|| rect_for(this, "titleRectForContentRect:", content), |pair| pair.1);
    let shown = |key| shown_state(this, key, state);
    let background = state_get(this, "backgroundImage", shown("backgroundImage"));
    if background != 0 {
        let view = button_background_view(this);
        runtime::send(view, "setImage:", &[background]);
        send_rect(view, "setFrame:", rect_for(this, "backgroundRectForBounds:", bounds));
        set_hidden(view, false);
        runtime::send(
            view,
            "setDrawMode:",
            &[draw_mode(this, "backgroundImage", shown("backgroundImage"))],
        );
    } else {
        set_hidden(get_id(this, "backgroundView"), true);
    }
    let image = state_get(this, "image", shown("image"));
    if image != 0 {
        let view = button_picture_view(this);
        let symbol_configuration = symbol_configuration_for(this, shown("image"));
        runtime::send(view, "setPreferredSymbolConfiguration:", &[symbol_configuration]);
        runtime::send(view, "setImage:", &[image]);
        send_rect(view, "setFrame:", image_rect());
        set_hidden(view, false);
        runtime::send(view, "setDrawMode:", &[draw_mode(this, "image", shown("image"))]);
        if get_float(view, "alpha", 1.0) != 1.0 {
            send_struct(view, "setAlpha:", 1.0f64);
        }
    } else {
        set_hidden(get_id(this, "imageView"), true);
    }
    let (title, attributed_title) = title_shown(this, state);
    if !title.is_empty() {
        let label = button_title_view(this);
        if attributed_title != 0 {
            if get_id(label, "attributedText") != attributed_title {
                runtime::send(label, "setAttributedText:", &[attributed_title]);
            }
            // UILabel's text is the attributed string's.
            if text_of(get_id(label, "text")) != title {
                property_set(label, "text", string::make(&title) as u64);
            }
        } else {
            if get_id(label, "attributedText") != 0 {
                runtime::send(label, "setAttributedText:", &[0]);
            }
            if text_of(get_id(label, "text")) != title {
                runtime::send(label, "setText:", &[state_get(this, "title", state)]);
            }
            let color = match state_get(this, "titleColor", state) {
                0 => plain_title_color(this, state),
                state_color => state_color,
            };
            runtime::send(label, "setTextColor:", &[color]);
            runtime::send(label, "setShadowColor:", &[state_get(this, "titleShadowColor", state)]);
        }
        send_rect(label, "setFrame:", title_rect());
        set_hidden(label, false);
    } else {
        set_hidden(get_id(this, "titleLabel"), true);
    }
    let glow = runtime::send(this, "viewWithTag:", &[GLOW_TAG]);
    if glow != 0 {
        center_glow(this, glow);
    }
}

/// Applies `-[UIButton setFrame:]`, laying out subviews immediately when the size changes.
pub(super) extern "C" fn button_set_frame(this: Id, selector: Sel, frame: Rect) {
    let old = view_frame(this, selector).size;
    control_super_rect(this, selector, frame);
    if old != frame.size {
        runtime::send(this, "setNeedsLayout", &[]);
        runtime::send(this, "layoutIfNeeded", &[]);
    }
}

/// Applies `-[UIButton setBounds:]`, requesting layout when the size changes.
pub(super) extern "C" fn button_set_bounds(this: Id, selector: Sel, bounds: Rect) {
    let old = view_state(this).frame.size;
    control_super_rect(this, selector, bounds);
    if old != bounds.size {
        runtime::send(this, "setNeedsLayout", &[]);
    }
}

fn bounds_of(this: Id) -> Rect {
    let state = view_state(this);
    Rect {
        origin: state.bounds_origin,
        size: state.frame.size,
    }
}

/// Calls a rect-computing method dynamically so button subclasses can override it.
fn rect_for(this: Id, name: &str, rect: Rect) -> Rect {
    let selector = runtime::sel(name);
    match runtime::imp_for(this, selector) {
        Some(imp) => {
            let function: extern "C" fn(Id, Sel, Rect) -> Rect = unsafe { std::mem::transmute(imp) };
            function(this, selector, rect)
        }
        None => rect,
    }
}

fn content_rect(this: Id) -> Rect {
    rect_for(this, "contentRectForBounds:", bounds_of(this))
}

fn part_image_view(frame: Rect) -> Id {
    let view = new_view_named("UIImageView", frame);
    runtime::send(view, "setUserInteractionEnabled:", &[0]);
    runtime::send(view, "setOpaque:", &[0]);
    runtime::send(view, "setClipsToBounds:", &[1]);
    view
}

fn button_background_view(this: Id) -> Id {
    if let Some(view) = property_get(this, "backgroundView") {
        return view as Id;
    }
    let view = part_image_view(rect_for(this, "backgroundRectForBounds:", bounds_of(this)));
    property_set(this, "backgroundView", view as u64);
    runtime::send(this, "insertSubview:atIndex:", &[view, 0]);
    view
}

pub(super) fn button_picture_view(this: Id) -> Id {
    if let Some(view) = property_get(this, "imageView") {
        return view as Id;
    }
    let view = part_image_view(rect_for(this, "imageRectForContentRect:", content_rect(this)));
    property_set(this, "imageView", view as u64);
    let glow = runtime::send(this, "viewWithTag:", &[GLOW_TAG]);
    match (glow, get_id(this, "backgroundView")) {
        (0, 0) => runtime::send(this, "insertSubview:atIndex:", &[view, 0]),
        (0, back) => runtime::send(this, "insertSubview:aboveSubview:", &[view, back]),
        (glow, _) => runtime::send(this, "insertSubview:aboveSubview:", &[view, glow]),
    };
    view
}

/// Whether `view` shows the picture of a system button, which iOS 7 and later draw as a template.
pub(crate) fn is_system_button_picture(view: Id) -> bool {
    let button = view_state(view).superview;
    button != 0
        && get_id(button, "buttonType") as isize == SYSTEM_BUTTON
        && get_id(button, "imageView") == view
        && built_with_sdk_at_least(TEMPLATES_SDK)
}

/// Chooses the `UIImageView` draw mode (0 normal, 1 dimmed, 2 darkened) for a button part.
///
/// Darkens normal-state pictures when pressed unless `showsTouchWhenHighlighted` is active, and
/// dims them when disabled according to `adjustsImageWhenDisabled`.
fn draw_mode(button: Id, key: &'static str, state: usize) -> usize {
    let uses_normal = !has_own(button, key, state);
    let darkens =
        get_flag(button, "adjustsImageWhenHighlighted", true) && !get_flag(button, "showsTouchWhenHighlighted", false);
    if uses_normal && darkens && state & STATE_HIGHLIGHTED != 0 {
        DRAW_MODE_HIGHLIGHTED
    } else if uses_normal && get_flag(button, "adjustsImageWhenDisabled", true) && state & STATE_DISABLED != 0 {
        DRAW_MODE_DISABLED
    } else {
        DRAW_MODE_NORMAL
    }
}

/// Resolves which state's picture is displayed for `state`.
///
/// A selected-and-pressed button without its own combined picture displays its selected picture
/// instead of falling back to a darkened normal picture.
fn shown_state(button: Id, key: &'static str, state: usize) -> usize {
    let selected = state & !STATE_HIGHLIGHTED;
    if state & STATE_SELECTED_AND_HIGHLIGHTED == STATE_SELECTED_AND_HIGHLIGHTED
        && !has_own(button, key, state)
        && has_own(button, key, selected)
    {
        selected
    } else {
        state
    }
}

fn insets_of(this: Id, key: &'static str) -> Insets {
    property_get(this, key)
        .map(|pointer| unsafe { *(pointer as *const Insets) })
        .unwrap_or_default()
}

fn inset(rect: Rect, by: Insets) -> Rect {
    Rect::new(
        rect.origin.x + by.left,
        rect.origin.y + by.top,
        rect.size.width - by.left - by.right,
        rect.size.height - by.top - by.bottom,
    )
}

/// The title a button shows in `state`, and the attributed string it comes from (or 0).
pub(super) fn title_shown(button: Id, state: usize) -> (String, Id) {
    let attributed_title = state_get(button, "attributedTitle", state);
    if attributed_title != 0 {
        let text = attributed::text(attributed_title);
        if !text.is_empty() {
            return (text, attributed_title);
        }
    }
    (text_of(state_get(button, "title", state)), 0)
}

/// Computes side-by-side image and title rectangles within `content`.
///
/// Honors content alignments (`center`, `left/top`, `right/bottom`, `fill`), per-part edge
/// insets, image point size, and label/attributed font text metrics.
fn place_parts(button: Id, content: Rect) -> (Rect, Rect) {
    let state = control_state(button);
    let room = |length: f64| length.max(0.0);
    let image = button_shown_image(button, state);
    let mut image_size = match image {
        0 => Size::default(),
        image => {
            let size = image_points(image);
            Size {
                width: size.width.min(room(content.size.width)),
                height: size.height.min(room(content.size.height)),
            }
        }
    };
    let label = get_id(button, "titleLabel");
    let title_font = font_name_and_size(if label != 0 {
        text_font(label, 0)
    } else {
        usual_font(button)
    });
    let line_break = if label != 0 {
        property_get(label, "lineBreakMode").map_or(BUTTON_TITLE_LINE_BREAK_MIDDLE, |value| value as isize)
    } else {
        BUTTON_TITLE_LINE_BREAK_MIDDLE
    };
    let lines = if label != 0 {
        property_get(label, "numberOfLines").map_or(1, |value| value as isize)
    } else {
        1
    };
    let (title, attributed_title) = title_shown(button, state);
    let title_room = room(content.size.width - image_size.width);
    let (width, height) = match (title.is_empty(), attributed_title) {
        (true, _) => (0.0, 0.0),
        (false, 0) => text_box(&title, &title_font, title_room, lines, line_break),
        (false, attributed_title) => {
            let usual = Style {
                font: title_font,
                ..Style::default()
            };
            let (width, height) = rich_box(
                &Rich::of_attributed(attributed_title, usual),
                title_room,
                lines,
                line_break,
            );
            (width.ceil(), height.ceil())
        }
    };
    let title_size = Size { width, height };
    let horizontal = property_get(button, "contentHorizontalAlignment").unwrap_or(0);
    let vertical = property_get(button, "contentVerticalAlignment").unwrap_or(0);
    let image_area = inset(content, insets_of(button, "imageEdgeInsets"));
    let title_area = inset(content, insets_of(button, "titleEdgeInsets"));
    if image != 0 && horizontal == CONTENT_ALIGNMENT_FILL {
        image_size.width = room(image_area.size.width - title_size.width);
    }
    if image != 0 && vertical == CONTENT_ALIGNMENT_FILL {
        image_size.height = room(image_area.size.height);
    }
    let together = image_size.width + title_size.width;
    let across = |area: Rect, before: f64| match horizontal {
        CONTENT_ALIGNMENT_START | CONTENT_ALIGNMENT_FILL => area.origin.x + before,
        CONTENT_ALIGNMENT_END => area.origin.x + area.size.width - together + before,
        _ => area.origin.x + (area.size.width - together) / 2.0 + before,
    };
    let down = |area: Rect, height: f64| match vertical {
        CONTENT_ALIGNMENT_START | CONTENT_ALIGNMENT_FILL => area.origin.y,
        CONTENT_ALIGNMENT_END => area.origin.y + area.size.height - height,
        _ => area.origin.y + (area.size.height - height) / 2.0,
    };
    let scale = screen_points().2.max(1.0);
    let snap = |value: f64| (value * scale).round() / scale;
    let image_rect = Rect {
        origin: Point {
            x: snap(across(image_area, 0.0)),
            y: snap(down(image_area, image_size.height)),
        },
        size: image_size,
    };
    let title_rect = Rect {
        origin: Point {
            x: snap(across(title_area, image_size.width)),
            y: snap(down(title_area, title_size.height)),
        },
        size: title_size,
    };
    (image_rect, title_rect)
}

/// The color of a button's words when nobody set one: white for custom buttons, else the tint color.
pub(super) fn plain_title_color(button: Id, state: usize) -> Id {
    static WHITE: AtomicUsize = AtomicUsize::new(0);
    if get_id(button, "buttonType") != 0 {
        return if state & STATE_DISABLED != 0 {
            disabled_tint(button)
        } else {
            tint_of(button)
        };
    }
    match WHITE.load(Ordering::Relaxed) {
        0 => {
            let color = colored([1.0; 4]);
            counted::retain(color);
            WHITE.store(color, Ordering::Relaxed);
            color
        }
        color => color,
    }
}

fn set_hidden(view: Id, hidden: bool) {
    if view != 0 {
        runtime::send(view, "setHidden:", &[hidden as usize]);
    }
}

/// Calls `UIControl`'s geometry setter as `[super setFrame:]` or `[super setBounds:]`.
fn control_super_rect(this: Id, selector: Sel, rect: Rect) {
    let class = runtime::class_named("UIControl");
    let imp = lock().lookup(class, selector);
    if let Some(imp) = imp {
        unsafe { std::mem::transmute::<usize, extern "C" fn(Id, Sel, Rect)>(imp)(this, selector, rect) }
    }
}
