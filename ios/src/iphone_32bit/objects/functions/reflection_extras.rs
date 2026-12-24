//! Extended 32-bit Objective-C reflection: class lists, swizzling, and method/property metadata.
//!
//! Companion module to `reflection` and `reflection_protocols` used by `objects::functions`.
//! Implements `objc_getClassList`, `objc_copyClassList`, `objc_copyClassNamesForImage`,
//! `object_getIndexedIvars`, `class_isMetaClass`, `class_copyMethodList`, `class_copyIvarList`,
//! method swizzling/type queries, and property attribute inspection.
//!
//! Uses `super::{reflection, reflection_protocols}`, `super::super::{bridge, classes, mirror}`,
//! `crate::apple_objects`, and `crate::iphone_32bit::main_image`.
//!
//! Main parts, in order: 32-bit ABI constants, class-list and indexed-ivar functions, method
//! swizzling and encoding helpers, property attribute queries, and guest-memory helpers.

use std::collections::HashSet;

use crate::apple_objects::{reflect, runtime};
use crate::iphone_32bit::main_image;

use super::super::bridge::{framework_row, message_stub, Bridge};
use super::super::classes::Lookup;
use super::super::mirror;
use super::reflection::{
    cache_method_entry, class_named, framework_instance_size, ivar_entry, method_owner, update_cached_method_imp,
    CLASS_DATA_MASK, CLASS_DATA_OFFSET, CLASS_RO_META_FLAG, CLASS_RO_NAME_OFFSET,
};
use super::reflection_protocols;
use super::{ok, Ctx, Words};

const WORD_BYTES: u32 = 4;
const WORD_ALIGN_ROUND: u32 = 3;
const WORD_ALIGN_MASK: u32 = !3;
const CLASS_STRUCT_BYTES: u32 = 20;
const METHOD_TYPES_OFFSET: u32 = 4;
const METHOD_IMP_OFFSET: u32 = 8;
const PROPERTY_ATTRIBUTES_OFFSET: u32 = 4;
const PROPERTY_ATTRIBUTE_BYTES: u32 = 8;
const DEFAULT_METHOD_ARGUMENTS: u32 = 2;

/// Implements `objc_getRequiredClass(name)`, faulting if the class does not exist.
pub(super) fn required_class(context: &Ctx, words: Words) -> Result<u64, String> {
    let name = context.cstr(words(0));
    let class = class_named(context, &name);
    if class == 0 {
        return Err(format!("objc_getRequiredClass: no class {name}"));
    }
    ok(class)
}

/// Implements `class_isMetaClass(class)` for both game classes and framework class copies.
pub(super) fn is_meta_class(context: &Ctx, words: Words) -> Result<u64, String> {
    let class = words(0);
    if class == 0 {
        return ok(0);
    }
    if let Some(meta) = context.lock().classes.class(class).map(|entry| entry.meta) {
        return ok(u32::from(meta));
    }
    let read_only = context.word(class + CLASS_DATA_OFFSET) & CLASS_DATA_MASK;
    ok(u32::from(
        read_only != 0 && context.word(read_only) & CLASS_RO_META_FLAG != 0,
    ))
}

/// Implements `objc_getClassList(buffer, buffer_count) -> i32`.
pub(super) fn get_class_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let (buffer, buffer_count) = (words(0), words(1) as i32);
    let classes = all_registered_classes(context);
    if buffer != 0 && buffer_count > 0 {
        let copy_count = classes.len().min(buffer_count as usize);
        let bytes: Vec<u8> = classes
            .iter()
            .take(copy_count)
            .flat_map(|class| class.to_le_bytes())
            .collect();
        context.g.write(buffer, &bytes);
    }
    ok(classes.len() as u32)
}

/// Implements `objc_copyClassList(out_count) -> Class *`.
pub(super) fn copy_class_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let classes = all_registered_classes(context);
    ok(write_word_list(context, &classes, words(0)))
}

/// Implements `objc_copyClassNamesForImage(image, out_count) -> const char **`.
pub(super) fn copy_class_names_for_image(context: &Ctx, words: Words) -> Result<u64, String> {
    let (image_pointer, count_pointer) = (words(0), words(1));
    if count_pointer != 0 {
        context.set_word(count_pointer, 0);
    }
    if image_pointer == 0 {
        return ok(0);
    }
    let requested_path = context.cstr(image_pointer);
    let main_path = main_image().map(|image| image.2.clone()).unwrap_or_default();
    if !main_path.is_empty() && requested_path != main_path {
        return ok(0);
    }
    let names: Vec<String> = context
        .lock()
        .classes
        .all_classes()
        .into_iter()
        .map(|entry| entry.name.clone())
        .collect();
    let pointers: Vec<u32> = names.iter().map(|name| context.name(name)).collect();
    ok(write_word_list(context, &pointers, count_pointer))
}

/// Implements `object_getIndexedIvars(object) -> void *`.
pub(super) fn object_indexed_ivars(context: &Ctx, words: Words) -> Result<u64, String> {
    let object = words(0);
    if object == 0 {
        return ok(0);
    }
    let is_class = {
        let bridge = context.lock();
        bridge.classes.class(object).is_some() || reflection_protocols::is_dynamic_class(context, object)
    };
    if is_class {
        return ok(object + CLASS_STRUCT_BYTES);
    }
    let class = context.word(object);
    let size = context
        .lock()
        .classes
        .class(class)
        .map(|entry| entry.instance_size)
        .unwrap_or_else(|| framework_instance_size(context, class));
    let aligned = (size.max(WORD_BYTES) + WORD_ALIGN_ROUND) & WORD_ALIGN_MASK;
    ok(object + aligned)
}

/// Implements `class_copyMethodList(class, out_count) -> Method *`.
pub(super) fn copy_method_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, count_pointer) = (words(0), words(1));
    let mut bridge = context.lock();
    let methods = bridge.classes.methods_of(class);
    let entries: Vec<u32> = methods
        .into_iter()
        .map(|(name, method)| cache_method_entry(context, &mut bridge, class, &name, method.imp, &method.types))
        .collect();
    drop(bridge);
    ok(write_word_list(context, &entries, count_pointer))
}

/// Implements `class_copyIvarList(class, out_count) -> Ivar *`.
pub(super) fn copy_ivar_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, count_pointer) = (words(0), words(1));
    let ivars = context
        .lock()
        .classes
        .class(class)
        .map(|entry| entry.ivars.clone())
        .unwrap_or_default();
    let entries: Vec<u32> = ivars.iter().map(|ivar| ivar_entry(context, class, ivar)).collect();
    ok(write_word_list(context, &entries, count_pointer))
}

/// Implements `class_replaceMethod(class, sel, imp, types) -> IMP`.
pub(super) fn replace_method(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, selector, implementation) = (words(0), words(1), words(2));
    if class == 0 || selector == 0 {
        return ok(0);
    }
    let types = context.cstr(words(3));
    let mut bridge = context.lock();
    let name = bridge.selector_name(context.g, selector);
    if let Some((meta, partner)) = bridge.classes.class(class).map(|entry| (entry.meta, entry.partner)) {
        let old = bridge
            .classes
            .replace_or_add_method(class, &name, implementation, &types);
        if let Some(mirror_class) = bridge.mirror_of(if meta { partner } else { class }) {
            let host = if meta {
                runtime::lock().classes[&mirror_class].partner
            } else {
                mirror_class
            };
            mirror::add_mirror_method(host, &name);
        }
        drop(bridge);
        update_cached_method_imp(context, class, &name, implementation);
        return ok(old.unwrap_or(0));
    }
    let (framework_name, is_meta) = framework_class_info(context, class);
    let old = bridge
        .classes
        .replace_framework_method(&framework_name, is_meta, &name, implementation, &types);
    mirror::add_mirror_method(Bridge::host_class_named(&framework_name, is_meta), &name);
    drop(bridge);
    update_cached_method_imp(context, class, &name, implementation);
    ok(old.unwrap_or(0))
}

/// Implements `class_getMethodImplementation` and `class_getMethodImplementation_stret`.
pub(super) fn method_implementation(context: &Ctx, words: Words) -> Result<u64, String> {
    let (class, selector) = (words(0), words(1));
    if class == 0 || selector == 0 {
        return ok(0);
    }
    let mut bridge = context.lock();
    let name = bridge.selector_name(context.g, selector);
    let found = if bridge.classes.class(class).is_some() {
        match bridge.classes.lookup(class, &name) {
            Lookup::Guest(entry) => Some(entry.imp),
            Lookup::Framework { class: owner, .. } => {
                framework_row(&owner, &name).map(|row| message_stub(context.g, Some(row.encoding)))
            }
            Lookup::Missing => None,
        }
    } else {
        let (owner, _) = bridge.class_display(class);
        framework_row(&owner, &name).map(|row| message_stub(context.g, Some(row.encoding)))
    };
    ok(found.unwrap_or(0))
}

/// Implements `method_setImplementation(method, imp) -> IMP`.
pub(super) fn set_method_implementation(context: &Ctx, words: Words) -> Result<u64, String> {
    let (method_entry, new_imp) = (words(0), words(1));
    if method_entry == 0 || new_imp == 0 {
        return ok(0);
    }
    ok(apply_method_imp(context, method_entry, new_imp))
}

/// Implements `method_exchangeImplementations(method1, method2)`.
pub(super) fn exchange_method_implementations(context: &Ctx, words: Words) -> Result<u64, String> {
    let (first, second) = (words(0), words(1));
    if first == 0 || second == 0 || first == second {
        return ok(0);
    }
    let first_imp = context.word(first + METHOD_IMP_OFFSET);
    let second_imp = context.word(second + METHOD_IMP_OFFSET);
    apply_method_imp(context, first, second_imp);
    apply_method_imp(context, second, first_imp);
    ok(0)
}

/// Implements `method_getNumberOfArguments(method) -> unsigned int`.
pub(super) fn method_number_of_arguments(context: &Ctx, words: Words) -> Result<u64, String> {
    let method_entry = words(0);
    if method_entry == 0 {
        return ok(0);
    }
    let parts = method_parts(context, method_entry);
    if parts.len() > 1 {
        return ok((parts.len() - 1) as u32);
    }
    let selector = context.cstr(context.word(method_entry));
    let colons = selector.bytes().filter(|&byte| byte == b':').count() as u32;
    ok(DEFAULT_METHOD_ARGUMENTS + colons)
}

/// Implements `method_copyReturnType(method) -> char *`.
pub(super) fn method_copy_return_type(context: &Ctx, words: Words) -> Result<u64, String> {
    let part = method_parts(context, words(0))
        .into_iter()
        .next()
        .unwrap_or_else(|| "@".to_string());
    ok(alloc_guest_cstring(context, &part))
}

/// Implements `method_getReturnType(method, dst, dst_len)`.
pub(super) fn method_get_return_type(context: &Ctx, words: Words) -> Result<u64, String> {
    let part = method_parts(context, words(0))
        .into_iter()
        .next()
        .unwrap_or_else(|| "@".to_string());
    write_guest_cstring(context, words(1), words(2), &part);
    ok(0)
}

/// Implements `method_copyArgumentType(method, index) -> char *`.
pub(super) fn method_copy_argument_type(context: &Ctx, words: Words) -> Result<u64, String> {
    let parts = method_parts(context, words(0));
    match parts.get(words(1) as usize + 1) {
        Some(part) => ok(alloc_guest_cstring(context, part)),
        None => ok(0),
    }
}

/// Implements `method_getArgumentType(method, index, dst, dst_len)`.
pub(super) fn method_get_argument_type(context: &Ctx, words: Words) -> Result<u64, String> {
    let parts = method_parts(context, words(0));
    let text = parts.get(words(1) as usize + 1).map(String::as_str).unwrap_or("");
    write_guest_cstring(context, words(2), words(3), text);
    ok(0)
}

/// Implements `property_copyAttributeValue(property, attribute_name) -> char *`.
pub(super) fn property_copy_attribute_value(context: &Ctx, words: Words) -> Result<u64, String> {
    let (property, name_pointer) = (words(0), words(1));
    if property == 0 || name_pointer == 0 {
        return ok(0);
    }
    let wanted = context.cstr(name_pointer);
    let attributes = context.cstr(context.word(property + PROPERTY_ATTRIBUTES_OFFSET));
    let Some((_, value)) = reflect::parse_attributes(&attributes)
        .into_iter()
        .find(|(name, _)| name == &wanted)
    else {
        return ok(0);
    };
    ok(alloc_guest_cstring(context, &value))
}

/// Implements `property_copyAttributeList(property, out_count) -> objc_property_attribute_t *`.
pub(super) fn property_copy_attribute_list(context: &Ctx, words: Words) -> Result<u64, String> {
    let (property, count_pointer) = (words(0), words(1));
    if count_pointer != 0 {
        context.set_word(count_pointer, 0);
    }
    if property == 0 {
        return ok(0);
    }
    let attributes = context.cstr(context.word(property + PROPERTY_ATTRIBUTES_OFFSET));
    let pairs = reflect::parse_attributes(&attributes);
    if pairs.is_empty() {
        return ok(0);
    }
    let table_bytes = (pairs.len() as u32 + 1) * PROPERTY_ATTRIBUTE_BYTES;
    let text_bytes: u32 = pairs
        .iter()
        .map(|(name, value)| (name.len() + value.len() + 2) as u32)
        .sum();
    let block = context.g.alloc(table_bytes + text_bytes);
    context.g.write(block, &vec![0u8; (table_bytes + text_bytes) as usize]);
    let mut cursor = block + table_bytes;
    for (index, (name, value)) in pairs.iter().enumerate() {
        let name_address = cursor;
        context.g.write(cursor, name.as_bytes());
        cursor += name.len() as u32 + 1;
        let value_address = cursor;
        context.g.write(cursor, value.as_bytes());
        cursor += value.len() as u32 + 1;
        let record = block + index as u32 * PROPERTY_ATTRIBUTE_BYTES;
        context.set_word(record, name_address);
        context.set_word(record + WORD_BYTES, value_address);
    }
    if count_pointer != 0 {
        context.set_word(count_pointer, pairs.len() as u32);
    }
    ok(block)
}

/// Writes a null-terminated 32-bit word array into guest heap memory and optionally stores its count.
pub(super) fn write_word_list(context: &Ctx, items: &[u32], count_pointer: u32) -> u32 {
    if count_pointer != 0 {
        context.set_word(count_pointer, items.len() as u32);
    }
    if items.is_empty() {
        return 0;
    }
    let bytes: Vec<u8> = items
        .iter()
        .copied()
        .chain([0])
        .flat_map(|word| word.to_le_bytes())
        .collect();
    let list = context.g.alloc(bytes.len() as u32);
    context.g.write(list, &bytes);
    list
}

fn all_registered_classes(context: &Ctx) -> Vec<u32> {
    let mut bridge = context.lock();
    let mut list: Vec<u32> = bridge
        .classes
        .all_classes()
        .into_iter()
        .map(|entry| entry.address)
        .collect();
    let mut seen: HashSet<String> = bridge
        .classes
        .all_classes()
        .into_iter()
        .map(|entry| entry.name.clone())
        .collect();
    let host_names: Vec<String> = {
        let runtime_state = runtime::lock();
        runtime_state
            .by_name
            .iter()
            .filter_map(|(name, class)| {
                runtime_state
                    .classes
                    .get(class)
                    .filter(|record| !record.meta && !record.placeholder)
                    .map(|_| name.clone())
            })
            .collect()
    };
    for name in host_names {
        if seen.insert(name.clone()) {
            list.push(bridge.framework_class(context.g, &name).0);
        }
    }
    list
}

fn framework_class_info(context: &Ctx, class: u32) -> (String, bool) {
    let read_only = context.word(class + CLASS_DATA_OFFSET) & CLASS_DATA_MASK;
    (
        context.cstr(context.word(read_only + CLASS_RO_NAME_OFFSET)),
        context.word(read_only) & CLASS_RO_META_FLAG != 0,
    )
}

fn apply_method_imp(context: &Ctx, method_entry: u32, new_imp: u32) -> u32 {
    let old_imp = context.word(method_entry + METHOD_IMP_OFFSET);
    context.set_word(method_entry + METHOD_IMP_OFFSET, new_imp);
    let Some((class, name)) = method_owner(context, method_entry) else {
        return old_imp;
    };
    let types = context.cstr(context.word(method_entry + METHOD_TYPES_OFFSET));
    let mut bridge = context.lock();
    if let Some((meta, partner)) = bridge.classes.class(class).map(|entry| (entry.meta, entry.partner)) {
        bridge.classes.replace_or_add_method(class, &name, new_imp, &types);
        if let Some(mirror_class) = bridge.mirror_of(if meta { partner } else { class }) {
            let host = if meta {
                runtime::lock().classes[&mirror_class].partner
            } else {
                mirror_class
            };
            mirror::add_mirror_method(host, &name);
        }
    } else {
        let (framework_name, is_meta) = framework_class_info(context, class);
        bridge
            .classes
            .replace_framework_method(&framework_name, is_meta, &name, new_imp, &types);
        mirror::add_mirror_method(Bridge::host_class_named(&framework_name, is_meta), &name);
    }
    old_imp
}

fn method_parts(context: &Ctx, method_entry: u32) -> Vec<String> {
    if method_entry == 0 {
        return Vec::new();
    }
    let types = context.word(method_entry + METHOD_TYPES_OFFSET);
    if types == 0 {
        return Vec::new();
    }
    reflect::split_method_encoding(&context.cstr(types))
}

fn alloc_guest_cstring(context: &Ctx, text: &str) -> u32 {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    let address = context.g.alloc(bytes.len() as u32);
    context.g.write(address, &bytes);
    address
}

fn write_guest_cstring(context: &Ctx, destination: u32, length: u32, text: &str) {
    if destination == 0 || length == 0 {
        return;
    }
    let copy = text.len().min(length as usize - 1);
    context.g.write(destination, &text.as_bytes()[..copy]);
    context.g.write(destination + copy as u32, &[0]);
}
