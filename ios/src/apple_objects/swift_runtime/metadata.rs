//! Swift 5 `swift_once`, dynamic type queries, type names, and ObjC class helpers.
//!
//! Used by `super::register`, `super::casting`, and `super::errors` for thread-safe one-time
//! initialization, dynamic type inspection, dynamic function replacement, and ObjC class
//! initialization.
//!
//! Uses `super` ABI helpers, `super::composite_metadata`, `crate::apple_objects::runtime`,
//! `crate::loader::symbols::{leak_cstr, Registry}`, and `rustc_hash`.
//!
//! Main parts, in order: constants and caches, registration, `describe_type_name` and
//! `get_object_type`, the C-ABI entry points, and the descriptor name reader.

use std::ffi::CStr;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};

use rustc_hash::FxHashMap as HashMap;

use crate::apple_objects::runtime;
use crate::loader::symbols::{leak_cstr, Registry};

use super::composite_metadata::{
    get_metatype_metadata, get_objc_class_from_metadata, get_objc_class_metadata, ExistentialTypeMetadata,
    EXISTENTIAL_FLAG_NON_CLASS,
};
use super::{
    resolve_relative_pointer, Metadata, TypeNamePair, CLASS_DESCRIPTOR_OFFSET, EXISTENTIAL_INLINE_BUFFER_SIZE,
    MAXIMUM_NON_CLASS_METADATA_KIND, METADATA_KIND_ENUM, METADATA_KIND_EXISTENTIAL, METADATA_KIND_FOREIGN_CLASS,
    METADATA_KIND_FUNCTION, METADATA_KIND_METATYPE, METADATA_KIND_OBJC_CLASS_WRAPPER, METADATA_KIND_OPTIONAL,
    METADATA_KIND_STRUCT, METADATA_KIND_TUPLE, VALUE_DESCRIPTOR_OFFSET,
};

const ONCE_NOT_STARTED: isize = 0;
const ONCE_RUNNING: isize = 1;
const ONCE_DONE: isize = -1;
/// Conservative upper bound (in bytes) where Swift stack promotion stays safe.
const MAXIMUM_SAFE_STACK_ALLOCATION: usize = 1024;
/// Offset of relative `Name` pointer inside a Swift 5 `TypeContextDescriptor`.
const DESCRIPTOR_NAME_OFFSET: usize = 8;

static ONCE_WAIT: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());
/// The C string handed out for each type, so asking again makes no new copy.
static TYPE_NAMES: OnceLock<Mutex<HashMap<usize, (usize, usize)>>> = OnceLock::new();

/// Registers `swift_once`, type queries, function replacement, and ObjC helpers.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_once", swift_once as usize);
    registry.function("swift_getObjectType", get_object_type as usize);
    registry.function("swift_getDynamicType", get_dynamic_type as usize);
    registry.function("swift_getTypeName", get_type_name as usize);

    registry.function("swift_getFunctionReplacement", get_function_replacement as usize);
    registry.function("swift_getOrigOfReplaceable", get_original_of_replaceable as usize);
    registry.function(
        "swift_stdlib_isStackAllocationSafe",
        stdlib_is_stack_allocation_safe as usize,
    );
    registry.function("swift_instantiateObjCClass", instantiate_objc_class as usize);
    registry.function("swift_getInitializedObjCClass", get_initialized_objc_class as usize);
}

/// Returns a human-readable type name string for `type_metadata`.
pub(super) fn describe_type_name(type_metadata: *const Metadata) -> String {
    if type_metadata.is_null() {
        return "Unknown".to_string();
    }
    let kind = unsafe { (*type_metadata).kind };
    if kind > MAXIMUM_NON_CLASS_METADATA_KIND {
        let descriptor = unsafe { *((type_metadata as usize + CLASS_DESCRIPTOR_OFFSET) as *const usize) };
        if let Some(name) = descriptor_name(descriptor) {
            return name;
        }
        let runtime_name = runtime::lock().class_name(type_metadata as usize);
        if !runtime_name.starts_with("<unknown") {
            return runtime_name;
        }
        return format!("SwiftClass_{:#x}", type_metadata as usize);
    }
    match kind {
        METADATA_KIND_STRUCT | METADATA_KIND_ENUM | METADATA_KIND_OPTIONAL => {
            let descriptor = unsafe { *((type_metadata as usize + VALUE_DESCRIPTOR_OFFSET) as *const usize) };
            descriptor_name(descriptor).unwrap_or_else(|| format!("SwiftValue_{:#x}", type_metadata as usize))
        }
        METADATA_KIND_FOREIGN_CLASS => format!("ForeignClass_{:#x}", type_metadata as usize),
        METADATA_KIND_TUPLE => "Tuple".to_string(),
        METADATA_KIND_FUNCTION => "Function".to_string(),
        METADATA_KIND_EXISTENTIAL => "Any".to_string(),
        METADATA_KIND_METATYPE => "Metatype".to_string(),
        METADATA_KIND_OBJC_CLASS_WRAPPER => {
            let class_pointer = get_objc_class_from_metadata(type_metadata);
            runtime::lock().class_name(class_pointer)
        }
        _ => format!("SwiftType_{:#x}", type_metadata as usize),
    }
}

/// Returns the dynamic class metadata for `object`.
pub(super) extern "C" fn get_object_type(object: usize) -> *const Metadata {
    if object == 0 || super::is_tagged_value(object) || !super::is_plausible_pointer(object) {
        return std::ptr::null();
    }
    let isa = unsafe { *(object as *const usize) };
    get_objc_class_metadata(isa)
}

// ----- Private C-ABI entry points -----

extern "C" fn swift_once(
    predicate: *mut isize,
    callback: extern "C" fn(*mut libc::c_void),
    context: *mut libc::c_void,
) {
    if predicate.is_null() {
        return;
    }
    let state = unsafe { &*(predicate as *const AtomicIsize) };
    if state.load(Ordering::Acquire) == ONCE_DONE {
        return;
    }
    if state
        .compare_exchange(ONCE_NOT_STARTED, ONCE_RUNNING, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        callback(context);
        let _guard = ONCE_WAIT.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        state.store(ONCE_DONE, Ordering::Release);
        ONCE_WAIT.1.notify_all();
        return;
    }
    let mut guard = ONCE_WAIT.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while state.load(Ordering::Acquire) != ONCE_DONE {
        guard = ONCE_WAIT.1.wait(guard).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
}

extern "C" fn get_dynamic_type(
    value: *const u8,
    self_type: *const Metadata,
    existential_metatype: bool,
) -> *const Metadata {
    if value.is_null() || self_type.is_null() {
        return self_type;
    }
    let kind = unsafe { (*self_type).kind };
    if kind > MAXIMUM_NON_CLASS_METADATA_KIND || kind == METADATA_KIND_OBJC_CLASS_WRAPPER {
        let object = unsafe { *(value as *const usize) };
        let dynamic = get_object_type(object);
        return if dynamic.is_null() { self_type } else { dynamic };
    }
    if kind == METADATA_KIND_EXISTENTIAL {
        let header = unsafe { &*(self_type as *const ExistentialTypeMetadata) };
        let is_class_constrained = header.flags & EXISTENTIAL_FLAG_NON_CLASS == 0;
        let dynamic = if is_class_constrained {
            get_object_type(unsafe { *(value as *const usize) })
        } else {
            unsafe { *(value.add(EXISTENTIAL_INLINE_BUFFER_SIZE) as *const *const Metadata) }
        };
        if existential_metatype {
            return get_metatype_metadata(dynamic);
        }
        return dynamic;
    }
    self_type
}

extern "C" fn get_type_name(type_metadata: *const Metadata, _qualified: bool) -> TypeNamePair {
    let cache = TYPE_NAMES.get_or_init(|| Mutex::new(HashMap::default()));
    let key = type_metadata as usize;
    let cached = cache
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .copied();
    let (pointer, length) = cached.unwrap_or_else(|| {
        let name = describe_type_name(type_metadata);
        let made = (leak_cstr(&name), name.len());
        *cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .entry(key)
            .or_insert(made)
    });
    TypeNamePair {
        data: pointer as *const u8,
        length,
    }
}

extern "C" fn get_function_replacement(original_pointer: *const *const u8, current_function: *const u8) -> *const u8 {
    if original_pointer.is_null() {
        return std::ptr::null();
    }
    let stored = unsafe { *original_pointer };
    if !stored.is_null() && stored != current_function {
        stored
    } else {
        std::ptr::null()
    }
}

extern "C" fn get_original_of_replaceable(original_pointer: *const *const u8) -> *const u8 {
    if original_pointer.is_null() {
        std::ptr::null()
    } else {
        unsafe { *original_pointer }
    }
}

extern "C" fn stdlib_is_stack_allocation_safe(byte_size: usize, _align_mask: usize) -> bool {
    byte_size <= MAXIMUM_SAFE_STACK_ALLOCATION
}

extern "C" fn instantiate_objc_class(class_metadata: usize) {
    if class_metadata != 0 {
        runtime::ensure_initialized(class_metadata);
    }
}

extern "C" fn get_initialized_objc_class(class_pointer: usize) -> usize {
    if class_pointer != 0 {
        runtime::ensure_initialized(class_pointer);
    }
    class_pointer
}

// ----- Private helpers -----

fn descriptor_name(descriptor: usize) -> Option<String> {
    if !super::is_plausible_pointer(descriptor) {
        return None;
    }
    let name_address = unsafe { resolve_relative_pointer(descriptor + DESCRIPTOR_NAME_OFFSET) };
    if !super::is_plausible_pointer(name_address) {
        return None;
    }
    let text = unsafe { CStr::from_ptr(name_address as *const libc::c_char) }
        .to_string_lossy()
        .into_owned();
    (!text.is_empty()).then_some(text)
}
