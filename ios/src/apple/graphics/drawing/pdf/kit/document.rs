//! PDFKit `PDFDocument`, `PDFOutline`, `PDFDestination`, and `PDFAction` classes.
//!
//! Used by `super::register`. Parses PDF files through `super::super::document`, exposes page
//! management, search, outline trees built from `CGPDFDocumentGetOutline`, destinations, and all
//! five `PDFAction` subclasses.
//!
//! Uses `super::{page, selection}`, `super::super::document`,
//! `crate::apple::core_data::{collections, data, string}`, `crate::apple::graphics::geometry`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: state tables, `register`, `PDFDocument` methods, `PDFOutline` methods,
//! `PDFDestination` methods, and `PDFAction` subclass methods.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::outline_actions::{build_outline_node, forget_document as forget_outline_document};
use super::page::{make_page, page_text, set_page_document};
use super::search::{
    begin_async_find, document_selection_chars, document_selection_entire, document_selection_points,
    document_selection_points_granularity, document_write_file, document_write_file_options, document_write_url,
    document_write_url_options, find_matches, serialize_document_pages,
};
use super::selection::forget_document as forget_selection_document;
use crate::apple::core_data::{collections, data, string};
use crate::apple::graphics::drawing::pdf::document as cg_document;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;

#[derive(Default)]
struct DocumentRecord {
    cg_document: Id,
    url: Id,
    raw_bytes: Vec<u8>,
    dirty: bool,
    pages: Vec<Id>,
    outline_root: Id,
    attributes: Id,
    delegate: Id,
    finding: bool,
    find_cancel: Option<Arc<AtomicBool>>,
}

impl Drop for DocumentRecord {
    fn drop(&mut self) {
        if let Some(cancel) = self.find_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        if self.cg_document != 0 {
            counted::release(self.cg_document);
        }
        counted::release(self.url);
        counted::release(self.outline_root);
        counted::release(self.attributes);
        for &page_object in &self.pages {
            set_page_document(page_object, 0);
            counted::release(page_object);
        }
    }
}

fn documents() -> &'static Mutex<HashMap<Id, DocumentRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, DocumentRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `PDFDocument`, `PDFOutline`, `PDFDestination`, and `PDFAction*`.
pub(super) fn register() {
    register_document();
}

fn register_document() {
    let class = define_class("PDFDocument", "NSObject", INSTANCE_SIZE);
    methods(
        class,
        &[
            ("init", document_init as usize),
            ("initWithURL:", document_init_url as usize),
            ("initWithData:", document_init_data as usize),
            ("documentURL", document_url as usize),
            ("documentRef", document_ref as usize),
            ("documentAttributes", document_attributes as usize),
            ("setDocumentAttributes:", document_set_attributes as usize),
            ("majorVersion", document_major_version as usize),
            ("minorVersion", document_minor_version as usize),
            ("isEncrypted", document_is_encrypted as usize),
            ("isLocked", document_is_locked as usize),
            ("unlockWithPassword:", document_unlock as usize),
            ("allowsPrinting", document_allows_printing as usize),
            ("allowsCopying", document_allows_copying as usize),
            ("allowsDocumentChanges", return_true_method as usize),
            ("allowsDocumentAssembly", return_true_method as usize),
            ("allowsContentAccessibility", return_true_method as usize),
            ("allowsCommenting", return_true_method as usize),
            ("allowsFormFieldEntry", return_true_method as usize),
            ("accessPermissions", document_permissions as usize),
            ("permissionsStatus", document_permissions_status as usize),
            ("string", document_string as usize),
            ("delegate", document_delegate as usize),
            ("setDelegate:", document_set_delegate as usize),
            ("dataRepresentation", document_data as usize),
            ("dataRepresentationWithOptions:", document_data_options as usize),
            ("writeToFile:", document_write_file as usize),
            ("writeToFile:withOptions:", document_write_file_options as usize),
            ("writeToURL:", document_write_url as usize),
            ("writeToURL:withOptions:", document_write_url_options as usize),
            ("outlineRoot", document_outline_root as usize),
            ("setOutlineRoot:", document_set_outline_root as usize),
            ("outlineItemForSelection:", document_outline_for_selection as usize),
            ("pageCount", document_page_count as usize),
            ("pageAtIndex:", document_page_at_index as usize),
            ("pageClass", document_page_class as usize),
            ("indexForPage:", document_index_for_page as usize),
            ("insertPage:atIndex:", document_insert_page as usize),
            ("removePageAtIndex:", document_remove_page as usize),
            ("exchangePageAtIndex:withPageAtIndex:", document_exchange_pages as usize),
            ("findString:withOptions:", document_find_string as usize),
            (
                "findString:fromSelection:withOptions:",
                document_find_from_selection as usize,
            ),
            ("beginFindString:withOptions:", document_begin_find as usize),
            ("beginFindStrings:withOptions:", document_begin_find_many as usize),
            ("cancelFindString", document_cancel_find as usize),
            ("isFinding", document_is_finding as usize),
            ("selectionForEntireDocument", document_selection_entire as usize),
            (
                "selectionFromPage:atPoint:toPage:atPoint:",
                document_selection_points as usize,
            ),
            (
                "selectionFromPage:atPoint:toPage:atPoint:withGranularity:",
                document_selection_points_granularity as usize,
            ),
            (
                "selectionFromPage:atCharacterIndex:toPage:atCharacterIndex:",
                document_selection_chars as usize,
            ),
            (
                "printOperationForPrintInfo:scalingMode:autoRotate:",
                return_nil as usize,
            ),
        ],
    );
}

extern "C" fn return_true_method(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn return_nil(_this: Id, _: Sel) -> Id {
    0
}

fn clean_up_document(object: Id) {
    let removed = documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    drop(removed);
    forget_selection_document(object);
    forget_outline_document(object);
    runtime::object_finished(object);
}

/// Marks `document_id` modified so `dataRepresentation` re-serializes its current pages.
pub(super) fn mark_document_dirty(document_id: Id) {
    if document_id == 0 {
        return;
    }
    if let Some(record) = documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&document_id)
    {
        record.dirty = true;
    }
}

/// Returns a snapshot of the page IDs currently owned by `document_id`.
pub(super) fn snapshot_document_pages(document_id: Id) -> Vec<Id> {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&document_id)
        .map(|record| record.pages.clone())
        .unwrap_or_default()
}

/// Returns the weak delegate pointer stored on `document_id`.
pub(super) fn document_delegate_of(document_id: Id) -> Id {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&document_id)
        .map_or(0, |record| record.delegate)
}

/// Replaces any in-flight search token on `document_id`, marks `finding`, and snapshots its pages.
pub(super) fn start_find_token(document_id: Id, token: Arc<AtomicBool>) -> Vec<Id> {
    let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = table.get_mut(&document_id) else {
        return Vec::new();
    };
    if let Some(previous) = record.find_cancel.replace(token) {
        previous.store(true, Ordering::Release);
    }
    record.finding = true;
    record.pages.clone()
}

/// Clears `finding` when `token` is still the active search on `document_id`.
pub(super) fn finish_find_token(document_id: Id, token: &Arc<AtomicBool>) {
    let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(record) = table.get_mut(&document_id) {
        let same_search = record
            .find_cancel
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(active, token));
        if same_search {
            record.finding = false;
            record.find_cancel = None;
        }
    }
}

fn populate_pages_and_outline(document_id: Id, cg_doc: Id) -> (Vec<Id>, Id) {
    let count = cg_document::document_get_number_of_pages(cg_doc);
    let mut pages = Vec::with_capacity(count);
    for number in 1..=count {
        let cg_page = cg_document::document_get_page(cg_doc, number);
        let page_object = make_page(document_id, cg_page, number - 1);
        pages.push(page_object);
    }
    let cg_outline = cg_document::document_get_outline(cg_doc);
    let root = if cg_outline != 0 {
        build_outline_node(document_id, 0, cg_outline, &pages)
    } else {
        0
    };
    (pages, root)
}

// ----- PDFDocument -----

extern "C" fn document_init(this: Id, _: Sel) -> Id {
    counted::track(this, clean_up_document);
    let mut record = DocumentRecord::default();
    record.dirty = true;
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(this, record);
    this
}

extern "C" fn document_init_data(this: Id, _: Sel, raw_data: Id) -> Id {
    if raw_data == 0 {
        return 0;
    }
    let bytes = data::bytes(raw_data);
    let Some(cg_doc) = cg_document::parse_pdf_document(&bytes) else {
        return 0;
    };
    let (pages, outline_root) = populate_pages_and_outline(this, cg_doc);
    counted::track(this, clean_up_document);
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            this,
            DocumentRecord {
                cg_document: cg_doc,
                url: 0,
                raw_bytes: bytes,
                dirty: false,
                pages,
                outline_root,
                attributes: 0,
                delegate: 0,
                finding: false,
                find_cancel: None,
            },
        );
    this
}

extern "C" fn document_init_url(this: Id, _: Sel, url: Id) -> Id {
    if url == 0 {
        return 0;
    }
    let path = string::get(runtime::send(url, "path", &[]));
    let Ok(bytes) = std::fs::read(&path) else {
        return 0;
    };
    let ns_data = counted::autorelease(data::make(&bytes));
    let initialized = document_init_data(this, 0, ns_data);
    if initialized == 0 {
        return 0;
    }
    counted::keep(url);
    if let Some(record) = documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&initialized)
    {
        record.url = url;
    }
    initialized
}

extern "C" fn document_url(this: Id, _: Sel) -> Id {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.url)
}

extern "C" fn document_ref(this: Id, _: Sel) -> Id {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.cg_document)
}

extern "C" fn document_attributes(this: Id, _: Sel) -> Id {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.attributes)
}

extern "C" fn document_set_attributes(this: Id, _: Sel, attributes: Id) {
    let copied = if attributes == 0 {
        0
    } else {
        runtime::send(attributes, "copy", &[])
    };
    let old = {
        let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match table.get_mut(&this) {
            Some(record) => {
                record.dirty = true;
                std::mem::replace(&mut record.attributes, copied)
            }
            None => copied,
        }
    };
    counted::release(old);
}

extern "C" fn document_major_version(this: Id, _: Sel) -> isize {
    let cg_doc = document_ref(this, 0);
    let mut major = 1i32;
    let mut minor = 4i32;
    if cg_doc != 0 {
        cg_document::document_get_version(cg_doc, &mut major, &mut minor);
    }
    major as isize
}

extern "C" fn document_minor_version(this: Id, _: Sel) -> isize {
    let cg_doc = document_ref(this, 0);
    let mut major = 1i32;
    let mut minor = 4i32;
    if cg_doc != 0 {
        cg_document::document_get_version(cg_doc, &mut major, &mut minor);
    }
    minor as isize
}

extern "C" fn document_is_encrypted(this: Id, _: Sel) -> bool {
    let cg_doc = document_ref(this, 0);
    cg_doc != 0 && cg_document::document_is_encrypted(cg_doc)
}

extern "C" fn document_is_locked(this: Id, _: Sel) -> bool {
    let cg_doc = document_ref(this, 0);
    cg_doc != 0 && !cg_document::document_is_unlocked(cg_doc)
}

extern "C" fn document_unlock(this: Id, _: Sel, password: Id) -> bool {
    let cg_doc = document_ref(this, 0);
    if cg_doc == 0 {
        return true;
    }
    let text = string::get(password);
    let password_text = CString::new(text).unwrap_or_default();
    let unlocked = cg_document::document_unlock_with_password(cg_doc, password_text.as_ptr());
    if unlocked {
        let (pages, root) = populate_pages_and_outline(this, cg_doc);
        let (old_pages, old_root) = {
            let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(record) = table.get_mut(&this) {
                (
                    std::mem::replace(&mut record.pages, pages),
                    std::mem::replace(&mut record.outline_root, root),
                )
            } else {
                (pages, root)
            }
        };
        for page_object in old_pages {
            set_page_document(page_object, 0);
            counted::release(page_object);
        }
        counted::release(old_root);
        let center = runtime::send(runtime::class_named("NSNotificationCenter"), "defaultCenter", &[]);
        let name = string::hand_out("PDFDocumentDidUnlock");
        runtime::send(center, "postNotificationName:object:", &[name, this]);
    }
    unlocked
}

extern "C" fn document_permissions(this: Id, _: Sel) -> u32 {
    let cg_doc = document_ref(this, 0);
    if cg_doc == 0 {
        0xFF
    } else {
        cg_document::document_access_permissions(cg_doc)
    }
}

extern "C" fn document_permissions_status(this: Id, _: Sel) -> isize {
    if document_is_locked(this, 0) {
        0
    } else {
        2
    }
}

extern "C" fn document_allows_printing(this: Id, _: Sel) -> bool {
    document_permissions(this, 0) & 1 != 0
}

extern "C" fn document_allows_copying(this: Id, _: Sel) -> bool {
    document_permissions(this, 0) & 16 != 0
}

extern "C" fn document_string(this: Id, _: Sel) -> Id {
    let pages: Vec<Id> = documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map(|record| record.pages.clone())
        .unwrap_or_default();
    let joined: Vec<String> = pages.iter().map(|&page_object| page_text(page_object)).collect();
    string::hand_out(&joined.join("\n"))
}

extern "C" fn document_delegate(this: Id, _: Sel) -> Id {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.delegate)
}

extern "C" fn document_set_delegate(this: Id, _: Sel, delegate: Id) {
    if let Some(record) = documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        record.delegate = delegate;
    }
}

pub(super) extern "C" fn document_data(this: Id, _: Sel) -> Id {
    let (original, pages, attributes) = {
        let table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(record) = table.get(&this) else {
            return 0;
        };
        if !record.dirty && !record.raw_bytes.is_empty() {
            (Some(record.raw_bytes.clone()), Vec::new(), 0)
        } else {
            (None, record.pages.clone(), record.attributes)
        }
    };
    let bytes = match original {
        Some(raw) => raw,
        None => serialize_document_pages(&pages, attributes),
    };
    if bytes.is_empty() {
        0
    } else {
        counted::autorelease(data::make(&bytes))
    }
}

extern "C" fn document_data_options(this: Id, _: Sel, _options: Id) -> Id {
    document_data(this, 0)
}

extern "C" fn document_outline_root(this: Id, _: Sel) -> Id {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.outline_root)
}

extern "C" fn document_set_outline_root(this: Id, _: Sel, root: Id) {
    let old = {
        let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(record) = table.get_mut(&this) {
            counted::keep(root);
            record.dirty = true;
            std::mem::replace(&mut record.outline_root, root)
        } else {
            0
        }
    };
    counted::release(old);
}

extern "C" fn document_outline_for_selection(this: Id, _: Sel, _selection: Id) -> Id {
    document_outline_root(this, 0)
}

extern "C" fn document_page_count(this: Id, _: Sel) -> usize {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .map_or(0, |record| record.pages.len())
}

extern "C" fn document_page_at_index(this: Id, _: Sel, index: usize) -> Id {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| record.pages.get(index).copied())
        .unwrap_or(0)
}

extern "C" fn document_page_class(_this: Id, _: Sel) -> Class {
    runtime::class_named("PDFPage")
}

extern "C" fn document_index_for_page(this: Id, _: Sel, page_object: Id) -> usize {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|record| record.pages.iter().position(|&item| item == page_object))
        .unwrap_or(usize::MAX)
}

extern "C" fn document_insert_page(this: Id, _: Sel, page_object: Id, index: usize) {
    if page_object == 0 {
        return;
    }
    let inserted = {
        let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(record) = table.get_mut(&this) {
            let clamped = index.min(record.pages.len());
            counted::keep(page_object);
            record.pages.insert(clamped, page_object);
            record.dirty = true;
            true
        } else {
            false
        }
    };
    if inserted {
        set_page_document(page_object, this);
    }
}

extern "C" fn document_remove_page(this: Id, _: Sel, index: usize) {
    let removed = {
        let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get_mut(&this).and_then(|record| {
            if index < record.pages.len() {
                record.dirty = true;
                Some(record.pages.remove(index))
            } else {
                None
            }
        })
    };
    if let Some(page_object) = removed {
        set_page_document(page_object, 0);
        counted::release(page_object);
    }
}

extern "C" fn document_exchange_pages(this: Id, _: Sel, first: usize, second: usize) {
    let mut table = documents().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(record) = table.get_mut(&this) {
        if first < record.pages.len() && second < record.pages.len() {
            record.pages.swap(first, second);
            record.dirty = true;
        }
    }
}

extern "C" fn document_find_string(this: Id, _: Sel, query: Id, options: usize) -> Id {
    let results = find_matches(this, &string::get(query), options);
    collections::array_from(&results)
}

extern "C" fn document_find_from_selection(this: Id, _: Sel, query: Id, _from: Id, options: usize) -> Id {
    find_matches(this, &string::get(query), options)
        .into_iter()
        .next()
        .unwrap_or(0)
}

extern "C" fn document_begin_find(this: Id, _: Sel, query: Id, options: usize) {
    let needle = string::get(query);
    if needle.is_empty() {
        return;
    }
    begin_async_find(this, vec![needle], options);
}

extern "C" fn document_begin_find_many(this: Id, _: Sel, queries: Id, options: usize) {
    let list: Vec<String> = collections::array_items(queries)
        .into_iter()
        .map(string::get)
        .filter(|text| !text.is_empty())
        .collect();
    if list.is_empty() {
        return;
    }
    begin_async_find(this, list, options);
}

extern "C" fn document_cancel_find(this: Id, _: Sel) {
    if let Some(record) = documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_mut(&this)
    {
        if let Some(cancel) = record.find_cancel.take() {
            cancel.store(true, Ordering::Release);
        }
        record.finding = false;
    }
}

extern "C" fn document_is_finding(this: Id, _: Sel) -> bool {
    documents()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .is_some_and(|record| record.finding)
}
