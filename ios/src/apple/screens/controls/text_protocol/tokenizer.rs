//! `UITextInputStringTokenizer`: where characters, words, sentences, lines and paragraphs start and end.
//!
//! Used by `super::register`. Reads any `UITextInput`, a program's own too, through the protocol's methods. Uses
//! `core_data::string` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, reading the input, the units of each size, and the four questions.

use std::ops::Range;

use crate::apple::core_data::string;
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UITextGranularity`
const CHARACTER: isize = 0;
const WORD: isize = 1;
const SENTENCE: isize = 2;
const PARAGRAPH: isize = 3;
const LINE: isize = 4;

pub(super) fn register() {
    let class = define_class("UITextInputStringTokenizer", "NSObject", 8);
    methods(
        class,
        &[
            ("initWithTextInput:", init as usize),
            (
                "rangeEnclosingPosition:withGranularity:inDirection:",
                enclosing as usize,
            ),
            ("isPosition:atBoundary:inDirection:", at_boundary as usize),
            ("positionFromPosition:toBoundary:inDirection:", to_boundary as usize),
            ("isPosition:withinTextUnit:inDirection:", within as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, input: Id) -> Id {
    property_set(this, "textInput", input as u64);
    this
}

// ----- Reading the input -----

/// The input's text, with how to speak of places in it.
struct Read {
    input: Id,
    start: Id,
    units: Vec<u16>,
}

impl Read {
    fn of(tokenizer: Id) -> Option<Read> {
        let input = property_get(tokenizer, "textInput")? as Id;
        if input == 0 {
            return None;
        }
        let start = runtime::send(input, "beginningOfDocument", &[]);
        let end = runtime::send(input, "endOfDocument", &[]);
        let range = runtime::send(input, "textRangeFromPosition:toPosition:", &[start, end]);
        let text = runtime::send(input, "textInRange:", &[range]);
        let units = match text {
            0 => Vec::new(),
            text => string::units(text).to_vec(),
        };
        Some(Read { input, start, units })
    }

    fn offset(&self, position: Id) -> usize {
        let parts = [self.start, position];
        let offset = runtime::send(self.input, "offsetFromPosition:toPosition:", &parts) as isize;
        offset.clamp(0, self.units.len() as isize) as usize
    }

    fn position(&self, offset: usize) -> Id {
        runtime::send(self.input, "positionFromPosition:offset:", &[self.start, offset])
    }

    /// The top of the caret before `offset`, if the input says where its carets are.
    fn caret_top(&self, offset: usize) -> Option<f64> {
        let selector = runtime::sel("caretRectForPosition:");
        let found = runtime::imp_for(self.input, selector)?;
        // `-caretRectForPosition:` takes a position and answers a box.
        let ask: extern "C" fn(Id, Sel, Id) -> Rect = unsafe { std::mem::transmute(found) };
        Some(ask(self.input, selector, self.position(offset)).origin.y)
    }

    fn units_of(&self, granularity: isize) -> Vec<Range<usize>> {
        match granularity {
            CHARACTER => characters(&self.units),
            WORD => words(&self.units),
            SENTENCE => sentences(&self.units),
            PARAGRAPH => paragraphs(&self.units),
            LINE => self.lines(),
            _ => std::iter::once(0..self.units.len()).collect(),
        }
    }

    /// The lines as they are laid out: runs of places whose carets are level.
    fn lines(&self) -> Vec<Range<usize>> {
        if self.caret_top(0).is_none() {
            return paragraphs(&self.units);
        }
        let mut lines = Vec::new();
        let (mut begun, mut level) = (0, self.caret_top(0));
        for offset in 1..=self.units.len() {
            let top = self.caret_top(offset);
            if top.zip(level).is_some_and(|(top, level)| (top - level).abs() >= 1.0) {
                lines.push(begun..offset);
                (begun, level) = (offset, top);
            }
        }
        lines.push(begun..self.units.len());
        lines
    }
}

// ----- The units of each size -----

/// Each letter with the units it takes.
fn letters(units: &[u16]) -> Vec<(Range<usize>, char)> {
    let mut at = 0;
    char::decode_utf16(units.iter().copied())
        .map(|letter| {
            let letter = letter.unwrap_or('\u{FFFD}');
            let start = at;
            at += letter.len_utf16();
            (start..at, letter)
        })
        .collect()
}

fn characters(units: &[u16]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < units.len() {
        let end = string::character_bounds(units, at).1.max(at + 1);
        found.push(at..end);
        at = end;
    }
    found
}

fn words(units: &[u16]) -> Vec<Range<usize>> {
    let letters = letters(units);
    let is_word = |at: usize| letters.get(at).is_some_and(|(_, letter)| letter.is_alphanumeric());
    let mut found: Vec<Range<usize>> = Vec::new();
    let mut begun = None;
    for (at, (place, letter)) in letters.iter().enumerate() {
        // An apostrophe between two letters belongs to the word.
        let joins = matches!(letter, '\'' | '’' | '_') && begun.is_some() && is_word(at + 1);
        if is_word(at) || joins {
            begun.get_or_insert(place.start);
        } else if let Some(start) = begun.take() {
            found.push(start..place.start);
        }
    }
    found.extend(begun.map(|start| start..units.len()));
    found
}

fn is_break(letter: char) -> bool {
    matches!(letter, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// Each sentence takes the spaces after it.
fn sentences(units: &[u16]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = 0;
    let mut ended = false;
    let mut spaced = false;
    for (place, letter) in letters(units) {
        if ended && spaced && !letter.is_whitespace() {
            found.push(start..place.start);
            (start, ended, spaced) = (place.start, false, false);
        }
        if is_break(letter) {
            (ended, spaced) = (true, true);
        } else if matches!(letter, '.' | '!' | '?' | '\u{3002}') {
            ended = true;
        } else if ended && letter.is_whitespace() {
            spaced = true;
        } else if !spaced && letter.is_alphanumeric() {
            ended = false;
        }
    }
    if start < units.len() {
        found.push(start..units.len());
    }
    found
}

fn paragraphs(units: &[u16]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut start = 0;
    for (place, letter) in letters(units) {
        if is_break(letter) {
            found.push(start..place.start);
            start = place.end;
        }
    }
    found.push(start..units.len());
    found
}

// ----- The four questions -----

/// Whether a direction goes back through the text: `UITextDirection`.
fn is_backward(direction: isize) -> bool {
    matches!(direction, 1 | 3 | 4)
}

fn holds(unit: &Range<usize>, offset: usize, direction: isize) -> bool {
    match is_backward(direction) {
        true => offset > unit.start && offset <= unit.end,
        false => offset >= unit.start && offset < unit.end,
    }
}

extern "C" fn enclosing(this: Id, _: Sel, position: Id, granularity: isize, direction: isize) -> Id {
    let Some(read) = Read::of(this) else {
        return 0;
    };
    let offset = read.offset(position);
    let found = read.units_of(granularity);
    let Some(unit) = found.iter().find(|unit| holds(unit, offset, direction)) else {
        return 0;
    };
    let ends = [read.position(unit.start), read.position(unit.end)];
    runtime::send(read.input, "textRangeFromPosition:toPosition:", &ends)
}

extern "C" fn at_boundary(this: Id, _: Sel, position: Id, granularity: isize, direction: isize) -> bool {
    Read::of(this).is_some_and(|read| {
        let offset = read.offset(position);
        read.units_of(granularity).iter().any(|unit| {
            offset
                == match is_backward(direction) {
                    true => unit.start,
                    false => unit.end,
                }
        })
    })
}

extern "C" fn to_boundary(this: Id, _: Sel, position: Id, granularity: isize, direction: isize) -> Id {
    let Some(read) = Read::of(this) else {
        return 0;
    };
    let offset = read.offset(position);
    let units = read.units_of(granularity);
    let found = match is_backward(direction) {
        true => units
            .iter()
            .map(|unit| unit.start)
            .filter(|&start| start < offset)
            .max(),
        false => units.iter().map(|unit| unit.end).filter(|&end| end > offset).min(),
    };
    found.map_or(0, |offset| read.position(offset))
}

extern "C" fn within(this: Id, _: Sel, position: Id, granularity: isize, direction: isize) -> bool {
    Read::of(this).is_some_and(|read| {
        let offset = read.offset(position);
        read.units_of(granularity)
            .iter()
            .any(|unit| holds(unit, offset, direction))
    })
}
