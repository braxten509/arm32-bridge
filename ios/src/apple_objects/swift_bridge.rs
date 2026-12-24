//! Swift-Objective-C runtime interop hooks and root object helpers.
//!
//! Used by `apple_objects::register` at startup, and by `apple_objects`, `reflect::instances`,
//! and `services::extras` to name classes (`class_name`, `lasting_string_pointer`).
//!
//! Uses `super::{reflect, register_retain_release, runtime}`,
//! `crate::apple::shared::{counted, object}`, `crate::loader::images`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: lazy class-namer hook state, `register`, class-name lookup, Swift
//! class realization and root object primitives, `objc_opt_*` fast paths, and dyld header
//! lookup.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::shared::{counted, object as shared_object};
use crate::loader::images;
use crate::loader::symbols::{leak_cstr, Registry};

use super::runtime::{self, cstr, lock, Class, Id, Sel};
use super::{reflect, register_retain_release};

const DEFAULT_RETAIN_COUNT: usize = 1;

/// Installed Swift lazy class-namer callback (`0` when none is registered).
static LAZY_CLASS_NAMER_HOOK: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// Classes currently being named by `LAZY_CLASS_NAMER_HOOK` on this thread.
    static NAMING: RefCell<HashSet<Class>> = RefCell::new(HashSet::new());
}

type LazyClassNamerHook = extern "C" fn(Class) -> usize;

/// Registers Swift-ObjC interop symbols, root helpers, optimized dispatchers, and ARC trampolines.
pub fn register(registry: &mut Registry) {
    registry.function("_objc_realizeClassFromSwift", realize_class_from_swift as usize);
    registry.function("objc_setHook_lazyClassNamer", set_lazy_class_namer_hook as usize);
    registry.function("_objc_rootAlloc", root_alloc as usize);
    registry.function("_objc_rootAllocWithZone", root_alloc_with_zone as usize);
    registry.function("_objc_rootRetain", root_retain as usize);
    registry.function("_objc_rootRelease", root_release as usize);
    registry.function("_objc_rootReleaseWasZero", root_release_was_zero as usize);
    registry.function("_objc_rootRetainCount", root_retain_count as usize);
    registry.function("_objc_rootDealloc", root_dealloc as usize);
    registry.function("_objc_rootInit", root_init as usize);
    registry.function("_objc_rootIsDeallocating", root_is_deallocating as usize);
    registry.function("_objc_rootTryRetain", root_try_retain as usize);
    registry.function("_objc_rootHash", root_hash as usize);
    registry.function("_objc_rootFinalize", root_finalize as usize);
    registry.function(
        "objc_claimAutoreleasedReturnValue",
        claim_autoreleased_return_value as usize,
    );
    registry.function("objc_opt_class", opt_class as usize);
    registry.function("objc_opt_isKindOfClass", opt_is_kind_of_class as usize);
    registry.function("objc_opt_respondsToSelector", opt_responds_to_selector as usize);
    registry.function("objc_opt_self", opt_self as usize);
    registry.function("objc_opt_new", opt_new as usize);
    registry.function("objc_alloc_init", alloc_init as usize);
    registry.function(
        "dyld_image_header_containing_address",
        image_header_containing_address as usize,
    );
    register_retain_release::register(registry);
}

/// The name of `class`, asking Swift's namer for a class that has none yet.
pub(crate) fn class_name(class: Class) -> String {
    let stored = lock().classes.get(&class).map(|record| record.name.clone());
    match stored {
        Some(name) if !name.is_empty() => name,
        _ => resolve_lazy_class_name(class).unwrap_or_else(|| lock().class_name(class)),
    }
}

/// A C string for `text` that lives for the rest of the run, the same one every time.
pub(crate) fn lasting_string_pointer(text: &str) -> usize {
    static STRINGS: Mutex<Option<HashMap<String, usize>>> = Mutex::new(None);
    let mut strings = STRINGS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let strings = strings.get_or_insert_with(HashMap::new);
    if let Some(&pointer) = strings.get(text) {
        return pointer;
    }
    let pointer = leak_cstr(text);
    strings.insert(text.to_string(), pointer);
    pointer
}

/// Resolves and caches a Swift lazily named class via `objc_setHook_lazyClassNamer`.
fn resolve_lazy_class_name(class: Class) -> Option<String> {
    let hook = LAZY_CLASS_NAMER_HOOK.load(Ordering::Acquire);
    if class == 0 || hook == 0 {
        return None;
    }
    // A metaclass is named after its class, which is what Swift's namer understands.
    let class = lock()
        .classes
        .get(&class)
        .filter(|record| record.meta)
        .map_or(class, |record| record.partner);
    if !NAMING.with(|naming| naming.borrow_mut().insert(class)) {
        return None;
    }
    let namer: LazyClassNamerHook = unsafe { std::mem::transmute(hook) };
    let pointer = namer(class);
    NAMING.with(|naming| naming.borrow_mut().remove(&class));
    if pointer == 0 {
        return None;
    }
    let name = unsafe { cstr(pointer) };
    if name.is_empty() {
        return None;
    }
    let mut state = lock();
    let partner = state.classes.get(&class).map(|record| record.partner);
    if let Some(partner) = partner {
        for entry in [class, partner] {
            if let Some(record) = state.classes.get_mut(&entry) {
                if record.name.is_empty() {
                    record.name = name.clone();
                }
            }
        }
        state.by_name.entry(name.clone()).or_insert(class);
    }
    Some(name)
}

extern "C" fn realize_class_from_swift(class: Class, previously: Class) -> Class {
    runtime::realize_swift_class(class, previously)
}

extern "C" fn set_lazy_class_namer_hook(hook: usize, previous: *mut usize) {
    if hook == 0 || previous.is_null() {
        return;
    }
    // The old hook must be stored before the new one can run, as the new one chains to it.
    let mut old = LAZY_CLASS_NAMER_HOOK.load(Ordering::Acquire);
    loop {
        unsafe {
            *previous = if old == 0 {
                default_lazy_class_namer as usize
            } else {
                old
            };
        }
        match LAZY_CLASS_NAMER_HOOK.compare_exchange(old, hook, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => return,
            Err(current) => old = current,
        }
    }
}

extern "C" fn default_lazy_class_namer(_class: Class) -> usize {
    0
}

extern "C" fn root_alloc(class: Class) -> Id {
    if class == 0 {
        return 0;
    }
    shared_object::root_alloc(class)
}

extern "C" fn root_alloc_with_zone(class: Class, _zone: usize) -> Id {
    if class == 0 {
        return 0;
    }
    runtime::alloc_instance(class)
}

extern "C" fn root_retain(object: Id) -> Id {
    counted::root_retain(object)
}

extern "C" fn root_release(object: Id) {
    counted::root_release(object);
}

extern "C" fn root_release_was_zero(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    let was_one = counted::count(object) == Some(1) || counted::game_count(object) == Some(1);
    counted::root_release(object);
    was_one
}

extern "C" fn root_retain_count(object: Id) -> usize {
    if object == 0 {
        return 0;
    }
    counted::count(object)
        .or_else(|| counted::game_count(object))
        .unwrap_or(DEFAULT_RETAIN_COUNT)
}

extern "C" fn root_dealloc(object: Id) {
    let _ = reflect::dispose_object(object);
}

extern "C" fn root_init(object: Id) -> Id {
    object
}

extern "C" fn root_is_deallocating(object: Id) -> bool {
    if object == 0 {
        return false;
    }
    counted::is_ending(object) || counted::count(object) == Some(0) || counted::game_count(object) == Some(0)
}

extern "C" fn root_try_retain(object: Id) -> bool {
    if object == 0 || counted::is_ending(object) {
        return false;
    }
    match counted::try_retain_live(object) {
        Some(retained) => retained,
        None => {
            counted::root_retain(object);
            true
        }
    }
}

extern "C" fn root_hash(object: Id) -> usize {
    object
}

extern "C" fn root_finalize(_object: Id) {}

extern "C" fn claim_autoreleased_return_value(object: Id) -> Id {
    counted::retain(object)
}

extern "C" fn opt_class(object: Id) -> Class {
    if object == 0 {
        return 0;
    }
    runtime::send(object, "class", &[])
}

extern "C" fn opt_is_kind_of_class(object: Id, class: Class) -> bool {
    if object == 0 || class == 0 {
        return false;
    }
    runtime::send(object, "isKindOfClass:", &[class]) & 0xFF != 0
}

extern "C" fn opt_responds_to_selector(object: Id, selector: Sel) -> bool {
    if object == 0 || selector == 0 {
        return false;
    }
    runtime::send(object, "respondsToSelector:", &[selector]) & 0xFF != 0
}

extern "C" fn opt_self(object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    runtime::send(object, "self", &[])
}

extern "C" fn opt_new(class: Class) -> Id {
    if class == 0 {
        return 0;
    }
    runtime::send(class, "new", &[])
}

extern "C" fn alloc_init(class: Class) -> Id {
    if class == 0 {
        return 0;
    }
    let object = runtime::send(class, "alloc", &[]);
    if object == 0 {
        0
    } else {
        runtime::send(object, "init", &[])
    }
}

extern "C" fn image_header_containing_address(address: usize) -> usize {
    images::image_containing(address).map_or(0, |file| file.start)
}
