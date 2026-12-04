//! Runtime class reflection, method swizzling, class-pair creation, and metadata lookups.
//!
//! Used by `apple_objects::register` (via `register`), `fw/object.rs` and `fw/nib.rs`
//! (via `get_instance_variable`), and Objective-C code that inspects or edits classes at
//! run time. Uses `super::runtime` and `crate::loader::symbols`.
//!
//! Main parts, in order: submodules (`classes`, `metadata`, and unit tests), re-exports,
//! symbol registration (`register`), method lookup and swizzling handlers, and shared
//! read-only class helpers.

mod classes;
mod metadata;

#[cfg(test)]
mod reflect_tests;

use crate::loader::symbols::Registry;

use super::runtime::{lock, Class, ClassObject, Imp, Sel};

pub(crate) use metadata::get_instance_variable;
pub use metadata::{attribute_string, parse_attributes, MethodDescription};

const CLASS_DATA_MASK: usize = !7;

/// Registers all Objective-C reflection functions (methods, classes, ivars, protocols, properties).
pub fn register(registry: &mut Registry) {
    registry.function("class_getInstanceMethod", get_instance_method as usize);
    registry.function("class_getClassMethod", get_class_method as usize);
    registry.function("class_addMethod", add_method as usize);
    registry.function("class_replaceMethod", replace_method as usize);
    registry.function("method_setImplementation", method_set_implementation as usize);
    classes::register(registry);
    metadata::register(registry);
}

pub(super) unsafe fn read<T: Copy>(address: usize) -> T {
    std::ptr::read_unaligned(address as *const T)
}

/// A class's compiled description (class_ro_t).
pub(super) fn class_read_only(class: Class) -> usize {
    unsafe { (*(class as *const ClassObject)).data & CLASS_DATA_MASK }
}

pub(super) extern "C" fn get_instance_method(class: Class, selector: Sel) -> usize {
    if class == 0 || selector == 0 {
        return 0;
    }
    let mut runtime = lock();
    match runtime.owner_of(class, selector) {
        Some(owner) => runtime.method_object(owner, selector, 0),
        None => 0,
    }
}

pub(super) extern "C" fn get_class_method(class: Class, selector: Sel) -> usize {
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
    runtime.add_method(class, selector, implementation);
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
    runtime.add_method(class, selector, implementation);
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

/// Our own lasting copy of a C string (Apple copies a new method's type
/// string, so the caller may free or reuse its buffer).
fn copy_type_string(address: usize) -> usize {
    if address == 0 {
        return 0;
    }
    let bytes = unsafe { std::ffi::CStr::from_ptr(address as *const libc::c_char) }.to_bytes_with_nul();
    Box::leak(bytes.to_vec().into_boxed_slice()).as_ptr() as usize
}
