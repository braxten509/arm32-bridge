//! The pieces of one line: letters of one look, tabs and pictures, put in the order the eye sees them.
//!
//! Used by `super::layout`. Uses `super::{fonts, letters, styles}`.
//!
//! Main parts, in order: `Piece`, `Shown` and `Source`, `wide_letters`, `cut`, `set_pieces`, and the reach of fonts that
//! helped out.

use std::ops::Range;
use std::sync::Arc;

use super::fonts::Font;
use super::layout::{HEAD_TRUNCATION, MIDDLE_TRUNCATION, RIGHT};
use super::letters::{shape, Glyph, Stretch, Wish};
use super::styles::{Paragraph, Rich, Style};

const DOTS: u16 = 0x2026;
const TAB: u16 = 0x09;
const SPACE: u16 = 0x20;
const FIT: f64 = 0.001;

/// Glyphs of one look, or a tab or picture, whose one glyph only takes room.
#[derive(Clone)]
pub(crate) struct Piece {
    pub(crate) style: Arc<Style>,
    pub(crate) left: f64,
    pub(crate) width: f64,
    pub(crate) stretch: Stretch,
    pub(crate) kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Kind {
    Letters,
    /// The "…" in place of what was cut.
    Dots,
    Tab,
    Picture,
}

/// What a line shows of its text.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Shown {
    Text(Range<usize>),
    /// "…", looking like the letter at this place.
    Dots(usize),
}

/// A measured paragraph; places in `levels`, `wide` and `starts` count from `start`.
pub(super) struct Source<'a> {
    pub(super) rich: &'a Rich,
    pub(super) start: usize,
    pub(super) levels: &'a [u8],
    pub(super) wide: &'a [f64],
    pub(super) starts: &'a [bool],
    pub(super) backward: bool,
    pub(super) paragraph: &'a Paragraph,
}

pub(super) struct Set {
    pub(super) pieces: Vec<Piece>,
    pub(super) width: f64,
    /// How much of the width spaces at the end take.
    pub(super) hanging: f64,
}

impl Source<'_> {
    fn is_space(&self, unit: usize) -> bool {
        matches!(self.rich.units[unit], SPACE | TAB | 0x0A..=0x0D | 0x85 | 0x3000 | 0x2000..=0x200A | 0x2028 | 0x2029)
    }

    fn width_of(&self, units: Range<usize>) -> f64 {
        self.wide[units.start - self.start..units.end - self.start].iter().sum()
    }

    /// The range without the spaces at its end.
    fn trimmed(&self, units: Range<usize>) -> Range<usize> {
        let end = units.clone().rev().find(|&unit| !self.is_space(unit));
        units.start..end.map_or(units.start, |last| last + 1)
    }
}

fn wish(style: &Style, font: &Font) -> Wish {
    Wish {
        loaded: font.loaded,
        size: font.size,
        weight: font.weight,
        widths: font.widths,
        kern: style.kern,
        joined: style.joined,
        stretch: font.stretch,
    }
}

/// Parts of `units` that share look and direction, with tabs and pictures by themselves.
fn segments(
    rich: &Rich,
    units: Range<usize>,
    level: impl Fn(usize) -> u8,
) -> Vec<(Range<usize>, Arc<Style>, u8, Kind)> {
    let mut found = Vec::new();
    let runs = rich.runs.iter();
    for (range, style) in runs.filter(|(range, _)| range.start < units.end && range.end > units.start) {
        let (mut from, end) = (range.start.max(units.start), range.end.min(units.end));
        while from < end {
            let kind = |unit: usize| match rich.units[unit] {
                TAB => Kind::Tab,
                0xFFFC if style.picture.is_some() => Kind::Picture,
                _ => Kind::Letters,
            };
            let (own, own_level) = (kind(from), level(from));
            let same = |&unit: &usize| own == Kind::Letters && kind(unit) == own && level(unit) == own_level;
            let to = (from + 1..end).find(|unit| !same(unit)).unwrap_or(end);
            found.push((from..to, style.clone(), own_level, own));
            from = to;
        }
    }
    found
}

/// How wide each letter of a paragraph is, on the first of its places, and which places start a letter.
pub(super) fn wide_letters(rich: &Rich, units: Range<usize>, levels: &[u8]) -> (Vec<f64>, Vec<bool>) {
    let mut wide = vec![0.0; units.len()];
    let mut starts = vec![false; units.len()];
    let start = units.start;
    for (part, style, level, kind) in segments(rich, units, |unit| levels[unit - start]) {
        match (kind, &style.picture) {
            (Kind::Letters, _) => {
                let font = Font::named(&style.font.0, style.font.1);
                for stretch in shape(&rich.units, part, &wish(&style, &font), level % 2 == 1) {
                    for glyph in &stretch.glyphs {
                        wide[glyph.unit - start] += glyph.advance * style.widening.exp();
                        starts[glyph.unit - start] = true;
                    }
                }
            }
            (Kind::Picture, Some(picture)) => {
                wide[part.start - start] = picture.size.0;
                starts[part.start - start] = true;
            }
            _ => starts[part.start - start] = true,
        }
    }
    (wide, starts)
}

fn dots(style: &Arc<Style>, at: usize) -> Piece {
    let font = Font::named(&style.font.0, style.font.1);
    let mut made = shape(&[DOTS], 0..1, &wish(style, &font), false);
    let mut stretch = made.swap_remove(0);
    for glyph in &mut stretch.glyphs {
        glyph.unit = at;
    }
    stretch.units = at..at;
    Piece {
        style: style.clone(),
        left: 0.0,
        width: width_of(&stretch, style),
        stretch,
        kind: Kind::Dots,
    }
}

fn width_of(stretch: &Stretch, style: &Style) -> f64 {
    let width: f64 = stretch.glyphs.iter().map(|glyph| glyph.advance).sum();
    width * style.widening.exp()
}

/// What is shown of `units` in `width`, with "…" where `mode` cuts; `more` tells that text follows, which also needs it.
pub(super) fn cut(source: &Source, units: Range<usize>, width: f64, mode: isize, more: bool) -> Vec<Shown> {
    let whole = source.trimmed(units.clone());
    if !more && source.width_of(whole.clone()) <= width + FIT {
        return vec![Shown::Text(units)];
    }
    let dots_wide = |place: usize| dots(source.rich.style_at(place), place).width;
    // Every place where one letter ends and the next starts.
    let inner = (whole.start..whole.end).filter(|&unit| source.starts[unit - source.start]);
    let places: Vec<usize> = inner.chain([whole.end]).collect();
    match mode {
        HEAD_TRUNCATION => {
            let fits = |&&place: &&usize| source.width_of(place..whole.end) + dots_wide(place) <= width + FIT;
            let from = places.iter().find(fits).copied().unwrap_or(whole.end);
            vec![
                Shown::Dots(from.min(whole.end.max(1) - 1)),
                Shown::Text(from..whole.end),
            ]
        }
        MIDDLE_TRUNCATION => {
            let room = width - dots_wide(whole.start);
            let front = places
                .iter()
                .take_while(|&&place| source.width_of(whole.start..place) <= room / 2.0 + FIT);
            let front = front.last().copied().unwrap_or(whole.start);
            let left = room - source.width_of(whole.start..front);
            let fits = |&&place: &&usize| place >= front && source.width_of(place..whole.end) <= left + FIT;
            let back = places.iter().find(fits).copied().unwrap_or(whole.end);
            vec![
                Shown::Text(whole.start..front),
                Shown::Dots(front.max(whole.start + 1) - 1),
                Shown::Text(back..whole.end),
            ]
        }
        _ => {
            let mut used = 0.0;
            let mut last = whole.start;
            for pair in places.windows(2) {
                used += source.width_of(pair[0]..pair[1]);
                if used > width + FIT {
                    break;
                }
                last = pair[1];
            }
            let fits = |&place: &usize| {
                let kept = source.trimmed(whole.start..place);
                source.width_of(kept.clone()) + dots_wide(kept.end.max(1) - 1) <= width + FIT
            };
            let ends = places
                .iter()
                .rev()
                .copied()
                .filter(|&place| place <= last && place > whole.start);
            let kept = ends
                .into_iter()
                .find(fits)
                .map(|place| source.trimmed(whole.start..place));
            let kept = kept.unwrap_or(whole.start..whole.start);
            vec![Shown::Text(kept.clone()), Shown::Dots(kept.end.max(kept.start + 1) - 1)]
        }
    }
}

/// Puts what a line shows side by side from 0 on; `place` is where the line starts and its width.
pub(super) fn set_pieces(source: &Source, shown: &[Shown], place: (f64, f64), justified: bool) -> Set {
    let base = u8::from(source.backward);
    let last = shown.iter().rev().find_map(|shown| match shown {
        Shown::Text(units) => Some(source.trimmed(units.clone()).end),
        Shown::Dots(_) => None,
    });
    let ends_with_text = matches!(shown.last(), Some(Shown::Text(_)));
    let spaces_from = last.filter(|_| ends_with_text).unwrap_or(usize::MAX);
    let mut pieces: Vec<(Piece, u8)> = Vec::new();
    for shown in shown {
        match shown {
            Shown::Dots(at) => pieces.push((dots(source.rich.style_at(*at), *at), base)),
            Shown::Text(units) => {
                // Spaces at the end of a line stand where the whole paragraph runs to.
                let level = |unit: usize| match unit >= spaces_from {
                    true => base,
                    false => source.levels[unit - source.start],
                };
                for (part, style, level, kind) in segments(source.rich, units.clone(), level) {
                    add_segment(source, &mut pieces, (part, style, level, kind));
                }
            }
        }
    }
    set_tabs(source.paragraph, &mut pieces, place.0);
    let hanging = |pieces: &[(Piece, u8)]| -> f64 {
        let glyphs = pieces.iter().filter(|(piece, _)| piece.kind != Kind::Dots);
        glyphs
            .flat_map(|(piece, _)| {
                let wider = piece.style.widening.exp();
                piece
                    .stretch
                    .glyphs
                    .iter()
                    .map(move |glyph| (glyph.unit, glyph.advance * wider))
            })
            .filter(|(unit, _)| *unit >= spaces_from)
            .map(|(_, advance)| advance)
            .sum()
    };
    let hanging = hanging(&pieces);
    let mut width: f64 = pieces.iter().map(|(piece, _)| piece.width).sum();
    if justified && place.1.is_finite() {
        width += justify(source, &mut pieces, spaces_from, place.1 - (width - hanging));
    }
    let mut pieces = seen_order(pieces);
    let mut left = 0.0;
    for piece in &mut pieces {
        piece.left = left;
        left += piece.width;
    }
    Set { pieces, width, hanging }
}

fn add_segment(source: &Source, pieces: &mut Vec<(Piece, u8)>, segment: (Range<usize>, Arc<Style>, u8, Kind)) {
    let (part, style, level, kind) = segment;
    let font = Font::named(&style.font.0, style.font.1);
    let stretches = match kind {
        Kind::Letters | Kind::Dots => shape(&source.rich.units, part, &wish(&style, &font), level % 2 == 1),
        Kind::Tab | Kind::Picture => {
            let advance = style.picture.as_ref().filter(|_| kind == Kind::Picture);
            let glyph = Glyph {
                id: 0,
                unit: part.start,
                advance: advance.map_or(0.0, |picture| picture.size.0),
                right: 0.0,
                up: 0.0,
            };
            vec![Stretch {
                loaded: None,
                own: true,
                size: font.size,
                units: part,
                backward: level % 2 == 1,
                glyphs: vec![glyph],
            }]
        }
    };
    for stretch in stretches {
        let piece = Piece {
            style: style.clone(),
            left: 0.0,
            width: match kind {
                Kind::Letters => width_of(&stretch, &style),
                _ => stretch.glyphs[0].advance,
            },
            stretch,
            kind,
        };
        pieces.push((piece, level));
    }
}

/// Gives each tab the room up to its place, less what stands before it at a place aligned to the right or middle.
fn set_tabs(paragraph: &Paragraph, pieces: &mut [(Piece, u8)], start: f64) {
    let mut used = start;
    for at in 0..pieces.len() {
        if pieces[at].0.kind == Kind::Tab {
            let after = pieces[at + 1..].iter().take_while(|(piece, _)| piece.kind != Kind::Tab);
            let after: f64 = after.map(|(piece, _)| piece.width).sum();
            let room = paragraph
                .next_tab(used)
                .map_or(0.0, |(alignment, place)| match alignment {
                    RIGHT => place - used - after,
                    super::layout::CENTER => place - used - after / 2.0,
                    _ => place - used,
                });
            let tab = &mut pieces[at].0;
            tab.width = room.max(0.0);
            tab.stretch.glyphs[0].advance = tab.width;
        }
        used += pieces[at].0.width;
    }
}

/// Shares `room` out to the spaces between words; tells how much wider the line became.
fn justify(source: &Source, pieces: &mut [(Piece, u8)], spaces_from: usize, room: f64) -> f64 {
    let between = |glyph: &Glyph| glyph.unit < spaces_from && source.rich.units[glyph.unit] == SPACE;
    let letters = |piece: &Piece| piece.kind == Kind::Letters;
    let all = pieces.iter().filter(|(piece, _)| letters(piece));
    let count = all
        .flat_map(|(piece, _)| &piece.stretch.glyphs)
        .filter(|glyph| between(glyph))
        .count();
    if count == 0 || room <= 0.0 {
        return 0.0;
    }
    let each = room / count as f64;
    for (piece, _) in pieces.iter_mut().filter(|(piece, _)| letters(piece)) {
        let wider = piece.style.widening.exp();
        for glyph in piece.stretch.glyphs.iter_mut().filter(|glyph| between(glyph)) {
            glyph.advance += each / wider;
            piece.width += each;
        }
    }
    room
}

/// The pieces from left to right: every row of pieces of a level or higher is turned round, from the highest down.
fn seen_order(pieces: Vec<(Piece, u8)>) -> Vec<Piece> {
    let mut pieces = pieces;
    let highest = pieces.iter().map(|(_, level)| *level).max().unwrap_or(0);
    for turned in (1..=highest).rev() {
        let mut from = 0;
        while from < pieces.len() {
            let row = pieces[from..].iter().take_while(|(_, level)| *level >= turned).count();
            pieces[from..from + row].reverse();
            from += row + 1;
        }
    }
    pieces.into_iter().map(|(piece, _)| piece).collect()
}

/// How far fonts that helped out with letters of `units` reach up and down, if wanted with their gap between lines.
pub(super) fn helpers_reach(rich: &Rich, units: Range<usize>, style: &Style, gaps: bool) -> Vec<(f64, f64)> {
    let font = Font::named(&style.font.0, style.font.1);
    let made = shape(&rich.units, units, &wish(style, &font), false);
    let helped = made
        .iter()
        .filter(|stretch| !stretch.own)
        .filter_map(|stretch| stretch.loaded);
    helped
        .map(|loaded| {
            let face = loaded.face;
            let scale = font.size / f64::from(face.units_per_em().max(1));
            let gap = if gaps { i32::from(face.line_gap().max(0)) } else { 0 };
            let down = gap - i32::from(face.descender());
            (f64::from(face.ascender()) * scale, f64::from(down) * scale)
        })
        .collect()
}
