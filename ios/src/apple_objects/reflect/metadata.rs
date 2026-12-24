//! Runtime inspection of Objective-C instance variables, protocols, and properties.
//!
//! Used by `reflect::register`, `reflect::reflect_tests`, and framework helpers (`fw/object.rs`
//! and `fw/nib.rs` via `get_instance_variable`). Uses `super::super::runtime` and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: layout offsets and dynamic-property table, `MethodDescription`,
//! property attribute formatting/parsing, symbol registration, instance-variable lookups,
//! protocol reflection, and property reflection.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::loader::symbols::{leak, leak_cstr, Registry};

use super::super::runtime::{self, cstr, lock, Class, Id, Sel};
use super::accessors::ivar_get_offset;
use super::{class_read_only, read};

const CLASS_RO_IVARS_OFFSET: usize = 48;
const CLASS_RO_PROPERTIES_OFFSET: usize = 64;
const LIST_COUNT_OFFSET: usize = 4;
const LIST_HEADER_BYTES: usize = 8;
const METHOD_LIST_ENTRY_SIZE_MASK: u32 = !3;
const IVAR_NAME_OFFSET: usize = 8;
const POINTER_BYTES: usize = 8;
const WORD_ALIGN_ROUND: usize = 7;
const WORD_ALIGN_MASK: usize = !7;
const PROTOCOL_NAME_OFFSET: usize = 8;
const PROTOCOL_INCLUDED_OFFSET: usize = 16;
const PROTOCOL_REQUIRED_INSTANCE_OFFSET: usize = 24;
const PROTOCOL_REQUIRED_CLASS_OFFSET: usize = 32;
const PROTOCOL_OPTIONAL_INSTANCE_OFFSET: usize = 40;
const PROTOCOL_OPTIONAL_CLASS_OFFSET: usize = 48;
const PROTOCOL_MAX_DEPTH: usize = 16;
const METHOD_ENTRY_TYPES_OFFSET: usize = 8;
const METHOD_DESCRIPTION_WORDS: usize = 2;
const PROPERTY_ATTRIBUTES_OFFSET: usize = 8;
const ATTRIBUTE_RECORD_BYTES: usize = 16;

/// Properties added with class_addProperty: property_t { name; attributes }.
static ADDED_PROPERTIES: Mutex<Option<HashMap<Class, Vec<(String, usize)>>>> = Mutex::new(None);

#[repr(C)]
pub struct MethodDescription {
    name: Sel,
    types: usize,
}

/// Apple's attribute string: one letter (or a "quoted" longer name) then
/// the value, separated by commas, e.g. T@"NSString",C,V_title.
pub fn attribute_string(attributes: &[(String, String)]) -> String {
    attributes
        .iter()
        .map(|(name, value)| {
            if name.len() > 1 {
                format!("\"{name}\"{value}")
            } else {
                format!("{name}{value}")
            }
        })
        .collect::<Vec<_>>()
        .join(",")
}

/// Reads an attribute string back into (name, value) pairs.
pub fn parse_attributes(text: &str) -> Vec<(String, String)> {
    let mut output = Vec::new();
    for part in text.split(',').filter(|part| !part.is_empty()) {
        if let Some(rest) = part.strip_prefix('"') {
            let end = rest.find('"').unwrap_or(rest.len());
            let value = rest.get(end + 1..).unwrap_or("");
            output.push((rest[..end].to_string(), value.to_string()));
        } else {
            let split = part.chars().next().map(|character| character.len_utf8()).unwrap_or(0);
            output.push((part[..split].to_string(), part[split..].to_string()));
        }
    }
    output
}

/// ivar_t { int32_t *offset; const char *name; const char *type; u32 alignment; u32 size; }
pub(crate) extern "C" fn get_instance_variable(class: Class, name: *const libc::c_char) -> usize {
    if class == 0 || name.is_null() {
        return 0;
    }
    let wanted = unsafe { cstr(name as usize) };
    let runtime = lock();
    let mut current = class;
    while let Some(record) = runtime.classes.get(&current) {
        unsafe {
            let ivars = read::<usize>(class_read_only(current) + CLASS_RO_IVARS_OFFSET);
            if ivars != 0 {
                let entry_size = read::<u32>(ivars) as usize;
                let count = read::<u32>(ivars + LIST_COUNT_OFFSET) as usize;
                for index in 0..count {
                    let entry = ivars + LIST_HEADER_BYTES + index * entry_size;
                    if cstr(read::<usize>(entry + IVAR_NAME_OFFSET)) == wanted {
                        return entry;
                    }
                }
            }
        }
        current = record.superclass;
    }
    0
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("class_getInstanceVariable", get_instance_variable as usize);
    registry.function("class_getProperty", get_property as usize);
    registry.function("class_copyIvarList", copy_ivar_list as usize);
    registry.function("object_getIvar", object_get_ivar as usize);
    registry.function("object_getIndexedIvars", object_get_indexed_ivars as usize);
    registry.function("objc_getProtocol", get_protocol as usize);
    registry.function("objc_copyProtocolList", copy_protocol_list as usize);
    registry.function("protocol_getName", protocol_get_name as usize);
    registry.function("protocol_conformsToProtocol", protocol_conforms_to_protocol as usize);
    registry.function("protocol_isEqual", protocol_is_equal as usize);
    registry.function(
        "protocol_getMethodDescription",
        protocol_get_method_description as usize,
    );
    registry.function(
        "protocol_copyMethodDescriptionList",
        protocol_copy_method_descriptions as usize,
    );
    registry.function("protocol_copyProtocolList", protocol_copy_protocols as usize);
    registry.function("class_addProtocol", add_protocol as usize);
    registry.function("class_conformsToProtocol", class_conforms_to_protocol as usize);
    registry.function("class_copyProtocolList", class_copy_protocol_list as usize);
    registry.function("class_addProperty", add_property as usize);
    registry.function("class_copyPropertyList", copy_property_list as usize);
    registry.function("property_copyAttributeList", copy_attribute_list as usize);
    registry.function("property_copyAttributeValue", copy_attribute_value as usize);
}

pub(super) extern "C" fn object_get_ivar(object: Id, ivar: usize) -> Id {
    if object == 0 || ivar == 0 {
        return 0;
    }
    unsafe { read::<usize>((object as isize + ivar_get_offset(ivar)) as usize) }
}

/// The bytes after the object's own fields (its class's size, word-aligned).
pub(super) extern "C" fn object_get_indexed_ivars(object: Id) -> usize {
    if object == 0 {
        return 0;
    }
    let runtime = lock();
    match runtime.classes.get(&runtime.class_of(object)) {
        Some(record) => object + ((record.instance_size + WORD_ALIGN_ROUND) & WORD_ALIGN_MASK),
        None => 0,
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
            let entry_size = (read::<u32>(list) & METHOD_LIST_ENTRY_SIZE_MASK) as usize;
            let mut runtime = lock();
            for index in 0..read::<u32>(list + LIST_COUNT_OFFSET) as usize {
                let entry = list + LIST_HEADER_BYTES + index * entry_size;
                words.push(runtime.sel(&cstr(read::<usize>(entry))));
                words.push(read::<usize>(entry + METHOD_ENTRY_TYPES_OFFSET));
            }
        }
    }
    malloc_list(&words, METHOD_DESCRIPTION_WORDS, count)
}

/// The protocols this one includes, as the runtime knows them by name.
pub(super) extern "C" fn protocol_copy_protocols(protocol: usize, count: *mut u32) -> usize {
    let mut found = Vec::new();
    if protocol != 0 {
        unsafe {
            let included = read::<usize>(protocol + PROTOCOL_INCLUDED_OFFSET);
            if included != 0 {
                for index in 0..read::<u64>(included) as usize {
                    let child = read::<usize>(included + LIST_HEADER_BYTES + index * POINTER_BYTES);
                    let known = runtime::protocol_named(&cstr(read::<usize>(child + PROTOCOL_NAME_OFFSET)));
                    found.push(if known != 0 { known } else { child });
                }
            }
        }
    }
    malloc_list(&found, 1, count)
}

extern "C" fn get_protocol(name: *const libc::c_char) -> usize {
    runtime::protocol_named(&unsafe { cstr(name as usize) })
}

extern "C" fn protocol_get_name(protocol: usize) -> usize {
    static NIL: &[u8] = b"nil\0";
    if protocol == 0 {
        return NIL.as_ptr() as usize;
    }
    unsafe { read::<usize>(protocol + PROTOCOL_NAME_OFFSET) }
}

fn protocol_method_list_offset(required: bool, instance: bool) -> usize {
    match (required, instance) {
        (true, true) => PROTOCOL_REQUIRED_INSTANCE_OFFSET,
        (true, false) => PROTOCOL_REQUIRED_CLASS_OFFSET,
        (false, true) => PROTOCOL_OPTIONAL_INSTANCE_OFFSET,
        (false, false) => PROTOCOL_OPTIONAL_CLASS_OFFSET,
    }
}

/// Looks through the protocol's method list of one kind, then the
/// protocols it includes.
fn find_description(protocol: usize, name: &str, required: bool, instance: bool, depth: usize) -> Option<usize> {
    if protocol == 0 || depth > PROTOCOL_MAX_DEPTH {
        return None;
    }
    let offset = protocol_method_list_offset(required, instance);
    unsafe {
        let list = read::<usize>(protocol + offset);
        if list != 0 {
            let entry_size = (read::<u32>(list) & METHOD_LIST_ENTRY_SIZE_MASK) as usize;
            let count = read::<u32>(list + LIST_COUNT_OFFSET) as usize;
            for index in 0..count {
                let entry = list + LIST_HEADER_BYTES + index * entry_size;
                if cstr(read::<usize>(entry)) == name {
                    return Some(read::<usize>(entry + METHOD_ENTRY_TYPES_OFFSET));
                }
            }
        }
        let included = read::<usize>(protocol + PROTOCOL_INCLUDED_OFFSET);
        if included != 0 {
            let count = read::<u64>(included) as usize;
            for index in 0..count {
                let child = read::<usize>(included + LIST_HEADER_BYTES + index * POINTER_BYTES);
                if let Some(types) = find_description(child, name, required, instance, depth + 1) {
                    return Some(types);
                }
            }
        }
    }
    None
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

/// A malloc'd array of records of `record_words` 8-byte words each, ended by
/// one all-zero record as Apple's lists are (callers without a count walk to
/// it), or 0 for none. The caller frees it with free().
fn malloc_list(items: &[usize], record_words: usize, count: *mut u32) -> usize {
    if !count.is_null() {
        unsafe { *count = (items.len() / record_words) as u32 };
    }
    if items.is_empty() {
        return 0;
    }
    let list = unsafe { libc::calloc(items.len() + record_words, POINTER_BYTES) } as *mut usize;
    for (index, &item) in items.iter().enumerate() {
        unsafe { *list.add(index) = item };
    }
    list as usize
}

/// Adds a protocol unless the class itself already takes it on.
extern "C" fn add_protocol(class: Class, protocol: usize) -> bool {
    if class == 0 || protocol == 0 {
        return false;
    }
    let target = unsafe { cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) };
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

/// The property of that name the class or a parent declares (compiled or added), or 0.
fn find_property(class: Class, name: &str) -> usize {
    // The chain is read first: the two tables are never locked together here.
    let chain: Vec<Class> = {
        let runtime = lock();
        std::iter::successors(Some(class), |current| {
            runtime.classes.get(current).map(|record| record.superclass)
        })
        .take_while(|current| runtime.classes.contains_key(current))
        .collect()
    };
    let added = ADDED_PROPERTIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    for current in chain {
        let found = added
            .as_ref()
            .and_then(|table| table.get(&current))
            .and_then(|list| list.iter().find(|(property_name, _)| property_name == name));
        if let Some(&(_, property)) = found {
            return property;
        }
        let compiled = unsafe { read::<usize>(class_read_only(current) + CLASS_RO_PROPERTIES_OFFSET) };
        let found = property_records(compiled)
            .into_iter()
            .find(|&property| unsafe { cstr(read::<usize>(property)) } == name);
        if let Some(property) = found {
            return property;
        }
    }
    0
}

/// The property_t records of a compiled property list.
fn property_records(list: usize) -> Vec<usize> {
    if list == 0 {
        return Vec::new();
    }
    let (entry_size, count) = unsafe {
        (
            read::<u32>(list) as usize,
            read::<u32>(list + LIST_COUNT_OFFSET) as usize,
        )
    };
    (0..count)
        .map(|index| list + LIST_HEADER_BYTES + index * entry_size)
        .collect()
}

extern "C" fn get_property(class: Class, name: *const libc::c_char) -> usize {
    if class == 0 || name.is_null() {
        return 0;
    }
    find_property(class, &unsafe { cstr(name as usize) })
}

/// Takes in the properties a category adds to `class`; they are listed before the class's own.
pub(crate) fn add_category_properties(class: Class, list: usize) {
    let records = property_records(list);
    if records.is_empty() {
        return;
    }
    let mut added = ADDED_PROPERTIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let properties = added.get_or_insert_with(HashMap::new).entry(class).or_default();
    for property in records {
        properties.push((unsafe { cstr(read::<usize>(property)) }, property));
    }
}

/// objc_property_attribute_t { const char *name; const char *value; }
unsafe fn read_attribute_list(list: usize, count: u32) -> Vec<(String, String)> {
    (0..count as usize)
        .map(|i| {
            let entry = list + i * ATTRIBUTE_RECORD_BYTES;
            (cstr(read::<usize>(entry)), cstr(read::<usize>(entry + POINTER_BYTES)))
        })
        .collect()
}

extern "C" fn add_property(class: Class, name: *const libc::c_char, attributes: usize, count: u32) -> bool {
    if class == 0 || name.is_null() || !lock().classes.contains_key(&class) {
        return false;
    }
    let name = unsafe { cstr(name as usize) };
    if find_property(class, &name) != 0 {
        return false;
    }
    let pairs = if attributes == 0 {
        Vec::new()
    } else {
        unsafe { read_attribute_list(attributes, count) }
    };
    let property = leak([leak_cstr(&name), leak_cstr(&attribute_string(&pairs))]);
    ADDED_PROPERTIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .entry(class)
        .or_default()
        .push((name, property));
    true
}

/// One malloc'd block: the attribute records, an empty record, then the
/// strings they point at (the caller frees it with free()).
extern "C" fn copy_attribute_list(property: usize, count: *mut u32) -> usize {
    let set_count = |total: usize| {
        if !count.is_null() {
            unsafe { *count = total as u32 };
        }
    };
    set_count(0);
    if property == 0 {
        return 0;
    }
    let pairs = parse_attributes(&unsafe { cstr(read::<usize>(property + PROPERTY_ATTRIBUTES_OFFSET)) });
    if pairs.is_empty() {
        return 0;
    }
    let table = (pairs.len() + 1) * ATTRIBUTE_RECORD_BYTES;
    let text: usize = pairs.iter().map(|(name, value)| name.len() + value.len() + 2).sum();
    let block = unsafe { libc::calloc(1, table + text) } as usize;
    let mut cursor = block + table;
    let mut put = |slice: &str| unsafe {
        std::ptr::copy_nonoverlapping(slice.as_ptr(), cursor as *mut u8, slice.len());
        let start = cursor;
        cursor += slice.len() + 1;
        start
    };
    for (index, (name, value)) in pairs.iter().enumerate() {
        let (name_address, value_address) = (put(name), put(value));
        unsafe {
            *((block + index * ATTRIBUTE_RECORD_BYTES) as *mut usize) = name_address;
            *((block + index * ATTRIBUTE_RECORD_BYTES + POINTER_BYTES) as *mut usize) = value_address;
        }
    }
    set_count(pairs.len());
    block
}

extern "C" fn copy_ivar_list(class: Class, count: *mut u32) -> usize {
    let mut found = Vec::new();
    if class != 0 && lock().classes.contains_key(&class) {
        unsafe {
            let ivars = read::<usize>(class_read_only(class) + CLASS_RO_IVARS_OFFSET);
            if ivars != 0 {
                let entry_size = read::<u32>(ivars) as usize;
                let total = read::<u32>(ivars + LIST_COUNT_OFFSET) as usize;
                for index in 0..total {
                    found.push(ivars + LIST_HEADER_BYTES + index * entry_size);
                }
            }
        }
    }
    malloc_list(&found, 1, count)
}

extern "C" fn copy_protocol_list(count: *mut u32) -> usize {
    let protocols = lock().protocol_pointers();
    malloc_list(&protocols, 1, count)
}

extern "C" fn protocol_conforms_to_protocol(protocol: usize, other: usize) -> bool {
    if protocol == 0 || other == 0 {
        return false;
    }
    let target = unsafe { cstr(read::<usize>(other + PROTOCOL_NAME_OFFSET)) };
    runtime::protocol_matches(protocol, &target, 0)
}

extern "C" fn protocol_is_equal(protocol: usize, other: usize) -> bool {
    if protocol == other {
        return true;
    }
    if protocol == 0 || other == 0 {
        return false;
    }
    let left = unsafe { cstr(read::<usize>(protocol + PROTOCOL_NAME_OFFSET)) };
    let right = unsafe { cstr(read::<usize>(other + PROTOCOL_NAME_OFFSET)) };
    left == right
}

extern "C" fn class_conforms_to_protocol(class: Class, protocol: usize) -> bool {
    if class == 0 || protocol == 0 {
        return false;
    }
    runtime::conforms(class, protocol)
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

extern "C" fn copy_property_list(class: Class, count: *mut u32) -> usize {
    let mut properties = Vec::new();
    if class != 0 && lock().classes.contains_key(&class) {
        if let Some(added) = ADDED_PROPERTIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .and_then(|table| table.get(&class))
        {
            properties.extend(added.iter().map(|(_, property)| *property));
        }
        unsafe {
            let list = read::<usize>(class_read_only(class) + CLASS_RO_PROPERTIES_OFFSET);
            if list != 0 {
                let entry_size = read::<u32>(list) as usize;
                let total = read::<u32>(list + LIST_COUNT_OFFSET) as usize;
                for index in 0..total {
                    properties.push(list + LIST_HEADER_BYTES + index * entry_size);
                }
            }
        }
    }
    malloc_list(&properties, 1, count)
}

extern "C" fn copy_attribute_value(property: usize, attribute_name: *const libc::c_char) -> *mut libc::c_char {
    if property == 0 || attribute_name.is_null() {
        return std::ptr::null_mut();
    }
    let wanted = unsafe { cstr(attribute_name as usize) };
    let pairs = parse_attributes(&unsafe { cstr(read::<usize>(property + PROPERTY_ATTRIBUTES_OFFSET)) });
    let Some((_, value)) = pairs.into_iter().find(|(name, _)| name == &wanted) else {
        return std::ptr::null_mut();
    };
    let block = unsafe { libc::calloc(value.len() + 1, 1) } as *mut u8;
    if !block.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(value.as_ptr(), block, value.len()) };
    }
    block as *mut libc::c_char
}
