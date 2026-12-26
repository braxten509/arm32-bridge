//! Reading the parts of the handles reflection gives out: Method, Ivar, Property and SEL.
//!
//! The handles are the ones the lookup and copy functions return (`MethodObject`, and the
//! compiled `ivar_t` and `property_t` records). Used by `reflect::register`, by `reflect`'s
//! method type readers (`type_encoding`) and by `object_getIvar` (`ivar_get_offset`). Uses
//! `super::super::runtime` and the method type tables in `core_data::invocation`.
//!
//! Main parts, in order: symbol registration, the method, instance-variable and property
//! readers, and `sel_isEqual`.

use crate::loader::symbols::{leak_cstr, Registry};

use super::super::runtime::{lock, Imp, MethodObject, Sel};
use super::read;

/// ivar_t { int32_t *offset; const char *name; const char *type; ... }
const IVAR_NAME_OFFSET: usize = 8;
const IVAR_TYPE_OFFSET: usize = 16;
/// property_t { const char *name; const char *attributes; }
const PROPERTY_ATTRIBUTES_OFFSET: usize = 8;

pub(super) fn register(registry: &mut Registry) {
    registry.function("method_getImplementation", method_get_implementation as usize);
    registry.function("method_getName", method_get_name as usize);
    registry.function("method_getTypeEncoding", type_encoding as usize);
    registry.function("method_getDescription", method_get_description as usize);
    registry.function("ivar_getName", ivar_get_name as usize);
    registry.function("ivar_getOffset", ivar_get_offset as usize);
    registry.function("ivar_getTypeEncoding", ivar_get_type_encoding as usize);
    registry.function("property_getName", property_get_name as usize);
    registry.function("property_getAttributes", property_get_attributes as usize);
    registry.function("sel_isEqual", selector_is_equal as usize);
}

/// A method's type string (0 if it is not known).
///
/// Methods of category lists and of our own classes get theirs on first use, from the same
/// tables `NSMethodSignature` reads, and keep it.
pub(super) extern "C" fn type_encoding(method: usize) -> usize {
    if method == 0 {
        return 0;
    }
    let (known, owner) = {
        let runtime = lock();
        let known = unsafe { (*(method as *const MethodObject)).types };
        (known, runtime.method_owner_of(method))
    };
    let Some((class, selector)) = owner.filter(|_| known == 0) else {
        return known;
    };
    // The lock is not held here: this lookup takes it itself.
    let Some(text) = crate::apple::core_data::invocation::method_types(class, selector) else {
        return 0;
    };
    let _runtime = lock();
    let object = unsafe { &mut *(method as *mut MethodObject) };
    if object.types == 0 {
        object.types = leak_cstr(&text);
    }
    object.types
}

/// A method's `objc_method_description { SEL name; char *types; }`, which a `MethodObject` starts with.
extern "C" fn method_get_description(method: usize) -> usize {
    type_encoding(method);
    method
}

pub(super) extern "C" fn ivar_get_offset(ivar: usize) -> isize {
    if ivar == 0 {
        return 0;
    }
    unsafe {
        let offset_cell = read::<usize>(ivar);
        if offset_cell == 0 {
            0
        } else {
            read::<i32>(offset_cell) as isize
        }
    }
}

extern "C" fn method_get_implementation(method: usize) -> Imp {
    if method == 0 {
        return 0;
    }
    let _runtime = lock();
    unsafe { (*(method as *const MethodObject)).imp }
}

extern "C" fn method_get_name(method: usize) -> Sel {
    if method == 0 {
        return 0;
    }
    unsafe { (*(method as *const MethodObject)).name }
}

extern "C" fn ivar_get_name(ivar: usize) -> usize {
    record_word(ivar, IVAR_NAME_OFFSET)
}

extern "C" fn ivar_get_type_encoding(ivar: usize) -> usize {
    record_word(ivar, IVAR_TYPE_OFFSET)
}

extern "C" fn property_get_name(property: usize) -> usize {
    record_word(property, 0)
}

extern "C" fn property_get_attributes(property: usize) -> usize {
    record_word(property, PROPERTY_ATTRIBUTES_OFFSET)
}

/// Selectors are unique per name, so equal names are equal pointers.
extern "C" fn selector_is_equal(first: Sel, second: Sel) -> bool {
    first == second
}

/// The pointer at `offset` of a compiled record (NULL for a NULL record).
fn record_word(record: usize, offset: usize) -> usize {
    if record == 0 {
        return 0;
    }
    unsafe { read::<usize>(record + offset) }
}
