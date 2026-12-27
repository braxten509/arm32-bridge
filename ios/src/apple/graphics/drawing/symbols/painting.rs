//! Drawing a symbol that was read from its name: its parts in their places, cut free from each other.
//!
//! Used by `super`. Uses `super::{forms, icons, marks, reading}`, `graphics::core_text` for letters, and
//! `super::super::shapes`.
//!
//! Main parts, in order: `Brush` and `Place`, `paint`, the parts around a thing, and each kind of thing.

use std::cell::Cell;

use super::super::context_calls::set_alpha_and_blend;
use super::super::{
    clip_path_in, fill_path_in, new_path, path_arc, path_close, path_curve, path_line, path_move, path_rect,
    restore_state, save_state, set_fill_in, set_stroke_in, stroke_path_in, StrokeStyle,
};
use super::forms::{Form, Part};
use super::icons::{trace, Named, Reach, Stand};
use super::marks::Mark;
use super::reading::{Badge, Body, Symbol};
use crate::apple::graphics::core_text::{text_outlines, Cut, Setting, Way};
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// A line's width in a square of side 1, at the usual weight.
const LINE: f64 = 0.088;
/// The thinnest a line gets in a small part, for its size.
const SMALL_LINE: f64 = 0.72;
/// The room between parts that lie over each other.
const GAP: f64 = 0.055;
/// How strong the outlines are that a variable value doesn't reach.
const UNLIT: f64 = 0.3;
const ROUND: i32 = 1;
const NORMAL: i32 = 0;
/// `kCGBlendModeDestinationOut`: takes away what is under it.
const ERASE: i32 = 23;

/// Where a part lies in the symbol's square: its corner, and its side.
#[derive(Clone, Copy)]
struct Place(f64, f64, f64);

const WHOLE: Place = Place(0.0, 0.0, 1.0);

pub(super) struct Brush {
    pub(super) context: Id,
    /// Top-left corner of the centered drawing square inside the symbol's box, in points.
    pub(super) origin: Point,
    /// The square's side in points.
    pub(super) side: f64,
    /// Times the usual thickness.
    pub(super) weight: f64,
    /// The colors of the thing and of what is around or behind it.
    pub(super) colors: [[f64; 4]; 2],
    /// Whether the thing in a full shape is a hole in it, not a second color.
    pub(super) cuts_out: bool,
    /// How many of the outlines light up, 0 to 1.
    pub(super) value: Option<f64>,
    /// Whether drawing takes away right now.
    pub(super) erases: Cell<bool>,
}

impl Brush {
    fn at(&self, place: Place) -> impl Fn((f64, f64)) -> Point {
        let origin = self.origin;
        let side = self.side;
        move |(x, y)| Point {
            x: origin.x + (place.0 + x * place.2) * side,
            y: origin.y + (place.1 + y * place.2) * side,
        }
    }

    fn line(&self, place: Place) -> f64 {
        LINE * self.weight * place.2.max(SMALL_LINE)
    }

    fn color(&self, color: [f64; 4]) {
        set_fill_in(self.context, color);
        set_stroke_in(self.context, color);
    }

    fn erase(&self, erases: bool) {
        self.erases.set(erases);
        self.strength(1.0);
    }

    fn strength(&self, alpha: f64) {
        set_alpha_and_blend(self.context, alpha, if self.erases.get() { ERASE } else { NORMAL });
    }

    /// Draws a line along a path, `width` parts of the square wide, and lets the path go.
    fn stroke(&self, path: Id, width: f64) {
        let style = StrokeStyle {
            width: width * self.side,
            cap: ROUND,
            join: ROUND,
            miter_limit: 10.0,
            dash: None,
        };
        stroke_path_in(self.context, path, &style);
        counted::release(path);
    }

    fn fill(&self, path: Id) {
        fill_path_in(self.context, path, false);
        counted::release(path);
    }
}

pub(super) fn paint(brush: &Brush, symbol: &Symbol) {
    let [front, behind] = brush.colors;
    let mut place = WHOLE;
    let mut is_hole = false;
    if let Some(form) = symbol.around {
        brush.color(behind);
        paint_form(brush, form, None, symbol.is_filled, WHOLE);
        let (x, y, part) = form.inner();
        place = Place(x, y, part);
        is_hole = symbol.is_filled && brush.cuts_out;
    }
    brush.color(front);
    let is_full = symbol.is_filled || symbol.around.is_some();
    match &symbol.beside {
        Some((other, true)) => {
            let lies = |x: f64, y: f64| Place(place.0 + x * place.2, place.1 + y * place.2, place.2 * 0.8);
            brush.erase(is_hole);
            brush.color(behind);
            paint_body(brush, other, is_full, lies(0.0, 0.0), 0.0);
            clear(brush, &symbol.body, lies(0.2, 0.2), is_hole);
            brush.color(front);
            paint_body(brush, &symbol.body, is_full, lies(0.2, 0.2), 0.0);
        }
        Some((other, false)) => {
            let small = Place(place.0 + place.2 * 0.5, place.1 + place.2 * 0.5, place.2 * 0.5);
            brush.erase(is_hole);
            paint_body(brush, &symbol.body, is_full, place, 0.0);
            clear(brush, other, small, is_hole);
            paint_body(brush, other, is_full, small, 0.0);
        }
        None => {
            brush.erase(is_hole);
            paint_body(brush, &symbol.body, is_full, place, 0.0);
        }
    }
    if let Some(inside) = &symbol.inside {
        // Numbers are wider than signs.
        let part = if matches!(inside, Body::Letters(_)) { 0.35 } else { 0.44 };
        let middle = Place(
            place.0 + place.2 * (0.5 - part / 2.0),
            place.1 + place.2 * (0.52 - part / 2.0),
            place.2 * part,
        );
        if symbol.is_filled {
            brush.erase(!is_hole);
        }
        paint_body(brush, inside, true, middle, 0.0);
    }
    if symbol.is_slashed {
        paint_slash(brush, place, is_hole);
    }
    if let Some(badge) = &symbol.badge {
        paint_badge(brush, badge);
    }
    brush.erase(false);
}

// ----- Around, over and at the corner -----

/// Makes room for a part that will lie over others.
fn clear(brush: &Brush, body: &Body, place: Place, is_hole: bool) {
    brush.erase(!is_hole);
    paint_body(brush, body, true, place, GAP);
    brush.erase(is_hole);
}

fn paint_slash(brush: &Brush, place: Place, is_hole: bool) {
    let at = brush.at(place);
    let line = brush.line(place);
    let slash = || {
        let path = new_path();
        path_move(path, at((0.1, 0.08)));
        path_line(path, at((0.9, 0.92)));
        path
    };
    brush.erase(!is_hole);
    brush.stroke(slash(), line + 2.0 * GAP * place.2);
    brush.erase(is_hole);
    brush.stroke(slash(), line);
}

/// A full small circle or triangle with what it says cut out of it; without a word it is the dot for news.
fn paint_badge(brush: &Brush, badge: &Badge) {
    let form = if badge.is_triangle {
        Form::Triangle
    } else {
        Form::Circle
    };
    let place = match badge.body {
        Some(_) => Place(0.5, 0.5, 0.5),
        None => Place(0.64, 0.0, 0.36),
    };
    brush.erase(true);
    paint_form(
        brush,
        form,
        None,
        true,
        Place(place.0 - GAP, place.1 - GAP, place.2 + 2.0 * GAP),
    );
    brush.erase(false);
    brush.color(brush.colors[0]);
    paint_form(brush, form, None, true, place);
    if let Some(body) = &badge.body {
        let (x, y, part) = form.inner();
        brush.erase(true);
        paint_body(
            brush,
            body,
            true,
            Place(place.0 + x * place.2, place.1 + y * place.2, part * place.2),
            0.0,
        );
        brush.erase(false);
    }
}

fn paint_form(brush: &Brush, form: Form, part: Option<&Part>, is_filled: bool, place: Place) {
    let at = brush.at(place);
    let line = brush.line(place);
    let edge = line / 2.0 / place.2;
    if is_filled {
        brush.fill(form.path(0.0, &at));
        return;
    }
    if let Some(part) = part {
        let less = if part.is_inset { edge * 3.4 } else { edge };
        let shape = form.path(less, &at);
        save_state(brush.context);
        clip_path_in(brush.context, shape, false);
        counted::release(shape);
        let room = form.room();
        let reach = |(x, y): (f64, f64), (left, top): (f64, f64)| {
            let gap = if part.is_inset { edge * 0.7 } else { 0.0 };
            at((
                room.origin.x + less + x * (room.size.width - 2.0 * less) + left * gap,
                room.origin.y + less + y * (room.size.height - 2.0 * less) + top * gap,
            ))
        };
        // A part that ends inside keeps a little away from the middle as well.
        let near = |value: f64, sign: f64| if value > 0.0 && value < 1.0 { sign } else { 0.0 };
        let from = reach(part.from, (near(part.from.0, 1.0), near(part.from.1, 1.0)));
        let to = reach(part.to, (near(part.to.0, -1.0), near(part.to.1, -1.0)));
        let path = new_path();
        path_rect(path, Rect::new(from.x, from.y, to.x - from.x, to.y - from.y));
        brush.fill(path);
        restore_state(brush.context);
    }
    brush.stroke(form.path(edge, &at), line);
}

// ----- Each kind of thing -----

/// Draws a thing in a place; `more` makes it that much bigger all around, to clear room for it.
fn paint_body(brush: &Brush, body: &Body, is_full: bool, place: Place, more: f64) {
    match body {
        Body::Marks(marks) => marks
            .iter()
            .for_each(|mark| paint_mark(brush, mark, is_full, place, more)),
        Body::Icon(known) => paint_icon(brush, known, is_full, place, more),
        Body::Letters(text) => paint_letters(brush, text, place, more),
        Body::Area(form, part) => {
            let place = Place(place.0 - more, place.1 - more, place.2 + 2.0 * more);
            paint_form(brush, *form, part.as_ref(), is_full && part.is_none(), place);
        }
        Body::Moon(lit, is_right) => paint_moon(brush, *lit, *is_right, place),
        Body::Dial(turn) => paint_dial(brush, *turn, place, more),
    }
}

fn paint_mark(brush: &Brush, mark: &Mark, is_full: bool, place: Place, more: f64) {
    let at = brush.at(place);
    let line = brush.line(place) + 2.0 * more;
    let path = new_path();
    let round = |middle: (f64, f64), radius: f64, from: f64, to: f64| {
        let turn = std::f64::consts::TAU;
        path_arc(path, at(middle), radius * brush.side, from * turn, to * turn, false);
    };
    match mark {
        Mark::Line(points) | Mark::Shape(points) => {
            path_move(path, at(points[0]));
            points[1..].iter().for_each(|&point| path_line(path, at(point)));
        }
        Mark::Arc(middle, radius, from, to) => round(*middle, radius * place.2, *from, *to),
        Mark::Dot(middle, radius) => round(*middle, radius * place.2 + more, 0.0, 1.0),
    }
    match mark {
        Mark::Shape(_) => {
            path_close(path);
            if is_full {
                fill_path_in(brush.context, path, false);
            }
            let width = if is_full {
                0.03 * place.2 + 2.0 * more
            } else {
                line * 0.8
            };
            brush.stroke(path, width);
        }
        Mark::Dot(..) => brush.fill(path),
        Mark::Line(_) | Mark::Arc(..) => brush.stroke(path, line),
    }
}

fn paint_icon(brush: &Brush, known: &Named, is_full: bool, place: Place, more: f64) {
    let Stand::Drawn(icon) = known.stand else {
        return;
    };
    let at = brush.at(place);
    let line = brush.line(place) + 2.0 * more;
    let traced = |outline: &str| {
        let path = new_path();
        trace(path, outline, &at);
        path
    };
    let steps = known.lights.len() as f64;
    let is_lit = |outline: usize| {
        let step = known.lights.iter().position(|step| step.contains(&outline));
        match (step, brush.value) {
            (Some(step), Some(value)) => value > step as f64 / steps,
            _ => true,
        }
    };
    let counts = brush.value.is_some() && !known.lights.is_empty();
    if is_full && !icon.filled.is_empty() && !counts {
        for outline in &icon.filled {
            brush.fill(traced(outline));
            if more > 0.0 {
                brush.stroke(traced(outline), 2.0 * more);
            }
        }
        return;
    }
    // Without a full shape of its own, the outline that goes around the most is filled, and those in it become holes.
    let reaches: Vec<Reach> = icon.outlines.iter().map(|outline| Reach::of(outline)).collect();
    let biggest = (is_full && !counts)
        .then(|| {
            let around = reaches.iter().enumerate().filter(|(_, reach)| reach.is_around);
            around.max_by(|first, second| first.1.size().total_cmp(&second.1.size()))
        })
        .flatten();
    if let Some((outline, _)) = biggest {
        brush.fill(traced(icon.outlines[outline]));
    }
    for (number, outline) in icon.outlines.iter().enumerate() {
        let is_hole = more == 0.0 && biggest.is_some_and(|(big, reach)| big != number && reach.holds(&reaches[number]));
        let before = brush.erases.get();
        brush.erase(before != is_hole);
        if !is_lit(number) {
            brush.strength(UNLIT);
        }
        brush.stroke(traced(outline), line);
        brush.erase(before);
    }
}

/// Letters as big as fits: a single one is as high as the place, more of them stay as wide.
fn paint_letters(brush: &Brush, text: &str, place: Place, more: f64) {
    const HIGHEST: f64 = 0.92;
    const WIDEST: f64 = 1.16;
    let setting = Setting {
        frame: None,
        wraps: false,
        way: Way::Left,
        cut: Cut::Never,
    };
    let letters = text_outlines(0, 100.0, text, &setting);
    let points = || letters.iter().flatten().flatten();
    let least = |of: fn(&Point) -> f64| points().map(of).fold(f64::MAX, f64::min);
    let most = |of: fn(&Point) -> f64| points().map(of).fold(f64::MIN, f64::max);
    if points().next().is_none() {
        return;
    }
    let (left, right) = (least(|point| point.x), most(|point| point.x));
    let (bottom, top) = (least(|point| point.y), most(|point| point.y));
    let scale = (HIGHEST / (top - bottom)).min(WIDEST / (right - left));
    let at = brush.at(place);
    let path = new_path();
    for figure in letters.iter().flatten().filter(|figure| !figure.is_empty()) {
        let spot = |point: &Point| {
            at((
                0.5 + (point.x - (left + right) / 2.0) * scale,
                0.5 - (point.y - (bottom + top) / 2.0) * scale,
            ))
        };
        path_move(path, spot(&figure[0]));
        figure[1..].iter().for_each(|point| path_line(path, spot(point)));
        path_close(path);
    }
    fill_path_in(brush.context, path, false);
    // A line along the letters makes them as strong as the drawings beside them.
    brush.stroke(path, (LINE * 0.35 * brush.weight * place.2) + 2.0 * more);
}

fn paint_moon(brush: &Brush, lit: f64, is_right: bool, place: Place) {
    /// How far a curve's handles lie from its ends to look like a quarter of a circle.
    const HANDLE: f64 = 0.5523;
    let at = brush.at(place);
    let line = brush.line(place);
    let radius = 0.5 - line / place.2;
    let toward = if is_right { 1.0 } else { -1.0 };
    let path = new_path();
    let half = |bulge: f64, down: f64| {
        let spot = |x: f64, y: f64| at((0.5 + toward * x * radius, 0.5 + down * y * radius));
        path_curve(path, spot(bulge * HANDLE, -1.0), spot(bulge, -HANDLE), spot(bulge, 0.0));
        path_curve(path, spot(bulge, HANDLE), spot(bulge * HANDLE, 1.0), spot(0.0, 1.0));
    };
    if lit > 0.0 {
        path_move(path, at((0.5, 0.5 - radius)));
        half(1.0, 1.0);
        half(1.0 - 2.0 * lit, -1.0);
        path_close(path);
    }
    brush.fill(path);
    paint_form(brush, Form::Circle, None, false, place);
}

/// A dial open at the bottom, with its needle.
fn paint_dial(brush: &Brush, turn: f64, place: Place, more: f64) {
    /// Where the scale begins and how far it goes, in turns from the right on, downward.
    const BEGIN: f64 = 0.375;
    const LONG: f64 = 0.75;
    let at = brush.at(place);
    let line = brush.line(place) + 2.0 * more;
    let full = std::f64::consts::TAU;
    let scale = new_path();
    let radius = (0.5 * place.2 - brush.line(place) / 2.0) * brush.side;
    path_arc(
        scale,
        at((0.5, 0.5)),
        radius,
        BEGIN * full,
        (BEGIN + LONG) * full,
        false,
    );
    brush.stroke(scale, line);
    let angle = (BEGIN + LONG * turn.clamp(0.0, 1.0)) * full;
    let needle = new_path();
    path_move(needle, at((0.5, 0.5)));
    path_line(needle, at((0.5 + angle.cos() * 0.27, 0.5 + angle.sin() * 0.27)));
    brush.stroke(needle, line);
    let hub = new_path();
    path_arc(hub, at((0.5, 0.5)), 0.085 * place.2 * brush.side, 0.0, full, false);
    brush.fill(hub);
}
