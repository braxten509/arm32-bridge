//! Swift 5 mangled type-name lookups (`swift_getTypeByMangledName*`).
//!
//! Used by `super::register` and `super::conformances` (associated types). Only simple standard
//! types, Objective-C classes, and registered non-generic types are resolved; a full
//! demangler is not written yet, and each name that fails is logged once.
//!
//! Uses `super::{composite_metadata, conformances}`, `crate::apple_objects::runtime`,
//! `crate::loader::symbols::Registry`, and `rustc_hash`.
//!
//! Main parts, in order: registration, the C-ABI entry points, and the private resolvers.

use std::sync::{Mutex, OnceLock};

use rustc_hash::FxHashSet as HashSet;

use crate::apple_objects::runtime;
use crate::loader::symbols::Registry;

use super::composite_metadata::{
    any_existential_metadata, any_object_existential_metadata, bool_metadata, builtin_pod_metadata,
    get_objc_class_metadata,
};
use super::conformances::find_registered_type_by_name;
use super::Metadata;

/// First byte values below this mark a symbolic reference followed by a relative pointer.
const SYMBOLIC_REFERENCE_LIMIT: u8 = 0x20;

/// Registers the mangled type-name lookups.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_getTypeByMangledNameInContext", in_context as usize);
    registry.function("swift_getTypeByMangledNameInContext2", in_context as usize);
    registry.function(
        "swift_getTypeByMangledNameInContextInMetadataState",
        in_context_in_state as usize,
    );
    registry.function(
        "swift_getTypeByMangledNameInContextInMetadataState2",
        in_context_in_state as usize,
    );
    registry.function("swift_getTypeByMangledNameInEnvironment", in_context as usize);
    registry.function(
        "swift_getTypeByMangledNameInEnvironmentInMetadataState",
        in_context_in_state as usize,
    );
}

/// Finds the metadata a plain (not symbolic) mangled name stands for, or null.
pub(super) fn resolve_mangled_type_name(start: *const u8, length: usize) -> *const Metadata {
    if start.is_null() || length == 0 {
        return std::ptr::null();
    }
    let bytes = unsafe { std::slice::from_raw_parts(start, length) };
    let found = match std::str::from_utf8(bytes) {
        Ok(mangled) if bytes.iter().all(|&byte| byte >= SYMBOLIC_REFERENCE_LIMIT) => resolve(mangled),
        _ => std::ptr::null(),
    };
    if found.is_null() {
        log_unresolved(bytes);
    }
    found
}

extern "C" fn in_context(
    name: *const u8,
    length: usize,
    _context: *const u8,
    _generic_arguments: *const *const u8,
) -> *const Metadata {
    resolve_mangled_type_name(name, length)
}

extern "C" fn in_context_in_state(
    _metadata_request: usize,
    name: *const u8,
    length: usize,
    _context: *const u8,
    _generic_arguments: *const *const u8,
) -> *const Metadata {
    resolve_mangled_type_name(name, length)
}

fn resolve(mangled: &str) -> *const Metadata {
    match mangled {
        "yt" => builtin_pod_metadata(0, 0, 0),
        "Sb" => bool_metadata(),
        "s4Int8V" | "s5UInt8V" => builtin_pod_metadata(1, 0, 0),
        "s5Int16V" | "s6UInt16V" => builtin_pod_metadata(2, 1, 0),
        "Sf" | "s5Int32V" | "s6UInt32V" => builtin_pod_metadata(4, 3, 0),
        "Si" | "Su" | "Sd" | "s5Int64V" | "s6UInt64V" => builtin_pod_metadata(8, 7, 0),
        // A raw pointer has one spare value: null.
        "SV" | "Sv" => builtin_pod_metadata(8, 7, 1),
        "yp" => any_existential_metadata(),
        "yXl" => any_object_existential_metadata(),
        other => resolve_objc_or_registered(other),
    }
}

fn resolve_objc_or_registered(mangled: &str) -> *const Metadata {
    if let Some(rest) = mangled.strip_prefix("So").and_then(|text| text.strip_suffix('C')) {
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(expected_length) = digits.parse::<usize>() {
            let class_name = &rest[digits.len()..];
            if class_name.len() == expected_length {
                let class_pointer = runtime::class_named(class_name);
                if class_pointer != 0 {
                    return get_objc_class_metadata(class_pointer);
                }
            }
        }
    }
    find_registered_type_by_name(mangled)
}

fn log_unresolved(bytes: &[u8]) {
    static SEEN: OnceLock<Mutex<HashSet<Vec<u8>>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::default()));
    if seen
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(bytes.to_vec())
    {
        crate::log!(
            "Swift type name not resolved (no demangler yet): {:?}",
            String::from_utf8_lossy(bytes)
        );
    }
}
