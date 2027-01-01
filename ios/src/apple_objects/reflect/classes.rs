//! Class hierarchy queries, runtime class-pair creation, and low-level object allocation.
//!
//! Used by `reflect::register` and `reflect::reflect_tests`. Uses `super::super::runtime`,
//! and `crate::loader::{report, symbols}`.
//!
//! Main parts, in order: pending class-pair tracking, symbol registration, class fact
//! queries (`class_getSuperclass`, `class_getInstanceSize`, versions), runtime class creation
//! (`objc_allocateClassPair`, `objc_registerClassPair`, `objc_duplicateClass`), instance
//! construction, and `object_setClass`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::shared::game_objects;
use crate::loader::symbols::Registry;

use super::super::runtime::{self, cstr, lock, Class, ClassObject, Id, Sel};
use super::{class_read_only, paired_class, read};

const CLASS_FLAG_META: u32 = 1;
/// What `class_getVersion` answers for a metaclass nobody gave a version.
const METACLASS_VERSION: i32 = 7;
const CLASS_RO_INSTANCE_SIZE_OFFSET: usize = 8;
const MIN_CLASS_INSTANCE_SIZE: usize = 8;
const POINTER_BYTES: usize = 8;
const WORD_ALIGN_ROUND: usize = 7;
const WORD_ALIGN_MASK: usize = !7;

/// Classes made by objc_allocateClassPair/objc_initializeClassPair that are
/// not registered yet (their names cannot be found until then).
static PENDING: Mutex<Option<HashSet<Class>>> = Mutex::new(None);
/// All runtime-created class pairs (both caller-provided and heap-allocated).
static DYNAMIC_PAIRS: Mutex<Option<HashSet<Class>>> = Mutex::new(None);
/// Classes made by objc_duplicateClass. They share their original's metaclass, so are not pairs.
static DUPLICATES: Mutex<Option<HashSet<Class>>> = Mutex::new(None);
/// Versions set with `class_setVersion`.
static VERSIONS: Mutex<Option<HashMap<Class, i32>>> = Mutex::new(None);

pub(super) fn register(registry: &mut Registry) {
    registry.function("class_getSuperclass", get_superclass as usize);
    registry.function("class_setSuperclass", set_superclass as usize);
    registry.function("class_getInstanceSize", get_instance_size as usize);
    registry.function("object_setClass", object_set_class as usize);
    registry.function("class_isMetaClass", is_meta_class as usize);
    registry.function("class_respondsToSelector", class_responds_to_selector as usize);
    registry.function("objc_getMetaClass", get_meta_class as usize);
    registry.function("objc_getRequiredClass", get_required_class as usize);
    registry.function("objc_getClassList", get_class_list as usize);
    registry.function("objc_copyClassList", copy_class_list as usize);
    registry.function("objc_allocateClassPair", allocate_class_pair as usize);
    registry.function("objc_initializeClassPair", initialize_class_pair as usize);
    registry.function("objc_registerClassPair", register_class_pair as usize);
    registry.function("objc_disposeClassPair", dispose_class_pair as usize);
    registry.function("objc_readClassPair", read_class_pair as usize);
    registry.function("objc_duplicateClass", duplicate_class as usize);
    registry.function("class_getVersion", get_version as usize);
    registry.function("class_setVersion", set_version as usize);
    registry.function("class_respondsToMethod", class_responds_to_selector as usize);
    registry.function("class_createInstanceFromZone", create_instance_from_zone as usize);
    registry.function("objc_constructInstance", construct_instance as usize);
    registry.function("class_createInstance", create_instance as usize);
    registry.function("NSAllocateObject", allocate_object as usize);
    registry.function("NSDefaultMallocZone", default_malloc_zone as usize);
    registry.function("NSZoneFromPointer", zone_from_pointer as usize);
}

pub(super) extern "C" fn get_superclass(class: Class) -> Class {
    if class == 0 {
        return 0;
    }
    match lock().classes.get(&class) {
        Some(record) => record.superclass,
        None => unsafe { (*(class as *const ClassObject)).superclass },
    }
}

/// Moves a class (and its metaclass) under another parent and gives the parent it had. Swift's
/// library uses it to put its own text and list classes under Foundation's.
extern "C" fn set_superclass(class: Class, parent: Class) -> Class {
    if class == 0 || parent == 0 {
        return 0;
    }
    lock().set_parent(class, parent)
}

/// The bytes an instance takes, rounded up to whole 8-byte words as Apple
/// reports it (0 for Nil).
extern "C" fn get_instance_size(class: Class) -> usize {
    if class == 0 {
        return 0;
    }
    let size = match lock().classes.get(&class) {
        Some(record) => record.instance_size,
        None => unsafe { read::<u32>(class_read_only(class) + CLASS_RO_INSTANCE_SIZE_OFFSET) as usize },
    };
    (size + WORD_ALIGN_ROUND) & WORD_ALIGN_MASK
}

pub(super) extern "C" fn is_meta_class(class: Class) -> bool {
    if class == 0 {
        return false;
    }
    match lock().classes.get(&class) {
        Some(record) => record.meta,
        None => unsafe { read::<u32>(class_read_only(class)) & CLASS_FLAG_META != 0 },
    }
}

/// class_respondsToSelector: whether instances of the class (class methods
/// for a metaclass) answer the selector, inherited ones included.
extern "C-unwind" fn class_responds_to_selector(class: Class, selector: Sel) -> bool {
    crate::apple_objects::forward::resolve_method(class, selector)
}

pub(super) extern "C" fn get_meta_class(raw_name: *const libc::c_char) -> Class {
    let class = super::look_up_class(raw_name);
    match lock().classes.get(&class) {
        Some(record) => record.partner,
        None => {
            let name = unsafe { cstr(raw_name as usize) };
            crate::log!("objc_getMetaClass: no class {name}");
            0
        }
    }
}

extern "C" fn get_required_class(raw_name: *const libc::c_char) -> Class {
    let name = unsafe { cstr(raw_name as usize) };
    let class = super::look_up_class(raw_name);
    if class == 0 {
        crate::log!("STOP: objc_getRequiredClass: no class {name}");
        crate::loader::report::finish(1);
    }
    class
}

/// Class and metaclass each get `extra` bytes after them (object_getIndexedIvars).
pub(super) extern "C" fn allocate_class_pair(superclass: Class, name: *const libc::c_char, extra: usize) -> Class {
    let size = std::mem::size_of::<ClassObject>() + extra;
    let class = unsafe { libc::calloc(1, size) } as usize;
    let meta = unsafe { libc::calloc(1, size) } as usize;
    let made = make_class_pair(superclass, name, class, meta);
    if made == 0 {
        unsafe {
            libc::free(class as *mut _);
            libc::free(meta as *mut _);
        }
    }
    made
}

extern "C" fn initialize_class_pair(superclass: Class, name: *const libc::c_char, class: Class, meta: Class) -> Class {
    if class == 0 || meta == 0 {
        return 0;
    }
    make_class_pair(superclass, name, class, meta)
}

pub(super) extern "C" fn register_class_pair(class: Class) {
    let pending = PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .map(|pending_set| pending_set.remove(&class))
        .unwrap_or(false);
    let mut runtime = lock();
    let Some(name) = runtime.classes.get(&class).map(|record| record.name.clone()) else {
        return;
    };
    if !pending {
        crate::log!("objc_registerClassPair: {name} was not made by objc_allocateClassPair or is registered already");
        return;
    }
    // Until now the class's description may have changed (code that copies a
    // compiled class writes its field list and final size there), so the
    // sizes objects get are taken from it now.
    let meta = runtime.classes[&class].partner;
    for entry in [class, meta] {
        let size = unsafe { read::<u32>(class_read_only(entry) + CLASS_RO_INSTANCE_SIZE_OFFSET) } as usize;
        if let Some(record) = runtime.classes.get_mut(&entry) {
            record.instance_size = size.max(MIN_CLASS_INSTANCE_SIZE);
        }
    }
    game_objects::count_game_class(class);
    if let Some(old) = runtime.by_name.insert(name.clone(), class) {
        crate::log!("objc_registerClassPair: {name} replaces a stand-in class ({old:#x})");
    }
}

extern "C" fn get_class_list(buffer: *mut Class, buffer_count: i32) -> i32 {
    let classes = registered_classes();
    if !buffer.is_null() && buffer_count > 0 {
        let copy = classes.len().min(buffer_count as usize);
        for (index, &class) in classes.iter().take(copy).enumerate() {
            unsafe { *buffer.add(index) = class };
        }
    }
    classes.len() as i32
}

extern "C" fn copy_class_list(count: *mut u32) -> usize {
    let classes = registered_classes();
    if !count.is_null() {
        unsafe { *count = classes.len() as u32 };
    }
    if classes.is_empty() {
        return 0;
    }
    let list = unsafe { libc::calloc(classes.len() + 1, POINTER_BYTES) } as *mut Class;
    for (index, &class) in classes.iter().enumerate() {
        unsafe { *list.add(index) = class };
    }
    list as usize
}

/// Whether `class` is a runtime-allocated pair not yet registered by `objc_registerClassPair`.
pub(super) fn is_pending(class: Class) -> bool {
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .is_some_and(|pending_set| pending_set.contains(&class))
}

/// Whether the game made this class while running: as a pair or as a copy of another.
pub(crate) fn is_made_at_runtime(class: Class) -> bool {
    [&DYNAMIC_PAIRS, &DUPLICATES].into_iter().any(|made| {
        made.lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .is_some_and(|set| set.contains(&class))
    })
}

/// A class of its own with its original's parent, methods, variables and metaclass, known by `name`.
extern "C" fn duplicate_class(original: Class, name: *const libc::c_char, extra: usize) -> Class {
    if original == 0 || name.is_null() {
        return 0;
    }
    let name = unsafe { cstr(name as usize) };
    let size = std::mem::size_of::<ClassObject>() + extra;
    let copy = unsafe { libc::calloc(1, size) } as usize;
    if !lock().duplicate_class(original, copy, &name) {
        crate::log!("objc_duplicateClass {name}: the original is not a class");
        unsafe { libc::free(copy as *mut _) };
        return 0;
    }
    DUPLICATES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(copy);
    super::ivars::copy_added_ivars(original, copy);
    super::metadata::copy_added_properties(original, copy);
    if game_objects::is_game_class(original) {
        game_objects::count_game_class(copy);
    }
    copy
}

extern "C" fn get_version(class: Class) -> i32 {
    if class == 0 {
        return 0;
    }
    let set = VERSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|versions| versions.get(&class).copied());
    set.unwrap_or_else(|| if is_meta_class(class) { METACLASS_VERSION } else { 0 })
}

extern "C" fn set_version(class: Class, version: i32) {
    if class != 0 {
        VERSIONS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get_or_insert_with(HashMap::new)
            .insert(class, version);
    }
}

extern "C" fn create_instance_from_zone(class: Class, extra: usize, _zone: usize) -> Id {
    create_instance(class, extra)
}

pub(super) fn registered_classes() -> Vec<Class> {
    let runtime = lock();
    runtime
        .by_name
        .values()
        .copied()
        .filter(|class| {
            runtime
                .classes
                .get(class)
                .is_some_and(|record| !record.meta && !record.placeholder)
        })
        .collect()
}

pub(super) extern "C" fn dispose_class_pair(class: Class) {
    if class == 0 {
        return;
    }
    let was_dynamic = DYNAMIC_PAIRS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|set| set.remove(&class));
    if !was_dynamic {
        return;
    }
    if let Some(pending_set) = PENDING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
        pending_set.remove(&class);
    }
    super::ivars::remove_added_ivars(class);
    if let Some(versions) = VERSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        versions.remove(&class);
    }
    lock().dispose_class_pair(class);
    // The memory stays: the address is known as a class whose objects count, and another class
    // that came to lie there would be taken for it.
}

pub(super) extern "C" fn read_class_pair(class: Class, _image_info: usize) -> Class {
    if class == 0 {
        return 0;
    }
    runtime::read_class_pair(class)
}

/// Sets the class pointer and runs the C++ constructors of the class and its
/// parents (root first). The memory must already be zeroed.
extern "C" fn construct_instance(class: Class, bytes: usize) -> Id {
    if class == 0 || bytes == 0 {
        return 0;
    }
    unsafe { *(bytes as *mut usize) = class };
    // The caller may build again where it destroyed an object by hand.
    crate::apple::shared::counted::forget_ending(bytes);
    crate::apple::shared::game_objects::end_object(bytes);
    if runtime::construct_members(class, bytes) {
        bytes
    } else {
        0
    }
}

/// Changes the object's class and returns the one it had (Nil for nil). The
/// new class gets +initialize first, as on Apple's runtime.
extern "C" fn object_set_class(object: Id, class: Class) -> Class {
    if object == 0 {
        return 0;
    }
    // Apple crashes on a Nil class; here the object keeps the one it has.
    if class == 0 {
        return lock().class_of(object);
    }
    runtime::ensure_initialized(paired_class(class));
    // The isa word is swapped in one step: other threads may be sending messages.
    let isa = unsafe { &*(object as *const AtomicUsize) };
    isa.swap(class, Ordering::AcqRel)
}

/// class_createInstance(class, extra bytes): the root allocator (no +alloc runs).
extern "C" fn create_instance(class: Class, extra: usize) -> Id {
    if class == 0 {
        return 0;
    }
    runtime::allocate_instance(class, extra)
}

/// NSAllocateObject(class, extra bytes, zone): the same; zones are only names here.
extern "C" fn allocate_object(class: Class, extra: usize, _zone: usize) -> Id {
    create_instance(class, extra)
}

/// NSDefaultMallocZone(): zones are only names here (every allocation uses malloc).
extern "C" fn default_malloc_zone() -> usize {
    static ZONE: [usize; 4] = [0; 4];
    ZONE.as_ptr() as usize
}

/// NSZoneFromPointer(): every block of memory is in the default zone (NULL has none).
extern "C" fn zone_from_pointer(pointer: usize) -> usize {
    if pointer == 0 {
        0
    } else {
        default_malloc_zone()
    }
}

/// A new name and a usable parent (none for a new root class), as Apple asks.
fn may_make_class(runtime: &runtime::Runtime, name: &str, superclass: Class) -> bool {
    let taken = runtime
        .by_name
        .get(name)
        .and_then(|class| runtime.classes.get(class))
        .map(|record| !record.placeholder)
        .unwrap_or(false);
    let parent_ok = superclass == 0
        || runtime
            .classes
            .get(&superclass)
            .map(|record| !record.meta)
            .unwrap_or(false);
    !taken && parent_ok
}

fn make_class_pair(superclass: Class, name: *const libc::c_char, class: Class, meta: Class) -> Class {
    if name.is_null() {
        return 0;
    }
    let name = unsafe { cstr(name as usize) };
    let mut runtime = lock();
    if !may_make_class(&runtime, &name, superclass) {
        crate::log!("objc_allocateClassPair {name}: name in use or parent unknown");
        return 0;
    }
    runtime.build_class_pair(class, meta, &name, superclass, 0);
    PENDING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(class);
    DYNAMIC_PAIRS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(class);
    class
}
