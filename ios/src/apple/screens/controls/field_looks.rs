//! What a `UITextField` shows: its box, words, caret, side views, and the button that clears it.
//!
//! Used by `graphics::{drawing::render, pictures}` (through `field_pieces`), `screens::typing` (`field_words`,
//! `is_on_clear`), and sibling `text_inputs` (the places of the parts). Uses `super::{fonts, helpers}`,
//! `graphics::{drawing, geometry}`, and `screens::{pickers, typing, views}`.
//!
//! The places were measured from UIKit's own answers.
//!
//! Main parts, in order: the measures, the places of the parts, the side views, what is shown, and the words.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::helpers::{frame_of, get_flag, get_id, set_frame, text_of};
use super::{chosen_tint, fonts, text_protocol};
use crate::apple::core_data::attributed;
use crate::apple::graphics::drawing::render::pieces::Piece;
use crate::apple::graphics::drawing::{
    color_rgba, field_box_picture, symbol_picture, tinted_image, BoxLook, Paragraph, Rich, Style, TextLook,
    SIDE_PER_POINT,
};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::traits::{shade, Shade};
use crate::apple::screens::typing::{is_editing, PLACEHOLDER};
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

// `UITextBorderStyle`
const LINE: u64 = 1;
const BEZEL: u64 = 2;
const ROUND: u64 = 3;
/// Marks a search bar's field, which has a box and a picture of its own.
pub(super) const IS_SEARCH: &str = "isSearchField";
/// How much of a field's right side the clear button takes, and the button's side.
const CLEAR_ROOM: f64 = 27.0;
const CLEAR_SIDE: f64 = 19.0;
const CLEAR_PICTURE: f64 = 15.0;
const CLEAR_COLOR: Shade = ([0.78, 0.78, 0.8, 1.0], [0.6, 0.6, 0.62, 1.0]);
/// The magnifying glass of a search bar.
const GLASS_PICTURE: f64 = 14.0;
const GLASS_LEFT: f64 = 8.0;
const GLASS_ROOM: f64 = 20.0;
const GLASS_COLOR: Shade = ([0.55, 0.55, 0.57, 1.0], [0.6, 0.6, 0.62, 1.0]);
const HIGHLIGHT_COLOR: Shade = ([0.0, 0.48, 1.0, 0.25], [0.04, 0.518, 1.0, 0.35]);
const CARET_COLOR: Shade = ([0.0, 0.48, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);
const BLACK: Shade = ([0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]);
/// `NSLineBreakByClipping`: a text field's text is never cut with dots.
const LINE_BREAK_CLIPPING: isize = 2;

// ----- the places -----

/// Whether a part shows: `UITextFieldViewMode` is never, while editing, unless editing, or always.
fn is_shown(field: Id, mode: &'static str) -> bool {
    let is_editing = is_editing(field);
    match property_get(field, mode).unwrap_or(0) {
        1 => is_editing,
        2 => !is_editing,
        3 => true,
        _ => false,
    }
}

/// A field's side view, when there is one to show.
fn side_view(field: Id, view: &'static str, mode: &'static str) -> Id {
    if is_shown(field, mode) {
        get_id(field, view)
    } else {
        0
    }
}

fn shows_clear(field: Id) -> bool {
    is_shown(field, "clearButtonMode")
        && side_view(field, "rightView", "rightViewMode") == 0
        && !text_of(get_id(field, "text")).is_empty()
}

pub(super) extern "C" fn left_rect(field: Id, _: Sel, bounds: Rect) -> Rect {
    let size = match side_view(field, "leftView", "leftViewMode") {
        0 => Default::default(),
        view => frame_of(view).size,
    };
    let top = ((bounds.size.height - size.height) / 2.0).floor();
    Rect::new(bounds.origin.x, bounds.origin.y + top, size.width, size.height)
}

pub(super) extern "C" fn right_rect(field: Id, _: Sel, bounds: Rect) -> Rect {
    let size = match side_view(field, "rightView", "rightViewMode") {
        0 => Default::default(),
        view => frame_of(view).size,
    };
    let top = ((bounds.size.height - size.height) / 2.0).floor();
    let left = bounds.origin.x + bounds.size.width - size.width;
    Rect::new(left, bounds.origin.y + top, size.width, size.height)
}

pub(super) extern "C" fn clear_rect(_: Id, _: Sel, bounds: Rect) -> Rect {
    let top = ((bounds.size.height - CLEAR_SIDE) / 2.0).ceil();
    let left = bounds.origin.x + bounds.size.width - 24.0;
    Rect::new(left, bounds.origin.y + top, CLEAR_SIDE, CLEAR_SIDE)
}

/// Where the words go, between the box's edges and whatever is at the sides.
pub(super) extern "C" fn words_rect(field: Id, _: Sel, bounds: Rect) -> Rect {
    let [mut left, top, mut right, bottom] = match property_get(field, "borderStyle").unwrap_or(0) {
        LINE => [2.0, 2.0, 2.0, 2.0],
        BEZEL => [7.0, 4.0, 7.0, 1.0],
        ROUND => [7.0, 2.0, 7.0, 2.0],
        _ => [0.0; 4],
    };
    left += ask(field, "leftViewRectForBounds:", bounds).size.width;
    if get_flag(field, IS_SEARCH, false) {
        left += GLASS_ROOM;
    }
    right += match ask(field, "rightViewRectForBounds:", bounds).size.width {
        0.0 if shows_clear(field) => CLEAR_ROOM,
        width => width,
    };
    Rect::new(
        bounds.origin.x + left,
        bounds.origin.y + top,
        (bounds.size.width - left - right).max(0.0),
        (bounds.size.height - top - bottom).max(0.0),
    )
}

/// Where the placeholder goes: empty fields report a zero-height line centered vertically.
pub(super) extern "C" fn placeholder_rect(field: Id, selector: Sel, bounds: Rect) -> Rect {
    let rect = words_rect(field, selector, bounds);
    let has_placeholder =
        !text_of(get_id(field, "placeholder")).is_empty() || get_id(field, "attributedPlaceholder") != 0;
    if has_placeholder {
        return rect;
    }
    let scale = crate::apple::screens::views::screen_points().2.max(1.0);
    let middle = rect.origin.y + rect.size.height / 2.0;
    let snapped = (middle * scale).ceil() / scale;
    Rect::new(rect.origin.x, snapped, rect.size.width, 0.0)
}

/// Asks a field for a place, so that a game's own method is heard.
pub(super) fn ask(field: Id, name: &str, bounds: Rect) -> Rect {
    let selector = runtime::sel(name);
    match runtime::imp_for(field, selector) {
        Some(implementation) => {
            // Methods with these names take and return a rectangle.
            let method: extern "C" fn(Id, Sel, Rect) -> Rect = unsafe { std::mem::transmute(implementation) };
            method(field, selector, bounds)
        }
        None => bounds,
    }
}

pub(super) fn own_bounds(field: Id) -> Rect {
    let size = view_state(field).frame.size;
    Rect::new(0.0, 0.0, size.width, size.height)
}

/// Adds, places or takes away the side views, as their modes say.
pub(super) extern "C" fn lay_side_views(field: Id, _: Sel) {
    for (view, mode, place) in [
        ("leftView", "leftViewMode", "leftViewRectForBounds:"),
        ("rightView", "rightViewMode", "rightViewRectForBounds:"),
    ] {
        let wanted = side_view(field, view, mode);
        let kept = get_id(field, view);
        if wanted != 0 {
            if view_state(wanted).superview != field {
                runtime::send(field, "addSubview:", &[wanted]);
            }
            set_frame(wanted, ask(field, place, own_bounds(field)));
        } else if kept != 0 && view_state(kept).superview == field {
            runtime::send(kept, "removeFromSuperview", &[]);
        }
    }
}

/// Whether a touch is on the clear button.
pub fn is_on_clear(field: Id, at: Point) -> bool {
    let place = ask(field, "clearButtonRectForBounds:", own_bounds(field));
    let is_inside = |value: f64, start: f64, length: f64| value >= start - 4.0 && value <= start + length + 4.0;
    shows_clear(field)
        && is_inside(at.x, place.origin.x, place.size.width)
        && is_inside(at.y, place.origin.y, place.size.height)
}

// ----- what is shown -----

/// Whether a search field is shown in dark mode or inside a black-style search bar.
fn is_dark_search(field: Id) -> bool {
    if shade(([0.0; 4], [1.0; 4]))[0] > 0.5 || crate::apple::screens::traits::is_dark_for(field) {
        return true;
    }
    let parent = view_state(field).superview;
    parent != 0 && property_get(parent, "barStyle") == Some(1)
}

/// Everything a field shows by itself, from the back to the front.
pub fn field_pieces(field: Id, bounds: Rect) -> Vec<Piece> {
    let mut pieces = Vec::new();
    let is_search = get_flag(field, IS_SEARCH, false);
    let border = property_get(field, "borderStyle").unwrap_or(0);
    let is_off = !get_flag(field, "enabled", true);
    let own_picture = match get_id(field, "disabledBackground") {
        picture if picture != 0 && is_off => picture,
        _ => get_id(field, "backgroundImage"),
    };
    let look = match border {
        _ if is_search => Some(if is_dark_search(field) {
            BoxLook::SearchDark
        } else {
            BoxLook::Search
        }),
        ROUND => Some(BoxLook::Round),
        // A picture of the game's own takes the place of the plainer boxes.
        _ if own_picture != 0 => None,
        LINE => Some(BoxLook::Line),
        BEZEL => Some(BoxLook::Bezel),
        _ => None,
    };
    match look {
        // A color of the game's own shows instead of the white inside.
        Some(BoxLook::Bezel | BoxLook::Round | BoxLook::Search | BoxLook::SearchDark)
            if color_rgba(get_id(field, "background")).is_some() => {}
        Some(look) => pieces.push(Piece::Picture(field_box_picture(look), bounds)),
        None if own_picture != 0 => pieces.push(Piece::Picture(own_picture, bounds)),
        None => {}
    }
    if is_search {
        let top = (bounds.size.height - GLASS_PICTURE) / 2.0;
        let place = Rect::new(GLASS_LEFT, top, GLASS_PICTURE, GLASS_PICTURE);
        pieces.push(Piece::Picture(
            small_picture("magnifyingglass", shade(GLASS_COLOR)),
            place,
        ));
    }
    let words = field_words(field);
    pieces.extend(selected(field));
    pieces.extend(words.map(|(look, rect)| Piece::Text(look, rect)));
    let under = text_protocol::field_underline(field);
    pieces.extend(under.map(|place| Piece::Color(caret_color(field), place)));
    if shows_clear(field) {
        let room = ask(field, "clearButtonRectForBounds:", bounds);
        let inset = (room.size.width - CLEAR_PICTURE) / 2.0;
        let place = Rect::new(
            room.origin.x + inset,
            room.origin.y + (room.size.height - CLEAR_PICTURE) / 2.0,
            CLEAR_PICTURE,
            CLEAR_PICTURE,
        );
        pieces.push(Piece::Picture(
            small_picture("xmark.circle.fill", shade(CLEAR_COLOR)),
            place,
        ));
    }
    pieces
}

/// A small drawing in one color, made once.
fn small_picture(name: &'static str, color: [f64; 4]) -> Id {
    static MADE: Mutex<Option<HashMap<&'static str, Id>>> = Mutex::new(None);
    let known = {
        let made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        made.as_ref().and_then(|made| made.get(name).copied())
    };
    if let Some(picture) = known {
        return picture;
    }
    let plain = counted::retain(symbol_picture(name, CLEAR_PICTURE / SIDE_PER_POINT, 1.0));
    let picture = counted::retain(tinted_image(plain, color));
    let mut made = MADE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    made.get_or_insert_with(HashMap::new).insert(name, picture);
    picture
}

/// The color of the caret and of the marks: the tint color somebody chose, or blue.
fn caret_color(field: Id) -> [f64; 4] {
    // Before iOS 7 a tint color was only the bars' own.
    let chosen = match built_for_ios6() {
        true => 0,
        false => chosen_tint(field),
    };
    color_rgba(chosen).unwrap_or(shade(CARET_COLOR))
}

/// The box behind selected letters, or the caret, while the field is edited.
fn selected(field: Id) -> Option<Piece> {
    if !is_editing(field) {
        return None;
    }
    match text_protocol::field_highlight(field) {
        Some(place) => {
            let ([red, green, blue, alpha], [.., share]) = (caret_color(field), shade(HIGHLIGHT_COLOR));
            Some(Piece::Color([red, green, blue, alpha * share], place))
        }
        None => text_protocol::field_caret(field).map(|place| Piece::Color(caret_color(field), place)),
    }
}

/// The words a field shows (its text, dots for a password, or the gray placeholder), and where.
pub(crate) fn field_words(field: Id) -> Option<(TextLook, Rect)> {
    let text = text_of(get_id(field, "text"));
    let mut place = if is_editing(field) {
        "editingRectForBounds:"
    } else {
        "textRectForBounds:"
    };
    let (text_shown, secret) = (!text.is_empty(), get_flag(field, "secureTextEntry", false));
    let (shown, color) = if text.is_empty() {
        place = "placeholderRectForBounds:";
        (text_of(get_id(field, "placeholder")), PLACEHOLDER)
    } else {
        let color = color_rgba(get_id(field, "textColor")).unwrap_or(shade(BLACK));
        if secret {
            ("•".repeat(text.chars().count()), color)
        } else {
            (text, color)
        }
    };
    if shown.is_empty() {
        return None;
    }
    let rect = ask(field, place, own_bounds(field));
    let font = fonts::font_name_and_size(runtime::send(field, "font", &[]));
    let alignment = property_get(field, "textAlignment").map_or(0, |value| value as isize);
    // The words' own looks count only while they still say what the field says.
    let attributed_words = match get_id(
        field,
        if text_shown {
            "attributedText"
        } else {
            "attributedPlaceholder"
        },
    ) {
        words if words != 0 && !secret && attributed::text(words) == shown => Some(words),
        _ => None,
    };
    let rich = attributed_words.map(|words| {
        let usual = Style {
            font: font.clone(),
            color: Some(color),
            paragraph: Arc::new(Paragraph {
                alignment,
                ..Paragraph::default()
            }),
            ..Style::default()
        };
        Arc::new(Rich::of_attributed(words, usual).stamped())
    });
    let minimum = property_get(field, "minimumFontSize").map_or(0.0, f64::from_bits);
    let look = TextLook {
        text: shown,
        font,
        color,
        shadow: None,
        alignment,
        line_break: LINE_BREAK_CLIPPING,
        lines: 1,
        size: (rect.size.width, rect.size.height),
        minimum_font_size: get_flag(field, "adjustsFontSizeToFitWidth", false).then_some(minimum),
        rich,
    };
    Some((look, rect))
}
