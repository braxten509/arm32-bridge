//! What a key does in a text being edited: letters, deleting, and moving or stretching the selection.
//!
//! Used by `super::delivery`. Uses `screens::typing`, `core_data::string`, `shared` and `apple_objects::runtime`.
//!
//! Text fields and text views do all of it; a program's own view that takes text gets letters and deletions.
//!
//! Main parts, in order: which keys are for text, `handle`, words and lines, deleting, and moving.

use super::delivery::Typed;
use super::modifiers::{ALTERNATE, COMMAND, CONTROL, SHIFT};
use super::usage;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::typing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id};

/// The end of the selection that stays while Shift and an arrow move the other one.
const ANCHOR: &str = "keyAnchor";
/// How far from the left the caret stood when it began to move up or down.
const GOAL: &str = "keyGoal";

/// Whether the key would do something to a text, so that a shortcut without priority does not get it.
pub(super) fn is_for_text(typed: &Typed) -> bool {
    match typed.usage {
        usage::DELETE | usage::FORWARD_DELETE => true,
        usage::LEFT | usage::RIGHT | usage::UP | usage::DOWN => true,
        usage::HOME | usage::END | usage::PAGE_UP | usage::PAGE_DOWN => true,
        usage::ESCAPE => false,
        _ => typed.flags & (COMMAND | CONTROL) == 0 && !typed.characters.is_empty(),
    }
}

/// Does to the text being edited what the key means there; false if it means nothing there.
pub(super) fn handle(view: Id, typed: &Typed) -> bool {
    if !is_for_text(typed) {
        return false;
    }
    let is_kind = |class: &str| runtime::is_kind_of(view, runtime::class_named(class));
    let (field, area) = (is_kind("UITextField"), is_kind("UITextView"));
    match typed.usage {
        usage::RETURN | usage::KEYPAD_ENTER => typing::type_text("\n"),
        usage::TAB if field => return false,
        usage::TAB => typing::type_text("\t"),
        usage::DELETE | usage::FORWARD_DELETE if field || area => delete(view, typed),
        usage::DELETE => typing::type_text("\u{8}"),
        usage::LEFT
        | usage::RIGHT
        | usage::UP
        | usage::DOWN
        | usage::HOME
        | usage::END
        | usage::PAGE_UP
        | usage::PAGE_DOWN => {
            if !(field || area) {
                return false;
            }
            move_caret(view, typed, area);
        }
        usage::FORWARD_DELETE => return false,
        _ => typing::type_text(&typed.characters),
    }
    true
}

// ----- Words and lines -----

fn units_of(view: Id) -> Vec<u16> {
    string::units(runtime::send(view, "text", &[]))
}

fn is_word(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_none_or(|letter| letter.is_alphanumeric() || letter == '_')
}

/// Where the word before `at` begins.
fn word_before(units: &[u16], at: usize) -> usize {
    let words_end = units[..at]
        .iter()
        .rposition(|&unit| is_word(unit))
        .map_or(0, |last| last + 1);
    let start = units[..words_end].iter().rposition(|&unit| !is_word(unit));
    start.map_or(0, |before| before + 1)
}

/// Where the word after `at` ends.
fn word_after(units: &[u16], at: usize) -> usize {
    let begin = units[at..].iter().position(|&unit| is_word(unit));
    let begin = begin.map_or(units.len(), |skipped| at + skipped);
    let end = units[begin..].iter().position(|&unit| !is_word(unit));
    end.map_or(units.len(), |length| begin + length)
}

fn character_before(units: &[u16], at: usize) -> usize {
    match at {
        0 => 0,
        at => string::character_bounds(units, at - 1).0,
    }
}

fn character_after(units: &[u16], at: usize) -> usize {
    match at < units.len() {
        true => string::character_bounds(units, at).1,
        false => units.len(),
    }
}

fn caret_rect(view: Id, offset: usize) -> Rect {
    let selector = runtime::sel("caretRectForPosition:");
    let position = typing::position_at(offset);
    runtime::imp_for(view, selector).map_or_else(Rect::default, |found| {
        // `-caretRectForPosition:` takes a position and answers a rectangle.
        let method: extern "C" fn(Id, runtime::Sel, Id) -> Rect = unsafe { std::mem::transmute(found) };
        method(view, selector, position)
    })
}

fn offset_near(view: Id, point: Point) -> usize {
    let selector = runtime::sel("closestPositionToPoint:");
    let position = runtime::imp_for(view, selector).map_or(0, |found| {
        // `-closestPositionToPoint:` takes a point and answers a position.
        let method: extern "C" fn(Id, runtime::Sel, Point) -> Id = unsafe { std::mem::transmute(found) };
        method(view, selector, point)
    });
    typing::offset_of(position).unwrap_or(0)
}

/// The start or end of the line `at` is in. A field has one line.
fn line_edge(view: Id, area: bool, at: usize, end: bool) -> usize {
    if !area {
        return if end { units_of(view).len() } else { 0 };
    }
    let caret = caret_rect(view, at);
    let across = if end { f64::MAX / 2.0 } else { -1.0 };
    let down = caret.origin.y + caret.size.height / 2.0;
    offset_near(view, Point { x: across, y: down })
}

// ----- Deleting -----

/// Backspace and forward delete; with Option a word goes, with Command everything to the line's edge.
fn delete(view: Id, typed: &Typed) {
    let units = units_of(view);
    let selected = typing::selection(view, &units);
    if selected.is_empty() {
        let at = selected.start;
        let backwards = typed.usage == usage::DELETE;
        let area = runtime::is_kind_of(view, runtime::class_named("UITextView"));
        let to = match (typed.flags & ALTERNATE != 0, typed.flags & COMMAND != 0, backwards) {
            (_, true, _) => line_edge(view, area, at, !backwards),
            (true, false, true) => word_before(&units, at),
            (true, false, false) => word_after(&units, at),
            (false, false, true) => return typing::type_text("\u{8}"),
            (false, false, false) => character_after(&units, at),
        };
        if to == at {
            return;
        }
        typing::store_selection(view, at.min(to)..at.max(to));
    }
    typing::type_text("\u{8}");
}

// ----- Moving -----

fn move_caret(view: Id, typed: &Typed, area: bool) {
    let units = units_of(view);
    let selected = typing::selection(view, &units);
    let stretch = typed.flags & SHIFT != 0;
    let kept = property_get(view, ANCHOR).map(|kept| kept as usize);
    let anchor = match kept {
        Some(anchor) if anchor == selected.start || anchor == selected.end => anchor,
        _ if matches!(typed.usage, usage::LEFT | usage::UP | usage::HOME) => selected.end,
        _ => selected.start,
    };
    let head = if anchor == selected.start {
        selected.end
    } else {
        selected.start
    };
    let (option, command) = (typed.flags & ALTERNATE != 0, typed.flags & COMMAND != 0);
    let vertical = matches!(typed.usage, usage::UP | usage::DOWN | usage::PAGE_UP | usage::PAGE_DOWN);
    if !vertical {
        property_set(view, GOAL, f64::NAN.to_bits());
    }
    let collapses = !stretch && !selected.is_empty() && !option && !command;
    let to = match typed.usage {
        usage::LEFT if collapses => selected.start,
        usage::RIGHT if collapses => selected.end,
        usage::LEFT if command => line_edge(view, area, head, false),
        usage::RIGHT if command => line_edge(view, area, head, true),
        usage::LEFT if option => word_before(&units, head),
        usage::RIGHT if option => word_after(&units, head),
        usage::LEFT => character_before(&units, head),
        usage::RIGHT => character_after(&units, head),
        usage::HOME => line_edge(view, area, head, false),
        usage::END => line_edge(view, area, head, true),
        usage::UP if command => 0,
        usage::DOWN if command => units.len(),
        usage::UP | usage::PAGE_UP if !area => 0,
        usage::DOWN | usage::PAGE_DOWN if !area => units.len(),
        _ => line_away(view, head, typed.usage, units.len()),
    };
    let range = if stretch {
        anchor.min(to)..anchor.max(to)
    } else {
        to..to
    };
    property_set(view, ANCHOR, if stretch { anchor } else { to } as u64);
    typing::store_selection(view, range);
    if area {
        runtime::send(view, "scrollRangeToVisible:", &[to, 0]);
    }
}

/// The place a line or a page above or below, as far from the left as the caret was when this began.
fn line_away(view: Id, from: usize, code: u32, length: usize) -> usize {
    let caret = caret_rect(view, from);
    let goal = property_get(view, GOAL)
        .map(f64::from_bits)
        .filter(|goal| goal.is_finite());
    let goal = goal.unwrap_or(caret.origin.x + caret.size.width / 2.0);
    property_set(view, GOAL, goal.to_bits());
    let page = {
        let bounds: Rect = ask(view, "bounds");
        bounds.size.height
    };
    let down = match code {
        usage::UP => caret.origin.y - 1.0,
        usage::DOWN => caret.origin.y + caret.size.height + 1.0,
        usage::PAGE_UP => caret.origin.y - page,
        _ => caret.origin.y + page,
    };
    let to = offset_near(view, Point { x: goal, y: down });
    let now = caret_rect(view, to);
    // Above the first line and below the last one the caret goes to the text's end.
    if code == usage::UP && now.origin.y >= caret.origin.y {
        return 0;
    }
    if code == usage::DOWN && now.origin.y <= caret.origin.y {
        return length;
    }
    to
}
