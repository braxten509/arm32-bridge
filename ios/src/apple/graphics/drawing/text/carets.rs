//! Where each letter of a laid out line stands, for touches, carets and marked words.
//!
//! Used by the layout manager's and text view's classes. Uses `super::{layout, pieces}`.
//!
//! Main parts, in order: `Letter`, the letters of a line, a part of a line, and finding lines and letters by place.

use std::ops::Range;

use super::layout::{Laid, Line};
use super::pieces::{Kind, Piece};

/// Letters from here on never join in a way that could be cut in the middle of a glyph.
const FIRST_JOINED_WRITING: u16 = 0x0590;

/// One letter and the room it takes from left to right, counted as the line's pieces are.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Letter {
    pub(crate) units: Range<usize>,
    pub(crate) left: f64,
    pub(crate) right: f64,
    /// Whether it is read from right to left.
    pub(crate) backward: bool,
}

impl Letter {
    /// The edge where the letter begins for a reader.
    pub(crate) fn start(&self) -> f64 {
        if self.backward {
            self.right
        } else {
            self.left
        }
    }

    pub(crate) fn end(&self) -> f64 {
        if self.backward {
            self.left
        } else {
            self.right
        }
    }
}

impl Line {
    /// The line's letters in the order of the text `units`.
    pub(crate) fn letters(&self, units: &[u16]) -> Vec<Letter> {
        let shown = self.pieces.iter().filter(|piece| piece.kind != Kind::Dots);
        let mut letters: Vec<Letter> = shown.flat_map(|piece| piece_letters(piece, units)).collect();
        letters.sort_by_key(|letter| letter.units.start);
        letters
    }
}

impl Line {
    /// The same line with only the letters in `units`, each where it was.
    pub(crate) fn only(&self, units: &Range<usize>) -> Line {
        let mut line = self.clone();
        if units.start <= line.units.start && units.end >= line.units.end {
            return line;
        }
        line.pieces.retain_mut(|piece| {
            if piece.kind == Kind::Dots {
                return units.contains(&(self.units.end - 1));
            }
            let wide = |advance: f64| match piece.kind {
                Kind::Letters => advance * piece.style.widening.exp(),
                _ => piece.width,
            };
            let glyphs = &piece.stretch.glyphs;
            let before = glyphs.iter().take_while(|glyph| !units.contains(&glyph.unit));
            let skipped: f64 = before.map(|glyph| wide(glyph.advance)).sum();
            let kept = glyphs.iter().filter(|glyph| units.contains(&glyph.unit));
            let width: f64 = kept.map(|glyph| wide(glyph.advance)).sum();
            let own = &piece.stretch.units;
            let own = own.start.max(units.start)..own.end.min(units.end);
            piece.stretch.glyphs.retain(|glyph| units.contains(&glyph.unit));
            (piece.left, piece.width) = (piece.left + skipped, width);
            piece.stretch.units = own.start..own.end.max(own.start);
            !piece.stretch.glyphs.is_empty()
        });
        line
    }
}

fn piece_letters(piece: &Piece, units: &[u16]) -> Vec<Letter> {
    let widening = piece.style.widening.exp();
    let glyphs = piece.stretch.glyphs.iter().map(|glyph| match piece.kind {
        Kind::Letters => (glyph.unit, glyph.advance * widening),
        _ => (glyph.unit, piece.width),
    });
    letters_between(
        glyphs,
        piece.left,
        piece.stretch.units.end,
        piece.stretch.backward,
        units,
    )
}

/// The letters some glyphs stand for: `glyphs` tells the letter and width of each, from left to right; they begin at
/// `left`, and their part of the text `units` ends at `end`.
pub(crate) fn letters_between(
    glyphs: impl Iterator<Item = (usize, f64)>,
    left: f64,
    end: usize,
    backward: bool,
    units: &[u16],
) -> Vec<Letter> {
    // Glyphs of one letter stand side by side: they become one place.
    let mut places: Vec<(usize, f64, f64)> = Vec::new();
    let mut at = left;
    for (letter, wide) in glyphs {
        match places.last_mut().filter(|(unit, _, _)| *unit == letter) {
            Some(place) => place.2 += wide,
            None => places.push((letter, at, at + wide)),
        }
        at += wide;
    }
    let mut starts: Vec<usize> = places.iter().map(|(unit, _, _)| *unit).collect();
    starts.sort_unstable();
    let mut letters = Vec::new();
    for (unit, left, right) in places {
        let next = starts.partition_point(|&start| start <= unit);
        let next = starts.get(next).copied().unwrap_or(end);
        let end = next.clamp(unit + 1, units.len().max(unit + 1));
        // Joined letters like "fi" share their glyph's width.
        let own = units.get(unit..end).unwrap_or_default();
        let parts: Vec<usize> = match own.iter().all(|&own| own < FIRST_JOINED_WRITING && !is_mark(own)) {
            true => (unit..end).collect(),
            false => vec![unit],
        };
        let each = (right - left) / parts.len() as f64;
        for (index, &start) in parts.iter().enumerate() {
            let index = if backward { parts.len() - 1 - index } else { index };
            letters.push(Letter {
                units: start..if parts.len() > 1 { start + 1 } else { end },
                left: left + each * index as f64,
                right: left + each * (index + 1) as f64,
                backward,
            });
        }
    }
    letters
}

fn is_mark(unit: u16) -> bool {
    matches!(unit, 0x0300..=0x036F | 0x0D | 0x0A)
}

impl Laid {
    /// The line at a place, the nearest one above or below all of them.
    pub(crate) fn line_at(&self, across: f64, down: f64) -> Option<&Line> {
        let at = self.lines.partition_point(|line| line.row.0 + line.row.1 <= down);
        let first = self.lines.get(at).or(self.lines.last())?;
        // Lines around something may stand side by side.
        let row = self.lines.iter().filter(|line| line.row.0 == first.row.0);
        let away = |line: &Line| (line.left - across).max(across - line.left - line.width).max(0.0);
        row.min_by(|one, other| away(one).total_cmp(&away(other)))
    }
}

/// The letter at a place along a line, and how far through it the place is (0 to 1); None for a line without letters.
pub(crate) fn letter_at(letters: &[Letter], across: f64) -> Option<(usize, f64)> {
    let under = letters
        .iter()
        .position(|letter| letter.left <= across && across < letter.right);
    if let Some(at) = under {
        let letter = &letters[at];
        let share = (across - letter.left) / (letter.right - letter.left);
        return Some((at, if letter.backward { 1.0 - share } else { share }));
    }
    let leftmost = (0..letters.len()).min_by(|&one, &other| letters[one].left.total_cmp(&letters[other].left))?;
    if across < letters[leftmost].left {
        return Some((leftmost, if letters[leftmost].backward { 1.0 } else { 0.0 }));
    }
    // Right of all letters: the last one, also when it is a line's end, which takes no room.
    let furthest = letters.iter().map(|letter| letter.right).fold(f64::MIN, f64::max);
    let rightmost = letters.iter().rposition(|letter| letter.right >= furthest)?;
    Some((rightmost, if letters[rightmost].backward { 0.0 } else { 1.0 }))
}
