//! Objective-C protocol lookup, registration, adoption, and conformance checks.
//!
//! Re-exported by `apple_objects::runtime` for reflection, Swift interop, and framework
//! protocol checks, and used by `super::loading` and `super::swift_classes` when reading
//! compiled protocol lists.
//!
//! Uses `super::{class_protocols, cstr, lock, read, Class, ClassRec, Runtime}` and
//! `crate::apple::shared::object::register_empty_protocol`.
//!
//! Main parts, in order: Mach-O protocol layout constants, public protocol lookup and
//! conformance functions, and compiled protocol-list reading.

use std::sync::atomic::{AtomicUsize, Ordering};

use super::{class_protocols, cstr, lock, read, Class, ClassRec, Runtime};

const POINTER_BYTES: usize = 8;
const LIST_HEADER_BYTES: usize = 8;
const PROTOCOL_NAME_OFFSET: usize = 8;
const PROTOCOL_INCLUDED_OFFSET: usize = 16;
const PROTOCOL_MAX_DEPTH: usize = 16;

/// Returns the registered protocol pointer for `name`, or 0 if unknown.
pub fn protocol_named(name: &str) -> usize {
    lock().protocols.get(name).copied().unwrap_or(0)
}

/// The protocol a program asks for by name: one some file has, or any of Apple's.
pub fn protocol_or_apples(name: &str) -> usize {
    match protocol_named(name) {
        0 if class_protocols::is_apple_protocol(name) => crate::apple::shared::object::register_empty_protocol(name),
        protocol => protocol,
    }
}

/// Cached address of the Objective-C `Protocol` class so `register_protocol` avoids map lookups.
static PROTOCOL_CLASS: AtomicUsize = AtomicUsize::new(0);

fn cached_protocol_class(runtime: &Runtime) -> Class {
    let cached = PROTOCOL_CLASS.load(Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    let found = runtime.by_name.get("Protocol").copied().unwrap_or(0);
    if found != 0 {
        PROTOCOL_CLASS.store(found, Ordering::Relaxed);
    }
    found
}

/// Makes `protocol` (a protocol_t) known by its name, unless one of that
/// name is known already; the one kept.
pub fn register_protocol(name: &str, protocol: usize) -> usize {
    let mut state = lock();
    let protocol_class = cached_protocol_class(&state);
    if protocol != 0 && protocol_class != 0 && unsafe { read::<usize>(protocol) } == 0 {
        unsafe { std::ptr::write_unaligned(protocol as *mut usize, protocol_class) };
    }
    *state.protocols.entry(name.to_string()).or_insert(protocol)
}

/// Adds protocols to the ones `class` adopts (a protocol already there is not repeated).
pub fn add_protocols(class: Class, protocols: &[usize]) {
    let mut runtime = lock();
    if let Some(record) = runtime.classes.get_mut(&class) {
        for &protocol in protocols {
            if protocol != 0 && !record.protocols.contains(&protocol) {
                record.protocols.push(protocol);
            }
        }
    }
}

/// Whether `class` or one of its parents follows `protocol`, as `conformsToProtocol:` tells.
pub fn conforms(class: Class, protocol: usize) -> bool {
    if protocol == 0 {
        return false;
    }
    let runtime = lock();
    let target = unsafe { cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) };
    let mut current = class;
    while let Some(record) = runtime.classes.get(&current) {
        if declares(record, &target) {
            return true;
        }
        current = record.superclass;
    }
    false
}

/// Whether `class` itself says it follows `protocol`, as `class_conformsToProtocol` tells: what
/// its parents follow doesn't count. Firebase replaces a method once per class found this way.
pub fn conforms_itself(class: Class, protocol: usize) -> bool {
    if protocol == 0 {
        return false;
    }
    let target = unsafe { cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) };
    lock()
        .classes
        .get(&class)
        .is_some_and(|record| declares(record, &target))
}

/// Whether `protocol` or any protocol it includes is named `target`.
pub fn protocol_matches(protocol: usize, target: &str, depth: usize) -> bool {
    if protocol == 0 || depth > PROTOCOL_MAX_DEPTH {
        return false;
    }
    unsafe {
        if cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) == target {
            return true;
        }
        protocol_list(read::<usize>(protocol + PROTOCOL_INCLUDED_OFFSET))
            .into_iter()
            .any(|adopted| protocol_matches(adopted, target, depth + 1))
    }
}

/// Reads the protocol pointers from a compiled Mach-O `protocol_list_t`.
pub(super) unsafe fn protocol_list(list: usize) -> Vec<usize> {
    if list == 0 {
        return Vec::new();
    }
    let count = read::<u64>(list) as usize;
    (0..count)
        .map(|i| read::<usize>(list + LIST_HEADER_BYTES + i * POINTER_BYTES))
        .collect()
}

fn declares(record: &ClassRec, protocol: &str) -> bool {
    record
        .protocols
        .iter()
        .any(|&adopted| protocol_matches(adopted, protocol, 0))
        || (!record.meta && class_protocols::built_in_follows(&record.name, protocol))
}
