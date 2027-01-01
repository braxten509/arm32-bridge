//! Runtime inspection of Objective-C properties, and the malloc'd lists reflection hands out.
//!
//! Used by `reflect::register`, `reflect::protocols`, `reflect::reflect_tests`, and framework helpers
//! (`fw/object.rs` and `fw/nib.rs` via `get_instance_variable`). Uses `super::super::runtime` and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: layout offsets and dynamic-property table, property attribute
//! formatting/parsing, symbol registration, malloc'd lists, and property reflection.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::loader::symbols::{leak, leak_cstr, Registry};

use super::super::runtime::{cstr, lock, Class};
use super::{class_read_only, read};

pub use super::ivars::get_instance_variable;
#[cfg(feature = "own_tests")]
pub(super) use super::ivars::{object_get_indexed_ivars, object_get_ivar};

const CLASS_RO_PROPERTIES_OFFSET: usize = 64;
const LIST_COUNT_OFFSET: usize = 4;
const LIST_HEADER_BYTES: usize = 8;
const POINTER_BYTES: usize = 8;
const PROPERTY_ATTRIBUTES_OFFSET: usize = 8;
const ATTRIBUTE_RECORD_BYTES: usize = 16;

/// Properties added with class_addProperty: property_t { name; attributes }.
static ADDED_PROPERTIES: Mutex<Option<HashMap<Class, Vec<(String, usize)>>>> = Mutex::new(None);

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

pub(super) fn register(registry: &mut Registry) {
    registry.function("class_getProperty", get_property as usize);
    registry.function("class_addProperty", add_property as usize);
    registry.function("class_copyPropertyList", copy_property_list as usize);
    registry.function("class_replaceProperty", replace_property as usize);
    registry.function("property_copyAttributeList", copy_attribute_list as usize);
    registry.function("property_copyAttributeValue", copy_attribute_value as usize);
}

/// A malloc'd array of records of `record_words` 8-byte words each, ended by
/// one all-zero record as Apple's lists are (callers without a count walk to
/// it), or 0 for none. The caller frees it with free().
pub(super) fn malloc_list(items: &[usize], record_words: usize, count: *mut u32) -> usize {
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
pub(super) fn property_records(list: usize) -> Vec<usize> {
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

/// What a class says about a property it declares, such as `T@"NSString",C,D,N`.
pub fn property_attributes(class: Class, name: &str) -> Option<String> {
    match find_property(class, name) {
        0 => None,
        property => Some(unsafe { cstr(read::<usize>(property + POINTER_BYTES)) }),
    }
}

extern "C" fn get_property(class: Class, name: *const libc::c_char) -> usize {
    if class == 0 || name.is_null() {
        return 0;
    }
    find_property(class, &unsafe { cstr(name as usize) })
}

/// Takes in the properties a category adds to `class`; they are listed before the class's own.
pub fn add_category_properties(class: Class, list: usize) {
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
pub(super) unsafe fn read_attribute_list(list: usize, count: u32) -> Vec<(String, String)> {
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

/// Gives a property new attributes where it is declared (a parent class too), or adds it to the class.
extern "C" fn replace_property(class: Class, name: *const libc::c_char, attributes: usize, count: u32) {
    if class == 0 || name.is_null() {
        return;
    }
    let property = find_property(class, &unsafe { cstr(name as usize) });
    if property == 0 {
        add_property(class, name, attributes, count);
        return;
    }
    let pairs = if attributes == 0 {
        Vec::new()
    } else {
        unsafe { read_attribute_list(attributes, count) }
    };
    let text = leak_cstr(&attribute_string(&pairs));
    unsafe { ((property + PROPERTY_ATTRIBUTES_OFFSET) as *mut usize).write_unaligned(text) };
}

/// A class made as a copy of another keeps the properties added to that one.
pub(super) fn copy_added_properties(original: Class, copy: Class) {
    let mut added = ADDED_PROPERTIES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(table) = added.as_mut() {
        if let Some(properties) = table.get(&original).cloned() {
            table.insert(copy, properties);
        }
    }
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
