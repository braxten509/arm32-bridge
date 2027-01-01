//! CoreFoundation allocators (`CFAllocator*`), generic base functions, and `CFCopyHomeDirectoryURL`.
//!
//! Used by `super::register` at startup and by sibling CoreFoundation modules for allocator
//! dispatch (`allocator_allocate`, `allocator_deallocate`). Supports both Apple's built-in
//! allocators (`kCFAllocatorDefault`, `Null`, `Malloc`, `MallocZone`, `SystemDefault`,
//! `UseContext`) and caller-defined custom `CFAllocatorContext` instances.
//!
//! Uses `super::ALLOCATORS`, `crate::apple::core_data::{foundation, string}`,
//! `crate::apple::shared::{counted, object, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: constants, `CFAllocatorContext` and custom-allocator state, `register`,
//! public allocator helpers, and `CFAllocator*` / `CFBase` / `CFUtilities` C entry points.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use super::ALLOCATORS;
use crate::apple::core_data::{foundation, string};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::symbols::{leak, Registry};

const ALLOCATOR_INSTANCE_SIZE: usize = 8;
const MINIMUM_ALLOCATION_SIZE: usize = 1;
const TYPE_ID_STRING: usize = 7;
const TYPE_ID_DICTIONARY: usize = 18;
const TYPE_ID_ARRAY: usize = 19;
const TYPE_ID_DATA: usize = 20;
const TYPE_ID_BOOLEAN: usize = 21;
const TYPE_ID_NUMBER: usize = 22;
const TYPE_ID_NULL: usize = 2;

/// C ABI layout of `CFAllocatorContext`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CFAllocatorContext {
    pub version: isize,
    pub info: usize,
    pub retain: Option<extern "C" fn(usize) -> usize>,
    pub release: Option<extern "C" fn(usize)>,
    pub copy_description: Option<extern "C" fn(usize) -> Id>,
    pub allocate: Option<extern "C" fn(isize, usize, usize) -> *mut u8>,
    pub reallocate: Option<extern "C" fn(*mut u8, isize, usize, usize) -> *mut u8>,
    pub deallocate: Option<extern "C" fn(*mut u8, usize)>,
    pub preferred_size: Option<extern "C" fn(isize, usize, usize) -> isize>,
}

static ALLOCATOR_CLASS: OnceLock<Class> = OnceLock::new();
static ALLOCATOR_TYPE_ID: OnceLock<usize> = OnceLock::new();
static DEFAULT_ALLOCATOR: AtomicUsize = AtomicUsize::new(0);
static EXTRA_ALLOCATORS: OnceLock<[Id; 2]> = OnceLock::new();

fn custom_allocators() -> &'static Mutex<HashMap<Id, CFAllocatorContext>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, CFAllocatorContext>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `CFAllocator*`, `CFBase` runtime introspection, and `CFCopyHomeDirectoryURL`.
pub(super) fn register(registry: &mut Registry, allocator_class: Class) {
    let type_id = type_ids::bind_counted_class(allocator_class);
    ALLOCATOR_CLASS.set(allocator_class).ok();
    ALLOCATOR_TYPE_ID.set(type_id).ok();

    let null_class = runtime::class_named("NSNull");
    if null_class != 0 {
        type_ids::register_fixed(null_class, TYPE_ID_NULL);
    }

    let extra = *EXTRA_ALLOCATORS.get_or_init(|| [(); 2].map(|_| runtime::alloc_instance(allocator_class)));
    registry.data("kCFAllocatorMallocZone", leak(extra[0]));
    registry.data("kCFAllocatorUseContext", leak(extra[1]));

    registry.function("CFAllocatorAllocate", cf_allocator_allocate as usize);
    registry.function("CFAllocatorCreate", cf_allocator_create as usize);
    registry.function("CFAllocatorDeallocate", cf_allocator_deallocate as usize);
    registry.function("CFAllocatorGetContext", cf_allocator_get_context as usize);
    registry.function("CFAllocatorGetDefault", cf_allocator_get_default as usize);
    registry.function(
        "CFAllocatorGetPreferredSizeForSize",
        cf_allocator_get_preferred_size as usize,
    );
    registry.function("CFAllocatorGetTypeID", cf_allocator_get_type_id as usize);
    registry.function("CFAllocatorReallocate", cf_allocator_reallocate as usize);
    registry.function("CFAllocatorSetDefault", cf_allocator_set_default as usize);
    registry.function("CFCopyDescription", cf_copy_description as usize);
    registry.function("CFCopyTypeIDDescription", cf_copy_type_id_description as usize);
    registry.function("CFGetAllocator", cf_get_allocator as usize);
    registry.function("CFGetRetainCount", cf_get_retain_count as usize);
    registry.function("CFNullGetTypeID", cf_null_get_type_id as usize);
    registry.function("CFCopyHomeDirectoryURL", cf_copy_home_directory_url as usize);
}

/// Reports whether `allocator` is `kCFAllocatorMallocZone` (uses standard `malloc`/`free`).
pub(super) fn is_malloc_zone_allocator(allocator: Id) -> bool {
    EXTRA_ALLOCATORS.get().is_some_and(|extra| extra[0] == allocator)
}

fn resolved_allocator(allocator: Id) -> Id {
    if allocator != 0 {
        return allocator;
    }
    let current = DEFAULT_ALLOCATOR.load(Ordering::Relaxed);
    if current != 0 {
        return current;
    }
    ALLOCATORS.get().map_or(0, |builtins| builtins[2])
}

fn is_null_allocator(allocator: Id) -> bool {
    ALLOCATORS.get().is_some_and(|builtins| builtins[0] == allocator)
}

fn is_use_context_allocator(allocator: Id) -> bool {
    EXTRA_ALLOCATORS.get().is_some_and(|extra| extra[1] == allocator)
}

fn custom_context(allocator: Id) -> Option<CFAllocatorContext> {
    custom_allocators()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&allocator)
        .copied()
}

/// Whether the game made `allocator` itself (`CFAllocatorCreate`).
pub(super) fn is_custom_allocator(allocator: Id) -> bool {
    custom_context(allocator).is_some()
}

fn clean_up_allocator(object: Id) {
    let removed = custom_allocators()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(context) = removed {
        if let Some(release) = context.release {
            release(context.info);
        }
    }
    runtime::object_finished(object);
}

extern "C" fn cf_allocator_allocate(allocator: Id, size: isize, hint: usize) -> *mut u8 {
    if size < 0 {
        return std::ptr::null_mut();
    }
    let target = resolved_allocator(allocator);
    if is_null_allocator(target) {
        return std::ptr::null_mut();
    }
    if let Some(context) = custom_context(target) {
        return match context.allocate {
            Some(allocate) => allocate(size, hint, context.info),
            None => std::ptr::null_mut(),
        };
    }
    unsafe { libc::malloc((size as usize).max(MINIMUM_ALLOCATION_SIZE)) as *mut u8 }
}

extern "C" fn cf_allocator_create(allocator: Id, context: *const CFAllocatorContext) -> Id {
    if context.is_null() {
        return 0;
    }
    let mut stored = unsafe { *context };
    if is_use_context_allocator(allocator) && stored.allocate.is_none() {
        return 0;
    }
    if let Some(retain) = stored.retain {
        stored.info = retain(stored.info);
    }
    let Some(&class) = ALLOCATOR_CLASS.get() else {
        return 0;
    };
    let object = runtime::alloc_instance(class);
    let _ = ALLOCATOR_INSTANCE_SIZE;
    custom_allocators()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object, stored);
    counted::track(object, clean_up_allocator);
    object
}

pub(super) extern "C" fn cf_allocator_deallocate(allocator: Id, pointer: *mut u8) {
    if pointer.is_null() {
        return;
    }
    let target = resolved_allocator(allocator);
    if is_null_allocator(target) {
        return;
    }
    if let Some(context) = custom_context(target) {
        if let Some(deallocate) = context.deallocate {
            deallocate(pointer, context.info);
        }
        return;
    }
    unsafe { libc::free(pointer as *mut libc::c_void) };
}

extern "C" fn cf_allocator_get_context(allocator: Id, context: *mut CFAllocatorContext) {
    if context.is_null() {
        return;
    }
    let target = resolved_allocator(allocator);
    if let Some(stored) = custom_context(target) {
        unsafe { *context = stored };
        return;
    }
    unsafe {
        *context = CFAllocatorContext {
            version: 0,
            info: 0,
            retain: None,
            release: None,
            copy_description: None,
            allocate: (!is_null_allocator(target)).then_some(system_allocate_callback),
            reallocate: (!is_null_allocator(target)).then_some(system_reallocate_callback),
            deallocate: (!is_null_allocator(target)).then_some(system_deallocate_callback),
            preferred_size: Some(system_preferred_size_callback),
        };
    }
}

extern "C" fn cf_allocator_get_default() -> Id {
    resolved_allocator(0)
}

extern "C" fn cf_allocator_get_preferred_size(allocator: Id, size: isize, hint: usize) -> isize {
    let target = resolved_allocator(allocator);
    if let Some(context) = custom_context(target) {
        if let Some(preferred) = context.preferred_size {
            return preferred(size, hint, context.info);
        }
    }
    size.max(0)
}

extern "C" fn cf_allocator_get_type_id() -> usize {
    *ALLOCATOR_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_allocator_reallocate(allocator: Id, pointer: *mut u8, new_size: isize, hint: usize) -> *mut u8 {
    if new_size <= 0 {
        cf_allocator_deallocate(allocator, pointer);
        return std::ptr::null_mut();
    }
    let target = resolved_allocator(allocator);
    if is_null_allocator(target) {
        return std::ptr::null_mut();
    }
    if let Some(context) = custom_context(target) {
        return match context.reallocate {
            Some(reallocate) => reallocate(pointer, new_size, hint, context.info),
            None => std::ptr::null_mut(),
        };
    }
    unsafe { libc::realloc(pointer as *mut libc::c_void, new_size as usize) as *mut u8 }
}

extern "C" fn cf_allocator_set_default(allocator: Id) {
    let target = if allocator == 0 {
        ALLOCATORS.get().map_or(0, |builtins| builtins[2])
    } else {
        allocator
    };
    let previous = DEFAULT_ALLOCATOR.swap(target, Ordering::SeqCst);
    if target != previous {
        if target != 0 {
            counted::retain(target);
        }
        if previous != 0 {
            counted::release(previous);
        }
    }
}

extern "C" fn cf_copy_description(object: Id) -> Id {
    if object == 0 {
        return string::make("(null)");
    }
    if let Some(context) = custom_context(object) {
        if let Some(copy_description) = context.copy_description {
            let result = copy_description(context.info);
            if result != 0 {
                return result;
            }
        }
    }
    let description = runtime::send(object, "description", &[]);
    if description != 0 && string::is_string(description) {
        string::make(&string::get(description))
    } else {
        string::make(&string::describe(object))
    }
}

extern "C" fn cf_copy_type_id_description(type_id: usize) -> Id {
    let builtin = match type_id {
        TYPE_ID_NULL => Some("CFNull"),
        TYPE_ID_STRING => Some("CFString"),
        TYPE_ID_DICTIONARY => Some("CFDictionary"),
        TYPE_ID_ARRAY => Some("CFArray"),
        TYPE_ID_DATA => Some("CFData"),
        TYPE_ID_BOOLEAN => Some("CFBoolean"),
        TYPE_ID_NUMBER => Some("CFNumber"),
        _ => None,
    };
    if let Some(name) = builtin {
        return string::make(name);
    }
    if let Some(name) = type_ids::class_name_for_type_id(type_id) {
        return string::make(&name);
    }
    string::make(&format!("CFType({type_id})"))
}

extern "C" fn cf_get_allocator(_object: Id) -> Id {
    cf_allocator_get_default()
}

extern "C" fn cf_get_retain_count(object: Id) -> isize {
    if object == 0 {
        return 0;
    }
    if let Some(value) = counted::count(object) {
        return value as isize;
    }
    if let Some(value) = counted::game_count(object) {
        return value as isize;
    }
    1
}

extern "C" fn cf_null_get_type_id() -> usize {
    TYPE_ID_NULL
}

extern "C" fn cf_copy_home_directory_url() -> Id {
    let path = string::make(&foundation::home());
    runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:isDirectory:",
        &[path, 1],
    )
}

extern "C" fn system_allocate_callback(size: isize, _hint: usize, _info: usize) -> *mut u8 {
    unsafe { libc::malloc((size.max(0) as usize).max(MINIMUM_ALLOCATION_SIZE)) as *mut u8 }
}

extern "C" fn system_reallocate_callback(pointer: *mut u8, new_size: isize, _hint: usize, _info: usize) -> *mut u8 {
    unsafe { libc::realloc(pointer as *mut libc::c_void, new_size.max(0) as usize) as *mut u8 }
}

extern "C" fn system_deallocate_callback(pointer: *mut u8, _info: usize) {
    unsafe { libc::free(pointer as *mut libc::c_void) };
}

extern "C" fn system_preferred_size_callback(size: isize, _hint: usize, _info: usize) -> isize {
    size.max(0)
}
