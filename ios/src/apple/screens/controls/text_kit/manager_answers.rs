//! What an `NSLayoutManager` tells: glyphs and their letters, lines, boxes, places and carets.
//!
//! Used by `super::register`, and by the text view through `boxes` and `letter_near`. Uses `super::settled` and
//! `graphics::drawing`'s letters.
//!
//! Main parts, in order: `register`, glyphs, containers and lines, boxes, places, and carets.

use std::ops::Range as Units;

use super::settled::{settled, Filled, Settled};
use crate::apple::core_data::string::Range;
use crate::apple::graphics::drawing::{letter_at, Kind, Line};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `NSNotFound`.
const NOT_FOUND: usize = isize::MAX as usize;
const NO_RANGE: Range = Range {
    location: NOT_FOUND,
    length: 0,
};
// `NSGlyphProperty`
const CONTROL: isize = 1 << 1;
const ELASTIC: isize = 1 << 2;

pub(super) fn register() {
    let same_range = same_range as usize;
    methods(
        runtime::class_named("NSLayoutManager"),
        &[
            ("numberOfGlyphs", number_of_glyphs as usize),
            ("CGGlyphAtIndex:", glyph_at as usize),
            ("glyphAtIndex:", glyph_at as usize),
            ("CGGlyphAtIndex:isValidIndex:", glyph_at_valid as usize),
            ("glyphAtIndex:isValidIndex:", glyph_at_valid as usize),
            ("isValidGlyphIndex:", is_valid as usize),
            ("propertyForGlyphAtIndex:", glyph_property as usize),
            ("notShownAttributeForGlyphAtIndex:", is_not_shown as usize),
            ("drawsOutsideLineFragmentForGlyphAtIndex:", draws_outside as usize),
            ("characterIndexForGlyphAtIndex:", same_index as usize),
            ("glyphIndexForCharacterAtIndex:", same_index as usize),
            ("glyphRangeForCharacterRange:actualCharacterRange:", same_range),
            ("characterRangeForGlyphRange:actualGlyphRange:", same_range),
            (
                "getGlyphsInRange:glyphs:properties:characterIndexes:bidiLevels:",
                get_glyphs as usize,
            ),
            ("getFirstUnlaidCharacterIndex:glyphIndex:", get_first_left_out as usize),
            ("firstUnlaidCharacterIndex", first_left_out as usize),
            ("firstUnlaidGlyphIndex", first_left_out as usize),
            ("glyphRangeForTextContainer:", container_range as usize),
            ("textContainerForGlyphAtIndex:effectiveRange:", container_at as usize),
            (
                "textContainerForGlyphAtIndex:effectiveRange:withoutAdditionalLayout:",
                container_at as usize,
            ),
            ("usedRectForTextContainer:", used_rect as usize),
            ("lineFragmentRectForGlyphAtIndex:effectiveRange:", line_rect as usize),
            (
                "lineFragmentRectForGlyphAtIndex:effectiveRange:withoutAdditionalLayout:",
                line_rect as usize,
            ),
            (
                "lineFragmentUsedRectForGlyphAtIndex:effectiveRange:",
                line_used as usize,
            ),
            (
                "lineFragmentUsedRectForGlyphAtIndex:effectiveRange:withoutAdditionalLayout:",
                line_used as usize,
            ),
            ("enumerateLineFragmentsForGlyphRange:usingBlock:", each_line as usize),
            ("extraLineFragmentRect", extra_rect as usize),
            ("extraLineFragmentUsedRect", extra_used as usize),
            ("extraLineFragmentTextContainer", extra_container as usize),
            ("locationForGlyphAtIndex:", location as usize),
            ("attachmentSizeForGlyphAtIndex:", attachment_size as usize),
            ("truncatedGlyphRangeInLineFragmentForGlyphAtIndex:", cut_range as usize),
            ("rangeOfNominallySpacedGlyphsContainingIndex:", even_range as usize),
            ("boundingRectForGlyphRange:inTextContainer:", bounding_rect as usize),
            (
                "enumerateEnclosingRectsForGlyphRange:withinSelectedGlyphRange:inTextContainer:usingBlock:",
                each_box as usize,
            ),
            ("glyphRangeForBoundingRect:inTextContainer:", range_in_rect as usize),
            (
                "glyphRangeForBoundingRectWithoutAdditionalLayout:inTextContainer:",
                range_in_rect as usize,
            ),
            ("glyphIndexForPoint:inTextContainer:", index_at as usize),
            (
                "glyphIndexForPoint:inTextContainer:fractionOfDistanceThroughGlyph:",
                index_at_share as usize,
            ),
            (
                "characterIndexForPoint:inTextContainer:fractionOfDistanceBetweenInsertionPoints:",
                index_at_share as usize,
            ),
            (
                "fractionOfDistanceThroughGlyphForPoint:inTextContainer:",
                share_at as usize,
            ),
            (
                "getLineFragmentInsertionPointsForCharacterAtIndex:alternatePositions:inDisplayOrder:positions:\
                 characterIndexes:",
                carets as usize,
            ),
        ],
    );
}

fn told(units: &Units<usize>) -> Range {
    Range {
        location: units.start,
        length: units.len(),
    }
}

fn tell(place: *mut Range, units: &Units<usize>) {
    if !place.is_null() {
        unsafe { *place = told(units) };
    }
}

fn clipped(range: Range, count: usize) -> Units<usize> {
    let start = range.location.min(count);
    start..range.location.saturating_add(range.length).clamp(start, count)
}

// ----- Glyphs -----

extern "C" fn number_of_glyphs(this: Id, _: Sel) -> usize {
    match runtime::send(this, "textStorage", &[]) {
        0 => 0,
        store => runtime::send(store, "length", &[]),
    }
}

extern "C" fn same_index(_: Id, _: Sel, index: usize) -> usize {
    index
}

extern "C" fn same_range(_: Id, _: Sel, range: Range, actual: *mut Range) -> Range {
    if !actual.is_null() {
        unsafe { *actual = range };
    }
    range
}

extern "C" fn is_valid(this: Id, selector: Sel, index: usize) -> bool {
    index < number_of_glyphs(this, selector)
}

fn glyph(settled: &Settled, unit: usize) -> u16 {
    let line = settled.line_of(unit);
    let glyphs = line
        .into_iter()
        .flat_map(|(_, line)| &line.pieces)
        .filter(|piece| piece.kind == Kind::Letters);
    let mut glyphs = glyphs.flat_map(|piece| &piece.stretch.glyphs);
    glyphs.find(|glyph| glyph.unit == unit).map_or(0, |glyph| glyph.id)
}

extern "C" fn glyph_at(this: Id, _: Sel, index: usize) -> u16 {
    glyph(&settled(this), index)
}

extern "C" fn glyph_at_valid(this: Id, selector: Sel, index: usize, valid: *mut bool) -> u16 {
    if !valid.is_null() {
        unsafe { *valid = is_valid(this, selector, index) };
    }
    glyph_at(this, selector, index)
}

fn property_of(unit: Option<&u16>) -> isize {
    match unit {
        Some(0x20 | 0xA0 | 0x3000) => ELASTIC,
        Some(0..=0x1F | 0x7F..=0x9F | 0x2028 | 0x2029) => CONTROL,
        _ => 0,
    }
}

extern "C" fn glyph_property(this: Id, _: Sel, index: usize) -> isize {
    property_of(settled(this).rich.units.get(index))
}

extern "C" fn is_not_shown(this: Id, _: Sel, index: usize) -> bool {
    let settled = settled(this);
    let unit = settled.rich.units.get(index);
    property_of(unit) == CONTROL && unit != Some(&0x09)
}

extern "C" fn draws_outside(_: Id, _: Sel, _index: usize) -> bool {
    false
}

extern "C" fn get_glyphs(
    this: Id,
    _: Sel,
    range: Range,
    glyphs: *mut u16,
    properties: *mut isize,
    letters: *mut usize,
    levels: *mut u8,
) -> usize {
    let settled = settled(this);
    let units = clipped(range, settled.count());
    for (at, unit) in units.clone().enumerate() {
        let backward = || {
            let line = settled.line_of(unit).map(|(_, line)| line);
            let mut pieces = line.into_iter().flat_map(|line| &line.pieces);
            pieces.any(|piece| piece.stretch.backward && piece.stretch.units.contains(&unit))
        };
        unsafe {
            if !glyphs.is_null() {
                *glyphs.add(at) = glyph(&settled, unit);
            }
            if !properties.is_null() {
                *properties.add(at) = property_of(settled.rich.units.get(unit));
            }
            if !letters.is_null() {
                *letters.add(at) = unit;
            }
            if !levels.is_null() {
                *levels.add(at) = u8::from(backward());
            }
        }
    }
    units.len()
}

extern "C" fn first_left_out(this: Id, _: Sel) -> usize {
    settled(this).first_left_out()
}

extern "C" fn get_first_left_out(this: Id, selector: Sel, letter: *mut usize, glyph: *mut usize) {
    let first = first_left_out(this, selector);
    for place in [letter, glyph].into_iter().filter(|place| !place.is_null()) {
        unsafe { *place = first };
    }
}

// ----- Containers and lines -----

extern "C" fn container_range(this: Id, _: Sel, container: Id) -> Range {
    settled(this)
        .of(container)
        .map_or(told(&(0..0)), |filled| told(&filled.units))
}

extern "C" fn container_at(this: Id, _: Sel, index: usize, actual: *mut Range) -> Id {
    let settled = settled(this);
    let Some(filled) = settled.filled.iter().find(|filled| filled.units.contains(&index)) else {
        return 0;
    };
    tell(actual, &filled.units);
    filled.container
}

/// The smallest rectangle around both.
fn joined(one: Rect, other: Rect) -> Rect {
    let left = one.origin.x.min(other.origin.x);
    let top = one.origin.y.min(other.origin.y);
    let right = (one.origin.x + one.size.width).max(other.origin.x + other.size.width);
    let bottom = (one.origin.y + one.size.height).max(other.origin.y + other.size.height);
    Rect::new(left, top, right - left, bottom - top)
}

/// The room all lines of a container use.
pub(super) fn used(filled: &Filled) -> Rect {
    let lines = filled.laid.lines.iter().map(|line| filled.used_rect(line));
    let used = lines.reduce(joined).unwrap_or_default();
    // It begins at the container's top, whatever stands away from there.
    Rect::new(used.origin.x, 0.0, used.size.width, used.origin.y + used.size.height)
}

extern "C" fn used_rect(this: Id, _: Sel, container: Id) -> Rect {
    settled(this).of(container).map_or(Rect::default(), used)
}

extern "C" fn line_rect(this: Id, _: Sel, index: usize, actual: *mut Range) -> Rect {
    let settled = settled(this);
    settled.line_of(index).map_or(Rect::default(), |(filled, line)| {
        tell(actual, &line.units);
        filled.line_rect(line)
    })
}

extern "C" fn line_used(this: Id, _: Sel, index: usize, actual: *mut Range) -> Rect {
    let settled = settled(this);
    settled.line_of(index).map_or(Rect::default(), |(filled, line)| {
        tell(actual, &line.units);
        filled.used_rect(line)
    })
}

extern "C" fn each_line(this: Id, _: Sel, range: Range, block: usize) {
    if block == 0 {
        return;
    }
    let settled = settled(this);
    let units = clipped(range, settled.count());
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Rect, Rect, Id, Range, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for filled in &settled.filled {
        let lines = filled.text_lines().iter();
        for line in lines.filter(|line| line.units.start < units.end && line.units.end > units.start) {
            let (whole, used) = (filled.line_rect(line), filled.used_rect(line));
            invoke(block, whole, used, filled.container, told(&line.units), &mut stop);
            if stop != 0 {
                return;
            }
        }
    }
    let rest = settled.first_left_out()..settled.count();
    if units.end > rest.start && !rest.is_empty() {
        invoke(block, Rect::default(), Rect::default(), 0, told(&rest), &mut stop);
    }
}

extern "C" fn extra_rect(this: Id, _: Sel) -> Rect {
    let settled = settled(this);
    if let Some((filled, line)) = settled.extra() {
        return filled.line_rect(line);
    }
    let bottom = settled.filled.last().map_or(0.0, |filled| filled.laid.height());
    Rect::new(0.0, bottom, 0.0, 0.0)
}

extern "C" fn extra_used(this: Id, _: Sel) -> Rect {
    let settled = settled(this);
    settled
        .extra()
        .map_or(Rect::default(), |(filled, line)| filled.used_rect(line))
}

extern "C" fn extra_container(this: Id, _: Sel) -> Id {
    settled(this).extra().map_or(0, |(filled, _)| filled.container)
}

extern "C" fn location(this: Id, _: Sel, index: usize) -> Point {
    let settled = settled(this);
    let Some((filled, line)) = settled.line_of(index) else {
        return Point::default();
    };
    let letters = line.letters(&settled.rich.units);
    let letter = letters.iter().rfind(|letter| letter.units.start <= index);
    // The end of a line stands behind its last letter.
    let left = letter.map_or(line.left, |letter| match letter.units.contains(&index) {
        true => letter.left,
        false => letter.end(),
    });
    let y = if letters.is_empty() {
        line.height
    } else {
        line.baseline - line.row.0
    };
    Point {
        x: left + filled.padding - filled.span(line).0,
        y,
    }
}

extern "C" fn attachment_size(this: Id, _: Sel, index: usize) -> crate::apple::graphics::geometry::Size {
    let settled = settled(this);
    let picture = settled.rich.style_at(index).picture.as_ref();
    let (width, height) = picture.map_or((-1.0, -1.0), |picture| picture.size);
    crate::apple::graphics::geometry::Size { width, height }
}

extern "C" fn cut_range(this: Id, _: Sel, index: usize) -> Range {
    let settled = settled(this);
    let Some((_, line)) = settled.line_of(index) else {
        return NO_RANGE;
    };
    if !line.pieces.iter().any(|piece| piece.kind == Kind::Dots) {
        return NO_RANGE;
    }
    let shown = line.pieces.iter().filter(|piece| piece.kind != Kind::Dots);
    let mut shown: Vec<Units<usize>> = shown.map(|piece| piece.stretch.units.clone()).collect();
    shown.sort_by_key(|units| units.start);
    let mut from = line.units.start;
    for units in shown {
        if units.start > from {
            return told(&(from..units.start));
        }
        from = units.end.max(from);
    }
    told(&(from..line.units.end))
}

/// Letters of one look and direction without a tab or picture between them.
extern "C" fn even_range(this: Id, _: Sel, index: usize) -> Range {
    let settled = settled(this);
    let line = settled.line_of(index).map(|(_, line)| line);
    let mut pieces = line.into_iter().flat_map(|line| &line.pieces);
    let piece = pieces.find(|piece| piece.stretch.units.contains(&index));
    piece.map_or(NO_RANGE, |piece| told(&piece.stretch.units))
}

// ----- Boxes -----

/// The boxes around letters, one for each line and one for full lines in a row, with the container's padding.
pub(super) fn boxes(settled: &Settled, filled: &Filled, units: Units<usize>) -> Vec<Rect> {
    let mut boxes: Vec<Rect> = Vec::new();
    let lines = filled.text_lines().iter();
    for line in lines.filter(|line| line.units.start < units.end && line.units.end > units.start) {
        let (left, right) = filled.span(line);
        let (first, last) = (left + filled.padding, right - filled.padding);
        let letters = line.letters(&settled.rich.units);
        let inside = letters
            .iter()
            .filter(|letter| letter.units.start < units.end && letter.units.end > units.start);
        // Letters that were cut stand where the "…" does.
        let hides = |unit: usize| !letters.iter().any(|letter| letter.units.contains(&unit));
        let cut = line.pieces.iter().filter(|piece| piece.kind == Kind::Dots);
        let mut asked = units.start.max(line.units.start)..units.end.min(line.units.end);
        let dots = cut
            .filter(|_| asked.any(hides))
            .map(|piece| (piece.left, piece.left + piece.width));
        let edges = inside.map(|letter| (letter.left, letter.right)).chain(dots);
        let edges = edges.reduce(|one, other| (one.0.min(other.0), one.1.max(other.1)));
        let (mut from, mut to) = edges.map_or((line.left, line.left), |edges| edges);
        (from, to) = (
            from + filled.padding,
            (to + filled.padding).min(last.max(from + filled.padding)),
        );
        // Text that comes from the line before, or goes on in the next one, takes the room up to the edge.
        if units.start < line.units.start {
            from = first.min(from);
        }
        if units.end > line.units.end && last.is_finite() {
            to = last.max(to);
        }
        let made = Rect::new(from, line.top, to - from, line.height);
        let above = boxes.last_mut().filter(|above| {
            let near = |one: f64, other: f64| (one - other).abs() < 0.01;
            near(above.origin.x, from) && near(above.size.width, to - from)
        });
        match above {
            Some(above) => *above = joined(*above, made),
            None => boxes.push(made),
        }
    }
    boxes
}

extern "C" fn bounding_rect(this: Id, _: Sel, range: Range, container: Id) -> Rect {
    let settled = settled(this);
    let Some(filled) = settled.of(container) else {
        return Rect::default();
    };
    let units = clipped(range, settled.count());
    let boxes = boxes(&settled, filled, units);
    boxes.into_iter().reduce(joined).unwrap_or_default()
}

extern "C" fn each_box(this: Id, _: Sel, range: Range, _selected: Range, container: Id, block: usize) {
    let settled = settled(this);
    let Some(filled) = settled.of(container).filter(|_| block != 0) else {
        return;
    };
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Rect, *mut u8) = unsafe { std::mem::transmute((*header).invoke) };
    let mut stop = 0u8;
    for made in boxes(&settled, filled, clipped(range, settled.count())) {
        invoke(block, made, &mut stop);
        if stop != 0 {
            return;
        }
    }
}

extern "C" fn range_in_rect(this: Id, _: Sel, bounds: Rect, container: Id) -> Range {
    let settled = settled(this);
    let Some(filled) = settled.of(container) else {
        return told(&(0..0));
    };
    let (top, bottom) = (bounds.origin.y, bounds.origin.y + bounds.size.height);
    let lines = filled.text_lines().iter();
    let seen = lines.filter(|line| line.row.0 < bottom && line.row.0 + line.row.1 > top);
    let units = seen.map(|line| line.units.clone());
    let units = units.reduce(|one, other| one.start.min(other.start)..one.end.max(other.end));
    told(&units.unwrap_or(0..0))
}

// ----- Places -----

/// The letter at a place in the container, and how far through it the place is.
pub(super) fn letter_near(settled: &Settled, filled: &Filled, point: Point) -> (usize, f64) {
    let across = point.x - filled.padding;
    let text_ends = filled.text_lines().last().map_or(0.0, |line| line.row.0 + line.row.1);
    if point.y >= text_ends && !filled.units.is_empty() {
        return (filled.units.end - 1, 1.0);
    }
    let Some(line) = filled.laid.line_at(across, point.y) else {
        return (filled.units.start, 0.0);
    };
    let letters = line.letters(&settled.rich.units);
    let end = line.units.end.max(line.units.start + 1) - 1;
    let furthest = letters.iter().map(|letter| letter.right).fold(f64::MIN, f64::max);
    let ends_line = settled
        .rich
        .units
        .get(end)
        .is_some_and(|unit| property_of(Some(unit)) == CONTROL);
    if letters.is_empty() || (ends_line && across >= furthest) {
        return (end, if line.units.is_empty() { 0.0 } else { 1.0 });
    }
    match letter_at(&letters, across) {
        Some((at, share)) => (letters[at].units.start, share),
        None => (line.units.start, 0.0),
    }
}

extern "C" fn index_at_share(this: Id, _: Sel, point: Point, container: Id, share: *mut f64) -> usize {
    let settled = settled(this);
    let (index, through) = match settled.of(container) {
        Some(filled) => letter_near(&settled, filled, point),
        None => (0, 0.0),
    };
    if !share.is_null() {
        unsafe { *share = through };
    }
    index
}

extern "C" fn index_at(this: Id, selector: Sel, point: Point, container: Id) -> usize {
    index_at_share(this, selector, point, container, std::ptr::null_mut())
}

extern "C" fn share_at(this: Id, selector: Sel, point: Point, container: Id) -> f64 {
    let mut share = 0.0;
    index_at_share(this, selector, point, container, &mut share);
    share
}

// ----- Carets -----

/// The places a caret may stand along a line, padding not counted, and the letter each stands before.
pub(super) fn caret_places(settled: &Settled, line: &Line) -> Vec<(f64, usize)> {
    let units = &settled.rich.units;
    let ends_line = line.units.end > line.units.start && property_of(units.get(line.units.end - 1)) == CONTROL;
    let ends_line = ends_line && units[line.units.end - 1] != 0x09;
    let end = line.units.end - usize::from(ends_line);
    let letters = line.letters(units);
    let shown = letters.iter().filter(|letter| letter.units.start < end);
    let mut places: Vec<(f64, usize)> = shown.map(|letter| (letter.start(), letter.units.start)).collect();
    let last = letters.iter().rfind(|letter| letter.units.start < end);
    places.push((last.map_or(line.left, |letter| letter.end()), end));
    places
}

extern "C" fn carets(
    this: Id,
    _: Sel,
    index: usize,
    _alternate: bool,
    display_order: bool,
    places: *mut f64,
    letters: *mut usize,
) -> usize {
    let settled = settled(this);
    let found = settled
        .line_of(index)
        .or_else(|| settled.extra().filter(|_| index >= settled.count()));
    let Some((filled, line)) = found else {
        return 0;
    };
    let edge = filled.span(line).1 - 2.0 * filled.padding;
    let mut made = caret_places(&settled, line);
    if display_order {
        made.sort_by(|one, other| one.0.total_cmp(&other.0));
    }
    for (at, (place, letter)) in made.iter().enumerate() {
        unsafe {
            if !places.is_null() {
                *places.add(at) = place.min(edge) + filled.padding;
            }
            if !letters.is_null() {
                *letters.add(at) = *letter;
            }
        }
    }
    made.len()
}
