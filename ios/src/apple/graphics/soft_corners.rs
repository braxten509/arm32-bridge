//! The outline of `UIBezierPath`'s round rectangles: corners that begin to bend early, not plain quarter circles.
//!
//! Used by `super::bezier`. The numbers were measured from the paths UIKit makes (their points at large sizes).
//!
//! A soft corner takes about one and a half times its radius of each side. Where a side is too short for that, the
//! corner becomes as large as half the shorter side, and where both are too short it is a quarter circle, or nearly.
//!
//! Main parts, in order: the measured distances, `Piece`, `soft_rectangle`, and `soft_corner`.

use super::geometry::{Point, Rect};

/// `UIRectCorner`'s bits, clockwise from the top left.
const TOP_LEFT: usize = 1;
const TOP_RIGHT: usize = 2;
const BOTTOM_RIGHT: usize = 8;
const BOTTOM_LEFT: usize = 4;

/// How much of a side a corner takes, by its radius.
const REACH: f64 = 1.528_664_83;

/// The points of a corner, as the way back along the side it comes from and the way along the next, by the radius.
type Corner = [(f64, f64); 10];

/// Both sides are long enough.
const FREE: Corner = [
    (REACH, 0.0),
    (1.088_492_96, 0.0),
    (0.868_406_94, 0.0),
    (0.631_493_79, 0.074_911_39),
    (0.372_823_83, 0.169_059_56),
    (0.169_059_56, 0.372_823_83),
    (0.074_911_39, 0.631_493_79),
    (0.0, 0.868_406_94),
    (0.0, 1.088_492_96),
    (0.0, REACH),
];

/// Only the side the corner comes from is long enough.
const SHORT_AFTER: Corner = [
    (REACH, 0.0),
    (1.069_742_7, 0.0),
    (0.849_656_7, 0.0),
    (0.612_743_6, 0.074_911_39),
    (0.244_857_7, 0.208_810_9),
    (0.0, 0.558_504),
    (0.0, 0.95),
    (0.0, 1.0),
    (0.0, 1.0),
    (0.0, 1.0),
];

/// Neither side is long enough: a quarter circle where the corner across from it is round too.
const CIRCLE: Corner = short_twice(1.0, 0.447_715_3);
/// Nearly one elsewhere.
const NEARLY_CIRCLE: Corner = short_twice(0.931_25, 0.416_934_7);

const fn short_twice(start: f64, handle: f64) -> Corner {
    let (before, after) = ((1.0, 0.0), (0.0, 1.0));
    [
        before,
        before,
        before,
        (start, 0.0),
        (handle, 0.0),
        (0.0, handle),
        (0.0, start),
        after,
        after,
        after,
    ]
}

/// One part of the outline.
#[derive(Clone, Copy)]
pub(super) enum Piece {
    Line(Point),
    /// The two handles, then the end.
    Curve(Point, Point, Point),
}

/// The outline of `rect` with the `rounded` corners (`UIRectCorner` bits), clockwise from the top left. The first
/// piece is the place to start at.
pub(super) fn soft_rectangle(rect: Rect, rounded: usize, radius: f64) -> Vec<Piece> {
    // A negative size means the same rectangle, given from its other corner.
    let (width, height) = (rect.size.width.abs(), rect.size.height.abs());
    let (left, top) = (
        rect.origin.x + rect.size.width.min(0.0),
        rect.origin.y + rect.size.height.min(0.0),
    );
    let (right, bottom) = (left + width, top + height);
    // Each corner: its bit, its place, the way back along the side before it, and the way on.
    let corners = [
        (TOP_LEFT, (left, top), (0.0, 1.0), (1.0, 0.0)),
        (TOP_RIGHT, (right, top), (-1.0, 0.0), (0.0, 1.0)),
        (BOTTOM_RIGHT, (right, bottom), (0.0, -1.0), (-1.0, 0.0)),
        (BOTTOM_LEFT, (left, bottom), (1.0, 0.0), (0.0, -1.0)),
    ];
    let is_round = |index: usize| radius > 0.0 && rounded & corners[index % 4].0 != 0;
    let half = width.min(height) / 2.0;
    let pieces_of = |index: usize| {
        let (_, (x, y), back, on) = corners[index];
        let place = |(before, after): (f64, f64)| Point {
            x: x + back.0 * before + on.0 * after,
            y: y + back.1 * before + on.1 * after,
        };
        if !is_round(index) {
            return vec![Piece::Line(place((0.0, 0.0)))];
        }
        // Two round corners share the side between them.
        let too_short = |side: f64, other: usize| REACH * radius > if is_round(other) { side / 2.0 } else { side };
        let (before, after) = if index.is_multiple_of(2) {
            (height, width)
        } else {
            (width, height)
        };
        let (short_before, short_after) = (too_short(before, index + 3), too_short(after, index + 1));
        let shape = soft_corner(short_before, short_after, is_round(index + 2));
        let size = if short_before || short_after { half } else { radius };
        let mut points = shape.map(|(before, after)| place((before * size, after * size)));
        // On a side that is long enough the bend starts where the wished radius says.
        if !short_before {
            points[0] = place((REACH * radius, 0.0));
        }
        if !short_after {
            points[9] = place((0.0, REACH * radius));
        }
        let mut pieces = vec![Piece::Line(points[0])];
        pieces.extend([1, 4, 7].map(|first| Piece::Curve(points[first], points[first + 1], points[first + 2])));
        pieces
    };
    let last = pieces_of(0);
    // The outline starts where its last corner, the top left one, ends.
    let start = last
        .last()
        .map(|&(Piece::Line(end) | Piece::Curve(_, _, end))| Piece::Line(end));
    let others = [1, 2, 3].into_iter().flat_map(pieces_of);
    start.into_iter().chain(others).chain(last.iter().copied()).collect()
}

/// The shape of a corner between sides that are `too_short` for it or not.
fn soft_corner(short_before: bool, short_after: bool, round_across: bool) -> Corner {
    match (short_before, short_after) {
        (false, false) => FREE,
        (false, true) => SHORT_AFTER,
        (true, false) => {
            let mut turned = SHORT_AFTER.map(|(before, after)| (after, before));
            turned.reverse();
            turned
        }
        (true, true) if round_across => CIRCLE,
        (true, true) => NEARLY_CIRCLE,
    }
}
