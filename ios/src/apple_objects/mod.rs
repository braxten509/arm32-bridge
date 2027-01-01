//! Apple's Objective-C runtime C entry points, ARC hooks, properties, and synchronization.
//!
//! Used by `ios/src/loader/run.rs` and `ios/src/loader/cxx.rs` via `register`, and by the
//! framework and 32-bit bridge layers via its `runtime`, `reflect`, and `forward` submodules.
//! Uses `crate::loader::{report, symbols}`, `crate::apple_system::mach`, and `crate::fw::{counted, string}`.
//!
//! Main parts, in order: submodules (`forward`, `hooks`, `message_forward`, `reflect`, `runtime`,
//! `swift_bridge`, `register_retain_release`), shared locks and synchronization state, symbol registration (`register`),
//! property and struct-copy hooks, `@synchronized` and associated objects, exception/lookup
//! helpers, and ARC reference-counting entry points.

pub mod endings;
pub mod forward;
pub mod hooks;
pub mod message_forward;
pub mod reflect;
mod register_retain_release;
pub mod runtime;
pub mod swift_bridge;
mod swift_runtime;

#[cfg(feature = "own_tests")]
mod forward_tests;

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};

use crate::apple::shared::{counted, self_counted};
use crate::loader::symbols::{leak, Registry};
use runtime::{lock, Id, Sel};

const STRUCT_LOCK_COUNT: usize = 64;
const STRUCT_LOCK_ADDRESS_SHIFT: usize = 4;
const PROPERTY_COPY_MUTABLE: i8 = 2;
const ASSOCIATION_ASSIGN: usize = 0;
/// The bits both "copy" policies have (3 and 0x303); the "retain" ones are 1 and 0x301.
const ASSOCIATION_COPY: usize = 3;
/// The atomic retain and copy policies also retain and autorelease on read.
const ASSOCIATION_ATOMIC_GET: usize = 0x300;

/// Like Apple's runtime: atomic struct properties are guarded by one of a
/// few locks picked by the property's address.
static STRUCT_LOCKS: [Mutex<()>; STRUCT_LOCK_COUNT] = [const { Mutex::new(()) }; STRUCT_LOCK_COUNT];

static SYNC: Mutex<Option<SyncState>> = Mutex::new(None);
static SYNC_WAIT: Condvar = Condvar::new();

/// Associated objects, grouped by owner.
static ASSOCIATED: Mutex<Option<HashMap<Id, Associations>>> = Mutex::new(None);

/// One object's associated values by their keys.
type Associations = HashMap<usize, Association>;

enum Association {
    Assigned(Id),
    Retained(Id),
    Atomic(Arc<AtomicAssociation>),
}

/// Owns the table's retain until any reader has taken its own retain.
struct AtomicAssociation(Id);

impl Drop for AtomicAssociation {
    fn drop(&mut self) {
        counted::release(self.0);
    }
}

struct SyncState {
    owners: HashMap<usize, (u64, usize)>,
}

/// Registers every Objective-C runtime function and data symbol imported by 64-bit games.
pub fn register(registry: &mut Registry) {
    registry.function("objc_unsafeClaimAutoreleasedReturnValue", arc_same as usize);
    registry.function("objc_retain", arc_retain as usize);
    registry.function("objc_retainAutoreleasedReturnValue", arc_retain as usize);
    registry.function("objc_autorelease", arc_autorelease as usize);
    registry.function("objc_autoreleaseReturnValue", arc_autorelease as usize);
    registry.function("objc_retainAutorelease", arc_retain_autorelease as usize);
    registry.function("objc_retainAutoreleaseReturnValue", arc_retain_autorelease as usize);
    registry.function("objc_release", arc_release as usize);
    registry.function("objc_storeStrong", arc_store_strong as usize);
    registry.function("objc_storeWeak", arc_store_weak as usize);
    registry.function("objc_initWeak", arc_init_weak as usize);
    registry.function("objc_loadWeak", arc_load_weak as usize);
    registry.function("objc_loadWeakRetained", arc_load_weak_retained as usize);
    registry.function("objc_destroyWeak", arc_destroy_weak as usize);
    registry.function("objc_copyWeak", arc_copy_weak as usize);
    registry.function("objc_moveWeak", arc_move_weak as usize);
    registry.function("objc_retainBlock", arc_retain_block as usize);
    registry.function("objc_msgSend", runtime::ios_objc_msgSend as usize);
    registry.function("objc_msgSendSuper2", runtime::ios_objc_msgSendSuper2 as usize);
    registry.function("objc_msgSendSuper", runtime::ios_objc_msgSendSuper as usize);
    registry.function("objc_autoreleasePoolPush", autorelease_pool_push as usize);
    registry.function("objc_autoreleasePoolPop", autorelease_pool_pop as usize);
    // Swift's own names for the same.
    registry.function("_objc_autoreleasePoolPush", autorelease_pool_push as usize);
    registry.function("_objc_autoreleasePoolPop", autorelease_pool_pop as usize);
    registry.function("objc_getProperty", get_property as usize);
    registry.function("objc_setProperty", set_property as usize);
    registry.function("objc_setProperty_atomic", set_property_plain as usize);
    registry.function("objc_setProperty_nonatomic", set_property_plain as usize);
    registry.function("objc_setProperty_atomic_copy", set_property_copy as usize);
    registry.function("objc_setProperty_nonatomic_copy", set_property_copy as usize);
    registry.function("objc_copyCppObjectAtomic", copy_cxx_object as usize);
    registry.function("objc_getCppObjectAtomic", copy_cxx_object as usize);
    registry.function("objc_setCppObjectAtomic", copy_cxx_object as usize);
    registry.function("objc_copyStruct", copy_struct as usize);
    registry.function("objc_sync_enter", sync_enter as usize);
    registry.function("objc_sync_exit", sync_exit as usize);
    registry.function("objc_enumerationMutation", enumeration_mutation as usize);
    registry.function("objc_exception_throw", exception_throw as usize);
    registry.function("objc_exception_rethrow", exception_rethrow as usize);
    registry.function("objc_terminate", terminate as usize);
    registry.function("objc_getAssociatedObject", get_associated as usize);
    registry.function("objc_setAssociatedObject", set_associated as usize);
    registry.function("objc_removeAssociatedObjects", remove_associated_entry as usize);
    registry.function("objc_getClass", objc_get_class as usize);
    registry.function("objc_lookUpClass", objc_get_class as usize);
    registry.function("sel_registerName", sel_register_name as usize);
    registry.function("sel_getUid", sel_register_name as usize);
    registry.function("sel_getName", sel_get_name as usize);
    registry.function("object_getClass", object_get_class as usize);
    registry.function("class_getName", class_get_name as usize);
    registry.function("__objc_personality_v0", personality as usize);
    reflect::register(registry);
    hooks::register(registry);
    message_forward::register(registry);
    swift_bridge::register(registry);
    swift_runtime::register(registry);
    registry.data("_objc_empty_cache", leak([0usize; 4]));
    registry.data("_objc_empty_vtable", leak([0usize; 4]));
    // Exception type records; only read while an exception is in flight.
    registry.data("OBJC_EHTYPE_id", leak([0usize; 4]));
    registry.data("OBJC_EHTYPE_$_NSException", leak([0usize; 4]));
}

// Pools only matter for objects with real reference counts (fw/counted.rs).
extern "C" fn autorelease_pool_push() -> usize {
    crate::apple::shared::counted::pool_push()
}

extern "C" fn autorelease_pool_pop(token: usize) {
    crate::apple::shared::counted::pool_pop(token)
}

extern "C" fn get_property(this: Id, _: Sel, offset: isize, atomic: bool) -> Id {
    if this == 0 {
        return 0;
    }
    let slot = (this as isize + offset) as *const usize;
    if !atomic {
        return unsafe { *slot };
    }
    // Another thread may set the property now, and its old value would end under the caller.
    let _guard = struct_lock(slot as usize)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let value = unsafe { *slot };
    self_counted::keep_for_pool(value);
    value
}

/// Puts `value` in a property's place and lets go of the old one; see `get_property`.
fn swap_property(slot: *mut usize, value: Id) {
    let old = {
        let _guard = struct_lock(slot as usize)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        unsafe { std::mem::replace(&mut *slot, value) }
    };
    crate::apple::shared::counted::release_for_game(old);
}

extern "C" fn set_property(this: Id, _: Sel, offset: isize, value: Id, _atomic: bool, copy: i8) {
    if this == 0 {
        return;
    }
    let stored = match copy {
        _ if value == 0 => 0,
        0 => value,
        PROPERTY_COPY_MUTABLE => runtime::send(value, "mutableCopy", &[]),
        _ => runtime::send(value, "copy", &[]),
    };
    if copy == 0 {
        crate::apple::shared::counted::retain(stored);
    }
    let slot = (this as isize + offset) as *mut usize;
    swap_property(slot, stored);
}

extern "C" fn set_property_plain(this: Id, _: Sel, value: Id, offset: isize) {
    if this != 0 {
        crate::apple::shared::counted::retain(value);
        swap_property((this as isize + offset) as *mut usize, value);
    }
}

extern "C" fn set_property_copy(this: Id, _: Sel, value: Id, offset: isize) {
    if this != 0 {
        let copied = runtime::send(value, "copy", &[]);
        swap_property((this as isize + offset) as *mut usize, copied);
    }
}

fn struct_lock(address: usize) -> &'static Mutex<()> {
    &STRUCT_LOCKS[(address >> STRUCT_LOCK_ADDRESS_SHIFT) % STRUCT_LOCKS.len()]
}

/// objc_copyStruct: one of `destination` or `source` is the property; with
/// `atomic` the copy cannot be seen half done.
/// Copies a C++ object behind a property with the class's own copying, one thread at a time.
extern "C" fn copy_cxx_object(destination: usize, source: usize, copy: extern "C" fn(usize, usize)) {
    static COPYING: Mutex<()> = Mutex::new(());
    let _held = COPYING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    copy(destination, source);
}

extern "C" fn copy_struct(destination: *mut u8, source: *const u8, size: usize, atomic: bool, _strong: bool) {
    if !atomic {
        unsafe { std::ptr::copy(source, destination, size) };
        return;
    }
    let (first, second) = {
        let destination_lock = struct_lock(destination as usize) as *const Mutex<()>;
        let source_lock = struct_lock(source as usize) as *const Mutex<()>;
        if destination_lock <= source_lock {
            (destination_lock, source_lock)
        } else {
            (source_lock, destination_lock)
        }
    };
    let _first = unsafe { &*first }
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _second = (first != second).then(|| {
        unsafe { &*second }
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    });
    unsafe { std::ptr::copy(source, destination, size) };
}

fn thread_number() -> u64 {
    unsafe { libc::pthread_self() as u64 }
}

// objc_sync_enter / exit: one re-entrant lock per object.
extern "C" fn sync_enter(object: Id) -> i32 {
    if object == 0 {
        return 0;
    }
    let current_thread = thread_number();
    let mut guard = SYNC.lock().unwrap();
    loop {
        let state = guard.get_or_insert_with(|| SyncState { owners: HashMap::new() });
        match state.owners.get_mut(&object) {
            None => {
                state.owners.insert(object, (current_thread, 1));
                return 0;
            }
            Some((owner, count)) if *owner == current_thread => {
                *count += 1;
                return 0;
            }
            Some(_) => guard = SYNC_WAIT.wait(guard).unwrap(),
        }
    }
}

extern "C" fn sync_exit(object: Id) -> i32 {
    if object == 0 {
        return 0;
    }
    let mut guard = SYNC.lock().unwrap();
    if let Some(state) = guard.as_mut() {
        if let Some((_, count)) = state.owners.get_mut(&object) {
            *count -= 1;
            if *count == 0 {
                state.owners.remove(&object);
                SYNC_WAIT.notify_all();
            }
        }
    }
    0
}

extern "C-unwind" fn enumeration_mutation(object: Id) {
    if let Some(handler) = hooks::mutation_handler() {
        return handler(object);
    }
    crate::apple::core_data::collections::raise_named(
        "NSGenericException",
        format!(
            "Collection <{}: {object:#x}> was mutated while being enumerated.",
            crate::apple::core_data::string::describe_class_of(object),
        ),
    );
}

extern "C" fn exception_throw(exception: Id) -> ! {
    let reason = crate::apple::core_data::string::describe(exception);
    crate::log!("STOP: the game threw an Objective-C exception: {reason}");
    crate::loader::report::finish(1);
}

extern "C" fn exception_rethrow() -> ! {
    crate::log!("STOP: the game re-threw an Objective-C exception");
    crate::loader::report::finish(1);
}

extern "C" fn terminate() -> ! {
    crate::log!("STOP: objc_terminate");
    crate::loader::report::finish(1);
}

extern "C-unwind" fn get_associated(object: Id, key: usize) -> Id {
    let pinned = {
        let table = ASSOCIATED.lock().unwrap();
        match table.as_ref().and_then(|table| table.get(&object)?.get(&key)) {
            None => return 0,
            Some(Association::Assigned(value) | Association::Retained(value)) => return *value,
            Some(Association::Atomic(value)) => Arc::clone(value),
        }
    };
    // Custom reference counting can send messages, including to this table.
    let value = pinned.0;
    counted::retain(value);
    drop(pinned);
    counted::autorelease(value)
}

extern "C-unwind" fn set_associated(object: Id, key: usize, value: Id, policy: usize) {
    let entry = match policy {
        _ if value == 0 => None,
        ASSOCIATION_ASSIGN => Some(Association::Assigned(value)),
        _ => {
            let value = if policy & ASSOCIATION_COPY == ASSOCIATION_COPY {
                runtime::send(value, "copy", &[])
            } else {
                counted::retain(value)
            };
            if value == 0 {
                None
            } else if policy & ASSOCIATION_ATOMIC_GET == ASSOCIATION_ATOMIC_GET {
                Some(Association::Atomic(Arc::new(AtomicAssociation(value))))
            } else {
                Some(Association::Retained(value))
            }
        }
    };
    let old = {
        let mut guard = ASSOCIATED.lock().unwrap();
        let table = guard.get_or_insert_with(HashMap::new);
        match entry {
            Some(entry) => table.entry(object).or_default().insert(key, entry),
            None => table.get_mut(&object).and_then(|own| own.remove(&key)),
        }
    };
    match old {
        Some(Association::Retained(old_value)) => counted::release_for_game(old_value),
        Some(Association::Atomic(old_value)) => {
            drop(old_value);
            counted::end_now();
        }
        _ => {}
    }
}

/// C entry point for `objc_removeAssociatedObjects`.
extern "C-unwind" fn remove_associated_entry(object: Id) {
    if object != 0 {
        drop_associated(object);
        counted::end_now();
    }
}

/// Lets go of everything tied to an object being destroyed.
pub(crate) fn remove_associated(object: Id) {
    swift_runtime::forget_executor_queue(object);
    drop_associated(object);
}

/// Drops what is associated with an object, releasing what was retained. The object may live on.
fn drop_associated(object: Id) {
    let own = ASSOCIATED
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|table| table.remove(&object));
    // Outside the lock: releasing may run clean-up that associates or removes.
    for entry in own.into_iter().flatten().map(|(_, entry)| entry) {
        if let Association::Retained(value) = entry {
            counted::release(value);
        }
    }
}

extern "C" fn objc_get_class(name: *const libc::c_char) -> usize {
    reflect::look_up_class(name)
}

extern "C" fn sel_register_name(name: *const libc::c_char) -> Sel {
    runtime::sel(&unsafe { runtime::cstr(name as usize) })
}

extern "C" fn sel_get_name(selector: Sel) -> usize {
    selector
}

extern "C" fn object_get_class(object: Id) -> usize {
    lock().class_of(object)
}

extern "C" fn class_get_name(class: usize) -> usize {
    static NIL: &[u8] = b"nil\0";
    if class == 0 {
        return NIL.as_ptr() as usize;
    }
    swift_bridge::lasting_string_pointer(&swift_bridge::class_name(class))
}

extern "C" fn personality() -> i32 {
    crate::log!("STOP: an exception reached the error handler (not supported yet)");
    crate::loader::report::finish(1);
}

// ----- ARC entry points (compiler-made calls in ARC code) -----
// The game's own objects and those of ours that hold much (pictures) are counted; every other
// object of ours lives forever, and these just pass it along and store it.

extern "C" fn arc_same(object: Id) -> Id {
    object
}

extern "C-unwind" fn arc_retain(object: Id) -> Id {
    crate::apple::shared::counted::retain(object)
}

extern "C-unwind" fn arc_release(object: Id) {
    crate::apple::shared::counted::release_for_game(object)
}

extern "C-unwind" fn arc_autorelease(object: Id) -> Id {
    crate::apple::shared::counted::autorelease(object)
}

extern "C-unwind" fn arc_retain_autorelease(object: Id) -> Id {
    crate::apple::shared::counted::autorelease(crate::apple::shared::counted::retain(object))
}

// Weak references (fw/counted.rs): zeroed when a counted object goes, or one the
// game destroys with object_dispose; other objects never go.

extern "C" fn arc_store_weak(location: *mut Id, object: Id) -> Id {
    crate::apple::shared::counted::store_weak(location, object)
}

/// objc_initWeak: `location` holds nothing yet (not even a valid old value).
extern "C" fn arc_init_weak(location: *mut Id, object: Id) -> Id {
    if location.is_null() {
        return 0;
    }
    unsafe { *location = 0 };
    crate::apple::shared::counted::store_weak(location, object)
}

extern "C-unwind" fn arc_store_strong(location: *mut Id, object: Id) {
    if !location.is_null() {
        crate::apple::shared::counted::retain(object);
        let old = unsafe { std::mem::replace(&mut *location, object) };
        crate::apple::shared::counted::release_for_game(old);
    }
}

/// objc_loadWeakRetained: +1, as ARC releases it after use.
extern "C" fn arc_load_weak_retained(location: *const Id) -> Id {
    crate::apple::shared::counted::load_weak_retained(location)
}

/// objc_loadWeak: retained and autoreleased, as on Apple.
extern "C" fn arc_load_weak(location: *const Id) -> Id {
    crate::apple::shared::counted::autorelease(crate::apple::shared::counted::load_weak_retained(location))
}

extern "C" fn arc_destroy_weak(location: *mut Id) {
    crate::apple::shared::counted::store_weak(location, 0);
}

/// objc_copyWeak: `to` (new) refers weakly to what `from` does.
extern "C" fn arc_copy_weak(to: *mut Id, from: *mut Id) {
    if !to.is_null() && !from.is_null() {
        let object = crate::apple::shared::counted::load_weak_retained(from);
        arc_init_weak(to, object);
        crate::apple::shared::counted::release(object);
    }
}

/// objc_moveWeak: as copy, then `from` is left nil.
extern "C" fn arc_move_weak(to: *mut Id, from: *mut Id) {
    arc_copy_weak(to, from);
    arc_destroy_weak(from);
}

extern "C" fn arc_retain_block(block: usize) -> usize {
    crate::apple_system::mach::block_copy(block as *mut _) as usize
}
