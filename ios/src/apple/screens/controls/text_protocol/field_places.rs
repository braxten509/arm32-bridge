//! Where a text field's letters are, for carets, selections and touches, in the field's own places.
//!
//! Used by `super::{register, marked}` and `controls::field_looks`. Uses `super::super::{field_looks, fonts}`,
//! `screens::typing` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, a field's line of text, what is drawn, and the text input methods.

use std::ops::Range;

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::get_flag;
use crate::apple::screens::controls::{field_looks, fonts, text_kit};
use crate::apple::screens::typing::{self, is_editing, offset_of, position_at, range_of};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CARET_WIDTH: f64 = 2.0;

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("caretRectForPosition:", caret_rect as usize),
            ("firstRectForRange:", first_rect as usize),
            ("selectionRectsForRange:", selection_rects as usize),
            ("closestPositionToPoint:", closest as usize),
            ("closestPositionToPoint:withinRange:", closest_within as usize),
            ("characterRangeAtPoint:", range_at_point as usize),
        ],
    );
}

/// A field's one line: its letters, and where they stand.
struct Line {
    pub units: Vec<u16>,
    font: Id,
    secret: bool,
    /// Where the first letter starts, and the line's top and height.
    pub left: f64,
    pub top: f64,
    pub height: f64,
}

impl Line {
    fn of(field: Id) -> Line {
        let units = string::units(runtime::send(field, "text", &[])).to_vec();
        let place = match is_editing(field) {
            true => "editingRectForBounds:",
            false => "textRectForBounds:",
        };
        let rect = field_looks::ask(field, place, field_looks::own_bounds(field));
        let font = runtime::send(field, "font", &[]);
        let mut line = Line {
            units,
            font,
            secret: get_flag(field, "secureTextEntry", false),
            left: rect.origin.x,
            top: rect.origin.y,
            height: fonts::text_size("Ag", font, f64::MAX, 1).height.min(rect.size.height),
        };
        line.top += (rect.size.height - line.height) / 2.0;
        let room = (rect.size.width - line.width(line.units.len())).max(0.0);
        // `NSTextAlignment`: left, middle, right.
        line.left += match property_get(field, "textAlignment").unwrap_or(0) {
            1 => room / 2.0,
            2 => (room - CARET_WIDTH).max(0.0),
            _ => 0.0,
        };
        line
    }

    /// How wide the letters before `offset` are as shown.
    fn width(&self, offset: usize) -> f64 {
        let before = String::from_utf16_lossy(&self.units[..offset.min(self.units.len())]);
        if before.is_empty() {
            return 0.0;
        }
        let shown = match self.secret {
            true => "\u{2022}".repeat(before.chars().count()),
            false => before,
        };
        fonts::text_size(&shown, self.font, f64::MAX, 1).width
    }

    fn caret(&self, offset: usize) -> Rect {
        Rect::new(self.left + self.width(offset), self.top, CARET_WIDTH, self.height)
    }

    fn boxed(&self, units: Range<usize>) -> Option<Rect> {
        let (from, to) = (self.width(units.start), self.width(units.end));
        (to > from).then(|| Rect::new(self.left + from, self.top, to - from, self.height))
    }

    fn offset_near(&self, across: f64) -> usize {
        let places = (0..=self.units.len()).filter(|&offset| {
            // Never between the two halves of one letter.
            !self
                .units
                .get(offset)
                .is_some_and(|unit| (0xDC00..=0xDFFF).contains(unit))
        });
        places
            .min_by(|&one, &other| {
                let away = |offset: usize| (self.left + self.width(offset) - across).abs();
                away(one).total_cmp(&away(other))
            })
            .unwrap_or(0)
    }
}

/// The caret to draw, while nothing is selected.
pub(in crate::apple::screens::controls) fn caret(field: Id) -> Option<Rect> {
    let line = Line::of(field);
    let chosen = typing::selection(field, &line.units);
    chosen.is_empty().then(|| line.caret(chosen.start))
}

/// The box behind a field's selected letters.
pub(in crate::apple::screens::controls) fn highlight(field: Id) -> Option<Rect> {
    let line = Line::of(field);
    let chosen = typing::selection(field, &line.units);
    line.boxed(chosen)
}

pub fn boxed(field: Id, units: Range<usize>) -> Option<Rect> {
    Line::of(field).boxed(units)
}

extern "C" fn caret_rect(this: Id, _: Sel, position: Id) -> Rect {
    Line::of(this).caret(offset_of(position).unwrap_or(0))
}

extern "C" fn first_rect(this: Id, _: Sel, range: Id) -> Rect {
    let units = range_of(this, range).unwrap_or(0..0);
    let line = Line::of(this);
    line.boxed(units.clone()).unwrap_or_else(|| line.caret(units.start))
}

extern "C" fn selection_rects(this: Id, _: Sel, range: Id) -> Id {
    let units = range_of(this, range).unwrap_or(0..0);
    let boxes: Vec<Rect> = Line::of(this).boxed(units).into_iter().collect();
    text_kit::selection_rect_objects(&boxes)
}

extern "C" fn closest(this: Id, _: Sel, point: Point) -> Id {
    position_at(Line::of(this).offset_near(point.x))
}

extern "C" fn closest_within(this: Id, _: Sel, point: Point, range: Id) -> Id {
    let offset = Line::of(this).offset_near(point.x);
    let units = range_of(this, range).unwrap_or(offset..offset);
    position_at(offset.clamp(units.start, units.end))
}

extern "C" fn range_at_point(this: Id, _: Sel, point: Point) -> Id {
    let line = Line::of(this);
    if point.y < 0.0 || line.units.is_empty() {
        return 0;
    }
    let mut unit = line.offset_near(point.x);
    if unit > 0 && line.left + line.width(unit) > point.x {
        unit -= 1;
    }
    if unit >= line.units.len() || point.x < line.left {
        return 0;
    }
    let (start, end) = (position_at(unit), position_at(unit + 1));
    runtime::send(this, "textRangeFromPosition:toPosition:", &[start, end])
}
