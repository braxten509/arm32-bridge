//! Making and ending objects through the runtime's C functions, and simple questions about them.
//!
//! These are the calls the compiler makes for `[Class alloc]` and the ones game code makes to
//! manage objects by hand. Used by `reflect::register`. Uses `super::super::runtime`, the
//! associated objects in `apple_objects`, `apple::shared` (counting and observers), the notification
//! observers in `apple::core_data::foundation`, and `apple_system::heap` (the objects' memory).
//!
//! Main parts, in order: the class mask, symbol registration, allocation (`objc_alloc`,
//! `objc_allocWithZone`), autorelease, copying (`object_copy`), destruction
//! (`objc_destructInstance`, `object_dispose`), and object queries (`object_getClassName`,
//! `object_isClass`).

use crate::apple::shared::{counted, game_objects, object as shared_object, properties};
use crate::apple_system::heap;
use crate::loader::symbols::{leak, Registry};

use super::super::runtime::{self, lock, Class, Id};
use super::super::swift_bridge;
use super::{class_read_only, read};

/// The bits of an object's first word that are its class.
///
/// That word holds the plain class address here (no packed counts, as on an iPhone), so only
/// the alignment bits are masked off and the top byte of an Android heap address stays.
const ISA_CLASS_MASK: usize = !7;
const CLASS_RO_NAME_OFFSET: usize = 24;
const POINTER_BYTES: usize = 8;

pub(super) fn register(registry: &mut Registry) {
    registry.function("objc_alloc", alloc as usize);
    registry.function("objc_allocWithZone", alloc_with_zone as usize);
    registry.function("_objc_rootAutorelease", root_autorelease as usize);
    registry.function("objc_destructInstance", destruct_instance as usize);
    registry.function("object_dispose", dispose as usize);
    registry.function("object_copy", copy_object as usize);
    registry.function("object_copyFromZone", copy_object_from_zone as usize);
    registry.function("object_getClassName", get_class_name as usize);
    registry.function("object_isClass", is_class as usize);
    registry.data("objc_debug_isa_class_mask", leak(ISA_CLASS_MASK));
}

/// `[class alloc]`: sent as a message, so a class's own `+alloc` or `+allocWithZone:` runs.
extern "C" fn alloc(class: Class) -> Id {
    if class == 0 {
        return 0;
    }
    runtime::send(class, "alloc", &[])
}

/// `[class allocWithZone:nil]`, sent as a message for the same reason.
extern "C" fn alloc_with_zone(class: Class) -> Id {
    if class == 0 {
        return 0;
    }
    runtime::send(class, "allocWithZone:", &[0])
}

/// NSObject's own autorelease, for a class that overrides `-autorelease`: no message is sent.
extern "C" fn root_autorelease(object: Id) -> Id {
    counted::root_autorelease(object)
}

/// A shallow copy with `extra` bytes after the fields, as Apple's runtime makes one: no constructors
/// run, the fields are copied, and what ARC variables hold is held once more. What our own classes keep
/// beside the object is their fields on an iPhone, so it is copied the same way.
extern "C" fn copy_object(object: Id, extra: usize) -> Id {
    if object == 0 {
        return 0;
    }
    let (class, size) = {
        let runtime = lock();
        let class = runtime.class_of(object);
        let size = runtime.classes.get(&class).map_or(0, |record| record.instance_size);
        (class, (size + POINTER_BYTES - 1) & ISA_CLASS_MASK)
    };
    let copy = runtime::allocate_bare(class, extra);
    if copy == 0 {
        return 0;
    }
    // Never past what the original holds, should it have been made without those extra bytes.
    let held = match heap::malloc_size(object as *const libc::c_void) {
        0 => size,
        held => held,
    };
    let bytes = size.saturating_add(extra).min(held).saturating_sub(POINTER_BYTES);
    // SAFETY: both objects hold at least the bytes copied, after their class words.
    unsafe {
        std::ptr::copy_nonoverlapping(
            (object + POINTER_BYTES) as *const u8,
            (copy + POINTER_BYTES) as *mut u8,
            bytes,
        )
    };
    super::ivars::keep_copied_ivars(copy, object);
    for (key, value, holds) in properties::stored_properties(object) {
        if holds {
            properties::property_set_object(copy, key, value as Id);
        } else {
            properties::property_set(copy, key, value);
        }
    }
    copy
}

extern "C" fn copy_object_from_zone(object: Id, extra: usize, _zone: usize) -> Id {
    copy_object(object, extra)
}

/// Ends everything an object holds without freeing its memory, and returns it.
///
/// In Apple's order: C++ and ARC instance variables, then associated objects, then what
/// refers to it (observers on it, weak references, its reference count).
pub(crate) extern "C" fn destruct_instance(object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    // First, so that code run while it is taken apart already reads weak references as nil.
    counted::begin_ending(object);
    runtime::destruct_members(object);
    super::super::remove_associated(object);
    shared_object::kvo_forget_object(object);
    crate::apple::core_data::foundation::forget_notification_observer(object);
    counted::destroy(object);
    runtime::object_finished(object);
    object
}

/// Destructs the object and frees its memory; always returns nil.
pub(crate) extern "C" fn dispose(object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    if lock().is_class_object(object) {
        crate::log!("object_dispose: {object:#x} is a class, not an object; left alone");
        return 0;
    }
    destruct_instance(object);
    // Keep storage alive until any concurrent weak load outside the weak lock finishes.
    counted::wait_for_weak_loads(object);
    // The address is free for new objects from here on.
    counted::forget_ending(object);
    game_objects::end_object(object);
    heap::free(object as *mut libc::c_void);
    0
}

/// The name of the object's class ("nil" for nil), as a string that lives as long as the class.
extern "C" fn get_class_name(object: Id) -> usize {
    static NIL: &[u8] = b"nil\0";
    let class = {
        let runtime = lock();
        let class = runtime.class_of(object);
        if !runtime.classes.contains_key(&class) {
            return NIL.as_ptr() as usize;
        }
        class
    };
    let pointer = unsafe { read::<usize>(class_read_only(class) + CLASS_RO_NAME_OFFSET) };
    if pointer != 0 {
        return pointer;
    }
    // A Swift class made at run time has no name in its data.
    swift_bridge::lasting_string_pointer(&swift_bridge::class_name(class))
}

/// Whether the object is itself a class or a metaclass.
extern "C" fn is_class(object: Id) -> bool {
    object != 0 && lock().is_class_object(object)
}
