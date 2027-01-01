//! Apple's protocols: what one lists, which classes follow it, and new ones built while the game runs.
//!
//! Used by `reflect::register`, `reflect::reflect_tests` and, through `reflect`, the 32-bit bridge. Uses
//! `super::metadata` (properties and malloc'd lists) and `super::super::runtime`.
//!
//! A protocol made with `objc_allocateProtocol` can be filled until it is registered, as on Apple's
//! runtime. It is laid out like a compiled one, so everything here reads both the same way.
//!
//! Main parts, in order: the layout of a protocol, `register`, what a protocol lists, which classes
//! follow it, its properties, and building a new one.

use std::collections::HashSet;
use std::sync::Mutex;

use crate::loader::symbols::{leak, leak_cstr, Registry};

use super::super::runtime::{self, compiled_methods, cstr, lock, Class, Sel};
use super::metadata::{attribute_string, malloc_list, property_records, read_attribute_list};
use super::read;

const PROTOCOL_NAME_OFFSET: usize = 8;
const PROTOCOL_INCLUDED_OFFSET: usize = 16;
const PROTOCOL_REQUIRED_INSTANCE_OFFSET: usize = 24;
const PROTOCOL_REQUIRED_CLASS_OFFSET: usize = 32;
const PROTOCOL_OPTIONAL_INSTANCE_OFFSET: usize = 40;
const PROTOCOL_OPTIONAL_CLASS_OFFSET: usize = 48;
const PROTOCOL_INSTANCE_PROPERTIES_OFFSET: usize = 56;
const PROTOCOL_SIZE_OFFSET: usize = 64;
const PROTOCOL_CLASS_PROPERTIES_OFFSET: usize = 88;
/// The bytes of a whole protocol; older compiled ones end before the class properties.
const PROTOCOL_BYTES: usize = 96;
const PROTOCOL_MAX_DEPTH: usize = 16;
const METHOD_DESCRIPTION_WORDS: usize = 2;
const LIST_HEADER_BYTES: usize = 8;
const POINTER_BYTES: usize = 8;
const METHOD_ENTRY_BYTES: usize = 24;
const PROPERTY_ENTRY_BYTES: usize = 16;
/// The count stands above the entry size in a method or property list's first word.
const LIST_COUNT_SHIFT: usize = 32;

/// Protocols made by `objc_allocateProtocol` and not yet registered: only these may be changed.
static UNDER_CONSTRUCTION: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

/// `objc_method_description { SEL name; char *types; }`.
#[repr(C)]
pub struct MethodDescription {
    name: Sel,
    types: usize,
}

pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("objc_getProtocol", get_protocol as *const () as usize),
        ("objc_copyProtocolList", copy_protocol_list as *const () as usize),
        ("objc_allocateProtocol", allocate_protocol as *const () as usize),
        ("objc_registerProtocol", register_protocol as *const () as usize),
        ("protocol_getName", protocol_get_name as *const () as usize),
        (
            "protocol_conformsToProtocol",
            protocol_conforms_to_protocol as *const () as usize,
        ),
        ("protocol_isEqual", protocol_is_equal as *const () as usize),
        (
            "protocol_getMethodDescription",
            protocol_get_method_description as *const () as usize,
        ),
        (
            "protocol_copyMethodDescriptionList",
            protocol_copy_method_descriptions as *const () as usize,
        ),
        (
            "protocol_copyProtocolList",
            protocol_copy_protocols as *const () as usize,
        ),
        ("protocol_getProperty", get_protocol_property as *const () as usize),
        (
            "protocol_copyPropertyList",
            copy_protocol_properties as *const () as usize,
        ),
        (
            "protocol_copyPropertyList2",
            copy_protocol_properties_of_kind as *const () as usize,
        ),
        (
            "protocol_addMethodDescription",
            add_method_description as *const () as usize,
        ),
        ("protocol_addProtocol", add_included_protocol as *const () as usize),
        ("protocol_addProperty", add_protocol_property as *const () as usize),
        ("class_addProtocol", add_protocol as *const () as usize),
        (
            "class_conformsToProtocol",
            class_conforms_to_protocol as *const () as usize,
        ),
        ("class_copyProtocolList", class_copy_protocol_list as *const () as usize),
    ] {
        registry.function(name, function);
    }
}

// ----- What a protocol lists -----

fn name_of(protocol: usize) -> String {
    unsafe { cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) }
}

/// The protocols this one includes, each the one the runtime knows by that name.
fn included(protocol: usize) -> Vec<usize> {
    unsafe {
        let list = read::<usize>(protocol + PROTOCOL_INCLUDED_OFFSET);
        if list == 0 {
            return Vec::new();
        }
        (0..read::<u64>(list) as usize)
            .map(|index| {
                let child = read::<usize>(list + LIST_HEADER_BYTES + index * POINTER_BYTES);
                match runtime::protocol_named(&name_of(child)) {
                    0 => child,
                    known => known,
                }
            })
            .collect()
    }
}

fn protocol_method_list_offset(required: bool, instance: bool) -> usize {
    match (required, instance) {
        (true, true) => PROTOCOL_REQUIRED_INSTANCE_OFFSET,
        (true, false) => PROTOCOL_REQUIRED_CLASS_OFFSET,
        (false, true) => PROTOCOL_OPTIONAL_INSTANCE_OFFSET,
        (false, false) => PROTOCOL_OPTIONAL_CLASS_OFFSET,
    }
}

/// The protocol's own methods of one kind (not those of the protocols it
/// includes) as objc_method_description { SEL name; char *types; } pairs.
pub(super) extern "C" fn protocol_copy_method_descriptions(
    protocol: usize,
    required: u8,
    instance: u8,
    count: *mut u32,
) -> usize {
    if protocol == 0 {
        return malloc_list(&[], METHOD_DESCRIPTION_WORDS, count);
    }
    let offset = protocol_method_list_offset(required != 0, instance != 0);
    let mut words = Vec::new();
    unsafe {
        let list = read::<usize>(protocol + offset);
        if list != 0 {
            let mut runtime = lock();
            for method in compiled_methods(list) {
                words.push(runtime.sel(&cstr(method.name)));
                words.push(method.types);
            }
        }
    }
    malloc_list(&words, METHOD_DESCRIPTION_WORDS, count)
}

/// The protocols this one includes.
pub(super) extern "C" fn protocol_copy_protocols(protocol: usize, count: *mut u32) -> usize {
    let found = if protocol == 0 { Vec::new() } else { included(protocol) };
    malloc_list(&found, 1, count)
}

extern "C" fn get_protocol(name: *const libc::c_char) -> usize {
    runtime::protocol_or_apples(&unsafe { cstr(name as usize) })
}

extern "C" fn copy_protocol_list(count: *mut u32) -> usize {
    let protocols = lock().protocol_pointers();
    malloc_list(&protocols, 1, count)
}

extern "C" fn protocol_get_name(protocol: usize) -> usize {
    static NIL: &[u8] = b"nil\0";
    if protocol == 0 {
        return NIL.as_ptr() as usize;
    }
    unsafe { read::<usize>(protocol + PROTOCOL_NAME_OFFSET) }
}

/// Looks through the protocol's method list of one kind, then the
/// protocols it includes.
fn find_description(protocol: usize, name: &str, required: bool, instance: bool, depth: usize) -> Option<usize> {
    if protocol == 0 || depth > PROTOCOL_MAX_DEPTH {
        return None;
    }
    let offset = protocol_method_list_offset(required, instance);
    let list = unsafe { read::<usize>(protocol + offset) };
    let methods = unsafe { compiled_methods(list) };
    if let Some(method) = methods.iter().find(|method| unsafe { cstr(method.name) } == name) {
        return Some(method.types);
    }
    included(protocol)
        .into_iter()
        .find_map(|child| find_description(child, name, required, instance, depth + 1))
}

extern "C" fn protocol_get_method_description(
    protocol: usize,
    selector: Sel,
    required: u8,
    instance: u8,
) -> MethodDescription {
    if protocol == 0 || selector == 0 {
        return MethodDescription { name: 0, types: 0 };
    }
    let name = lock().sel_name(selector);
    match find_description(protocol, &name, required != 0, instance != 0, 0) {
        Some(types) => MethodDescription { name: selector, types },
        None => MethodDescription { name: 0, types: 0 },
    }
}

// ----- Which classes follow it -----

/// Adds a protocol unless the class itself already takes it on.
extern "C" fn add_protocol(class: Class, protocol: usize) -> bool {
    if class == 0 || protocol == 0 {
        return false;
    }
    let target = name_of(protocol);
    let mut runtime = lock();
    let Some(record) = runtime.classes.get_mut(&class) else {
        return false;
    };
    if record
        .protocols
        .iter()
        .any(|&adopted| runtime::protocol_matches(adopted, &target, 0))
    {
        return false;
    }
    record.protocols.push(protocol);
    true
}

extern "C" fn protocol_conforms_to_protocol(protocol: usize, other: usize) -> bool {
    if protocol == 0 || other == 0 {
        return false;
    }
    runtime::protocol_matches(protocol, &name_of(other), 0)
}

extern "C" fn protocol_is_equal(protocol: usize, other: usize) -> bool {
    if protocol == other {
        return true;
    }
    if protocol == 0 || other == 0 {
        return false;
    }
    name_of(protocol) == name_of(other)
}

extern "C" fn class_conforms_to_protocol(class: Class, protocol: usize) -> bool {
    if class == 0 || protocol == 0 {
        return false;
    }
    runtime::conforms_itself(class, protocol)
}

extern "C" fn class_copy_protocol_list(class: Class, count: *mut u32) -> usize {
    let protocols = if class == 0 {
        Vec::new()
    } else {
        lock()
            .classes
            .get(&class)
            .map(|record| record.protocols.clone())
            .unwrap_or_default()
    };
    malloc_list(&protocols, 1, count)
}

// ----- Properties -----

/// The protocol's property list for instance or class properties (0 for none).
fn property_list(protocol: usize, instance: bool) -> usize {
    unsafe {
        if instance {
            return read::<usize>(protocol + PROTOCOL_INSTANCE_PROPERTIES_OFFSET);
        }
        let size = read::<u32>(protocol + PROTOCOL_SIZE_OFFSET) as usize;
        if size < PROTOCOL_CLASS_PROPERTIES_OFFSET + POINTER_BYTES {
            return 0;
        }
        read::<usize>(protocol + PROTOCOL_CLASS_PROPERTIES_OFFSET)
    }
}

fn find_protocol_property(protocol: usize, name: &str, instance: bool, depth: usize) -> usize {
    if depth > PROTOCOL_MAX_DEPTH {
        return 0;
    }
    property_records(property_list(protocol, instance))
        .into_iter()
        .find(|&property| unsafe { cstr(read::<usize>(property)) } == name)
        .or_else(|| {
            included(protocol)
                .into_iter()
                .map(|child| find_protocol_property(child, name, instance, depth + 1))
                .find(|&found| found != 0)
        })
        .unwrap_or(0)
}

/// As Apple's runtime, which finds required properties only.
pub(super) extern "C" fn get_protocol_property(
    protocol: usize,
    name: *const libc::c_char,
    required: u8,
    instance: u8,
) -> usize {
    if protocol == 0 || name.is_null() || required == 0 {
        return 0;
    }
    let name = unsafe { cstr(name as usize) };
    find_protocol_property(protocol, &name, instance != 0, 0)
}

extern "C" fn copy_protocol_properties_of_kind(protocol: usize, count: *mut u32, required: u8, instance: u8) -> usize {
    let found = if protocol == 0 || required == 0 {
        Vec::new()
    } else {
        property_records(property_list(protocol, instance != 0))
    };
    malloc_list(&found, 1, count)
}

extern "C" fn copy_protocol_properties(protocol: usize, count: *mut u32) -> usize {
    copy_protocol_properties_of_kind(protocol, count, 1, 1)
}

// ----- Building a new one -----

fn building() -> std::sync::MutexGuard<'static, Option<HashSet<usize>>> {
    UNDER_CONSTRUCTION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn is_under_construction(protocol: usize) -> bool {
    building().as_ref().is_some_and(|set| set.contains(&protocol))
}

/// Whether `protocol` may still be changed; says so in the log when it may not.
fn changeable(protocol: usize, call: &str) -> bool {
    if protocol == 0 {
        return false;
    }
    let open = is_under_construction(protocol);
    if !open {
        crate::log!("{call}: protocol {} is not under construction", name_of(protocol));
    }
    open
}

/// A new, empty protocol, not yet known by its name; nil when the name is taken.
pub(super) extern "C" fn allocate_protocol(name: *const libc::c_char) -> usize {
    if name.is_null() {
        return 0;
    }
    let text = unsafe { cstr(name as usize) };
    if runtime::protocol_or_apples(&text) != 0 {
        return 0;
    }
    let mut words = [0usize; PROTOCOL_BYTES / POINTER_BYTES];
    words[PROTOCOL_NAME_OFFSET / POINTER_BYTES] = leak_cstr(&text);
    words[PROTOCOL_SIZE_OFFSET / POINTER_BYTES] = PROTOCOL_BYTES;
    let protocol = leak(words);
    building().get_or_insert_with(HashSet::new).insert(protocol);
    protocol
}

pub(super) extern "C" fn register_protocol(protocol: usize) {
    if protocol == 0 {
        return;
    }
    if !building().as_mut().is_some_and(|set| set.remove(&protocol)) {
        crate::log!(
            "objc_registerProtocol: protocol {} was registered already or not made by objc_allocateProtocol",
            name_of(protocol)
        );
        return;
    }
    runtime::register_protocol(&name_of(protocol), protocol);
}

/// Puts a new list with one more entry in the protocol's place for it. The old list stays, since the
/// game may hold an entry of it.
fn grow_list(protocol: usize, offset: usize, entry_bytes: usize, entry: &[usize]) {
    let old = unsafe { read::<usize>(protocol + offset) };
    let count = if old == 0 {
        0
    } else {
        unsafe { read::<u64>(old) as usize >> LIST_COUNT_SHIFT }
    };
    let words = entry_bytes / POINTER_BYTES;
    let mut list = vec![0usize; 1 + (count + 1) * words];
    list[0] = entry_bytes | ((count + 1) << LIST_COUNT_SHIFT);
    for (index, slot) in list.iter_mut().skip(1).take(count * words).enumerate() {
        *slot = unsafe { read::<usize>(old + LIST_HEADER_BYTES + index * POINTER_BYTES) };
    }
    list[1 + count * words..].copy_from_slice(entry);
    let list = Box::leak(list.into_boxed_slice()).as_ptr() as usize;
    unsafe { ((protocol + offset) as *mut usize).write_unaligned(list) };
}

pub(super) extern "C" fn add_method_description(
    protocol: usize,
    selector: Sel,
    types: *const libc::c_char,
    required: u8,
    instance: u8,
) {
    if selector == 0 || !changeable(protocol, "protocol_addMethodDescription") {
        return;
    }
    let types = if types.is_null() {
        String::new()
    } else {
        unsafe { cstr(types as usize) }
    };
    let offset = protocol_method_list_offset(required != 0, instance != 0);
    grow_list(protocol, offset, METHOD_ENTRY_BYTES, &[selector, leak_cstr(&types), 0]);
}

/// Includes a finished protocol in one still being built.
pub(super) extern "C" fn add_included_protocol(protocol: usize, addition: usize) {
    if addition == 0 || !changeable(protocol, "protocol_addProtocol") {
        return;
    }
    if is_under_construction(addition) {
        crate::log!(
            "protocol_addProtocol: {} is still under construction",
            name_of(addition)
        );
        return;
    }
    // A protocol list is a count followed by the protocols.
    let old = unsafe { read::<usize>(protocol + PROTOCOL_INCLUDED_OFFSET) };
    let count = if old == 0 {
        0
    } else {
        unsafe { read::<u64>(old) as usize }
    };
    let mut list = vec![count + 1];
    list.extend((0..count).map(|index| unsafe { read::<usize>(old + LIST_HEADER_BYTES + index * POINTER_BYTES) }));
    list.push(addition);
    let list = Box::leak(list.into_boxed_slice()).as_ptr() as usize;
    unsafe { ((protocol + PROTOCOL_INCLUDED_OFFSET) as *mut usize).write_unaligned(list) };
}

/// Adds a required property; like Apple's runtime, optional ones are not kept.
pub(super) extern "C" fn add_protocol_property(
    protocol: usize,
    name: *const libc::c_char,
    attributes: usize,
    count: u32,
    required: u8,
    instance: u8,
) {
    if name.is_null() || !changeable(protocol, "protocol_addProperty") || required == 0 {
        return;
    }
    let pairs = if attributes == 0 {
        Vec::new()
    } else {
        unsafe { read_attribute_list(attributes, count) }
    };
    let offset = if instance != 0 {
        PROTOCOL_INSTANCE_PROPERTIES_OFFSET
    } else {
        PROTOCOL_CLASS_PROPERTIES_OFFSET
    };
    let entry = [
        leak_cstr(&unsafe { cstr(name as usize) }),
        leak_cstr(&attribute_string(&pairs)),
    ];
    grow_list(protocol, offset, PROPERTY_ENTRY_BYTES, &entry);
}
