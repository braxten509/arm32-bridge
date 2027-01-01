//! Runtime class reflection, method swizzling, class-pair creation, and metadata lookups.
//!
//! Used by `apple_objects::register` (via `register`), `fw/object.rs` and `fw/nib.rs`
//! (via `get_instance_variable`), and Objective-C code that inspects or edits classes at
//! run time. Uses `super::runtime` and `crate::loader::symbols`.
//!
//! Main parts, in order: submodules (`accessors`, `block_implementations`, `classes`,
//! `image_names`, `instances`, `metadata`, `system_code`, and unit tests), re-exports,
//! symbol registration (`register`), method lookup and swizzling handlers, and shared
//! read-only class helpers.

mod accessors;
mod block_implementations;
mod classes;
mod enumeration;
mod image_names;
pub(super) mod instances;
pub mod ivars;
pub mod metadata;
mod protocols;
mod system_code;

#[cfg(feature = "own_tests")]
mod reflect_tests;

use crate::loader::symbols::Registry;

use super::runtime::{cstr, lock, Class, ClassObject, Imp, MethodObject, Sel};

pub(crate) use classes::is_made_at_runtime;
pub(crate) use image_names::look_up_class;
pub(crate) use instances::dispose as dispose_object;
pub use metadata::{add_category_properties, get_instance_variable, property_attributes};
pub use metadata::{attribute_string, parse_attributes};
pub use protocols::MethodDescription;
pub(crate) use system_code::system_code_at;

const CLASS_DATA_MASK: usize = !7;
const POINTER_BYTES: usize = 8;
const DEFAULT_METHOD_ARGUMENTS: u32 = 2;

/// Registers all Objective-C reflection functions (methods, classes, ivars, protocols, properties).
pub fn register(registry: &mut Registry) {
    registry.function("class_getInstanceMethod", get_instance_method as usize);
    registry.function("class_getClassMethod", get_class_method as usize);
    registry.function("class_getMethodImplementation", get_method_implementation as usize);
    // The old name for the same.
    registry.function("class_lookupMethod", get_method_implementation as usize);
    registry.function(
        "class_getMethodImplementation_stret",
        get_method_implementation as usize,
    );
    registry.function("class_copyMethodList", copy_method_list as usize);
    registry.function("class_addMethod", add_method as usize);
    registry.function("class_replaceMethod", replace_method as usize);
    registry.function("method_setImplementation", method_set_implementation as usize);
    registry.function(
        "method_exchangeImplementations",
        method_exchange_implementations as usize,
    );
    registry.function("method_getNumberOfArguments", method_get_number_of_arguments as usize);
    registry.function("method_copyReturnType", method_copy_return_type as usize);
    registry.function("method_getReturnType", method_get_return_type as usize);
    registry.function("method_copyArgumentType", method_copy_argument_type as usize);
    registry.function("method_getArgumentType", method_get_argument_type as usize);
    accessors::register(registry);
    block_implementations::register(registry);
    classes::register(registry);
    enumeration::register(registry);
    image_names::register(registry);
    instances::register(registry);
    ivars::register(registry);
    metadata::register(registry);
    protocols::register(registry);
}

/// Splits an Objective-C method type encoding into `[return_type, arg0, arg1, ...]`.
pub fn split_method_encoding(encoding: &str) -> Vec<String> {
    let bytes = encoding.as_bytes();
    let mut index = 0;
    let mut parts = Vec::new();
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_digit() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let start = index;
        index = skip_encoded_type(bytes, index);
        if index > start {
            parts.push(encoding[start..index].to_string());
        } else {
            index += 1;
        }
    }
    parts
}

pub(super) unsafe fn read<T: Copy>(address: usize) -> T {
    std::ptr::read_unaligned(address as *const T)
}

/// A class's compiled description (class_ro_t).
pub(super) fn class_read_only(class: Class) -> usize {
    unsafe { (*(class as *const ClassObject)).data & CLASS_DATA_MASK }
}

/// The class itself, or for a metaclass the class it belongs to (the one +initialize is sent to).
pub(super) fn paired_class(class: Class) -> Class {
    match lock().classes.get(&class) {
        Some(record) if record.meta => record.partner,
        _ => class,
    }
}

pub(super) extern "C-unwind" fn get_instance_method(class: Class, selector: Sel) -> usize {
    if class == 0 || selector == 0 {
        return 0;
    }
    let mut runtime = lock();
    if let Some(owner) = runtime.owner_of(class, selector) {
        return runtime.method_object(owner, selector, 0);
    }
    drop(runtime);
    super::forward::resolve_method(class, selector);
    let mut runtime = lock();
    runtime
        .owner_of(class, selector)
        .map_or(0, |owner| runtime.method_object(owner, selector, 0))
}

pub(super) extern "C-unwind" fn get_class_method(class: Class, selector: Sel) -> usize {
    if class == 0 {
        return 0;
    }
    let meta = {
        let runtime = lock();
        match runtime.classes.get(&class) {
            Some(record) if record.meta => class,
            Some(record) => record.partner,
            None => return 0,
        }
    };
    get_instance_method(meta, selector)
}

/// Adds a method unless the class itself already has one by that name (a
/// parent's method is overridden, as on Apple's runtime).
pub(super) extern "C" fn add_method(class: Class, selector: Sel, implementation: Imp, types: usize) -> bool {
    if class == 0 || selector == 0 {
        return false;
    }
    let mut runtime = lock();
    match runtime.classes.get(&class) {
        Some(record) if !record.methods.contains_key(&selector) => {}
        _ => return false,
    }
    runtime.add_game_method(class, selector, implementation);
    runtime.method_object(class, selector, copy_type_string(types));
    true
}

/// Gives the class's own old code for the method, or 0 if it was added.
pub(super) extern "C" fn replace_method(class: Class, selector: Sel, implementation: Imp, types: usize) -> Imp {
    if class == 0 || selector == 0 {
        return 0;
    }
    let mut runtime = lock();
    let Some(record) = runtime.classes.get(&class) else {
        return 0;
    };
    let old = record.methods.get(&selector).copied();
    runtime.add_game_method(class, selector, implementation);
    if old.is_none() {
        runtime.method_object(class, selector, copy_type_string(types));
    }
    old.unwrap_or(0)
}

pub(super) extern "C" fn method_set_implementation(method: usize, implementation: Imp) -> Imp {
    if method == 0 || implementation == 0 {
        return 0;
    }
    lock().set_method_imp(method, implementation)
}

pub(super) extern "C" fn method_exchange_implementations(first: usize, second: usize) {
    lock().exchange_methods(first, second);
}

/// The code a message would run; `_objc_msgForward` when there is none, after the class's
/// resolver had its chance to add one. As on Apple, +initialize runs first (it may add methods).
pub(crate) extern "C-unwind" fn get_method_implementation(class: Class, selector: Sel) -> Imp {
    if class == 0 || selector == 0 {
        return 0;
    }
    super::runtime::ensure_initialized(paired_class(class));
    if let Some(implementation) = lock().lookup(class, selector) {
        return implementation;
    }
    super::forward::resolve_method(class, selector);
    let found = lock().lookup(class, selector);
    found.unwrap_or_else(super::message_forward::address)
}

extern "C" fn copy_method_list(class: Class, count: *mut u32) -> usize {
    let set_count = |total: usize| {
        if !count.is_null() {
            unsafe { *count = total as u32 };
        }
    };
    set_count(0);
    if class == 0 {
        return 0;
    }
    let mut runtime = lock();
    let selectors: Vec<Sel> = match runtime.classes.get(&class) {
        Some(record) => record.methods.keys().copied().collect(),
        None => return 0,
    };
    if selectors.is_empty() {
        return 0;
    }
    let methods: Vec<usize> = selectors
        .into_iter()
        .map(|selector| runtime.method_object(class, selector, 0))
        .collect();
    let list = unsafe { libc::calloc(methods.len() + 1, POINTER_BYTES) } as *mut usize;
    for (index, &method) in methods.iter().enumerate() {
        unsafe { *list.add(index) = method };
    }
    set_count(methods.len());
    list as usize
}

extern "C" fn method_get_number_of_arguments(method: usize) -> u32 {
    if method == 0 {
        return 0;
    }
    let parts = method_encoding_parts(method);
    if parts.len() > 1 {
        return (parts.len() - 1) as u32;
    }
    let selector_name = lock().sel_name(unsafe { (*(method as *const MethodObject)).name });
    let colons = selector_name.bytes().filter(|&byte| byte == b':').count() as u32;
    DEFAULT_METHOD_ARGUMENTS + colons
}

extern "C" fn method_copy_return_type(method: usize) -> *mut libc::c_char {
    let part = method_encoding_parts(method)
        .into_iter()
        .next()
        .unwrap_or_else(|| "@".to_string());
    alloc_cstring(&part)
}

extern "C" fn method_get_return_type(method: usize, destination: *mut libc::c_char, destination_length: usize) {
    let part = method_encoding_parts(method)
        .into_iter()
        .next()
        .unwrap_or_else(|| "@".to_string());
    write_cstring(destination, destination_length, &part);
}

extern "C" fn method_copy_argument_type(method: usize, index: u32) -> *mut libc::c_char {
    let parts = method_encoding_parts(method);
    match parts.get(index as usize + 1) {
        Some(part) => alloc_cstring(part),
        None => std::ptr::null_mut(),
    }
}

extern "C" fn method_get_argument_type(
    method: usize,
    index: u32,
    destination: *mut libc::c_char,
    destination_length: usize,
) {
    let parts = method_encoding_parts(method);
    let text = parts.get(index as usize + 1).map(String::as_str).unwrap_or("");
    write_cstring(destination, destination_length, text);
}

fn method_encoding_parts(method: usize) -> Vec<String> {
    let types = accessors::type_encoding(method);
    if types == 0 {
        return Vec::new();
    }
    split_method_encoding(&unsafe { cstr(types) })
}

fn alloc_cstring(text: &str) -> *mut libc::c_char {
    let block = unsafe { libc::calloc(text.len() + 1, 1) } as *mut u8;
    if !block.is_null() {
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), block, text.len()) };
    }
    block as *mut libc::c_char
}

fn write_cstring(destination: *mut libc::c_char, length: usize, text: &str) {
    if destination.is_null() || length == 0 {
        return;
    }
    let copy = text.len().min(length - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(text.as_ptr(), destination as *mut u8, copy);
        *(destination as *mut u8).add(copy) = 0;
    }
}

fn skip_encoded_type(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && matches!(bytes[index], b'r' | b'n' | b'N' | b'o' | b'O' | b'R' | b'V') {
        index += 1;
    }
    if index >= bytes.len() {
        return index;
    }
    match bytes[index] {
        b'^' => skip_encoded_type(bytes, index + 1),
        b'@' => {
            index += 1;
            if index < bytes.len() && bytes[index] == b'?' {
                index += 1;
            } else if index < bytes.len() && bytes[index] == b'"' {
                index += 1;
                while index < bytes.len() && bytes[index] != b'"' {
                    index += 1;
                }
                if index < bytes.len() {
                    index += 1;
                }
            }
            index
        }
        b'{' | b'(' | b'[' => {
            let open = bytes[index];
            let close = match open {
                b'{' => b'}',
                b'(' => b')',
                _ => b']',
            };
            let mut depth = 0usize;
            while index < bytes.len() {
                if bytes[index] == open {
                    depth += 1;
                } else if bytes[index] == close {
                    depth -= 1;
                    index += 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                index += 1;
            }
            index
        }
        b'b' => {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_digit() {
                index += 1;
            }
            index
        }
        _ => index + 1,
    }
}

/// Our own lasting copy of a C string (Apple copies a new method's type
/// string, so the caller may free or reuse its buffer).
fn copy_type_string(address: usize) -> usize {
    if address == 0 {
        return 0;
    }
    let bytes = unsafe { std::ffi::CStr::from_ptr(address as *const libc::c_char) }.to_bytes_with_nul();
    Box::leak(bytes.to_vec().into_boxed_slice()).as_ptr() as usize
}
