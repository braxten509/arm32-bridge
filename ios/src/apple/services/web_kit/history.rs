//! A web view's back and forward list, its items, going through them and saving where it was.
//!
//! Used by `super::loading` (which adds an item for each page shown) and `super` for registration.
//! Uses `core_data::{collections, data, string}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, adding and moving, the list's questions, the items and saved state.

use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::object::{changing, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

use super::loading::{self, History, Source};

const ITEMS: &str = "historyItems";
const PLACE: &str = "historyIndex";
/// The first bytes of a saved interaction state.
const STATE_MARK: &str = "gamebridge-web-history 1";

pub(super) fn register() {
    let list = define_class("WKBackForwardList", "NSObject", 8);
    methods(
        list,
        &[
            ("backList", back_list as usize),
            ("forwardList", forward_list as usize),
            ("currentItem", current_item as usize),
            ("backItem", back_item as usize),
            ("forwardItem", forward_item as usize),
            ("itemAtIndex:", item_at_offset as usize),
        ],
    );
    let item = define_class("WKBackForwardListItem", "NSObject", 8);
    methods(
        item,
        &[
            ("URL", item_url as usize),
            ("initialURL", item_initial_url as usize),
            ("title", item_title as usize),
        ],
    );
    methods(
        runtime::class_named("WKWebView"),
        &[
            ("backForwardList", back_forward_list as usize),
            ("canGoBack", can_go_back as usize),
            ("canGoForward", can_go_forward as usize),
            ("goBack", go_back as usize),
            ("goForward", go_forward as usize),
            ("goToBackForwardListItem:", go_to_item as usize),
            ("interactionState", interaction_state as usize),
            ("setInteractionState:", set_interaction_state as usize),
        ],
    );
}

fn items(view: Id) -> Vec<Id> {
    match property_get(view, ITEMS) {
        Some(list) if list != 0 => collections::array_items(list as Id),
        _ => Vec::new(),
    }
}

/// The place of the page shown now; the list is empty before the first one.
fn place(view: Id) -> usize {
    property_get(view, PLACE).unwrap_or(0) as usize
}

fn keep(view: Id, list: &[Id], at: usize) {
    changing(view, "canGoBack", || {
        changing(view, "canGoForward", || {
            property_set_object(view, ITEMS, collections::array_autoreleased(list));
            property_set(view, PLACE, at as u64);
        })
    });
}

/// What an item remembers, so that going back to it shows it again.
pub(super) struct Entry {
    pub request: Id,
    pub title: Id,
    pub initial_url: Id,
    /// What the program gave itself, and its kind; nothing for pages that are asked for again.
    pub content: Option<(Vec<u8>, String)>,
    /// Optional `allowingReadAccessToURL:` path scope kept for `file://` history entries.
    pub file_access_root: Option<String>,
}

/// Puts a page into the list as `change` says.
pub(super) fn record(view: Id, entry: Entry, change: History) {
    let item = super::autoreleased("WKBackForwardListItem");
    let url = runtime::send(entry.request, "URL", &[]);
    property_set_object(item, "itemRequest", entry.request);
    property_set_object(item, "URL", url);
    property_set_object(
        item,
        "initialURL",
        if entry.initial_url == 0 { url } else { entry.initial_url },
    );
    property_set_object(item, "title", entry.title);
    if let Some((bytes, kind)) = entry.content {
        let held = data::make(&bytes);
        property_set_object(item, "itemContent", held);
        runtime::send(held, "release", &[]);
        property_set_object(item, "itemKind", super::text(&kind));
    }
    if let Some(root) = entry.file_access_root {
        property_set_object(item, "itemFileAccessRoot", super::text(&root));
    }
    let mut list = items(view);
    let at = place(view);
    match change {
        History::Push => {
            if !list.is_empty() {
                list.truncate(at + 1);
            }
            list.push(item);
            let last = list.len() - 1;
            keep(view, &list, last);
        }
        History::Replace => {
            if list.is_empty() {
                list.push(item);
            } else {
                let shown = at.min(list.len() - 1);
                list[shown] = item;
            }
            keep(view, &list, at.min(list.len() - 1));
        }
        History::Move(to) => keep(view, &list, to.min(list.len().saturating_sub(1))),
    }
}

/// Gives the item shown now its title.
pub(super) fn name_current(view: Id, title: Id) {
    if let Some(&item) = items(view).get(place(view)) {
        property_set_object(item, "title", title);
    }
}

/// What a page that went to `address` by itself did to the list: a step back or on, or a new place.
pub(super) fn change_for(view: Id, address: &str) -> History {
    let list = items(view);
    let at = place(view);
    let is_at = |to: usize| {
        list.get(to)
            .is_some_and(|&item| super::address_of(item_part(item, "URL")) == address)
    };
    if is_at(at) {
        History::Replace
    } else if at > 0 && is_at(at - 1) {
        History::Move(at - 1)
    } else if is_at(at + 1) {
        History::Move(at + 1)
    } else {
        History::Push
    }
}

/// Follows a page that went somewhere by itself; staying at the same address changes nothing.
pub(super) fn went(view: Id, entry: Entry, change: History) {
    if !matches!(change, History::Replace) {
        record(view, entry, change);
    }
}

/// The request, content source, and file read-access scope of the page shown now, for reloading.
pub(super) fn current_source(view: Id) -> Option<(Id, Source, Option<String>)> {
    let item = *items(view).get(place(view))?;
    Some(source_of(item))
}

/// The `allowingReadAccessToURL:` scope of the currently active history entry, if any.
pub(super) fn current_file_access_root(view: Id) -> Option<String> {
    let item = *items(view).get(place(view))?;
    file_access_root_of(item)
}

fn file_access_root_of(item: Id) -> Option<String> {
    let stored = property_get(item, "itemFileAccessRoot").unwrap_or(0) as Id;
    if stored == 0 {
        return None;
    }
    let root = string::get(stored);
    (!root.is_empty()).then_some(root)
}

fn source_of(item: Id) -> (Id, Source, Option<String>) {
    let request = property_get(item, "itemRequest").unwrap_or(0) as Id;
    let source = match property_get(item, "itemContent") {
        Some(held) if held != 0 => Source::Own {
            bytes: data::bytes(held as Id),
            kind: string::get(property_get(item, "itemKind").unwrap_or(0) as Id),
        },
        _ => Source::Request,
    };
    (request, source, file_access_root_of(item))
}

/// Loads the item `offset` places from the current one, if there is one.
pub(super) fn go_by(view: Id, offset: isize) -> Id {
    let list = items(view);
    let Some(to) = place(view).checked_add_signed(offset).filter(|&to| to < list.len()) else {
        return 0;
    };
    let (request, source, file_access_root) = source_of(list[to]);
    loading::start_from_history(view, request, source, History::Move(to), file_access_root)
}

extern "C" fn can_go_back(this: Id, _: Sel) -> bool {
    !items(this).is_empty() && place(this) > 0
}

extern "C" fn can_go_forward(this: Id, _: Sel) -> bool {
    place(this) + 1 < items(this).len()
}

extern "C" fn go_back(this: Id, _: Sel) -> Id {
    go_by(this, -1)
}

extern "C" fn go_forward(this: Id, _: Sel) -> Id {
    go_by(this, 1)
}

extern "C" fn go_to_item(this: Id, _: Sel, item: Id) -> Id {
    match items(this).iter().position(|&kept| kept == item) {
        Some(to) => go_by(this, to as isize - place(this) as isize),
        None => 0,
    }
}

extern "C" fn back_forward_list(this: Id, _: Sel) -> Id {
    match property_get(this, "backForwardList") {
        Some(list) if list != 0 => list as Id,
        _ => {
            let list = super::autoreleased("WKBackForwardList");
            property_set(list, "listView", this as u64);
            property_set_object(this, "backForwardList", list);
            list
        }
    }
}

fn view_of(list: Id) -> Id {
    property_get(list, "listView").unwrap_or(0) as Id
}

fn item_from_current(list: Id, offset: isize) -> Id {
    let view = view_of(list);
    let all = items(view);
    place(view)
        .checked_add_signed(offset)
        .and_then(|at| all.get(at).copied())
        .unwrap_or(0)
}

extern "C" fn back_list(this: Id, _: Sel) -> Id {
    let view = view_of(this);
    let all = items(view);
    collections::array_autoreleased(&all[..place(view).min(all.len())])
}

extern "C" fn forward_list(this: Id, _: Sel) -> Id {
    let view = view_of(this);
    let all = items(view);
    collections::array_autoreleased(&all[(place(view) + 1).min(all.len())..])
}

extern "C" fn current_item(this: Id, _: Sel) -> Id {
    item_from_current(this, 0)
}

extern "C" fn back_item(this: Id, _: Sel) -> Id {
    item_from_current(this, -1)
}

extern "C" fn forward_item(this: Id, _: Sel) -> Id {
    item_from_current(this, 1)
}

extern "C" fn item_at_offset(this: Id, _: Sel, offset: isize) -> Id {
    item_from_current(this, offset)
}

fn item_part(item: Id, key: &'static str) -> Id {
    property_get(item, key).unwrap_or(0) as Id
}

extern "C" fn item_url(this: Id, _: Sel) -> Id {
    item_part(this, "URL")
}

extern "C" fn item_initial_url(this: Id, _: Sel) -> Id {
    item_part(this, "initialURL")
}

extern "C" fn item_title(this: Id, _: Sel) -> Id {
    item_part(this, "title")
}

/// The addresses of the list and the current place, as bytes a program can save.
extern "C" fn interaction_state(this: Id, _: Sel) -> Id {
    let list = items(this);
    if list.is_empty() {
        return 0;
    }
    let mut lines = vec![STATE_MARK.to_string(), place(this).to_string()];
    for item in list {
        lines.push(super::address_of(item_part(item, "URL")));
    }
    crate::apple::shared::counted::autorelease(data::make(lines.join("\n").as_bytes()))
}

extern "C" fn set_interaction_state(this: Id, _: Sel, state: Id) {
    if state == 0 || !data::is_data(state) {
        return;
    }
    let saved = String::from_utf8_lossy(&data::bytes(state)).into_owned();
    let mut lines = saved.split('\n');
    if lines.next() != Some(STATE_MARK) {
        return;
    }
    let at: usize = lines.next().and_then(|line| line.parse().ok()).unwrap_or(0);
    let mut list = Vec::new();
    for address in lines {
        let url = super::url_of(address);
        if url == 0 {
            continue;
        }
        let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
        let item = super::autoreleased("WKBackForwardListItem");
        property_set_object(item, "itemRequest", request);
        property_set_object(item, "URL", url);
        property_set_object(item, "initialURL", url);
        list.push(item);
    }
    if list.is_empty() {
        return;
    }
    let at = at.min(list.len() - 1);
    keep(this, &list, at);
    go_by(this, 0);
}
