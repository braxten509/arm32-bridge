//! Places in a finished layout that a program sets itself: lines, letters, and the empty line at the end.
//!
//! Used by `super::register`. Uses `super::settled`.
//!
//! Main parts, in order: `register`, changing what is kept, and the setters.

use std::sync::Arc;

use super::settled::{keep, place, settled, Filled};
use crate::apple::core_data::string::Range;
use crate::apple::graphics::drawing::Line;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    methods(
        runtime::class_named("NSLayoutManager"),
        &[
            ("setLineFragmentRect:forGlyphRange:usedRect:", set_line_rect as usize),
            (
                "setExtraLineFragmentRect:usedRect:textContainer:",
                set_extra_rect as usize,
            ),
            ("setLocation:forStartOfGlyphRange:", set_location as usize),
        ],
    );
}

/// Changes the lines a manager keeps, where `choose` finds one.
fn change(manager: Id, choose: impl Fn(&Filled) -> Option<usize>, change: impl FnOnce(&mut Line, f64)) {
    let mut now = settled(manager);
    let settled = Arc::make_mut(&mut now);
    let found = settled
        .filled
        .iter_mut()
        .find_map(|filled| choose(filled).map(|at| (filled, at)));
    if let Some((filled, at)) = found {
        change(&mut filled.laid.lines[at], filled.padding);
        keep(manager, now);
    }
}

/// Which line of a container shows the letter at `index`.
fn line_with(filled: &Filled, index: usize) -> Option<usize> {
    filled.laid.lines.iter().position(|line| line.units.contains(&index))
}

extern "C" fn set_line_rect(this: Id, _: Sel, whole: Rect, range: Range, used: Rect) {
    change(
        this,
        |filled| line_with(filled, range.location),
        |line, padding| place(line, whole, used, padding),
    );
}

extern "C" fn set_extra_rect(this: Id, _: Sel, whole: Rect, used: Rect, container: Id) {
    let extra = |filled: &Filled| {
        let is_it = filled.container == container && filled.laid.ends_empty;
        is_it.then(|| filled.laid.lines.len() - 1)
    };
    change(this, extra, |line, padding| place(line, whole, used, padding));
}

/// Moves the letters from the first of `range` on to a place counted from the corner of their line's room.
extern "C" fn set_location(this: Id, _: Sel, location: Point, range: Range) {
    let units = range.location..range.location.saturating_add(range.length);
    change(
        this,
        |filled| line_with(filled, range.location),
        |line, padding| {
            let left = line.span.0 + location.x - padding;
            line.baseline = line.row.0 + location.y;
            let inside = |start: usize| units.contains(&start);
            let moved = line.pieces.iter().filter(|piece| inside(piece.stretch.units.start));
            let first = moved.map(|piece| piece.left).fold(f64::INFINITY, f64::min);
            if first.is_finite() {
                for piece in line.pieces.iter_mut().filter(|piece| inside(piece.stretch.units.start)) {
                    piece.left += left - first;
                }
            }
        },
    );
}
