//! Network framework Bonjour TXT records (`nw_txt_record_t`) encoding, decoding, and lookup.
//!
//! Used by `super::register` and `super::browser` to build, inspect, and mutate DNS TXT records
//! attached to Bonjour browse results.
//!
//! Uses `super::support`, `crate::apple::shared::counted`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::BlockHeader`, and `crate::loader::symbols`.
//!
//! Main parts, in order: lookup constants, `TextRecordState`, `register`, internal builders, and
//! all `nw_txt_record_*` C entry points.

use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};

use super::support::{define_network_class, read_cstring};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::loader::symbols::Registry;

const FIND_KEY_NOT_PRESENT: i32 = 1;
const FIND_KEY_NO_VALUE: i32 = 2;
const FIND_KEY_EMPTY_VALUE: i32 = 3;
const FIND_KEY_NON_EMPTY_VALUE: i32 = 4;

#[derive(Clone, PartialEq, Eq)]
struct TextRecordState {
    is_dictionary: bool,
    entries: Vec<(String, Option<Vec<u8>>)>,
    raw_bytes: Vec<u8>,
}

static TEXT_RECORD_CLASS: OnceLock<Class> = OnceLock::new();

fn text_records() -> &'static Mutex<HashMap<Id, TextRecordState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, TextRecordState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers all `nw_txt_record_*` C entry points.
pub(super) fn register(registry: &mut Registry) {
    TEXT_RECORD_CLASS.set(define_network_class("OS_nw_txt_record")).ok();

    for (name, function) in [
        ("nw_txt_record_create_dictionary", record_create_dictionary as usize),
        ("nw_txt_record_create_with_bytes", record_create_with_bytes as usize),
        ("nw_txt_record_copy", record_copy as usize),
        ("nw_txt_record_access_bytes", record_access_bytes as usize),
        ("nw_txt_record_get_key_count", record_get_key_count as usize),
        ("nw_txt_record_find_key", record_find_key as usize),
        ("nw_txt_record_access_key", record_access_key as usize),
        ("nw_txt_record_set_key", record_set_key as usize),
        ("nw_txt_record_remove_key", record_remove_key as usize),
        ("nw_txt_record_apply", record_apply as usize),
        ("nw_txt_record_is_equal", record_is_equal as usize),
        ("nw_txt_record_is_dictionary", record_is_dictionary as usize),
    ] {
        registry.function(name, function);
    }
}

/// Creates a `+1` retained `nw_txt_record_t` from raw DNS TXT record wire bytes.
pub(super) fn create_from_wire_bytes(raw_bytes: Vec<u8>) -> Id {
    let entries = decode_text_entries(&raw_bytes);
    allocate_text_record(TextRecordState {
        is_dictionary: false,
        entries,
        raw_bytes,
    })
}

fn encode_text_entries(entries: &[(String, Option<Vec<u8>>)]) -> Vec<u8> {
    let mut output = Vec::new();
    for (key, value) in entries {
        let mut record = key.as_bytes().to_vec();
        if let Some(bytes) = value {
            record.push(b'=');
            record.extend_from_slice(bytes);
        }
        if record.len() <= u8::MAX as usize {
            output.push(record.len() as u8);
            output.extend_from_slice(&record);
        }
    }
    output
}

fn decode_text_entries(bytes: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
    let mut entries: Vec<(String, Option<Vec<u8>>)> = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let length = bytes[offset] as usize;
        offset += 1;
        let end = (offset + length).min(bytes.len());
        let slice = &bytes[offset..end];
        offset = end;
        if slice.is_empty() {
            continue;
        }
        let (key_bytes, value) = match slice.iter().position(|&byte| byte == b'=') {
            Some(position) => (&slice[..position], Some(slice[position + 1..].to_vec())),
            None => (slice, None),
        };
        if key_bytes.is_empty() {
            continue;
        }
        let key = String::from_utf8_lossy(key_bytes).into_owned();
        if !entries.iter().any(|(existing, _)| existing.eq_ignore_ascii_case(&key)) {
            entries.push((key, value));
        }
    }
    entries
}

fn allocate_text_record(state: TextRecordState) -> Id {
    let Some(&class) = TEXT_RECORD_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    text_records()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, state);
    counted::track(object_id, clean_up_text_record);
    object_id
}

fn clean_up_text_record(object_id: Id) {
    text_records()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id);
    runtime::object_finished(object_id);
}

extern "C" fn record_create_dictionary() -> Id {
    allocate_text_record(TextRecordState {
        is_dictionary: true,
        entries: Vec::new(),
        raw_bytes: Vec::new(),
    })
}

extern "C" fn record_create_with_bytes(bytes: *const u8, length: usize) -> Id {
    let raw = if bytes.is_null() || length == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(bytes, length) }.to_vec()
    };
    create_from_wire_bytes(raw)
}

extern "C" fn record_copy(record: Id) -> Id {
    let cloned = text_records()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&record)
        .cloned();
    cloned.map_or(0, allocate_text_record)
}

extern "C" fn record_access_bytes(record: Id, block: usize) -> bool {
    if record == 0 || block == 0 {
        return false;
    }
    let bytes = {
        let table = text_records().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(state) = table.get(&record) else {
            return false;
        };
        if state.is_dictionary {
            encode_text_entries(&state.entries)
        } else {
            state.raw_bytes.clone()
        }
    };
    let invoke: extern "C" fn(usize, *const u8, usize) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let pointer = if bytes.is_empty() { b"".as_ptr() } else { bytes.as_ptr() };
    invoke(block, pointer, bytes.len())
}

extern "C" fn record_get_key_count(record: Id) -> usize {
    text_records()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&record)
        .map_or(0, |state| state.entries.len())
}

extern "C" fn record_find_key(record: Id, key: *const libc::c_char) -> i32 {
    let Some(key_text) = read_cstring(key) else {
        return FIND_KEY_NOT_PRESENT;
    };
    let table = text_records().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get(&record) else {
        return FIND_KEY_NOT_PRESENT;
    };
    match state
        .entries
        .iter()
        .find(|(existing, _)| existing.eq_ignore_ascii_case(&key_text))
    {
        None => FIND_KEY_NOT_PRESENT,
        Some((_, None)) => FIND_KEY_NO_VALUE,
        Some((_, Some(value))) if value.is_empty() => FIND_KEY_EMPTY_VALUE,
        Some((_, Some(_))) => FIND_KEY_NON_EMPTY_VALUE,
    }
}

extern "C" fn record_access_key(record: Id, key: *const libc::c_char, block: usize) -> bool {
    if block == 0 {
        return false;
    }
    let Some(key_text) = read_cstring(key) else {
        return false;
    };
    let found = {
        let table = text_records().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        table.get(&record).and_then(|state| {
            state
                .entries
                .iter()
                .find(|(existing, _)| existing.eq_ignore_ascii_case(&key_text))
                .cloned()
        })
    };
    let invoke: extern "C" fn(usize, *const libc::c_char, i32, *const u8, usize) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    let key_name = CString::new(key_text).unwrap_or_default();
    match found {
        None => invoke(block, key_name.as_ptr(), FIND_KEY_NOT_PRESENT, std::ptr::null(), 0),
        Some((_, None)) => invoke(block, key_name.as_ptr(), FIND_KEY_NO_VALUE, std::ptr::null(), 0),
        Some((_, Some(bytes))) if bytes.is_empty() => {
            invoke(block, key_name.as_ptr(), FIND_KEY_EMPTY_VALUE, b"".as_ptr(), 0)
        }
        Some((_, Some(bytes))) => invoke(
            block,
            key_name.as_ptr(),
            FIND_KEY_NON_EMPTY_VALUE,
            bytes.as_ptr(),
            bytes.len(),
        ),
    }
}

extern "C" fn record_set_key(record: Id, key: *const libc::c_char, value: *const u8, value_len: usize) -> bool {
    let Some(key_text) = read_cstring(key) else {
        return false;
    };
    if key_text.is_empty() || key_text.contains('=') {
        return false;
    }
    let stored_value = if value.is_null() {
        None
    } else {
        Some(unsafe { std::slice::from_raw_parts(value, value_len) }.to_vec())
    };
    let total_length = key_text.len() + stored_value.as_ref().map_or(0, |bytes| bytes.len() + 1);
    if total_length > u8::MAX as usize {
        return false;
    }
    let mut table = text_records().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&record) else {
        return false;
    };
    if let Some(entry) = state
        .entries
        .iter_mut()
        .find(|(existing, _)| existing.eq_ignore_ascii_case(&key_text))
    {
        entry.1 = stored_value;
    } else {
        state.entries.push((key_text, stored_value));
    }
    state.is_dictionary = true;
    state.raw_bytes = encode_text_entries(&state.entries);
    true
}

extern "C" fn record_remove_key(record: Id, key: *const libc::c_char) -> bool {
    let Some(key_text) = read_cstring(key) else {
        return false;
    };
    let mut table = text_records().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(state) = table.get_mut(&record) else {
        return false;
    };
    let before = state.entries.len();
    state
        .entries
        .retain(|(existing, _)| !existing.eq_ignore_ascii_case(&key_text));
    if state.entries.len() == before {
        return false;
    }
    state.raw_bytes = encode_text_entries(&state.entries);
    true
}

extern "C" fn record_apply(record: Id, block: usize) -> bool {
    if record == 0 || block == 0 {
        return false;
    }
    let entries = text_records()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&record)
        .map(|state| state.entries.clone())
        .unwrap_or_default();
    let invoke: extern "C" fn(usize, *const libc::c_char, i32, *const u8, usize) -> bool =
        unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    for (key, value) in entries {
        let key_name = CString::new(key).unwrap_or_default();
        let keep_going = match value {
            None => invoke(block, key_name.as_ptr(), FIND_KEY_NO_VALUE, std::ptr::null(), 0),
            Some(bytes) if bytes.is_empty() => invoke(block, key_name.as_ptr(), FIND_KEY_EMPTY_VALUE, b"".as_ptr(), 0),
            Some(bytes) => invoke(
                block,
                key_name.as_ptr(),
                FIND_KEY_NON_EMPTY_VALUE,
                bytes.as_ptr(),
                bytes.len(),
            ),
        };
        if !keep_going {
            return false;
        }
    }
    true
}

extern "C" fn record_is_equal(left: Id, right: Id) -> bool {
    if left == right {
        return true;
    }
    let table = text_records().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    matches!((table.get(&left), table.get(&right)), (Some(first), Some(second)) if first.entries == second.entries)
}

extern "C" fn record_is_dictionary(record: Id) -> bool {
    text_records()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&record)
        .is_some_and(|state| state.is_dictionary)
}
