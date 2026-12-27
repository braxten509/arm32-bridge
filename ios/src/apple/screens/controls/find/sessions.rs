//! `UIFindSession`, `UITextSearchingFindSession`, `UITextSearchOptions` and the object that collects what is found.
//!
//! Used by `super::{interaction, navigator, searching}`. Uses `core_data::collections`, `shared` and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, `register`, the bare session, a search, moving between results, replacing,
//! and the aggregator.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::collections;
use crate::apple::screens::controls::helpers::object_dealloc;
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

const AT: &str = "highlightedResult";
const QUERY: &str = "searchQuery";
const OPTIONS: &str = "searchOptions";
const AGGREGATOR: &str = "aggregator";
/// The interaction whose bar shows the session's count; not held.
pub(super) const SHOWN_BY: &str = "shownByInteraction";

#[derive(Clone, Copy)]
struct Hit {
    range: Id,
    document: Id,
}

struct SessionState {
    searched_slot: Box<Id>,
    hits: Vec<Hit>,
}

static SESSIONS: Mutex<Option<HashMap<Id, SessionState>>> = Mutex::new(None);
static AGGREGATORS: Mutex<Option<HashMap<Id, Box<Id>>>> = Mutex::new(None);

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
            (
                "replaceAllInstancesOfSearchQuery:withReplacementString:options:",
                nothing,
            ),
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
            (
                "replaceAllInstancesOfSearchQuery:withReplacementString:options:",
                replace_all as usize,
            ),
            ("highlightNextResultInDirection:", highlight_next as usize),
            ("invalidateFoundResults", search_again as usize),
            ("dealloc", session_dealloc as usize),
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
            ("dealloc", aggregator_dealloc as usize),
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

fn release_hits(hits: Vec<Hit>) {
    for hit in hits {
        if hit.range != 0 {
            counted::release(hit.range);
        }
        if hit.document != 0 {
            counted::release(hit.document);
        }
    }
}

fn retain_hits(hits: &[Hit]) -> Vec<Hit> {
    hits.iter()
        .map(|&hit| {
            if hit.range != 0 {
                counted::retain(hit.range);
            }
            if hit.document != 0 {
                counted::retain(hit.document);
            }
            hit
        })
        .collect()
}

fn detach_aggregator(aggregator: Id) {
    if aggregator == 0 {
        return;
    }
    let removed = AGGREGATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&aggregator));
    if let Some(mut slot) = removed {
        counted::store_weak(&mut *slot, 0);
    }
}

fn bind_aggregator(aggregator: Id, session: Id) {
    let mut slot = Box::new(0usize);
    counted::store_weak(&mut *slot, session);
    let old = AGGREGATORS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(aggregator, slot);
    if let Some(mut old_slot) = old {
        counted::store_weak(&mut *old_slot, 0);
    }
}

fn load_searched_retained(session: Id) -> Id {
    let table = SESSIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.as_ref().and_then(|map| map.get(&session)) else {
        return 0;
    };
    counted::load_weak_retained(&*state.searched_slot)
}

extern "C" fn init_with_object(this: Id, _: Sel, object: Id) -> Id {
    let mut slot = Box::new(0usize);
    counted::store_weak(&mut *slot, object);
    let old = SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(
            this,
            SessionState {
                searched_slot: slot,
                hits: Vec::new(),
            },
        );
    if let Some(mut previous) = old {
        counted::store_weak(&mut *previous.searched_slot, 0);
        release_hits(previous.hits);
    }
    property_set(this, AT, NOT_FOUND as u64);
    this
}

extern "C" fn session_dealloc(this: Id, selector: Sel) {
    if let Some(old) = property_get(this, AGGREGATOR).filter(|&old| old != 0) {
        detach_aggregator(old as Id);
    }
    let removed = SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|map| map.remove(&this));
    if let Some(mut state) = removed {
        counted::store_weak(&mut *state.searched_slot, 0);
        release_hits(state.hits);
    }
    object_dealloc(this, selector);
}

extern "C" fn aggregator_dealloc(this: Id, selector: Sel) {
    detach_aggregator(this);
    object_dealloc(this, selector);
}

extern "C" fn searched_object(this: Id, _: Sel) -> Id {
    let object = load_searched_retained(this);
    if object != 0 {
        counted::autorelease(object);
    }
    object
}

fn results(session: Id) -> Vec<Hit> {
    let table = SESSIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    table
        .as_ref()
        .and_then(|map| map.get(&session))
        .map(|state| state.hits.clone())
        .unwrap_or_default()
}

fn keep_results(session: Id, hits: &[Hit]) {
    let mut retained = Some(retain_hits(hits));
    let old = {
        let mut table = SESSIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table
            .as_mut()
            .and_then(|map| map.get_mut(&session))
            .map(|state| std::mem::replace(&mut state.hits, retained.take().unwrap()))
    };
    if let Some(previous) = old {
        release_hits(previous);
    }
    if let Some(unused) = retained {
        release_hits(unused);
    }
}

extern "C" fn result_count(this: Id, _: Sel) -> usize {
    results(this).len()
}

extern "C" fn highlighted(this: Id, _: Sel) -> usize {
    property_get(this, AT).map_or(NOT_FOUND, |at| at as usize)
}

extern "C" fn supports_replacement(this: Id, _: Sel) -> bool {
    let object = load_searched_retained(this);
    if object == 0 {
        return false;
    }
    let supported = runtime::responds(object, "supportsTextReplacement")
        && runtime::send(object, "supportsTextReplacement", &[]) & 0xFF != 0;
    counted::release(object);
    supported
}

/// Asks the searched object to look for `query`; what it finds comes to a new aggregator.
extern "C" fn search(this: Id, _: Sel, query: Id, options: Id) {
    let object = load_searched_retained(this);
    if let Some(old) = property_get(this, AGGREGATOR).filter(|&old| old != 0) {
        detach_aggregator(old as Id);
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
    bind_aggregator(aggregator, this);
    property_set_object(this, AGGREGATOR, aggregator);
    counted::release(aggregator);
    let name = "performTextSearchWithQueryString:usingOptions:resultAggregator:";
    if query == 0 || runtime::send(query, "length", &[]) == 0 {
        show_count(this);
    } else if runtime::responds(object, name) {
        runtime::send(object, name, &[query, options, aggregator]);
    }
    counted::release(object);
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

/// Compares two found hits by document order first, then by range order within the same document.
fn order_hits(object: Id, one: Hit, other: Hit) -> std::cmp::Ordering {
    if one.document != other.document {
        let compare_docs = "compareOrderFromDocument:toDocument:";
        if runtime::responds(object, compare_docs) {
            let result = runtime::send(object, compare_docs, &[one.document, other.document]) as isize;
            if result < 0 {
                return std::cmp::Ordering::Less;
            }
            if result > 0 {
                return std::cmp::Ordering::Greater;
            }
        }
    }
    let name = "compareFoundRange:toRange:inDocument:";
    if runtime::responds(object, name) {
        let result = runtime::send(object, name, &[one.range, other.range, one.document]) as isize;
        if result < 0 {
            return std::cmp::Ordering::Less;
        }
        if result > 0 {
            return std::cmp::Ordering::Greater;
        }
    }
    std::cmp::Ordering::Equal
}

fn decorate(object: Id, hit: Hit, style: usize) {
    let name = "decorateFoundTextRange:inDocument:usingStyle:";
    if runtime::responds(object, name) {
        runtime::send(object, name, &[hit.range, hit.document, style]);
    }
}

fn highlight(session: Id, place: usize) {
    let object = load_searched_retained(session);
    if object == 0 {
        return;
    }
    let hits = results(session);
    let before = highlighted(session, 0);
    if let Some(&old) = hits.get(before) {
        decorate(object, old, FOUND);
    }
    let Some(&hit) = hits.get(place) else {
        counted::release(object);
        return;
    };
    property_set(session, AT, place as u64);
    if runtime::responds(object, "willHighlightFoundTextRange:inDocument:") {
        runtime::send(
            object,
            "willHighlightFoundTextRange:inDocument:",
            &[hit.range, hit.document],
        );
    }
    decorate(object, hit, HIGHLIGHTED);
    if runtime::responds(object, "scrollRangeToVisible:inDocument:") {
        runtime::send(object, "scrollRangeToVisible:inDocument:", &[hit.range, hit.document]);
    }
    show_count(session);
    counted::release(object);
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
fn first_from_selection(session: Id, object: Id) -> usize {
    let selected = match runtime::responds(object, "selectedTextRange") {
        true => runtime::send(object, "selectedTextRange", &[]),
        false => 0,
    };
    if selected == 0 {
        return 0;
    }
    let selected_doc = match runtime::responds(object, "selectedTextSearchDocument") {
        true => runtime::send(object, "selectedTextSearchDocument", &[]),
        false => 0,
    };
    let anchor = Hit {
        range: selected,
        document: selected_doc,
    };
    let behind = |&hit: &Hit| order_hits(object, hit, anchor) != std::cmp::Ordering::Less;
    results(session).iter().position(behind).unwrap_or(0)
}

// ----- Replacing -----

extern "C" fn replace_one(this: Id, selector: Sel, query: Id, replacement: Id, options: Id) {
    let object = load_searched_retained(this);
    if object == 0 {
        return;
    }
    let hit = results(this).get(highlighted(this, 0)).copied();
    let name = "replaceFoundTextInRange:inDocument:withText:";
    let may = "shouldReplaceFoundTextInRange:inDocument:withText:";
    if let Some(hit) = hit.filter(|_| runtime::responds(object, name)) {
        if !runtime::responds(object, may)
            || runtime::send(object, may, &[hit.range, hit.document, replacement]) & 0xFF != 0
        {
            runtime::send(object, name, &[hit.range, hit.document, replacement]);
        }
    }
    counted::release(object);
    search(this, selector, query, options);
}

extern "C" fn replace_all(this: Id, selector: Sel, query: Id, replacement: Id, options: Id) {
    let object = load_searched_retained(this);
    if object == 0 {
        return;
    }
    let name = "replaceAllOccurrencesOfQueryString:usingOptions:withText:";
    if runtime::responds(object, name) {
        runtime::send(object, name, &[query, options, replacement]);
    }
    counted::release(object);
    search(this, selector, query, options);
}

// ----- The aggregator -----

fn load_session_retained(aggregator: Id) -> Id {
    let table = AGGREGATORS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(slot) = table.as_ref().and_then(|map| map.get(&aggregator)) else {
        return 0;
    };
    counted::load_weak_retained(&**slot)
}

extern "C" fn found_range(this: Id, _: Sel, range: Id, _query: Id, document: Id) {
    let session = load_session_retained(this);
    if session == 0 || range == 0 {
        if session != 0 {
            counted::release(session);
        }
        return;
    }
    let mut hits = results(session);
    hits.push(Hit { range, document });
    keep_results(session, &hits);
    counted::release(session);
}

/// Puts what was found in order, marks it, and goes to the first one from the selection on.
extern "C" fn finished(this: Id, _: Sel) {
    let session = load_session_retained(this);
    if session == 0 {
        return;
    }
    let object = load_searched_retained(session);
    if object == 0 {
        counted::release(session);
        return;
    }
    let mut hits = results(session);
    hits.sort_by(|&one, &other| order_hits(object, one, other));
    keep_results(session, &hits);
    for &hit in &hits {
        decorate(object, hit, FOUND);
    }
    let first = first_from_selection(session, object);
    counted::release(object);
    highlight(session, first);
    show_count(session);
    counted::release(session);
}

extern "C" fn invalidate(this: Id, _: Sel) {
    let session = load_session_retained(this);
    if session == 0 {
        return;
    }
    let object = load_searched_retained(session);
    if object != 0 {
        runtime::send(object, "clearAllDecoratedFoundText", &[]);
        counted::release(object);
    }
    keep_results(session, &[]);
    property_set(session, AT, NOT_FOUND as u64);
    show_count(session);
    counted::release(session);
}

extern "C" fn invalidate_range(this: Id, _: Sel, range: Id, document: Id) {
    let session = load_session_retained(this);
    if session == 0 {
        return;
    }
    let object = load_searched_retained(session);
    let mut hits = results(session);
    let Some(place) = hits
        .iter()
        .position(|hit| hit.range == range && (document == 0 || hit.document == document))
    else {
        if object != 0 {
            counted::release(object);
        }
        counted::release(session);
        return;
    };
    let removed = hits.remove(place);
    if object != 0 {
        decorate(object, removed, NORMAL);
        counted::release(object);
    }
    keep_results(session, &hits);
    property_set(session, AT, NOT_FOUND as u64);
    show_count(session);
    counted::release(session);
}

extern "C" fn all_found(this: Id, _: Sel) -> Id {
    let session = load_session_retained(this);
    if session == 0 {
        return counted::autorelease(collections::array_from(&[]));
    }
    let ranges: Vec<Id> = results(session).into_iter().map(|hit| hit.range).collect();
    counted::release(session);
    counted::autorelease(collections::array_from(&ranges))
}
