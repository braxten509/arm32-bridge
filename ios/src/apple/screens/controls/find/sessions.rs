//! `UIFindSession`, `UITextSearchingFindSession`, `UITextSearchOptions` and the object that collects what is found.
//!
//! Used by `super::{interaction, navigator, searching}`. Uses `core_data::collections`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, the bare session, a search, moving between results, replacing,
//! and the aggregator.

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Whole;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSNotFound`
pub(super) const NOT_FOUND: usize = isize::MAX as usize;
/// `UITextSearchFoundTextStyle`
pub(super) const NORMAL: usize = 0;
pub(super) const FOUND: usize = 1;
pub(super) const HIGHLIGHTED: usize = 2;
/// `UITextStorageDirectionBackward`
pub(super) const BACKWARD: usize = 1;

const RESULTS: &str = "foundRanges";
const AT: &str = "highlightedResult";
const QUERY: &str = "searchQuery";
const OPTIONS: &str = "searchOptions";
const SEARCHED: &str = "searchableObject";
const AGGREGATOR: &str = "aggregator";
const SESSION: &str = "session";
/// The interaction whose bar shows the session's count; not held.
pub(super) const SHOWN_BY: &str = "shownByInteraction";

const CLASSES: &[Described] = &[Described {
    name: "UITextSearchOptions",
    properties: &[("wordMatchMethod", Whole(0)), ("stringCompareOptions", Whole(0))],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let session = define_class("UIFindSession", "NSObject", 8);
    let nothing = stubs::return_nothing as usize;
    methods(
        session,
        &[
            ("resultCount", no_results as usize),
            ("highlightedResultIndex", not_found as usize),
            ("searchResultDisplayStyle", display_style as usize),
            ("setSearchResultDisplayStyle:", set_display_style as usize),
            ("supportsReplacement", stubs::return_false as usize),
            ("performSearchWithQuery:options:", nothing),
            (
                "performSingleReplacementWithSearchQuery:replacementString:options:",
                nothing,
            ),
            ("replaceAllInstancesWithSearchQuery:replacementString:options:", nothing),
            ("highlightNextResultInDirection:", nothing),
            ("invalidateFoundResults", nothing),
        ],
    );
    let searching = define_class("UITextSearchingFindSession", "UIFindSession", 8);
    methods(
        searching,
        &[
            ("initWithSearchableObject:", init_with_object as usize),
            ("searchableObject", searched_object as usize),
            ("resultCount", result_count as usize),
            ("highlightedResultIndex", highlighted as usize),
            ("supportsReplacement", supports_replacement as usize),
            ("performSearchWithQuery:options:", search as usize),
            (
                "performSingleReplacementWithSearchQuery:replacementString:options:",
                replace_one as usize,
            ),
            (
                "replaceAllInstancesWithSearchQuery:replacementString:options:",
                replace_all as usize,
            ),
            ("highlightNextResultInDirection:", highlight_next as usize),
            ("invalidateFoundResults", search_again as usize),
        ],
    );
    let aggregator = define_class("UITextSearchAggregator", "NSObject", 8);
    methods(
        aggregator,
        &[
            ("foundRange:forSearchString:inDocument:", found_range as usize),
            ("finishedSearching", finished as usize),
            ("invalidate", invalidate as usize),
            ("invalidateFoundRange:inDocument:", invalidate_range as usize),
            ("allFoundRanges", all_found as usize),
        ],
    );
}

extern "C" fn no_results(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn not_found(_: Id, _: Sel) -> usize {
    NOT_FOUND
}

extern "C" fn display_style(this: Id, _: Sel) -> isize {
    property_get(this, "displayStyle").unwrap_or(0) as isize
}

extern "C" fn set_display_style(this: Id, _: Sel, style: isize) {
    property_set(this, "displayStyle", style as u64);
}

// ----- A search -----

extern "C" fn init_with_object(this: Id, _: Sel, object: Id) -> Id {
    property_set(this, SEARCHED, object as u64);
    property_set(this, AT, NOT_FOUND as u64);
    this
}

extern "C" fn searched_object(this: Id, _: Sel) -> Id {
    property_get(this, SEARCHED).unwrap_or(0) as Id
}

fn results(session: Id) -> Vec<Id> {
    match property_get(session, RESULTS) {
        Some(list) if list != 0 => collections::array_items(list as Id),
        _ => Vec::new(),
    }
}

fn keep_results(session: Id, ranges: &[Id]) {
    let list = collections::array_from(ranges);
    property_set_object(session, RESULTS, list);
    counted::release(list);
}

extern "C" fn result_count(this: Id, _: Sel) -> usize {
    results(this).len()
}

extern "C" fn highlighted(this: Id, _: Sel) -> usize {
    property_get(this, AT).map_or(NOT_FOUND, |at| at as usize)
}

extern "C" fn supports_replacement(this: Id, selector: Sel) -> bool {
    let object = searched_object(this, selector);
    runtime::responds(object, "supportsTextReplacement")
        && runtime::send(object, "supportsTextReplacement", &[]) & 0xFF != 0
}

/// Asks the searched object to look for `query`; what it finds comes to a new aggregator.
extern "C" fn search(this: Id, selector: Sel, query: Id, options: Id) {
    let object = searched_object(this, selector);
    if let Some(old) = property_get(this, AGGREGATOR).filter(|&old| old != 0) {
        property_set(old as Id, SESSION, 0);
    }
    property_set_object(this, QUERY, query);
    property_set_object(this, OPTIONS, options);
    property_set(this, AT, NOT_FOUND as u64);
    keep_results(this, &[]);
    if object == 0 {
        return;
    }
    runtime::send(object, "clearAllDecoratedFoundText", &[]);
    let aggregator = runtime::alloc_instance(runtime::class_named("UITextSearchAggregator"));
    property_set(aggregator, SESSION, this as u64);
    property_set_object(this, AGGREGATOR, aggregator);
    counted::release(aggregator);
    let name = "performTextSearchWithQueryString:options:resultAggregator:";
    if query == 0 || runtime::send(query, "length", &[]) == 0 {
        show_count(this);
    } else if runtime::responds(object, name) {
        runtime::send(object, name, &[query, options, aggregator]);
    }
}

extern "C" fn search_again(this: Id, selector: Sel) {
    let query = property_get(this, QUERY).unwrap_or(0) as Id;
    let options = property_get(this, OPTIONS).unwrap_or(0) as Id;
    if query != 0 {
        counted::retain(query);
        counted::retain(options);
        search(this, selector, query, options);
        counted::release(options);
        counted::release(query);
    }
}

fn show_count(session: Id) {
    let interaction = property_get(session, SHOWN_BY).unwrap_or(0) as Id;
    if interaction != 0 {
        runtime::send(interaction, "updateResultCount", &[]);
    }
}

// ----- Moving between results -----

/// `NSOrderedAscending` is -1.
fn comes_before(object: Id, one: Id, other: Id) -> bool {
    let name = "compareFoundRange:toRange:inDocument:";
    runtime::responds(object, name) && runtime::send(object, name, &[one, other, 0]) as isize == -1
}

fn decorate(object: Id, range: Id, style: usize) {
    let name = "decorateFoundTextRange:inDocument:usingStyle:";
    if runtime::responds(object, name) {
        runtime::send(object, name, &[range, 0, style]);
    }
}

fn highlight(session: Id, place: usize) {
    let object = property_get(session, SEARCHED).unwrap_or(0) as Id;
    let ranges = results(session);
    let before = highlighted(session, 0);
    if let Some(&old) = ranges.get(before) {
        decorate(object, old, FOUND);
    }
    let Some(&range) = ranges.get(place) else {
        return;
    };
    property_set(session, AT, place as u64);
    if runtime::responds(object, "willHighlightFoundTextRange:inDocument:") {
        runtime::send(object, "willHighlightFoundTextRange:inDocument:", &[range, 0]);
    }
    decorate(object, range, HIGHLIGHTED);
    if runtime::responds(object, "scrollRangeToVisible:inDocument:") {
        runtime::send(object, "scrollRangeToVisible:inDocument:", &[range, 0]);
    }
    show_count(session);
}

extern "C" fn highlight_next(this: Id, _: Sel, direction: usize) {
    let count = results(this).len();
    if count == 0 {
        return;
    }
    let now = highlighted(this, 0);
    let next = match (now < count, direction == BACKWARD) {
        (false, false) => 0,
        (false, true) => count - 1,
        (true, false) => (now + 1) % count,
        (true, true) => (now + count - 1) % count,
    };
    highlight(this, next);
}

/// The first result at or behind what is selected in the searched object.
fn first_from_selection(session: Id) -> usize {
    let object = property_get(session, SEARCHED).unwrap_or(0) as Id;
    let selected = match runtime::responds(object, "selectedTextRange") {
        true => runtime::send(object, "selectedTextRange", &[]),
        false => 0,
    };
    if selected == 0 {
        return 0;
    }
    let behind = |&range: &Id| !comes_before(object, range, selected);
    results(session).iter().position(behind).unwrap_or(0)
}

// ----- Replacing -----

extern "C" fn replace_one(this: Id, selector: Sel, query: Id, replacement: Id, options: Id) {
    let object = searched_object(this, selector);
    let range = results(this).get(highlighted(this, 0)).copied();
    let name = "replaceFoundTextInRange:inDocument:withText:";
    let may = "shouldReplaceFoundTextInRange:inDocument:withText:";
    if let Some(range) = range.filter(|_| runtime::responds(object, name)) {
        if !runtime::responds(object, may) || runtime::send(object, may, &[range, 0, replacement]) & 0xFF != 0 {
            runtime::send(object, name, &[range, 0, replacement]);
        }
    }
    search(this, selector, query, options);
}

extern "C" fn replace_all(this: Id, selector: Sel, query: Id, replacement: Id, options: Id) {
    let object = searched_object(this, selector);
    let name = "replaceAllOccurrencesOfQueryString:usingOptions:withText:";
    if runtime::responds(object, name) {
        runtime::send(object, name, &[query, options, replacement]);
    }
    search(this, selector, query, options);
}

// ----- The aggregator -----

fn session_of(aggregator: Id) -> Id {
    property_get(aggregator, SESSION).unwrap_or(0) as Id
}

extern "C" fn found_range(this: Id, _: Sel, range: Id, _query: Id, _document: Id) {
    let session = session_of(this);
    if session == 0 || range == 0 {
        return;
    }
    let mut ranges = results(session);
    ranges.push(range);
    keep_results(session, &ranges);
}

/// Puts what was found in order, marks it, and goes to the first one from the selection on.
extern "C" fn finished(this: Id, _: Sel) {
    let session = session_of(this);
    if session == 0 {
        return;
    }
    let object = property_get(session, SEARCHED).unwrap_or(0) as Id;
    let ranges = collections::merge_sort(
        results(session),
        &mut |one, other| match comes_before(object, one, other) {
            true => std::cmp::Ordering::Less,
            false if comes_before(object, other, one) => std::cmp::Ordering::Greater,
            false => std::cmp::Ordering::Equal,
        },
    );
    keep_results(session, &ranges);
    for &range in &ranges {
        decorate(object, range, FOUND);
    }
    highlight(session, first_from_selection(session));
    show_count(session);
}

extern "C" fn invalidate(this: Id, _: Sel) {
    let session = session_of(this);
    if session == 0 {
        return;
    }
    let object = property_get(session, SEARCHED).unwrap_or(0) as Id;
    if object != 0 {
        runtime::send(object, "clearAllDecoratedFoundText", &[]);
    }
    keep_results(session, &[]);
    property_set(session, AT, NOT_FOUND as u64);
    show_count(session);
}

extern "C" fn invalidate_range(this: Id, _: Sel, range: Id, _document: Id) {
    let session = session_of(this);
    if session == 0 {
        return;
    }
    let object = property_get(session, SEARCHED).unwrap_or(0) as Id;
    let mut ranges = results(session);
    let Some(place) = ranges.iter().position(|&one| one == range) else {
        return;
    };
    decorate(object, range, NORMAL);
    ranges.remove(place);
    keep_results(session, &ranges);
    property_set(session, AT, NOT_FOUND as u64);
    show_count(session);
}

extern "C" fn all_found(this: Id, _: Sel) -> Id {
    counted::autorelease(collections::array_from(&results(session_of(this))))
}
