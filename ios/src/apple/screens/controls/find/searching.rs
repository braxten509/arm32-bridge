//! `UITextView`'s `UITextSearching`: looking through its text, marking what is found, and replacing it.
//!
//! Used by `super::{interaction, sessions}` through messages and by `controls::text_kit`, which lays the marks anew.
//! Uses `screens::typing` for positions, `super::super::helpers`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, searching, the marks, replacing, and the find commands.

use std::collections::HashMap;
use std::ops::Range as Units;
use std::sync::Mutex;

use super::super::helpers::{new_view_named, set_frame};
use super::sessions::{FOUND, HIGHLIGHTED, NORMAL};
use crate::apple::core_data::collections;
use crate::apple::core_data::string::{self, Range};
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::get_flag;
use crate::apple::screens::typing;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const ENABLED: &str = "findInteractionEnabled";
const INTERACTION: &str = "findInteraction";
const HOLDER: &str = "foundHolder";
/// `NSCaseInsensitiveSearch`: how a search without options compares.
const ANY_CASE: usize = 1;
/// `NSStringCompareOptions`: a search that goes from the start and regards nothing else.
const ANCHORED_OR_BACKWARD: usize = 4 | 8;
/// `UITextSearchMatchMethodStartsWith` and `…FullWord`
const STARTS_WITH: isize = 1;
const FULL_WORD: isize = 2;
/// The paint behind a found place, and behind the one the search stands at.
const FOUND_PAINT: [f64; 4] = [1.0, 0.85, 0.2, 0.35];
const HIGHLIGHT_PAINT: [f64; 4] = [1.0, 0.75, 0.0, 0.75];

/// The marked places of each text view, with their style.
static MARKS: Mutex<Option<HashMap<Id, Vec<(Units<usize>, usize)>>>> = Mutex::new(None);

fn with_marks<Output>(work: impl FnOnce(&mut HashMap<Id, Vec<(Units<usize>, usize)>>) -> Output) -> Output {
    let mut marks = MARKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(marks.get_or_insert_with(HashMap::new))
}

pub(super) fn register() {
    methods(
        runtime::class_named("UITextView"),
        &[
            ("isFindInteractionEnabled", enabled as usize),
            ("findInteractionEnabled", enabled as usize),
            ("setFindInteractionEnabled:", set_enabled as usize),
            (INTERACTION, interaction as usize),
            (
                "performTextSearchWithQueryString:usingOptions:resultAggregator:",
                search as usize,
            ),
            ("compareFoundRange:toRange:inDocument:", compare as usize),
            ("compareOrderFromDocument:toDocument:", same_document as usize),
            ("decorateFoundTextRange:inDocument:usingStyle:", decorate as usize),
            ("_decorateFoundRange:style:", decorate_range as usize),
            ("clearAllDecoratedFoundText", clear as usize),
            ("_clearAllDecoratedFoundText", clear as usize),
            ("willHighlightFoundTextRange:inDocument:", about_to_highlight as usize),
            ("scrollRangeToVisible:inDocument:", scroll_to as usize),
            ("supportsTextReplacement", supports_replacement as usize),
            (
                "shouldReplaceFoundTextInRange:inDocument:withText:",
                may_replace as usize,
            ),
            ("replaceFoundTextInRange:inDocument:withText:", replace as usize),
            (
                "replaceAllOccurrencesOfQueryString:usingOptions:withText:",
                replace_all as usize,
            ),
            ("find:", find as usize),
            ("findAndReplace:", find_and_replace as usize),
            ("findNext:", find_next as usize),
            ("findPrevious:", find_previous as usize),
            ("useSelectionForFind:", use_selection as usize),
        ],
    );
}

pub(super) fn is_enabled(view: Id) -> bool {
    get_flag(view, ENABLED, false)
}

extern "C" fn enabled(this: Id, _: Sel) -> bool {
    is_enabled(this)
}

extern "C" fn set_enabled(this: Id, _: Sel, on: bool) {
    property_set(this, ENABLED, u64::from(on));
    let interaction = property_get(this, INTERACTION).unwrap_or(0) as Id;
    if !on && interaction != 0 {
        runtime::send(interaction, "dismissFindNavigator", &[]);
        runtime::send(this, "removeInteraction:", &[interaction]);
        property_set_object(this, INTERACTION, 0);
    }
}

/// The view's own find interaction, while searching in it is allowed.
extern "C" fn interaction(this: Id, _: Sel) -> Id {
    if !is_enabled(this) {
        return 0;
    }
    if let Some(known) = property_get(this, INTERACTION).filter(|&known| known != 0) {
        return known as Id;
    }
    let made = runtime::send(runtime::class_named("UIFindInteraction"), "alloc", &[]);
    let made = runtime::send(made, "initWithSessionDelegate:", &[this]);
    property_set_object(this, INTERACTION, made);
    runtime::send(this, "addInteraction:", &[made]);
    counted::release(made);
    made
}

// ----- Searching -----

fn units_of(view: Id) -> Vec<u16> {
    string::units(runtime::send(view, "text", &[]))
}

/// A `UITextRange` of the view over these units.
fn text_range(view: Id, units: Units<usize>) -> Id {
    let (start, end) = (typing::position_at(units.start), typing::position_at(units.end));
    runtime::send(view, "textRangeFromPosition:toPosition:", &[start, end])
}

fn is_combining_mark(character: char) -> bool {
    matches!(
        character as u32,
        0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0900..=0x0903
            | 0x093A..=0x094F
            | 0x0951..=0x0957
            | 0x0962..=0x0963
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn is_word_char(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || is_combining_mark(character)
}

fn char_before(units: &[u16], at: usize) -> Option<char> {
    if at == 0 || at > units.len() {
        return None;
    }
    let last = units[at - 1];
    if (0xDC00..=0xDFFF).contains(&last) && at >= 2 && (0xD800..=0xDBFF).contains(&units[at - 2]) {
        char::decode_utf16([units[at - 2], last]).next()?.ok()
    } else {
        char::from_u32(u32::from(last))
    }
}

fn char_at(units: &[u16], at: usize) -> Option<char> {
    let first = *units.get(at)?;
    if (0xD800..=0xDBFF).contains(&first) {
        if let Some(&second) = units.get(at + 1).filter(|&&unit| (0xDC00..=0xDFFF).contains(&unit)) {
            return char::decode_utf16([first, second]).next()?.ok();
        }
    }
    char::from_u32(u32::from(first))
}

fn is_word_before(units: &[u16], at: usize) -> bool {
    char_before(units, at).is_some_and(is_word_char)
}

fn is_word_at(units: &[u16], at: usize) -> bool {
    char_at(units, at).is_some_and(is_word_char)
}

/// Every place of `query` in the view's text that the options accept.
fn places(view: Id, query: Id, options: Id) -> Vec<Units<usize>> {
    let text = runtime::send(view, "text", &[]);
    let units = units_of(view);
    let (compare, words) = match options {
        0 => (ANY_CASE, 0),
        options => (
            runtime::send(options, "stringCompareOptions", &[]) & !ANCHORED_OR_BACKWARD,
            runtime::send(options, "wordMatchMethod", &[]) as isize,
        ),
    };
    let selector = runtime::sel("rangeOfString:options:range:");
    let Some(found) = runtime::imp_for(text, selector) else {
        return Vec::new();
    };
    // `-rangeOfString:options:range:` takes a range and answers one.
    let look: extern "C" fn(Id, Sel, Id, usize, Range) -> Range = unsafe { std::mem::transmute(found) };
    let mut places = Vec::new();
    let mut from = 0;
    while from < units.len() {
        let rest = Range {
            location: from,
            length: units.len() - from,
        };
        let hit = look(text, selector, query, compare, rest);
        if hit.location >= units.len() || hit.length == 0 {
            break;
        }
        let end = hit.location + hit.length;
        let begins = hit.location == 0 || !is_word_before(&units, hit.location);
        let ends = !is_word_at(&units, end);
        let fits = match words {
            STARTS_WITH => begins,
            FULL_WORD => begins && ends,
            _ => true,
        };
        if fits {
            places.push(hit.location..end);
        }
        from = end.max(from + 1);
    }
    places
}

extern "C" fn search(this: Id, _: Sel, query: Id, options: Id, aggregator: Id) {
    if query != 0 {
        for place in places(this, query, options) {
            let range = text_range(this, place);
            let told = [range, query, 0];
            runtime::send(aggregator, "foundRange:forSearchString:inDocument:", &told);
        }
    }
    runtime::send(aggregator, "finishedSearching", &[]);
}

extern "C" fn compare(this: Id, _: Sel, one: Id, other: Id, _document: Id) -> isize {
    let start = |range: Id| typing::range_of(this, range).map_or(0, |units| units.start);
    start(one).cmp(&start(other)) as isize
}

/// A text view has one document.
extern "C" fn same_document(_: Id, _: Sel, _one: Id, _other: Id) -> isize {
    0
}

// ----- The marks -----

extern "C" fn decorate(this: Id, _: Sel, range: Id, _document: Id, style: usize) {
    decorate_range(this, 0, range, style);
}

extern "C" fn decorate_range(this: Id, _: Sel, range: Id, style: usize) {
    let Some(units) = typing::range_of(this, range) else {
        return;
    };
    with_marks(|marks| {
        let list = marks.entry(this).or_default();
        list.retain(|(known, _)| *known != units);
        if style != NORMAL {
            list.push((units, style));
        }
    });
    redraw(this);
}

extern "C" fn clear(this: Id, _: Sel) {
    with_marks(|marks| marks.remove(&this));
    redraw(this);
}

/// Forgets the marks of a view that ends.
pub(crate) fn forget(view: Id) {
    with_marks(|marks| marks.remove(&view));
}

/// Lays the paint behind the marked places where the text is now.
pub(crate) fn redraw(view: Id) {
    let marks = with_marks(|marks| marks.get(&view).cloned()).unwrap_or_default();
    let mut holder = property_get(view, HOLDER).unwrap_or(0) as Id;
    if holder == 0 {
        if marks.is_empty() {
            return;
        }
        holder = new_view_named("UIView", Rect::default());
        runtime::send(holder, "setUserInteractionEnabled:", &[0]);
        property_set_object(view, HOLDER, holder);
        runtime::send(view, "insertSubview:atIndex:", &[holder, 0]);
        counted::release(holder);
    }
    let old = runtime::send(holder, "subviews", &[]);
    for mark in collections::array_items(old) {
        runtime::send(mark, "removeFromSuperview", &[]);
    }
    for (units, style) in marks {
        let paint = match style {
            HIGHLIGHTED => HIGHLIGHT_PAINT,
            FOUND => FOUND_PAINT,
            _ => continue,
        };
        let boxes = runtime::send(view, "selectionRectsForRange:", &[text_range(view, units)]);
        for one in collections::array_items(boxes) {
            let frame: Rect = ask(one, "rect");
            let mark = new_view_named("UIView", Rect::default());
            set_frame(mark, frame);
            let color = crate::apple::screens::controls::color_of(paint);
            runtime::send(mark, "setBackgroundColor:", &[color]);
            runtime::send(holder, "addSubview:", &[mark]);
            counted::release(mark);
        }
    }
}

extern "C" fn about_to_highlight(_: Id, _: Sel, _range: Id, _document: Id) {}

extern "C" fn scroll_to(this: Id, _: Sel, range: Id, _document: Id) {
    if let Some(units) = typing::range_of(this, range) {
        runtime::send(this, "scrollRangeToVisible:", &[units.start, units.len()]);
    }
}

// ----- Replacing -----

extern "C" fn supports_replacement(this: Id, _: Sel) -> bool {
    get_flag(this, "editable", true)
}

extern "C" fn may_replace(this: Id, selector: Sel, _range: Id, _document: Id, _text: Id) -> bool {
    supports_replacement(this, selector)
}

extern "C" fn replace(this: Id, selector: Sel, range: Id, _document: Id, replacement: Id) {
    if supports_replacement(this, selector) && replacement != 0 {
        runtime::send(this, "replaceRange:withText:", &[range, replacement]);
    }
}

extern "C" fn replace_all(this: Id, selector: Sel, query: Id, options: Id, replacement: Id) {
    if !supports_replacement(this, selector) || query == 0 || replacement == 0 {
        return;
    }
    // From the end, so that the places not yet replaced stay where they are.
    for place in places(this, query, options).into_iter().rev() {
        let range = text_range(this, place);
        runtime::send(this, "replaceRange:withText:", &[range, replacement]);
    }
}

// ----- The find commands -----

fn present(view: Id, with_replace: bool) {
    let interaction = interaction(view, 0);
    if interaction != 0 {
        let show = [usize::from(with_replace)];
        runtime::send(interaction, "presentFindNavigatorShowingReplace:", &show);
    }
}

extern "C" fn find(this: Id, _: Sel, _sender: Id) {
    present(this, false);
}

extern "C" fn find_and_replace(this: Id, _: Sel, _sender: Id) {
    present(this, true);
}

fn step(view: Id, name: &str) {
    let interaction = interaction(view, 0);
    if interaction == 0 {
        return;
    }
    if runtime::send(interaction, "isFindNavigatorVisible", &[]) & 0xFF == 0 {
        present(view, false);
    } else {
        runtime::send(interaction, name, &[]);
    }
}

extern "C" fn find_next(this: Id, _: Sel, _sender: Id) {
    step(this, "findNext");
}

extern "C" fn find_previous(this: Id, _: Sel, _sender: Id) {
    step(this, "findPrevious");
}

extern "C" fn use_selection(this: Id, _: Sel, _sender: Id) {
    let interaction = interaction(this, 0);
    let units = units_of(this);
    let selected = typing::selection(this, &units);
    if interaction != 0 && !selected.is_empty() {
        let text = string::hand_out(&String::from_utf16_lossy(&units[selected]));
        runtime::send(interaction, "setSearchText:", &[text]);
    }
}
