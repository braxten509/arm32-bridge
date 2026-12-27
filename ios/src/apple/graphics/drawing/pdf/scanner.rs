//! Core Graphics `CGPDFContentStream`, `CGPDFOperatorTable`, and `CGPDFScanner` C APIs.
//!
//! Used by `pdf::register` to expose page content-stream collections, resource dictionary lookup,
//! PDF operator callback registration, and token-by-token PDF content stream scanning with a typed
//! operand stack.
//!
//! Uses `super::{define_counted_class, document, make_counted, object_state, objects}`,
//! `crate::apple::core_data::collections`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, and `crate::loader::symbols`.
//!
//! Main parts, in order: callback types and state structs, `register()`, content-stream tokenizer
//! and stack helpers, and all 24 `CGPDFContentStream*`/`CGPDFOperatorTable*`/`CGPDFScanner*` C APIs.

use std::collections::HashMap;
use std::ffi::{c_char, CStr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

use super::document::pdf_page_state;
use super::objects::{
    extract_typed_value, materialize_object, parse_pdf_value, pdf_dictionary_find_handle, pdf_object_state,
    pdf_stream_decoded_bytes, read_token, skip_pdf_whitespace, PDF_TYPE_ARRAY, PDF_TYPE_BOOLEAN, PDF_TYPE_DICTIONARY,
    PDF_TYPE_INTEGER, PDF_TYPE_NAME, PDF_TYPE_REAL, PDF_TYPE_STREAM, PDF_TYPE_STRING,
};
use super::{define_counted_class, make_counted, object_state};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{Class, Id};
use crate::loader::symbols::Registry;

const MAX_STACK_DEPTH: usize = 4096;
const MAX_SCANNER_MATERIALIZE_DEPTH: usize = 16;

type PdfOperatorCallback = extern "C" fn(Id, usize);

struct ContentStreamState {
    streams: Vec<Id>,
    streams_array: Id,
    resources: Id,
    parent: Id,
}

impl Drop for ContentStreamState {
    fn drop(&mut self) {
        for &stream in &self.streams {
            counted::release(stream);
        }
        if self.resources != 0 {
            counted::release(self.resources);
        }
        if self.parent != 0 {
            counted::release(self.parent);
        }
    }
}

struct OperatorTableState {
    callbacks: Mutex<HashMap<String, PdfOperatorCallback>>,
}

struct ScannerState {
    content_stream: Id,
    operator_table: Id,
    info: usize,
    stack: Mutex<Vec<Id>>,
    popped: Mutex<Vec<Id>>,
    stopped: AtomicBool,
}

impl Drop for ScannerState {
    fn drop(&mut self) {
        if let Ok(mut items) = self.stack.lock() {
            for item in items.drain(..) {
                counted::release(item);
            }
        }
        if let Ok(mut items) = self.popped.lock() {
            for item in items.drain(..) {
                counted::release(item);
            }
        }
        if self.content_stream != 0 {
            counted::release(self.content_stream);
        }
        if self.operator_table != 0 {
            counted::release(self.operator_table);
        }
    }
}

static CONTENT_STREAM_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static OPERATOR_TABLE_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static SCANNER_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

/// Registers all 6 `CGPDFContentStream*`, 4 `CGPDFOperatorTable*`, and 14 `CGPDFScanner*` functions.
pub(super) fn register(registry: &mut Registry) {
    ensure_content_stream_class();
    ensure_operator_table_class();
    ensure_scanner_class();
    for (name, function) in [
        (
            "CGPDFContentStreamCreateWithPage",
            content_stream_create_with_page as usize,
        ),
        (
            "CGPDFContentStreamCreateWithStream",
            content_stream_create_with_stream as usize,
        ),
        ("CGPDFContentStreamRetain", content_stream_retain as usize),
        ("CGPDFContentStreamRelease", content_stream_release as usize),
        ("CGPDFContentStreamGetStreams", content_stream_get_streams as usize),
        ("CGPDFContentStreamGetResource", content_stream_get_resource as usize),
        ("CGPDFOperatorTableCreate", operator_table_create as usize),
        ("CGPDFOperatorTableRetain", operator_table_retain as usize),
        ("CGPDFOperatorTableRelease", operator_table_release as usize),
        ("CGPDFOperatorTableSetCallback", operator_table_set_callback as usize),
        ("CGPDFScannerCreate", scanner_create as usize),
        ("CGPDFScannerRetain", scanner_retain as usize),
        ("CGPDFScannerRelease", scanner_release as usize),
        ("CGPDFScannerScan", scanner_scan as usize),
        ("CGPDFScannerStop", scanner_stop as usize),
        ("CGPDFScannerGetContentStream", scanner_get_content_stream as usize),
        ("CGPDFScannerPopObject", scanner_pop_object as usize),
        ("CGPDFScannerPopBoolean", scanner_pop_boolean as usize),
        ("CGPDFScannerPopInteger", scanner_pop_integer as usize),
        ("CGPDFScannerPopNumber", scanner_pop_number as usize),
        ("CGPDFScannerPopName", scanner_pop_name as usize),
        ("CGPDFScannerPopString", scanner_pop_string as usize),
        ("CGPDFScannerPopArray", scanner_pop_array as usize),
        ("CGPDFScannerPopDictionary", scanner_pop_dictionary as usize),
        ("CGPDFScannerPopStream", scanner_pop_stream as usize),
    ] {
        registry.function(name, function);
    }
}

fn ensure_content_stream_class() -> (Class, usize) {
    *CONTENT_STREAM_CLASS.get_or_init(|| define_counted_class("CGPDFContentStream"))
}

fn ensure_operator_table_class() -> (Class, usize) {
    *OPERATOR_TABLE_CLASS.get_or_init(|| define_counted_class("CGPDFOperatorTable"))
}

fn ensure_scanner_class() -> (Class, usize) {
    *SCANNER_CLASS.get_or_init(|| define_counted_class("CGPDFScanner"))
}

fn lookup_resource(content_stream: Id, category: &str, name: &str) -> Id {
    let Some(state) = object_state::<ContentStreamState>(content_stream, ensure_content_stream_class().0) else {
        return 0;
    };
    if state.resources != 0 {
        if let Some(cat_object) = pdf_dictionary_find_handle(state.resources, category) {
            if let Some(cat_state) = pdf_object_state(cat_object) {
                if cat_state.kind == PDF_TYPE_DICTIONARY && cat_state.child_handle != 0 {
                    if let Some(resource) = pdf_dictionary_find_handle(cat_state.child_handle, name) {
                        return resource;
                    }
                }
            }
        }
    }
    if state.parent != 0 {
        lookup_resource(state.parent, category, name)
    } else {
        0
    }
}

fn pop_stack_item(scanner: Id) -> Option<Id> {
    let state = object_state::<ScannerState>(scanner, ensure_scanner_class().0)?;
    state
        .stack
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .pop()
}

fn retain_for_scanner_lifetime(scanner: Id, item: Id) {
    if let Some(state) = object_state::<ScannerState>(scanner, ensure_scanner_class().0) {
        state
            .popped
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .push(item);
    } else {
        counted::release(item);
    }
}

fn pop_typed(scanner: Id, expected_type: i32, out_value: *mut u8) -> bool {
    let Some(item) = pop_stack_item(scanner) else {
        return false;
    };
    let ok = extract_typed_value(item, expected_type, out_value);
    if !ok || matches!(expected_type, PDF_TYPE_BOOLEAN | PDF_TYPE_INTEGER | PDF_TYPE_REAL) {
        counted::release(item);
    } else {
        retain_for_scanner_lifetime(scanner, item);
    }
    ok
}

extern "C" fn content_stream_create_with_page(page: Id) -> Id {
    let Some(page_state) = pdf_page_state(page) else {
        return 0;
    };
    let mut streams = Vec::with_capacity(page_state.content_streams.len());
    for &stream in &page_state.content_streams {
        counted::retain(stream);
        streams.push(stream);
    }
    let resources = pdf_dictionary_find_handle(page_state.dictionary, "Resources")
        .and_then(pdf_object_state)
        .filter(|entry| entry.kind == PDF_TYPE_DICTIONARY && entry.child_handle != 0)
        .map_or(0, |entry| {
            counted::retain(entry.child_handle);
            entry.child_handle
        });
    let streams_array = collections::array_from_unretained(&streams);
    let (class, _) = ensure_content_stream_class();
    make_counted(
        class,
        ContentStreamState {
            streams,
            streams_array,
            resources,
            parent: 0,
        },
    )
}

extern "C" fn content_stream_create_with_stream(stream: Id, resources: Id, parent: Id) -> Id {
    let mut streams = Vec::new();
    if stream != 0 {
        counted::retain(stream);
        streams.push(stream);
    }
    if resources != 0 {
        counted::retain(resources);
    }
    if parent != 0 {
        counted::retain(parent);
    }
    let streams_array = collections::array_from_unretained(&streams);
    let (class, _) = ensure_content_stream_class();
    make_counted(
        class,
        ContentStreamState {
            streams,
            streams_array,
            resources,
            parent,
        },
    )
}

extern "C" fn content_stream_retain(content_stream: Id) -> Id {
    counted::retain(content_stream)
}

extern "C" fn content_stream_release(content_stream: Id) {
    counted::release(content_stream);
}

extern "C" fn content_stream_get_streams(content_stream: Id) -> Id {
    object_state::<ContentStreamState>(content_stream, ensure_content_stream_class().0)
        .map_or(0, |state| state.streams_array)
}

extern "C" fn content_stream_get_resource(content_stream: Id, category: *const c_char, name: *const c_char) -> Id {
    if category.is_null() || name.is_null() {
        return 0;
    }
    let Ok(category_text) = unsafe { CStr::from_ptr(category) }.to_str() else {
        return 0;
    };
    let Ok(name_text) = unsafe { CStr::from_ptr(name) }.to_str() else {
        return 0;
    };
    lookup_resource(content_stream, category_text, name_text)
}

extern "C" fn operator_table_create() -> Id {
    let (class, _) = ensure_operator_table_class();
    make_counted(
        class,
        OperatorTableState {
            callbacks: Mutex::new(HashMap::new()),
        },
    )
}

extern "C" fn operator_table_retain(table: Id) -> Id {
    counted::retain(table)
}

extern "C" fn operator_table_release(table: Id) {
    counted::release(table);
}

extern "C" fn operator_table_set_callback(table: Id, name: *const c_char, callback: Option<PdfOperatorCallback>) {
    if name.is_null() {
        return;
    }
    let Some(state) = object_state::<OperatorTableState>(table, ensure_operator_table_class().0) else {
        return;
    };
    let Ok(operator_name) = unsafe { CStr::from_ptr(name) }.to_str() else {
        return;
    };
    let mut map = state.callbacks.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    match callback {
        Some(function) => {
            map.insert(operator_name.to_string(), function);
        }
        None => {
            map.remove(operator_name);
        }
    }
}

extern "C" fn scanner_create(content_stream: Id, operator_table: Id, info: usize) -> Id {
    if content_stream == 0 {
        return 0;
    }
    counted::retain(content_stream);
    if operator_table != 0 {
        counted::retain(operator_table);
    }
    let (class, _) = ensure_scanner_class();
    make_counted(
        class,
        ScannerState {
            content_stream,
            operator_table,
            info,
            stack: Mutex::new(Vec::new()),
            popped: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
        },
    )
}

extern "C" fn scanner_retain(scanner: Id) -> Id {
    counted::retain(scanner)
}

extern "C" fn scanner_release(scanner: Id) {
    counted::release(scanner);
}

extern "C" fn scanner_get_content_stream(scanner: Id) -> Id {
    object_state::<ScannerState>(scanner, ensure_scanner_class().0).map_or(0, |state| state.content_stream)
}

extern "C" fn scanner_stop(scanner: Id) {
    if let Some(state) = object_state::<ScannerState>(scanner, ensure_scanner_class().0) {
        state.stopped.store(true, Ordering::Relaxed);
    }
}

extern "C" fn scanner_scan(scanner: Id) -> bool {
    let Some(state) = object_state::<ScannerState>(scanner, ensure_scanner_class().0) else {
        return false;
    };
    state.stopped.store(false, Ordering::Relaxed);
    let Some(content_state) = object_state::<ContentStreamState>(state.content_stream, ensure_content_stream_class().0)
    else {
        return false;
    };
    let mut combined_bytes = Vec::new();
    for &stream in &content_state.streams {
        combined_bytes.extend_from_slice(&pdf_stream_decoded_bytes(stream));
        combined_bytes.push(b'\n');
    }
    let empty_table = HashMap::new();
    let mut cursor = 0usize;
    while cursor < combined_bytes.len() && !state.stopped.load(Ordering::Relaxed) {
        skip_pdf_whitespace(&combined_bytes, &mut cursor);
        if cursor >= combined_bytes.len() {
            break;
        }
        let saved = cursor;
        if let Some(value) = parse_pdf_value(&combined_bytes, &mut cursor) {
            let object = materialize_object(&value, &empty_table, MAX_SCANNER_MATERIALIZE_DEPTH);
            let mut stack = state.stack.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if stack.len() < MAX_STACK_DEPTH {
                stack.push(object);
            } else {
                counted::release(object);
            }
            continue;
        }
        cursor = saved;
        let Some(operator) = read_token(&combined_bytes, &mut cursor) else {
            cursor += 1;
            continue;
        };
        let callback = object_state::<OperatorTableState>(state.operator_table, ensure_operator_table_class().0)
            .and_then(|table_state| {
                table_state
                    .callbacks
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .get(&operator)
                    .copied()
            });
        if let Some(function) = callback {
            function(scanner, state.info);
        }
        let mut stack = state.stack.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        for leftover in stack.drain(..) {
            counted::release(leftover);
        }
    }
    true
}

extern "C" fn scanner_pop_object(scanner: Id, value: *mut Id) -> bool {
    let Some(item) = pop_stack_item(scanner) else {
        return false;
    };
    if !value.is_null() {
        unsafe { *value = item };
    }
    retain_for_scanner_lifetime(scanner, item);
    true
}

extern "C" fn scanner_pop_boolean(scanner: Id, value: *mut u8) -> bool {
    pop_typed(scanner, PDF_TYPE_BOOLEAN, value)
}

extern "C" fn scanner_pop_integer(scanner: Id, value: *mut isize) -> bool {
    pop_typed(scanner, PDF_TYPE_INTEGER, value as *mut u8)
}

extern "C" fn scanner_pop_number(scanner: Id, value: *mut f64) -> bool {
    pop_typed(scanner, PDF_TYPE_REAL, value as *mut u8)
}

extern "C" fn scanner_pop_name(scanner: Id, value: *mut *const c_char) -> bool {
    pop_typed(scanner, PDF_TYPE_NAME, value as *mut u8)
}

extern "C" fn scanner_pop_string(scanner: Id, value: *mut Id) -> bool {
    pop_typed(scanner, PDF_TYPE_STRING, value as *mut u8)
}

extern "C" fn scanner_pop_array(scanner: Id, value: *mut Id) -> bool {
    pop_typed(scanner, PDF_TYPE_ARRAY, value as *mut u8)
}

extern "C" fn scanner_pop_dictionary(scanner: Id, value: *mut Id) -> bool {
    pop_typed(scanner, PDF_TYPE_DICTIONARY, value as *mut u8)
}

extern "C" fn scanner_pop_stream(scanner: Id, value: *mut Id) -> bool {
    pop_typed(scanner, PDF_TYPE_STREAM, value as *mut u8)
}
