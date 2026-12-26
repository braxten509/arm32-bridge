//! Foundation's old C functions: memory zones, extra reference counts, user names, and table calls.
//!
//! Used by `super::register`. Uses `crate::apple::core_data::{collections, string}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::{heap, mach}`.
//!
//! Main parts, in order: `register`, zones (all of them are the one heap), memory pages, extra
//! counts, names, and `NSMapTable`/`NSHashTable` as C functions.

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::heap;
use crate::apple_system::mach::APPLE_PAGE_SIZE;
use crate::loader::symbols::{self, Registry};

/// The names of the one account an iPhone has.
const USER_NAME: &str = "mobile";
const FULL_USER_NAME: &str = "Mobile User";

/// Registers the functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("NSZoneMalloc", zone_malloc as usize),
        ("NSZoneCalloc", zone_calloc as usize),
        ("NSZoneRealloc", zone_realloc as usize),
        ("NSZoneFree", zone_free as usize),
        ("NSCreateZone", create_zone as usize),
        ("NSRecycleZone", ignore_zone as usize),
        ("NSSetZoneName", ignore_zone as usize),
        ("NSZoneName", zone_name as usize),
        ("NSAllocateCollectable", collectable as usize),
        ("NSReallocateCollectable", collectable_again as usize),
        ("NSAllocateMemoryPages", allocate_pages as usize),
        ("NSDeallocateMemoryPages", free_pages as usize),
        ("NSLogPageSize", log_page_size as usize),
        ("NSRealMemoryAvailable", real_memory as usize),
        ("NSExtraRefCount", extra_count as usize),
        ("NSIncrementExtraRefCount", increment_extra_count as usize),
        ("NSShouldRetainWithZone", should_retain as usize),
        ("NSUserName", user_name as usize),
        ("NSFullUserName", full_user_name as usize),
        ("NSHomeDirectoryForUser", home_of_user as usize),
        ("NSOpenStepRootDirectory", root_directory as usize),
        ("NSMapGet", map_get as usize),
        ("NSMapInsert", map_insert as usize),
        ("NSMapInsertKnownAbsent", map_insert as usize),
        ("NSMapInsertIfAbsent", map_insert_if_absent as usize),
        ("NSMapRemove", map_remove as usize),
        ("NSAllMapTableKeys", map_keys as usize),
        ("NSAllMapTableValues", map_values as usize),
        ("NSCountMapTable", table_count as usize),
        ("NSResetMapTable", table_reset as usize),
        ("NSFreeMapTable", table_free as usize),
        ("NSHashGet", hash_get as usize),
        ("NSHashInsert", hash_insert as usize),
        ("NSHashInsertKnownAbsent", hash_insert as usize),
        ("NSHashInsertIfAbsent", hash_insert_if_absent as usize),
        ("NSHashRemove", hash_remove as usize),
        ("NSAllHashTableObjects", hash_objects as usize),
        ("NSCountHashTable", table_count as usize),
        ("NSResetHashTable", table_reset as usize),
        ("NSFreeHashTable", table_free as usize),
    ] {
        registry.function(name, function);
    }
}

extern "C" fn zone_malloc(_zone: usize, bytes: usize) -> usize {
    heap::malloc(bytes.max(1)) as usize
}

extern "C" fn zone_calloc(_zone: usize, count: usize, bytes: usize) -> usize {
    heap::calloc(count.max(1), bytes.max(1)) as usize
}

extern "C" fn zone_realloc(_zone: usize, memory: usize, bytes: usize) -> usize {
    heap::realloc(memory as *mut libc::c_void, bytes.max(1)) as usize
}

extern "C" fn zone_free(_zone: usize, memory: usize) {
    heap::free(memory as *mut libc::c_void);
}

/// There is only one heap: a new zone is the default one.
extern "C" fn create_zone(_size: usize, _step: usize, _can_free: bool) -> usize {
    symbols::lookup("NSDefaultMallocZone").map_or(0, |(address, _)| {
        let default: extern "C" fn() -> usize = unsafe { std::mem::transmute(address) };
        default()
    })
}

extern "C" fn ignore_zone(_zone: usize, _name: Id) {}

extern "C" fn zone_name(_zone: usize) -> Id {
    string::make("DefaultMallocZone")
}

extern "C" fn collectable(bytes: usize, _options: usize) -> usize {
    zone_calloc(0, 1, bytes)
}

extern "C" fn collectable_again(memory: usize, bytes: usize, _options: usize) -> usize {
    zone_realloc(0, memory, bytes)
}

/// Whole pages filled with zeros.
extern "C" fn allocate_pages(bytes: usize) -> usize {
    let size = bytes.div_ceil(APPLE_PAGE_SIZE).max(1) * APPLE_PAGE_SIZE;
    let mut memory = std::ptr::null_mut();
    if unsafe { libc::posix_memalign(&mut memory, APPLE_PAGE_SIZE, size) } != 0 {
        return 0;
    }
    unsafe { std::ptr::write_bytes(memory.cast::<u8>(), 0, size) };
    memory as usize
}

unsafe extern "C" fn free_pages(memory: usize, _bytes: usize) {
    libc::free(memory as *mut libc::c_void);
}

extern "C" fn log_page_size() -> usize {
    APPLE_PAGE_SIZE.trailing_zeros() as usize
}

extern "C" fn real_memory() -> usize {
    let information = runtime::send(runtime::class_named("NSProcessInfo"), "processInfo", &[]);
    runtime::send(information, "physicalMemory", &[])
}

/// References besides the first.
extern "C" fn extra_count(object: Id) -> usize {
    if object == 0 {
        return 0;
    }
    runtime::send(object, "retainCount", &[]).saturating_sub(1)
}

extern "C" fn increment_extra_count(object: Id) {
    if object != 0 {
        runtime::send(object, "retain", &[]);
    }
}

extern "C" fn should_retain(_object: Id, _zone: usize) -> bool {
    true
}

extern "C" fn user_name() -> Id {
    string::make(USER_NAME)
}

extern "C" fn full_user_name() -> Id {
    string::make(FULL_USER_NAME)
}

extern "C" fn home_of_user(_name: Id) -> Id {
    super::bundle::home_directory()
}

extern "C" fn root_directory() -> Id {
    string::make("/")
}

extern "C" fn map_get(table: Id, key: Id) -> Id {
    runtime::send(table, "objectForKey:", &[key])
}

extern "C" fn map_insert(table: Id, key: Id, value: Id) {
    runtime::send(table, "setObject:forKey:", &[value, key]);
}

/// The value already there, or nil once the new one is in.
extern "C" fn map_insert_if_absent(table: Id, key: Id, value: Id) -> Id {
    let old = map_get(table, key);
    if old == 0 {
        map_insert(table, key, value);
    }
    old
}

extern "C" fn map_remove(table: Id, key: Id) {
    runtime::send(table, "removeObjectForKey:", &[key]);
}

fn listed(table: Id, enumerator: &str) -> Id {
    let steps = runtime::send(table, enumerator, &[]);
    match runtime::send(steps, "allObjects", &[]) {
        0 => collections::array_from(&[]),
        list => list,
    }
}

extern "C" fn map_keys(table: Id) -> Id {
    listed(table, "keyEnumerator")
}

extern "C" fn map_values(table: Id) -> Id {
    listed(table, "objectEnumerator")
}

extern "C" fn table_count(table: Id) -> usize {
    runtime::send(table, "count", &[])
}

extern "C" fn table_reset(table: Id) {
    runtime::send(table, "removeAllObjects", &[]);
}

/// Gives the table up. As measured, one that somebody else holds too keeps what is in it.
extern "C" fn table_free(table: Id) {
    counted::release(table);
}

extern "C" fn hash_get(table: Id, object: Id) -> Id {
    runtime::send(table, "member:", &[object])
}

extern "C" fn hash_insert(table: Id, object: Id) {
    runtime::send(table, "addObject:", &[object]);
}

extern "C" fn hash_insert_if_absent(table: Id, object: Id) -> Id {
    let old = hash_get(table, object);
    if old == 0 {
        hash_insert(table, object);
    }
    old
}

extern "C" fn hash_remove(table: Id, object: Id) {
    runtime::send(table, "removeObject:", &[object]);
}

extern "C" fn hash_objects(table: Id) -> Id {
    runtime::send(table, "allObjects", &[])
}
