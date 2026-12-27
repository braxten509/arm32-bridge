//! Where a text view's letters are, for carets, selections and touches, in the view's own places.
//!
//! Used by `super::{view, view_showing, view_touches}`. Uses `super::{settled, manager_answers}` and `screens::typing`.
//!
//! Main parts, in order: `register`, `Shown`, caret and selection boxes, and the text input methods.

use std::ops::Range as Units;
use std::sync::Arc;

use super::manager_answers::{boxes, caret_places, letter_near};
use super::settled::{settled, Filled, Settled};
use super::view::parts;
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::helpers::Insets;
use crate::apple::screens::typing::{offset_of, position_at, range_of};
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CARET_WIDTH: f64 = 2.0;
/// Carets and selections reach this far beyond their line.
const BEYOND: f64 = 1.0;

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
    let class = define_class("UITextSelectionRect", "NSObject", 8);
    methods(
        class,
        &[
            ("rect", selection_rect as usize),
            ("containsStart", contains_start as usize),
            ("containsEnd", contains_end as usize),
            ("isVertical", is_vertical as usize),
            ("writingDirection", writing_direction as usize),
        ],
    );
}

/// A view's laid out text and where in the view its container begins.
pub(super) struct Shown {
    pub(super) settled: Arc<Settled>,
    container: Id,
    pub(super) corner: Point,
}

impl Shown {
    pub(super) fn of(view: Id) -> Shown {
        let parts = parts(view);
        let insets: Insets = ask(view, "textContainerInset");
        Shown {
            settled: settled(parts.manager),
            container: parts.container,
            corner: Point {
                x: insets.left,
                y: insets.top,
            },
        }
    }

    pub(super) fn filled(&self) -> Option<&Filled> {
        self.settled.of(self.container)
    }

    /// A rectangle of the container in the view's places.
    fn moved(&self, rect: Rect) -> Rect {
        let origin = rect.origin;
        Rect::new(
            origin.x + self.corner.x,
            origin.y + self.corner.y,
            rect.size.width,
            rect.size.height,
        )
    }

    /// The caret before the letter at `offset`.
    pub(super) fn caret(&self, offset: usize) -> Rect {
        let Some(filled) = self.filled() else {
            return Rect::default();
        };
        let lines = &filled.laid.lines;
        let line = lines.iter().find(|line| line.units.contains(&offset)).or(lines.last());
        let Some(line) = line else {
            return Rect::default();
        };
        let places = caret_places(&self.settled, line);
        let place = places.iter().rfind(|(_, unit)| *unit <= offset).or(places.first());
        let (_, edge) = filled.span(line);
        let across = place.map_or(line.left, |(across, _)| *across) + filled.padding;
        let across = across.min(edge - filled.padding);
        let caret = Rect::new(across - 1.0, line.top - BEYOND, CARET_WIDTH, line.height + 2.0 * BEYOND);
        on_pixels(self.moved(caret))
    }

    /// The boxes of selected letters, one for each line.
    pub(super) fn selection(&self, units: Units<usize>) -> Vec<Rect> {
        let Some(filled) = self.filled().filter(|_| !units.is_empty()) else {
            return Vec::new();
        };
        let mut made = boxes(&self.settled, filled, units);
        let last = made.len().saturating_sub(1);
        for (at, made) in made.iter_mut().enumerate() {
            let above = if at == 0 { BEYOND } else { 0.0 };
            made.origin.y -= above;
            made.size.height += above + if at == last { BEYOND } else { 0.0 };
        }
        made.into_iter().map(|made| on_pixels(self.moved(made))).collect()
    }

    /// The caret place nearest to a point.
    pub(super) fn offset_near(&self, point: Point) -> usize {
        let Some(filled) = self.filled() else {
            return 0;
        };
        let inside = Point {
            x: point.x - self.corner.x,
            y: point.y - self.corner.y,
        };
        let across = inside.x - filled.padding;
        let line = filled.laid.line_at(across, inside.y);
        let places = line.map(|line| caret_places(&self.settled, line)).unwrap_or_default();
        let away = |place: &(f64, usize)| (place.0 - across).abs();
        let nearest = places.iter().min_by(|one, other| away(one).total_cmp(&away(other)));
        nearest.map_or(0, |(_, unit)| *unit)
    }

    /// The letter right under a point.
    pub(super) fn letter_at(&self, point: Point) -> Option<usize> {
        let filled = self.filled()?;
        let inside = Point {
            x: point.x - self.corner.x,
            y: point.y - self.corner.y,
        };
        let (unit, _) = letter_near(&self.settled, filled, inside);
        let boxes = boxes(&self.settled, filled, unit..unit + 1);
        let hit = |made: &Rect| {
            let (across, down) = (inside.x - made.origin.x, inside.y - made.origin.y);
            across >= 0.0 && across < made.size.width && down >= 0.0 && down < made.size.height
        };
        boxes.iter().any(hit).then_some(unit)
    }
}

/// To whole pixels.
fn on_pixels(rect: Rect) -> Rect {
    let scale = screen_points().2.max(1.0);
    let round = |place: f64| (place * scale).round() / scale;
    let (left, top) = (round(rect.origin.x), round(rect.origin.y));
    let right = round(rect.origin.x + rect.size.width);
    let bottom = round(rect.origin.y + rect.size.height);
    Rect::new(left, top, right - left, bottom - top)
}

// ----- Text input methods -----

extern "C" fn caret_rect(this: Id, _: Sel, position: Id) -> Rect {
    Shown::of(this).caret(offset_of(position).unwrap_or(0))
}

extern "C" fn first_rect(this: Id, _: Sel, range: Id) -> Rect {
    let units = range_of(this, range).unwrap_or(0..0);
    let shown = Shown::of(this);
    let caret = shown.caret(units.start);
    shown.selection(units).first().copied().unwrap_or(caret)
}

extern "C" fn selection_rects(this: Id, _: Sel, range: Id) -> Id {
    let units = range_of(this, range).unwrap_or(0..0);
    selection_rect_objects(&Shown::of(this).selection(units))
}

/// The `UITextSelectionRect`s for the boxes of a selection, in an autoreleased array.
pub(crate) fn selection_rect_objects(boxes: &[Rect]) -> Id {
    let last = boxes.len().saturating_sub(1);
    let class = runtime::class_named("UITextSelectionRect");
    let made: Vec<Id> = boxes
        .iter()
        .enumerate()
        .map(|(at, rect)| {
            let object = runtime::alloc_instance(class);
            let sides = [rect.origin.x, rect.origin.y, rect.size.width, rect.size.height];
            for (key, side) in ["left", "top", "width", "height"].into_iter().zip(sides) {
                property_set(object, key, side.to_bits());
            }
            property_set(object, "first", u64::from(at == 0));
            property_set(object, "last", u64::from(at == last));
            counted::autorelease(object)
        })
        .collect();
    collections::array_autoreleased(&made)
}

extern "C" fn selection_rect(this: Id, _: Sel) -> Rect {
    let side = |key: &'static str| property_get(this, key).map_or(0.0, f64::from_bits);
    Rect::new(side("left"), side("top"), side("width"), side("height"))
}

extern "C" fn contains_start(this: Id, _: Sel) -> bool {
    property_get(this, "first") == Some(1)
}

extern "C" fn contains_end(this: Id, _: Sel) -> bool {
    property_get(this, "last") == Some(1)
}

extern "C" fn is_vertical(_: Id, _: Sel) -> bool {
    false
}

/// From left to right.
extern "C" fn writing_direction(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn closest(this: Id, _: Sel, point: Point) -> Id {
    position_at(Shown::of(this).offset_near(point))
}

extern "C" fn closest_within(this: Id, _: Sel, point: Point, range: Id) -> Id {
    let offset = Shown::of(this).offset_near(point);
    let units = range_of(this, range).unwrap_or(offset..offset);
    position_at(offset.clamp(units.start, units.end))
}

extern "C" fn range_at_point(this: Id, _: Sel, point: Point) -> Id {
    match Shown::of(this).letter_at(point) {
        Some(unit) => {
            let (start, end) = (position_at(unit), position_at(unit + 1));
            runtime::send(this, "textRangeFromPosition:toPosition:", &[start, end])
        }
        None => 0,
    }
}
