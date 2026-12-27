//! Lays text out in lines: where they break, how high each is, and where every piece of it stands.
//!
//! Used by `text::{string_drawing, attribute_drawing, labels, painting}` and the layout manager's classes. Uses
//! `super::{fonts, letters, styles, pieces}`.
//!
//! Main parts, in order: line break and alignment names, `Room`, `Line` and `Laid`, `lay_out`, `Setting` with `Measured`
//! for Core Text, and `Setter`, which goes
//! through the paragraphs: breaking, measuring heights, and placing.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use super::fonts::Font;
use super::letters::{directions, line_breaks, Break};
use super::pieces::{cut, helpers_reach, set_pieces, wide_letters, Piece, Shown, Source};
use super::styles::{Paragraph, Rich, Style};

// NSLineBreakMode
pub(super) const CHARACTER_WRAP: isize = 1;
pub(super) const CLIP: isize = 2;
pub(super) const HEAD_TRUNCATION: isize = 3;
pub(super) const TAIL_TRUNCATION: isize = 4;
pub(super) const MIDDLE_TRUNCATION: isize = 5;

// NSTextAlignment
pub(super) const CENTER: isize = 1;
pub(super) const RIGHT: isize = 2;
pub(super) const JUSTIFIED: isize = 3;
const NATURAL: isize = 4;

/// Slack, so that lines that fit exactly do fit.
const FIT: f64 = 0.001;

/// What counts for the height of a line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Heights {
    /// The asked fonts, without the gap between lines: as strings and labels are drawn.
    Asked,
    AskedWithGap,
    /// Also the fonts that helped out, and gaps if wanted: as the layout manager does it.
    All {
        gaps: bool,
    },
}

impl Heights {
    /// Whether lines count the gap below them.
    fn have_gaps(self) -> bool {
        !matches!(self, Heights::Asked | Heights::All { gaps: false })
    }
}

/// The free parts of a line, as left and right edges: asked with its top, its height and its first letter.
pub(crate) type FreeParts<'a> = &'a dyn Fn(f64, f64, usize) -> Vec<(f64, f64)>;

/// Where text may go.
#[derive(Clone, Copy)]
pub(crate) struct Room<'a> {
    /// Infinite: lines are as long as they need to be.
    pub(crate) width: f64,
    pub(crate) height: f64,
    /// The most lines, 0 for any number.
    pub(crate) lines: usize,
    /// Only the first paragraph, on one line.
    pub(crate) single: bool,
    /// Some: breaks lines after words (or anywhere for `CHARACTER_WRAP`) and cuts the last one shown this way; None:
    /// each paragraph as its own style says.
    pub(crate) line_break: Option<isize>,
    /// How the last line that fits is cut when the text goes on.
    pub(crate) cuts_last: Option<isize>,
    /// Where in the text to begin: the text before it is somewhere else.
    pub(crate) from: usize,
    pub(crate) heights: Heights,
    /// Some: text flows around something, so a line may come in several parts, or stand lower.
    pub(crate) free: Option<FreeParts<'a>>,
    /// Some: has a last word on where each line and its letters stand.
    pub(crate) adjust: Option<&'a dyn Fn(&mut Line)>,
}

impl Room<'_> {
    pub(crate) fn wide(width: f64) -> Self {
        Room {
            width,
            height: f64::INFINITY,
            lines: 0,
            single: false,
            line_break: None,
            cuts_last: None,
            from: 0,
            heights: Heights::Asked,
            free: None,
            adjust: None,
        }
    }
}

/// One line; heights are measured down from the top of the text.
#[derive(Clone)]
pub(crate) struct Line {
    /// The text it stands for, with its line end and what was cut from it.
    pub(crate) units: Range<usize>,
    /// With the room before and after the paragraph.
    pub(crate) row: (f64, f64),
    pub(crate) top: f64,
    pub(crate) height: f64,
    /// The line the letters stand on.
    pub(crate) baseline: f64,
    /// Where the letters start, and how much of the width they take with spaces at the end.
    pub(crate) left: f64,
    pub(crate) width: f64,
    pub(crate) pieces: Vec<Piece>,
    /// Below the line for its lowest letter, before any set line height.
    pub(crate) descent: f64,
    /// How far in its paragraph wants it to start.
    pub(crate) indent: f64,
    /// How much of `height`, and of `row`, only keeps the next line away.
    pub(crate) spacing: f64,
    pub(crate) after: f64,
    /// The left and right edge of the room it was given.
    pub(crate) span: (f64, f64),
}

/// Text in its lines.
#[derive(Clone, Default)]
pub(crate) struct Laid {
    pub(crate) lines: Vec<Line>,
    /// Whether the last line only stands for the end of a line before it, or for no text at all.
    pub(crate) ends_empty: bool,
}

impl Laid {
    pub(crate) fn width(&self) -> f64 {
        self.lines.iter().map(|line| line.left + line.width).fold(0.0, f64::max)
    }

    /// The width of the box around the lines, which begins at the smallest indent.
    pub(crate) fn box_width(&self) -> f64 {
        match self.lines.as_slice() {
            [line] => line.width,
            lines => {
                let indents = lines.iter().map(|line| line.indent);
                (self.width() - indents.fold(f64::INFINITY, f64::min)).max(0.0)
            }
        }
    }

    /// Nothing follows the last line shown, so nothing has to be kept away from it.
    fn end_tight(&mut self) {
        if let Some(line) = self.lines.last_mut() {
            line.row.1 -= line.after;
            line.height -= line.spacing;
            (line.after, line.spacing) = (0.0, 0.0);
        }
    }

    pub(crate) fn height(&self) -> f64 {
        let bottoms = self.lines.iter().map(|line| line.row.0 + line.row.1);
        bottoms.fold(0.0, f64::max)
    }
}

/// Lays `rich` out in `room`.
pub(crate) fn lay_out(rich: &Rich, room: &Room) -> Laid {
    let mut setter = Setter {
        rich,
        room,
        laid: Laid::default(),
        last: None,
        next_top: 0.0,
        full: false,
    };
    let before = rich.units[..room.from].iter().rposition(|&unit| ends_paragraph(unit));
    let mut start = before.map_or(0, |last| last + 1);
    while start < rich.units.len() && !setter.full {
        let end = paragraph_end(&rich.units, start);
        setter.paragraph(start..end, room.from.saturating_sub(start));
        start = end;
        if room.single {
            break;
        }
    }
    let ended = rich.units.last().is_none_or(|&unit| ends_line(unit));
    if ended && !setter.full && (!room.single || rich.units.is_empty()) {
        setter.empty_line();
    }
    if !matches!(room.heights, Heights::All { .. }) {
        setter.laid.end_tight();
    }
    setter.laid
}

fn ends_line(unit: u16) -> bool {
    matches!(unit, 0x0A..=0x0D | 0x85 | 0x2028 | 0x2029)
}

fn ends_paragraph(unit: u16) -> bool {
    matches!(unit, 0x0A | 0x0D | 0x85 | 0x2029)
}

/// The end of the paragraph that starts at `start`, with its line end.
fn paragraph_end(units: &[u16], start: usize) -> usize {
    match units[start..].iter().position(|&unit| ends_paragraph(unit)) {
        Some(at) if units[start + at] == 0x0D && units.get(start + at + 1) == Some(&0x0A) => start + at + 2,
        Some(at) => start + at + 1,
        None => units.len(),
    }
}

struct Setter<'a> {
    rich: &'a Rich,
    room: &'a Room<'a>,
    laid: Laid,
    /// Where the next line begins.
    next_top: f64,
    /// The paragraph, part and place of the last line, for cutting it once the next one finds no room.
    last: Option<(Rc<Setting<'a>>, Range<usize>, (f64, f64))>,
    /// Whether no more lines go in.
    full: bool,
}

/// How a line is cut: `NSLineBreakMode`, and whether more text follows its paragraph.
type Cut = (isize, bool);

/// A paragraph being set.
struct Setting<'a> {
    units: Range<usize>,
    style: Arc<Paragraph>,
    levels: Vec<u8>,
    backward: bool,
    /// How wide each letter is; what belongs to the letter before it is 0 and not a `start`.
    wide: Vec<f64>,
    starts: Vec<bool>,
    breaks: Vec<Break>,
    rich: &'a Rich,
}

/// A paragraph measured for Core Text, which places lines itself; places count from the start of the whole text.
pub(crate) struct Measured<'a>(Setting<'a>);

impl<'a> Measured<'a> {
    /// The paragraph that begins at `start`.
    pub(crate) fn from(rich: &'a Rich, start: usize) -> Measured<'a> {
        Measured(Setting::of(rich, start..paragraph_end(&rich.units, start)))
    }

    /// Where the paragraph that holds the letter at `unit` begins.
    pub(crate) fn start_of(rich: &Rich, unit: usize) -> usize {
        let before = rich.units[..unit].iter().rposition(|&unit| ends_paragraph(unit));
        before.map_or(0, |last| last + 1)
    }

    pub(crate) fn units(&self) -> Range<usize> {
        self.0.units.clone()
    }

    pub(crate) fn style(&self) -> &Paragraph {
        &self.0.style
    }

    /// Whether the paragraph runs from right to left.
    pub(crate) fn is_backward(&self) -> bool {
        self.0.backward
    }

    /// The end of a line from `from` on that is `width` long, ending after words or `anywhere`.
    pub(crate) fn line_end(&self, from: usize, width: f64, anywhere: bool) -> usize {
        let start = self.0.units.start;
        start + self.0.line_end(from - start, width, true, anywhere)
    }

    /// The pieces of a line from left to right, its width, and how much of that spaces at its end take.
    pub(crate) fn pieces(&self, units: Range<usize>, indent: f64) -> (Vec<Piece>, f64, f64) {
        let set = set_pieces(&self.0.source(), &[Shown::Text(units)], (indent, f64::INFINITY), false);
        (set.pieces, set.width, set.hanging)
    }
}

impl<'a> Setting<'a> {
    fn of(rich: &'a Rich, units: Range<usize>) -> Setting<'a> {
        let style = rich.style_at(units.start).paragraph.clone();
        let (levels, backward) = directions(&rich.units[units.clone()], style.backward);
        let (wide, starts) = wide_letters(rich, units.clone(), &levels);
        Setting {
            breaks: line_breaks(&rich.units[units.clone()]),
            units,
            style,
            levels,
            backward,
            wide,
            starts,
            rich,
        }
    }

    fn source(&self) -> Source<'_> {
        Source {
            rich: self.rich,
            start: self.units.start,
            levels: &self.levels,
            wide: &self.wide,
            starts: &self.starts,
            backward: self.backward,
            paragraph: &self.style,
        }
    }

    fn is_space(&self, at: usize) -> bool {
        let unit = self.rich.units[self.units.start + at];
        matches!(unit, 0x20 | 0x09 | 0x3000 | 0x2000..=0x200A) || ends_line(unit)
    }

    /// The place after the line that starts at `from` and may be `width` long; places count from the paragraph's start.
    fn line_end(&self, from: usize, width: f64, wraps: bool, anywhere: bool) -> usize {
        let count = self.wide.len();
        let (mut used, mut fitting) = (0.0, from);
        let mut at = from;
        while at < count {
            if at > from && self.breaks[at] == Break::Must {
                return at;
            }
            if self.starts[at] && at > from && (self.breaks[at] == Break::May || anywhere) {
                fitting = at;
            }
            let wide = if self.rich.units[self.units.start + at] == 0x09 {
                self.tab_width(used)
            } else {
                self.wide[at]
            };
            // Spaces may stand beyond the edge; letters may not, but one always goes in.
            if wraps && used + wide > width + FIT && !self.is_space(at) && at > from {
                if fitting > from {
                    return fitting;
                }
                let first = (from + 1..=at).rev().find(|&place| self.starts[place]);
                if let Some(place) = first {
                    return place;
                }
            }
            used += wide;
            at += 1;
        }
        count
    }

    /// How far a tab at `used` goes, for finding the ends of lines.
    fn tab_width(&self, used: f64) -> f64 {
        self.style.next_tab(used).map_or(0.0, |(_, place)| place - used)
    }
}

impl Paragraph {
    /// Alignment and place of the tab after `place`.
    pub(super) fn next_tab(&self, place: f64) -> Option<(isize, f64)> {
        let set = self.tabs.iter().find(|(_, tab)| *tab > place + FIT);
        set.copied()
            .or_else(|| (self.tab_step > 0.0).then(|| (0, ((place / self.tab_step).floor() + 1.0) * self.tab_step)))
    }

    fn align(&self) -> isize {
        match self.alignment {
            NATURAL if self.backward == Some(true) => RIGHT,
            NATURAL => 0,
            alignment => alignment,
        }
    }
}

impl<'a> Setter<'a> {
    /// Sets a paragraph from its letter `from` on.
    fn paragraph(&mut self, units: Range<usize>, from: usize) {
        let count = units.len();
        let setting = Rc::new(Setting::of(self.rich, units));
        let wraps = self.room.width.is_finite() && !self.room.single;
        let mode = self.room.line_break.unwrap_or(setting.style.line_break);
        // A paragraph that is cut or clipped by its own style stays on one line.
        let wraps = wraps && (self.room.line_break.is_some() || mode < CLIP);
        let mut from = from;
        while from < count && !self.full {
            let style = &setting.style;
            let indent = if from == 0 { style.first_indent } else { style.indent };
            let right = match style.tail {
                tail if tail > 0.0 => tail,
                tail => self.room.width + tail,
            };
            if self.room.free.is_some() && wraps {
                from = self.around(&setting, from, (indent, right), mode);
                continue;
            }
            let width = (right - indent).max(0.0);
            let end = setting.line_end(from, width, wraps, mode == CHARACTER_WRAP);
            let cuts = (!wraps && mode > CLIP).then_some((mode, false));
            self.line(&setting, from..end, (indent, width), cuts);
            if self.room.single {
                return;
            }
            from = end;
        }
    }

    /// Sets one line around what stands in its way; returns where the next one starts.
    fn around(&mut self, setting: &Rc<Setting<'a>>, from: usize, (left, right): (f64, f64), mode: isize) -> usize {
        /// How far a line without any room goes down to try again.
        const STEP: f64 = 1.0;
        let start = setting.units.start;
        let count = setting.wide.len();
        let (up, down) = self.reach(start + from..start + from + 1);
        let height = line_height(&setting.style, up + down);
        let before = if from == 0 && !self.laid.lines.is_empty() {
            setting.style.space_before
        } else {
            0.0
        };
        let top = self.next_top;
        if top + before + height > self.room.height + FIT || !(top.is_finite() && height > 0.0) {
            self.cut_last();
            return count;
        }
        let Some(free) = self.room.free else { return count };
        let (mut at, mut lowest) = (from, top);
        for (part_left, part_right) in free(top + before, height, start + from) {
            let (indent, end) = (part_left.max(left), part_right.min(right));
            let ended = at > from && setting.breaks.get(at) == Some(&Break::Must);
            if at >= count || ended || self.full {
                continue;
            }
            let end = setting.line_end(at, end - indent, true, mode == CHARACTER_WRAP);
            self.next_top = top;
            self.line(setting, at..end, (indent, part_right.min(right) - indent), None);
            if let Some(line) = self.laid.lines.last_mut() {
                line.span = (part_left, part_right);
            }
            lowest = lowest.max(self.next_top);
            at = end;
        }
        self.next_top = if at == from { top + STEP } else { lowest };
        at
    }

    /// Adds the line of `part` of a paragraph, whose letters go from `place.0` on in a width of `place.1`.
    fn line(&mut self, setting: &Rc<Setting<'a>>, part: Range<usize>, place: (f64, f64), cuts: Option<Cut>) {
        let (start, count) = (setting.units.start, setting.wide.len());
        let text_end = self.rich.units.len();
        let units = start + part.start..start + part.end;
        let (up, down) = self.reach(units.clone());
        let style = &setting.style;
        let height = line_height(style, up + down);
        let before = if part.start == 0 && !self.laid.lines.is_empty() {
            style.space_before
        } else {
            0.0
        };
        let row_top = self.next_top;
        let too_low = row_top + before + height > self.room.height + FIT;
        if too_low && !self.laid.lines.is_empty() {
            self.cut_last();
            return;
        }
        let ends_text = units.end == text_end;
        self.full = self.room.lines > 0 && self.laid.lines.len() + 1 >= self.room.lines;
        let hides = self.full && !ends_text && !self.room.single;
        let more = start + count < text_end;
        let cuts = cuts.or(self.cutting().filter(|_| hides).map(|mode| (mode, more)));
        // A line that is cut starts from all that is left of its paragraph.
        let (units, shown) = match cuts {
            Some((mode, more)) => {
                let rest = start + part.start..start + count;
                (rest.clone(), cut(&setting.source(), rest, place.1, mode, more))
            }
            None => (units.clone(), vec![Shown::Text(units)]),
        };
        let spacing = if ends_text {
            0.0
        } else {
            style.line_spacing + self.style_gap(units.clone())
        };
        let after = if part.end == count && !ends_text {
            style.space_after
        } else {
            0.0
        };
        let mut line = Line {
            units,
            row: (row_top, before + height + spacing + after),
            top: row_top + before,
            height: height + spacing,
            baseline: row_top + before + height - down,
            left: 0.0,
            width: 0.0,
            pieces: Vec::new(),
            descent: down,
            indent: place.0,
            spacing,
            after: spacing + after,
            span: (0.0, self.room.width),
        };
        let justified = style.align() == JUSTIFIED && part.end < count && cuts.is_none();
        let (indent, width) = place;
        let set = set_pieces(&setting.source(), &shown, (indent, width), justified);
        let seen = set.width - set.hanging;
        let room = if width.is_finite() {
            (width - seen).max(0.0)
        } else {
            0.0
        };
        let shift = match style.align() {
            CENTER => room / 2.0,
            RIGHT => room,
            _ => 0.0,
        };
        // From right to left the first indent is at the right.
        let edge = match setting.backward && self.room.width.is_finite() && self.room.free.is_none() {
            true => self.room.width - indent - width,
            false => indent,
        };
        let hanging = if setting.backward { set.hanging } else { 0.0 };
        line.left = edge + shift;
        // Letters end where the paragraph does, spaces only at the edge of the room.
        line.width = match width.is_finite() {
            true if seen > width => width,
            true => set.width.min((self.room.width - line.left).max(seen)),
            false => set.width,
        };
        line.pieces = set.pieces;
        for piece in &mut line.pieces {
            piece.left += line.left - hanging;
        }
        if let Some(adjust) = self.room.adjust {
            adjust(&mut line);
        }
        self.next_top = line.row.0 + line.row.1;
        self.laid.lines.push(line);
        self.last = Some((setting.clone(), part, place));
    }

    /// How the last line shown is cut when the text goes on, if at all.
    fn cutting(&self) -> Option<isize> {
        let mode = self.room.line_break.filter(|mode| *mode > CLIP);
        mode.or(self.room.cuts_last)
    }

    /// Ends the last line with "…" if the room asks for it, as the next one finds no place.
    fn cut_last(&mut self) {
        if let (Some(mode), Some((setting, part, place))) = (self.cutting(), self.last.take()) {
            self.next_top = self.laid.lines.pop().map_or(0.0, |line| line.row.0);
            let more = setting.units.end < self.rich.units.len();
            self.line(&setting, part, place, Some((mode, more)));
        }
        self.full = true;
    }

    /// The empty line after a last line end, or of an empty text.
    fn empty_line(&mut self) {
        let end = self.rich.units.len();
        let style = self.rich.usual.paragraph.clone();
        let (up, down) = self.reach(end..end);
        let height = line_height(&style, up + down);
        let top = self.next_top;
        let too_many = self.room.lines > 0 && self.laid.lines.len() >= self.room.lines;
        if !self.laid.lines.is_empty() && (too_many || top + height > self.room.height + FIT) {
            return;
        }
        self.laid.ends_empty = true;
        self.laid.lines.push(Line {
            units: end..end,
            row: (top, height),
            top,
            height,
            baseline: top + height - down,
            left: style.first_indent,
            width: 0.0,
            pieces: Vec::new(),
            descent: down,
            indent: style.first_indent,
            spacing: 0.0,
            after: 0.0,
            span: (0.0, self.room.width),
        });
    }

    /// The styles of these letters, each with its part of them; that of the place if there are none.
    fn styles_in(&self, units: &Range<usize>) -> Vec<(&Arc<Style>, Range<usize>)> {
        let runs = self.rich.runs.iter();
        let mut touched: Vec<_> = runs
            .filter(|(range, _)| range.start < units.end && range.end > units.start)
            .map(|(range, style)| (style, range.start.max(units.start)..range.end.min(units.end)))
            .collect();
        if touched.is_empty() {
            touched.push((self.rich.style_at(units.start), 0..0));
        }
        touched
    }

    /// What the text styles of a line add below it when another line follows, as far as its height lacks it.
    fn style_gap(&self, units: Range<usize>) -> f64 {
        let has_gaps = self.room.heights.have_gaps();
        let gaps = self.styles_in(&units).into_iter().map(|(style, _)| {
            let gap = Font::named(&style.font.0, style.font.1).style_gap();
            if has_gaps {
                gap.min(0.0)
            } else {
                gap
            }
        });
        gaps.reduce(f64::max).unwrap_or(0.0)
    }

    /// How far a line's letters may reach above and below what they stand on.
    fn reach(&self, units: Range<usize>) -> (f64, f64) {
        let mut reach: Option<(f64, f64)> = None;
        let mut add = |up: f64, down: f64| {
            let (most_up, most_down) = reach.unwrap_or((up, down));
            reach = Some((most_up.max(up), most_down.max(down)));
        };
        for (style, part) in self.styles_in(&units) {
            if let Some(picture) = &style.picture {
                add(picture.bottom + picture.size.1, -picture.bottom);
                // Room asked for by a Core Text delegate stands for itself; a picture stands among letters.
                if picture.object == 0 {
                    continue;
                }
            }
            let font = Font::named(&style.font.0, style.font.1);
            let gap = if self.room.heights.have_gaps() { font.gap() } else { 0.0 };
            add(font.ascender() + style.lift, font.descender() + gap - style.lift);
            if let Heights::All { gaps } = self.room.heights {
                for (up, down) in helpers_reach(self.rich, part, style, gaps) {
                    add(up + style.lift, down - style.lift);
                }
            }
        }
        reach.unwrap_or_default()
    }
}

/// A line's height as its paragraph wants it.
fn line_height(style: &Paragraph, natural: f64) -> f64 {
    let height = if style.multiple > 0.0 {
        natural * style.multiple
    } else {
        natural
    };
    let height = height.max(style.lowest);
    if style.highest > 0.0 {
        height.min(style.highest)
    } else {
        height
    }
}
