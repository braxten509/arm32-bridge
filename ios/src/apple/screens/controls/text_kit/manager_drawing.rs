//! Drawing what an `NSLayoutManager` laid out: backgrounds, then letters, for the letters asked for.
//!
//! Used by `super::register` and the text view's tiles. Uses `super::settled` and `graphics::drawing`.
//!
//! Main parts, in order: `register`, `draw`, letters, and backgrounds, which a program's own class may fill.

use std::ops::Range as Units;

use super::settled::{settled, Filled, Settled};
use crate::apple::core_data::string::Range;
use crate::apple::graphics::drawing::{
    current_ui_context, draw_lines_here, fill_path_in, make_color, new_path, path_rect, restore_state, save_state,
    set_fill_in, Kind, Line,
};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const BACKGROUND: &str = "drawBackgroundForGlyphRange:atPoint:";
const LETTERS: &str = "drawGlyphsForGlyphRange:atPoint:";
const FILL: &str = "fillBackgroundRectArray:count:forCharacterRange:color:";

pub(super) fn register() {
    methods(
        runtime::class_named("NSLayoutManager"),
        &[
            (BACKGROUND, draw_background as usize),
            (LETTERS, draw_letters as usize),
            (FILL, fill_background as usize),
        ],
    );
}

/// Draws letters with what lies behind them, asking the manager, so that a program's own class is heard.
pub(super) fn draw(manager: Id, units: Units<usize>, origin: Point) {
    type Draw = extern "C" fn(Id, Sel, Range, Point);
    let range = Range {
        location: units.start,
        length: units.len(),
    };
    for name in [BACKGROUND, LETTERS] {
        let selector = runtime::sel(name);
        if let Some(imp) = runtime::imp_for(manager, selector) {
            let method: Draw = unsafe { std::mem::transmute(imp) };
            method(manager, selector, range, origin);
        }
    }
}

/// The lines of the asked letters, each with only these letters, by container.
fn lines(settled: &Settled, range: Range) -> Vec<(&Filled, Vec<Line>)> {
    let units = range.location..range.location.saturating_add(range.length).min(settled.count());
    let touched = |line: &&Line| line.units.start < units.end && line.units.end > units.start;
    let of = |filled: &Filled| {
        let lines = filled.text_lines().iter().filter(touched);
        lines.map(|line| line.only(&units)).collect()
    };
    settled.filled.iter().map(|filled| (filled, of(filled))).collect()
}

extern "C" fn draw_letters(this: Id, _: Sel, range: Range, origin: Point) {
    let settled = settled(this);
    for (filled, lines) in lines(&settled, range) {
        if !lines.is_empty() {
            draw_lines_here(&lines, (origin.x + filled.padding, origin.y));
        }
    }
}

extern "C" fn draw_background(this: Id, _: Sel, range: Range, origin: Point) {
    let settled = settled(this);
    // Boxes of one color that go together: the color, the letters, and a box for each line.
    let mut fills: Vec<([f64; 4], Units<usize>, Vec<Rect>)> = Vec::new();
    for (filled, lines) in lines(&settled, range) {
        for line in &lines {
            let shown = line.pieces.iter().filter(|piece| piece.kind != Kind::Dots);
            for piece in shown {
                let Some(color) = piece.style.background else { continue };
                let left = origin.x + filled.padding + piece.left;
                let made = Rect::new(left, origin.y + line.top, piece.width, line.height);
                let units = piece.stretch.units.clone();
                let before = fills
                    .last_mut()
                    .filter(|(own, before, _)| *own == color && before.end == units.start);
                let Some((_, before, boxes)) = before else {
                    fills.push((color, units, vec![made]));
                    continue;
                };
                before.end = units.end;
                match boxes.last_mut().filter(|last| last.origin.y == made.origin.y) {
                    Some(last) => last.size.width = left + piece.width - last.origin.x,
                    None => boxes.push(made),
                }
            }
        }
    }
    type Fill = extern "C" fn(Id, Sel, *const Rect, usize, Range, Id);
    let selector = runtime::sel(FILL);
    let Some(imp) = runtime::imp_for(this, selector) else {
        return;
    };
    let method: Fill = unsafe { std::mem::transmute(imp) };
    let context = current_ui_context();
    save_state(context);
    for (color, units, boxes) in fills {
        set_fill_in(context, color);
        let range = Range {
            location: units.start,
            length: units.len(),
        };
        method(
            this,
            selector,
            boxes.as_ptr(),
            boxes.len(),
            range,
            counted::autorelease(make_color(color)),
        );
    }
    restore_state(context);
}

/// Fills boxes with the color that is set.
extern "C" fn fill_background(_: Id, _: Sel, boxes: *const Rect, count: usize, _range: Range, _color: Id) {
    if boxes.is_null() || count == 0 {
        return;
    }
    let path = new_path();
    for &made in unsafe { std::slice::from_raw_parts(boxes, count) } {
        path_rect(path, made);
    }
    fill_path_in(current_ui_context(), path, false);
    counted::release(path);
}
