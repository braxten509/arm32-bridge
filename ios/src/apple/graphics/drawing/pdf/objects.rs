//! Core Graphics `CGPDFObject`, `CGPDFArray`, `CGPDFDictionary`, `CGPDFStream`, and `CGPDFString`.
//!
//! Used by `pdf::register`, `pdf::document`, and `pdf::scanner` to represent parsed PDF values as
//! reference-counted Objective-C handles (so both 64-bit callers and 32-bit `Obj` wrappers share
//! one uniform object model) and to parse PDF tokens, arrays, dictionaries, strings, and streams.
//!
//! Uses `super::{define_counted_class, make_counted, object_state}`,
//! `crate::apple::core_data::{data, string}`, `crate::apple::shared::counted`,
//! `crate::apple_objects::runtime`, `miniz_oxide`, and `crate::loader::symbols`.
//!
//! Main parts, in order: PDF type constants, `PdfValue` and backing wrapper types, `register()`,
//! PDF parser and value-to-handle materializers, and all 30 `CGPDF*` object/container C APIs.

use std::collections::{HashMap, HashSet};
use std::ffi::{c_char, CStr, CString};
use std::sync::OnceLock;

use super::filters::{decode, Picture};
use super::parser::{dict_lookup, resolve_value, PdfObjectKey};
pub(super) use super::parser::{parse_pdf_value, read_token, skip_pdf_whitespace, PdfValue};
use super::{define_counted_class, make_counted, object_state};
use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::Registry;

pub(super) const PDF_TYPE_NULL: i32 = 1;
pub(super) const PDF_TYPE_BOOLEAN: i32 = 2;
pub(super) const PDF_TYPE_INTEGER: i32 = 3;
pub(super) const PDF_TYPE_REAL: i32 = 4;
pub(super) const PDF_TYPE_NAME: i32 = 5;
pub(super) const PDF_TYPE_STRING: i32 = 6;
pub(super) const PDF_TYPE_ARRAY: i32 = 7;
pub(super) const PDF_TYPE_DICTIONARY: i32 = 8;
pub(super) const PDF_TYPE_STREAM: i32 = 9;

const DATA_FORMAT_RAW: i32 = 0;
const DATA_FORMAT_JPEG: i32 = 1;
const DATA_FORMAT_JPEG2000: i32 = 2;
const UTF16_BE_BOM_HIGH: u8 = 0xFE;
const UTF16_BE_BOM_LOW: u8 = 0xFF;
const SECONDS_PER_DAY: f64 = 86_400.0;
const SECONDS_PER_HOUR: f64 = 3_600.0;
const SECONDS_PER_MINUTE: f64 = 60.0;
const APPLE_EPOCH_UNIX_OFFSET: f64 = 978_307_200.0;

static OBJECT_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static ARRAY_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static DICTIONARY_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static STREAM_CLASS: OnceLock<(Class, usize)> = OnceLock::new();
static STRING_CLASS: OnceLock<(Class, usize)> = OnceLock::new();

type DictionaryApplierFunction = extern "C" fn(*const c_char, Id, usize);

pub(super) struct PdfObjectState {
    pub(super) kind: i32,
    pub(super) bool_value: u8,
    pub(super) int_value: isize,
    pub(super) real_value: f64,
    pub(super) name_cstring: Option<CString>,
    pub(super) child_handle: Id,
}

impl PdfObjectState {
    fn new(kind: i32) -> Self {
        Self {
            kind,
            bool_value: 0,
            int_value: 0,
            real_value: 0.0,
            name_cstring: None,
            child_handle: 0,
        }
    }
}

impl Drop for PdfObjectState {
    fn drop(&mut self) {
        if self.child_handle != 0 {
            counted::release(self.child_handle);
        }
    }
}

pub(super) struct PdfArrayState {
    pub(super) items: Vec<Id>,
}

impl Drop for PdfArrayState {
    fn drop(&mut self) {
        for &item in &self.items {
            counted::release(item);
        }
    }
}

pub(super) struct PdfDictionaryState {
    pub(super) entries: Vec<(CString, Id)>,
}

impl Drop for PdfDictionaryState {
    fn drop(&mut self) {
        for (_, item) in &self.entries {
            counted::release(*item);
        }
    }
}

pub(super) struct PdfStreamState {
    pub(super) dictionary: Id,
    pub(super) raw_bytes: Vec<u8>,
    /// The `Filter` and `DecodeParms` entries, with no references left in them.
    filters: Vec<(String, PdfValue)>,
}

impl Drop for PdfStreamState {
    fn drop(&mut self) {
        if self.dictionary != 0 {
            counted::release(self.dictionary);
        }
    }
}

pub(super) struct PdfStringState {
    pub(super) bytes: Vec<u8>,
}

/// Registers all 30 `CGPDFObject*`, `CGPDFArray*`, `CGPDFDictionary*`, `CGPDFStream*`, and `CGPDFString*` APIs.
pub(super) fn register(registry: &mut Registry) {
    ensure_object_class();
    ensure_array_class();
    ensure_dictionary_class();
    ensure_stream_class();
    ensure_string_class();
    for (name, function) in [
        ("CGPDFObjectGetType", pdf_object_get_type as usize),
        ("CGPDFObjectGetValue", pdf_object_get_value as usize),
        ("CGPDFArrayGetCount", pdf_array_get_count as usize),
        ("CGPDFArrayGetObject", pdf_array_get_object as usize),
        ("CGPDFArrayGetNull", pdf_array_get_null as usize),
        ("CGPDFArrayGetBoolean", pdf_array_get_boolean as usize),
        ("CGPDFArrayGetInteger", pdf_array_get_integer as usize),
        ("CGPDFArrayGetNumber", pdf_array_get_number as usize),
        ("CGPDFArrayGetName", pdf_array_get_name as usize),
        ("CGPDFArrayGetString", pdf_array_get_string as usize),
        ("CGPDFArrayGetArray", pdf_array_get_array as usize),
        ("CGPDFArrayGetDictionary", pdf_array_get_dictionary as usize),
        ("CGPDFArrayGetStream", pdf_array_get_stream as usize),
        ("CGPDFDictionaryGetCount", pdf_dict_get_count as usize),
        ("CGPDFDictionaryGetObject", pdf_dict_get_object as usize),
        ("CGPDFDictionaryGetBoolean", pdf_dict_get_boolean as usize),
        ("CGPDFDictionaryGetInteger", pdf_dict_get_integer as usize),
        ("CGPDFDictionaryGetNumber", pdf_dict_get_number as usize),
        ("CGPDFDictionaryGetName", pdf_dict_get_name as usize),
        ("CGPDFDictionaryGetString", pdf_dict_get_string as usize),
        ("CGPDFDictionaryGetArray", pdf_dict_get_array as usize),
        ("CGPDFDictionaryGetDictionary", pdf_dict_get_dictionary as usize),
        ("CGPDFDictionaryGetStream", pdf_dict_get_stream as usize),
        ("CGPDFDictionaryApplyFunction", pdf_dict_apply_function as usize),
        ("CGPDFStreamGetDictionary", pdf_stream_get_dictionary as usize),
        ("CGPDFStreamCopyData", pdf_stream_copy_data as usize),
        ("CGPDFStringGetLength", pdf_string_get_length as usize),
        ("CGPDFStringGetBytePtr", pdf_string_get_byte_pointer as usize),
        ("CGPDFStringCopyTextString", pdf_string_copy_text_string as usize),
        ("CGPDFStringCopyDate", pdf_string_copy_date as usize),
    ] {
        registry.function(name, function);
    }
}

/// Resolves indirect references in `value` (up to `depth` hops) and returns a `CGPDFObjectRef`.
pub(super) fn materialize_object(value: &PdfValue, table: &HashMap<PdfObjectKey, PdfValue>, depth: usize) -> Id {
    let mut visited = HashSet::new();
    materialize_object_inner(value, table, depth, &mut visited)
}

pub(super) fn materialize_array(items: &[PdfValue], table: &HashMap<PdfObjectKey, PdfValue>, depth: usize) -> Id {
    let mut visited = HashSet::new();
    materialize_array_inner(items, table, depth, &mut visited)
}

pub(super) fn materialize_dictionary(
    entries: &[(String, PdfValue)],
    table: &HashMap<PdfObjectKey, PdfValue>,
    depth: usize,
) -> Id {
    let mut visited = HashSet::new();
    materialize_dictionary_inner(entries, table, depth, &mut visited)
}

pub(super) fn materialize_stream(
    dictionary: &[(String, PdfValue)],
    raw_bytes: Vec<u8>,
    table: &HashMap<PdfObjectKey, PdfValue>,
    depth: usize,
) -> Id {
    let mut visited = HashSet::new();
    materialize_stream_inner(dictionary, raw_bytes, table, depth, &mut visited)
}

pub(super) fn pdf_object_state(object: Id) -> Option<&'static PdfObjectState> {
    object_state::<PdfObjectState>(object, ensure_object_class().0)
}

pub(super) fn pdf_array_state(array: Id) -> Option<&'static PdfArrayState> {
    object_state::<PdfArrayState>(array, ensure_array_class().0)
}

pub(super) fn pdf_dictionary_state(dictionary: Id) -> Option<&'static PdfDictionaryState> {
    object_state::<PdfDictionaryState>(dictionary, ensure_dictionary_class().0)
}

pub(super) fn pdf_stream_decoded_bytes(stream: Id) -> Vec<u8> {
    let Some(state) = object_state::<PdfStreamState>(stream, ensure_stream_class().0) else {
        return Vec::new();
    };
    decode(&state.filters, &state.raw_bytes, &HashMap::new()).bytes
}

pub(super) fn pdf_dictionary_find_handle(dictionary: Id, key: &str) -> Option<Id> {
    let state = pdf_dictionary_state(dictionary)?;
    state
        .entries
        .iter()
        .find(|(entry_key, _)| entry_key.to_str().is_ok_and(|text| text == key))
        .map(|(_, value)| *value)
}

pub(super) fn extract_typed_value(object: Id, expected_type: i32, out_value: *mut u8) -> bool {
    let Some(state) = pdf_object_state(object) else {
        return false;
    };
    let compatible = state.kind == expected_type || (expected_type == PDF_TYPE_REAL && state.kind == PDF_TYPE_INTEGER);
    if !compatible {
        return false;
    }
    if out_value.is_null() {
        return true;
    }
    unsafe {
        match expected_type {
            PDF_TYPE_NULL => {}
            PDF_TYPE_BOOLEAN => *(out_value) = state.bool_value,
            PDF_TYPE_INTEGER => *(out_value as *mut isize) = state.int_value,
            PDF_TYPE_REAL => *(out_value as *mut f64) = state.real_value,
            PDF_TYPE_NAME => {
                let pointer = state
                    .name_cstring
                    .as_ref()
                    .map_or(std::ptr::null(), |name| name.as_ptr());
                *(out_value as *mut *const c_char) = pointer;
            }
            PDF_TYPE_STRING | PDF_TYPE_ARRAY | PDF_TYPE_DICTIONARY | PDF_TYPE_STREAM => {
                *(out_value as *mut Id) = state.child_handle;
            }
            _ => return false,
        }
    }
    true
}

fn make_object(state: PdfObjectState) -> Id {
    make_counted(ensure_object_class().0, state)
}

fn make_null_object() -> Id {
    make_object(PdfObjectState::new(PDF_TYPE_NULL))
}

fn make_child_object(kind: i32, child_handle: Id) -> Id {
    let mut state = PdfObjectState::new(kind);
    state.child_handle = child_handle;
    make_object(state)
}

fn materialize_object_inner(
    value: &PdfValue,
    table: &HashMap<PdfObjectKey, PdfValue>,
    depth: usize,
    visited: &mut HashSet<PdfObjectKey>,
) -> Id {
    if depth == 0 {
        return make_null_object();
    }
    if let PdfValue::Reference(object_number, generation) = value {
        let key = (*object_number, *generation);
        if !visited.insert(key) {
            return make_null_object();
        }
        let result = table.get(&key).map_or_else(make_null_object, |target| {
            materialize_object_inner(target, table, depth - 1, visited)
        });
        visited.remove(&key);
        return result;
    }
    match value {
        PdfValue::Null | PdfValue::Reference(_, _) => make_null_object(),
        PdfValue::Boolean(flag) => {
            let mut state = PdfObjectState::new(PDF_TYPE_BOOLEAN);
            state.bool_value = u8::from(*flag);
            make_object(state)
        }
        PdfValue::Integer(number) => {
            let mut state = PdfObjectState::new(PDF_TYPE_INTEGER);
            state.int_value = *number as isize;
            state.real_value = *number as f64;
            make_object(state)
        }
        PdfValue::Real(number) => {
            let mut state = PdfObjectState::new(PDF_TYPE_REAL);
            state.int_value = *number as isize;
            state.real_value = *number;
            make_object(state)
        }
        PdfValue::Name(name) => {
            let mut state = PdfObjectState::new(PDF_TYPE_NAME);
            state.name_cstring = Some(CString::new(name.replace('\0', "")).unwrap_or_default());
            make_object(state)
        }
        PdfValue::String(bytes) => make_child_object(PDF_TYPE_STRING, make_pdf_string(bytes.clone())),
        PdfValue::Array(items) => make_child_object(
            PDF_TYPE_ARRAY,
            materialize_array_inner(items, table, depth - 1, visited),
        ),
        PdfValue::Dictionary(entries) => make_child_object(
            PDF_TYPE_DICTIONARY,
            materialize_dictionary_inner(entries, table, depth - 1, visited),
        ),
        PdfValue::Stream { dictionary, bytes } => make_child_object(
            PDF_TYPE_STREAM,
            materialize_stream_inner(dictionary, bytes.clone(), table, depth - 1, visited),
        ),
    }
}

fn materialize_array_inner(
    items: &[PdfValue],
    table: &HashMap<PdfObjectKey, PdfValue>,
    depth: usize,
    visited: &mut HashSet<PdfObjectKey>,
) -> Id {
    let handles: Vec<Id> = if depth == 0 {
        Vec::new()
    } else {
        items
            .iter()
            .map(|entry| materialize_object_inner(entry, table, depth, visited))
            .collect()
    };
    make_counted(ensure_array_class().0, PdfArrayState { items: handles })
}

fn materialize_dictionary_inner(
    entries: &[(String, PdfValue)],
    table: &HashMap<PdfObjectKey, PdfValue>,
    depth: usize,
    visited: &mut HashSet<PdfObjectKey>,
) -> Id {
    let pairs: Vec<(CString, Id)> = if depth == 0 {
        Vec::new()
    } else {
        entries
            .iter()
            .map(|(key, value)| {
                (
                    CString::new(key.replace('\0', "")).unwrap_or_default(),
                    materialize_object_inner(value, table, depth, visited),
                )
            })
            .collect()
    };
    make_counted(ensure_dictionary_class().0, PdfDictionaryState { entries: pairs })
}

/// `value` with the references inside it followed.
fn settled(value: &PdfValue, table: &HashMap<PdfObjectKey, PdfValue>, depth: usize) -> PdfValue {
    let Some(deeper) = depth.checked_sub(1) else {
        return PdfValue::Null;
    };
    match resolve_value(value, table, depth) {
        PdfValue::Array(items) => PdfValue::Array(items.iter().map(|item| settled(item, table, deeper)).collect()),
        PdfValue::Dictionary(entries) => {
            let entries = entries
                .into_iter()
                .map(|(key, item)| (key, settled(&item, table, deeper)));
            PdfValue::Dictionary(entries.collect())
        }
        other => other,
    }
}

fn materialize_stream_inner(
    dictionary: &[(String, PdfValue)],
    raw_bytes: Vec<u8>,
    table: &HashMap<PdfObjectKey, PdfValue>,
    depth: usize,
    visited: &mut HashSet<PdfObjectKey>,
) -> Id {
    let filters = ["Filter", "DecodeParms"].iter().filter_map(|&key| {
        let value = dict_lookup(dictionary, key)?;
        Some((key.to_string(), settled(value, table, depth)))
    });
    let filters = filters.collect();
    let dictionary_handle = materialize_dictionary_inner(dictionary, table, depth, visited);
    make_counted(
        ensure_stream_class().0,
        PdfStreamState {
            dictionary: dictionary_handle,
            raw_bytes,
            filters,
        },
    )
}

fn ensure_object_class() -> (Class, usize) {
    *OBJECT_CLASS.get_or_init(|| define_counted_class("CGPDFObject"))
}

fn ensure_array_class() -> (Class, usize) {
    *ARRAY_CLASS.get_or_init(|| define_counted_class("CGPDFArray"))
}

fn ensure_dictionary_class() -> (Class, usize) {
    *DICTIONARY_CLASS.get_or_init(|| define_counted_class("CGPDFDictionary"))
}

fn ensure_stream_class() -> (Class, usize) {
    *STREAM_CLASS.get_or_init(|| define_counted_class("CGPDFStream"))
}

fn ensure_string_class() -> (Class, usize) {
    *STRING_CLASS.get_or_init(|| define_counted_class("CGPDFString"))
}

fn make_pdf_string(bytes: Vec<u8>) -> Id {
    make_counted(ensure_string_class().0, PdfStringState { bytes })
}

extern "C" fn pdf_object_get_type(object: Id) -> i32 {
    pdf_object_state(object).map_or(PDF_TYPE_NULL, |state| state.kind)
}

extern "C" fn pdf_object_get_value(object: Id, expected_type: i32, out_value: *mut u8) -> bool {
    extract_typed_value(object, expected_type, out_value)
}

fn array_item(array: Id, index: usize) -> Option<Id> {
    object_state::<PdfArrayState>(array, ensure_array_class().0)?
        .items
        .get(index)
        .copied()
}

extern "C" fn pdf_array_get_count(array: Id) -> usize {
    object_state::<PdfArrayState>(array, ensure_array_class().0).map_or(0, |state| state.items.len())
}

extern "C" fn pdf_array_get_object(array: Id, index: usize, value: *mut Id) -> bool {
    let Some(item) = array_item(array, index) else {
        return false;
    };
    if !value.is_null() {
        unsafe { *value = item };
    }
    true
}

extern "C" fn pdf_array_get_null(array: Id, index: usize) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_NULL, std::ptr::null_mut()))
}

extern "C" fn pdf_array_get_boolean(array: Id, index: usize, value: *mut u8) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_BOOLEAN, value))
}

extern "C" fn pdf_array_get_integer(array: Id, index: usize, value: *mut isize) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_INTEGER, value as *mut u8))
}

extern "C" fn pdf_array_get_number(array: Id, index: usize, value: *mut f64) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_REAL, value as *mut u8))
}

extern "C" fn pdf_array_get_name(array: Id, index: usize, value: *mut *const c_char) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_NAME, value as *mut u8))
}

extern "C" fn pdf_array_get_string(array: Id, index: usize, value: *mut Id) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_STRING, value as *mut u8))
}

extern "C" fn pdf_array_get_array(array: Id, index: usize, value: *mut Id) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_ARRAY, value as *mut u8))
}

extern "C" fn pdf_array_get_dictionary(array: Id, index: usize, value: *mut Id) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_DICTIONARY, value as *mut u8))
}

extern "C" fn pdf_array_get_stream(array: Id, index: usize, value: *mut Id) -> bool {
    array_item(array, index).is_some_and(|item| extract_typed_value(item, PDF_TYPE_STREAM, value as *mut u8))
}

fn dict_item_cstr(dictionary: Id, key: *const c_char) -> Option<Id> {
    if key.is_null() {
        return None;
    }
    let key_text = unsafe { CStr::from_ptr(key) }.to_str().ok()?;
    pdf_dictionary_find_handle(dictionary, key_text)
}

extern "C" fn pdf_dict_get_count(dictionary: Id) -> usize {
    pdf_dictionary_state(dictionary).map_or(0, |state| state.entries.len())
}

extern "C" fn pdf_dict_get_object(dictionary: Id, key: *const c_char, value: *mut Id) -> bool {
    let Some(item) = dict_item_cstr(dictionary, key) else {
        return false;
    };
    if !value.is_null() {
        unsafe { *value = item };
    }
    true
}

extern "C" fn pdf_dict_get_boolean(dictionary: Id, key: *const c_char, value: *mut u8) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_BOOLEAN, value))
}

extern "C" fn pdf_dict_get_integer(dictionary: Id, key: *const c_char, value: *mut isize) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_INTEGER, value as *mut u8))
}

extern "C" fn pdf_dict_get_number(dictionary: Id, key: *const c_char, value: *mut f64) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_REAL, value as *mut u8))
}

extern "C" fn pdf_dict_get_name(dictionary: Id, key: *const c_char, value: *mut *const c_char) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_NAME, value as *mut u8))
}

extern "C" fn pdf_dict_get_string(dictionary: Id, key: *const c_char, value: *mut Id) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_STRING, value as *mut u8))
}

extern "C" fn pdf_dict_get_array(dictionary: Id, key: *const c_char, value: *mut Id) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_ARRAY, value as *mut u8))
}

extern "C" fn pdf_dict_get_dictionary(dictionary: Id, key: *const c_char, value: *mut Id) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_DICTIONARY, value as *mut u8))
}

extern "C" fn pdf_dict_get_stream(dictionary: Id, key: *const c_char, value: *mut Id) -> bool {
    dict_item_cstr(dictionary, key).is_some_and(|item| extract_typed_value(item, PDF_TYPE_STREAM, value as *mut u8))
}

extern "C" fn pdf_dict_apply_function(dictionary: Id, function: Option<DictionaryApplierFunction>, info: usize) {
    let Some(callback) = function else {
        return;
    };
    let Some(state) = pdf_dictionary_state(dictionary) else {
        return;
    };
    for (key, value) in &state.entries {
        callback(key.as_ptr(), *value, info);
    }
}

extern "C" fn pdf_stream_get_dictionary(stream: Id) -> Id {
    object_state::<PdfStreamState>(stream, ensure_stream_class().0).map_or(0, |state| state.dictionary)
}

extern "C" fn pdf_stream_copy_data(stream: Id, format: *mut i32) -> Id {
    let Some(state) = object_state::<PdfStreamState>(stream, ensure_stream_class().0) else {
        return 0;
    };
    let decoded = decode(&state.filters, &state.raw_bytes, &HashMap::new());
    let data_format = match decoded.format {
        Some(Picture::Jpeg) => DATA_FORMAT_JPEG,
        Some(Picture::Jpeg2000) => DATA_FORMAT_JPEG2000,
        _ => DATA_FORMAT_RAW,
    };
    let bytes = decoded.bytes;
    if !format.is_null() {
        unsafe { *format = data_format };
    }
    let cf_data = data::make(&bytes);
    counted::retain(cf_data)
}

extern "C" fn pdf_string_get_length(pdf_string: Id) -> usize {
    object_state::<PdfStringState>(pdf_string, ensure_string_class().0).map_or(0, |state| state.bytes.len())
}

extern "C" fn pdf_string_get_byte_pointer(pdf_string: Id) -> *const u8 {
    object_state::<PdfStringState>(pdf_string, ensure_string_class().0)
        .map_or(std::ptr::null(), |state| state.bytes.as_ptr())
}

extern "C" fn pdf_string_copy_text_string(pdf_string: Id) -> Id {
    let Some(state) = object_state::<PdfStringState>(pdf_string, ensure_string_class().0) else {
        return 0;
    };
    let text = if state.bytes.len() >= 2 && state.bytes[0] == UTF16_BE_BOM_HIGH && state.bytes[1] == UTF16_BE_BOM_LOW {
        let units: Vec<u16> = state.bytes[2..]
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        state.bytes.iter().map(|&byte| char::from(byte)).collect()
    };
    let cf_string = string::make(&text);
    counted::retain(cf_string)
}

extern "C" fn pdf_string_copy_date(pdf_string: Id) -> Id {
    let Some(state) = object_state::<PdfStringState>(pdf_string, ensure_string_class().0) else {
        return 0;
    };
    let raw = String::from_utf8_lossy(&state.bytes);
    let stripped = raw.strip_prefix("D:").unwrap_or(&raw);
    if stripped.len() < 4 {
        return 0;
    }
    let parse_digits = |start: usize, end: usize, fallback: i64| -> i64 {
        stripped
            .get(start..end)
            .and_then(|part| part.parse::<i64>().ok())
            .unwrap_or(fallback)
    };
    let year = parse_digits(0, 4, 2001);
    let month = parse_digits(4, 6, 1).clamp(1, 12);
    let day = parse_digits(6, 8, 1).clamp(1, 31);
    let hour = parse_digits(8, 10, 0).clamp(0, 23);
    let minute = parse_digits(10, 12, 0).clamp(0, 59);
    let second = parse_digits(12, 14, 0).clamp(0, 59);
    let unix_days = days_from_civil(year, month, day) as f64;
    let unix_seconds = unix_days * SECONDS_PER_DAY
        + hour as f64 * SECONDS_PER_HOUR
        + minute as f64 * SECONDS_PER_MINUTE
        + second as f64;
    let apple_seconds = unix_seconds - APPLE_EPOCH_UNIX_OFFSET;
    let date = runtime::send(
        runtime::class_named("NSDate"),
        "dateWithTimeIntervalSinceReferenceDate:",
        &[apple_seconds.to_bits() as usize],
    );
    counted::retain(date)
}

fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}
