//! PDFKit `PDFView` and `PDFThumbnailView` UIView subclasses.
//!
//! Used by `super::register`. Implements display modes, scale factor and zoom bounds, page
//! navigation, back/forward destination history, selection, coordinate conversion between view
//! and page space, area-of-interest hit testing, notifications, and thumbnail view properties.
//!
//! Uses `super::{document, page}`, `crate::apple::core_data::{collections, string}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{counted, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: view state table, `register`, notification helper, `PDFView` methods,
//! and `PDFThumbnailView` methods.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::outline_actions::destination_init;
use super::page::page_bounds_for_box;
use crate::apple::core_data::string;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const INSTANCE_SIZE: usize = 8;
pub(super) const DEFAULT_MIN_SCALE: f64 = 0.25;
pub(super) const DEFAULT_MAX_SCALE: f64 = 4.0;

pub(super) struct ViewRecord {
    document: Id,
    current_page_index: usize,
    history: Vec<usize>,
    history_cursor: usize,
    pub(super) display_mode: isize,
    pub(super) display_direction: isize,
    pub(super) display_box: i32,
    pub(super) displays_as_book: bool,
    pub(super) displays_page_breaks: bool,
    pub(super) auto_scales: bool,
    pub(super) scale_factor: f64,
    pub(super) min_scale: f64,
    pub(super) max_scale: f64,
    pub(super) selection: Id,
    pub(super) delegate: Id,
    pub(super) markup_mode: bool,
}

impl Default for ViewRecord {
    fn default() -> Self {
        Self {
            document: 0,
            current_page_index: 0,
            history: Vec::new(),
            history_cursor: 0,
            display_mode: 1,
            display_direction: 0,
            display_box: 1,
            displays_as_book: false,
            displays_page_breaks: true,
            auto_scales: false,
            scale_factor: 1.0,
            min_scale: DEFAULT_MIN_SCALE,
            max_scale: DEFAULT_MAX_SCALE,
            selection: 0,
            delegate: 0,
            markup_mode: false,
        }
    }
}

impl Drop for ViewRecord {
    fn drop(&mut self) {
        counted::release(self.document);
        counted::release(self.selection);
    }
}

pub(super) fn views() -> &'static Mutex<HashMap<Id, ViewRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ViewRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_view(object: Id) {
    let removed = views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
}

/// Registers `PDFView` and `PDFThumbnailView` as `UIView` subclasses.
pub(super) fn register() {
    runtime::on_object_finished(forget_view);
    let parent = if runtime::class_named("UIView") != 0 {
        "UIView"
    } else {
        "NSObject"
    };
    let view = define_class("PDFView", parent, INSTANCE_SIZE);
    methods(
        view,
        &[
            ("document", view_document as usize),
            ("setDocument:", view_set_document as usize),
            ("canGoToFirstPage", view_can_go_first as usize),
            ("goToFirstPage:", view_go_first as usize),
            ("canGoToLastPage", view_can_go_last as usize),
            ("goToLastPage:", view_go_last as usize),
            ("canGoToNextPage", view_can_go_next as usize),
            ("goToNextPage:", view_go_next as usize),
            ("canGoToPreviousPage", view_can_go_previous as usize),
            ("goToPreviousPage:", view_go_previous as usize),
            ("canGoBack", view_can_go_back as usize),
            ("goBack:", view_go_back as usize),
            ("canGoForward", view_can_go_forward as usize),
            ("goForward:", view_go_forward as usize),
            ("currentPage", view_current_page as usize),
            ("goToPage:", view_go_to_page as usize),
            ("currentDestination", view_current_destination as usize),
            ("goToDestination:", view_go_to_destination as usize),
            ("goToSelection:", view_go_to_selection as usize),
            ("goToRect:onPage:", view_go_to_rect as usize),
        ],
    );

    super::view_controls::register(view, parent);
}

pub(super) fn post_notification(name: &str, sender: Id) {
    let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
    let key = string::hand_out(name);
    runtime::send(center, "postNotificationName:object:", &[key, sender]);
}

fn page_count_of(document: Id) -> usize {
    if document == 0 {
        0
    } else {
        runtime::send(document, "pageCount", &[])
    }
}

fn go_to_page_index(this: Id, index: usize, record_history: bool) {
    let document = view_document(this, 0);
    let count = page_count_of(document);
    if count == 0 || index >= count {
        return;
    }
    let changed = {
        let mut table = views().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let record = table.entry(this).or_default();
        let old = record.current_page_index;
        record.current_page_index = index;
        if record_history {
            if record.history.is_empty() {
                record.history.push(old);
            }
            record.history.truncate(record.history_cursor + 1);
            record.history.push(index);
            record.history_cursor = record.history.len() - 1;
        }
        old != index
    };
    if changed {
        post_notification("PDFViewChangedPage", this);
        post_notification("PDFViewVisiblePagesChanged", this);
        if record_history {
            post_notification("PDFViewChangedHistory", this);
        }
    }
}

// ----- PDFView -----

pub(super) extern "C" fn view_document(this: Id, _: Sel) -> Id {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.document)
}

extern "C" fn view_set_document(this: Id, _: Sel, document: Id) {
    let has_pages = page_count_of(document) > 0;
    let old = {
        let mut table = views().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let record = table.entry(this).or_default();
        counted::keep(document);
        let old = std::mem::replace(&mut record.document, document);
        record.current_page_index = 0;
        record.history.clear();
        record.history_cursor = 0;
        if has_pages {
            record.history.push(0);
        }
        old
    };
    counted::release(old);
    post_notification("PDFViewChangedDocument", this);
    post_notification("PDFViewChangedPage", this);
}

extern "C" fn view_can_go_first(this: Id, _: Sel) -> bool {
    let (index, document) = views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or((0, 0), |record| (record.current_page_index, record.document));
    index > 0 && page_count_of(document) > 0
}

pub(super) extern "C" fn view_go_first(this: Id, _: Sel, _sender: Id) {
    go_to_page_index(this, 0, true);
}

extern "C" fn view_can_go_last(this: Id, _: Sel) -> bool {
    let (index, document) = views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or((0, 0), |record| (record.current_page_index, record.document));
    let count = page_count_of(document);
    count > 0 && index + 1 < count
}

pub(super) extern "C" fn view_go_last(this: Id, _: Sel, _sender: Id) {
    let count = page_count_of(view_document(this, 0));
    if count > 0 {
        go_to_page_index(this, count - 1, true);
    }
}

extern "C" fn view_can_go_next(this: Id, _: Sel) -> bool {
    view_can_go_last(this, 0)
}

pub(super) extern "C" fn view_go_next(this: Id, _: Sel, _sender: Id) {
    let current = views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.current_page_index);
    go_to_page_index(this, current + 1, true);
}

extern "C" fn view_can_go_previous(this: Id, _: Sel) -> bool {
    view_can_go_first(this, 0)
}

pub(super) extern "C" fn view_go_previous(this: Id, _: Sel, _sender: Id) {
    let current = views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.current_page_index);
    if current > 0 {
        go_to_page_index(this, current - 1, true);
    }
}

extern "C" fn view_can_go_back(this: Id, _: Sel) -> bool {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.history_cursor > 0)
}

pub(super) extern "C" fn view_go_back(this: Id, _: Sel, _sender: Id) {
    let target = {
        let mut table = views().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let record = table.entry(this).or_default();
        if record.history_cursor == 0 {
            None
        } else {
            record.history_cursor -= 1;
            record.history.get(record.history_cursor).copied()
        }
    };
    if let Some(index) = target {
        go_to_page_index(this, index, false);
        post_notification("PDFViewChangedHistory", this);
    }
}

extern "C" fn view_can_go_forward(this: Id, _: Sel) -> bool {
    views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.history_cursor + 1 < record.history.len())
}

pub(super) extern "C" fn view_go_forward(this: Id, _: Sel, _sender: Id) {
    let target = {
        let mut table = views().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let record = table.entry(this).or_default();
        if record.history_cursor + 1 >= record.history.len() {
            None
        } else {
            record.history_cursor += 1;
            record.history.get(record.history_cursor).copied()
        }
    };
    if let Some(index) = target {
        go_to_page_index(this, index, false);
        post_notification("PDFViewChangedHistory", this);
    }
}

pub(super) extern "C" fn view_current_page(this: Id, _: Sel) -> Id {
    let (document, index) = views()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or((0, 0), |record| (record.document, record.current_page_index));
    if document == 0 {
        0
    } else {
        runtime::send(document, "pageAtIndex:", &[index])
    }
}

extern "C" fn view_go_to_page(this: Id, _: Sel, page_object: Id) {
    let document = view_document(this, 0);
    if document == 0 || page_object == 0 {
        return;
    }
    let index = runtime::send(document, "indexForPage:", &[page_object]);
    if index != usize::MAX {
        go_to_page_index(this, index, true);
    }
}

extern "C" fn view_current_destination(this: Id, _: Sel) -> Id {
    let page_object = view_current_page(this, 0);
    if page_object == 0 {
        return 0;
    }
    let dest = runtime::alloc_instance(runtime::class_named("PDFDestination"));
    let bounds = page_bounds_for_box(page_object, 0, super::view_controls::view_display_box(this, 0));
    counted::autorelease(destination_init(
        dest,
        0,
        page_object,
        Point {
            x: bounds.origin.x,
            y: bounds.origin.y + bounds.size.height,
        },
    ))
}

pub(super) extern "C" fn view_go_to_destination(this: Id, _: Sel, destination: Id) {
    if destination == 0 {
        return;
    }
    let page_object = runtime::send(destination, "page", &[]);
    view_go_to_page(this, 0, page_object);
}

extern "C" fn view_go_to_selection(this: Id, _: Sel, selection: Id) {
    if selection == 0 {
        return;
    }
    let pages = runtime::send(selection, "pages", &[]);
    if pages != 0 && runtime::send(pages, "count", &[]) > 0 {
        let first = runtime::send(pages, "objectAtIndex:", &[0]);
        view_go_to_page(this, 0, first);
    }
}

extern "C" fn view_go_to_rect(this: Id, _: Sel, _rect: Rect, page_object: Id) {
    view_go_to_page(this, 0, page_object);
}
