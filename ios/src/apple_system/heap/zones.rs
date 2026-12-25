//! Apple's malloc zones and heap figures: `malloc_default_zone`, `malloc_zone_from_ptr`, `mstats`.
//!
//! Used by `super` (which registers it and reports every block and page run). Uses `super`'s
//! allocator and `crate::loader::symbols`.
//!
//! There is one zone, the default one, and a game may call the functions in it directly. The
//! counts are kept here as blocks come and go.
//!
//! Main parts, in order: zone numbers, counters, Apple's structures, `register`, counting, the
//! entry points, and the zone's functions.

use super::{free, malloc, malloc_good_size, malloc_size};
use crate::loader::symbols::{leak, leak_cstr, Registry};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// The zone layout version with `memalign`, `free_definite_size` and `pressure_relief`.
const ZONE_VERSION: u32 = 8;
const KERN_FAILURE: i32 = 5;

static BLOCKS: AtomicUsize = AtomicUsize::new(0);
static BYTES_IN_USE: AtomicUsize = AtomicUsize::new(0);
static MOST_BYTES_IN_USE: AtomicUsize = AtomicUsize::new(0);
/// Pages the near heap holds, for blocks in use or waiting to be used.
static BYTES_HELD: AtomicUsize = AtomicUsize::new(0);

/// Apple's `struct mstats`.
#[repr(C)]
struct HeapStatistics {
    bytes_total: usize,
    chunks_used: usize,
    bytes_used: usize,
    chunks_free: usize,
    bytes_free: usize,
}

/// Apple's `malloc_statistics_t`.
#[repr(C)]
struct ZoneStatistics {
    blocks_in_use: u32,
    size_in_use: usize,
    max_size_in_use: usize,
    size_allocated: usize,
}

/// Apple's `malloc_zone_t`: function addresses, in its order.
#[repr(C)]
struct Zone {
    reserved: [usize; 2],
    size: usize,
    malloc: usize,
    calloc: usize,
    valloc: usize,
    free: usize,
    realloc: usize,
    destroy: usize,
    name: usize,
    batch_malloc: usize,
    batch_free: usize,
    introspect: usize,
    version: u32,
    memalign: usize,
    free_definite_size: usize,
    pressure_relief: usize,
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("malloc_default_zone", default_zone as usize);
    registry.function("malloc_zone_from_ptr", zone_of as usize);
    registry.function("mstats", heap_statistics as usize);
    registry.function("malloc_create_zone", new_zone as usize);
    registry.function("malloc_destroy_zone", ignore as usize);
    registry.function("malloc_zone_malloc", zone_malloc as usize);
    registry.function("malloc_zone_calloc", zone_calloc as usize);
    registry.function("malloc_zone_valloc", zone_valloc as usize);
    registry.function("malloc_zone_free", zone_free as usize);
    registry.function("malloc_zone_realloc", zone_realloc as usize);
    registry.function("malloc_zone_memalign", zone_memalign as usize);
    registry.function("malloc_zone_batch_malloc", batch_malloc as usize);
    registry.function("malloc_zone_batch_free", batch_free as usize);
    registry.function("malloc_zone_check", check as usize);
    registry.function("malloc_zone_print", ignore as usize);
    registry.function("malloc_zone_log", ignore as usize);
    registry.function("malloc_zone_statistics", statistics as usize);
    registry.function("malloc_zone_pressure_relief", answer_no as usize);
    registry.function("malloc_zone_register", ignore as usize);
    registry.function("malloc_zone_unregister", ignore as usize);
    registry.function("malloc_get_zone_name", zone_name as usize);
    registry.function("malloc_set_zone_name", set_zone_name as usize);
    registry.function("malloc_get_all_zones", all_zones as usize);
    registry.function("malloc_make_purgeable", ignore as usize);
    registry.function("malloc_make_nonpurgeable", stays as usize);
}

pub(super) fn block_added(size: usize) {
    BLOCKS.fetch_add(1, Ordering::Relaxed);
    let now = BYTES_IN_USE.fetch_add(size, Ordering::Relaxed) + size;
    MOST_BYTES_IN_USE.fetch_max(now, Ordering::Relaxed);
}

pub(super) fn block_removed(size: usize) {
    BLOCKS.fetch_sub(1, Ordering::Relaxed);
    BYTES_IN_USE.fetch_sub(size, Ordering::Relaxed);
}

pub(super) fn pages_added(size: usize) {
    BYTES_HELD.fetch_add(size, Ordering::Relaxed);
}

pub(super) fn pages_removed(size: usize) {
    BYTES_HELD.fetch_sub(size, Ordering::Relaxed);
}

/// Free space is not counted in pieces, so `chunks_free` stays 0.
extern "C" fn heap_statistics() -> HeapStatistics {
    let used = BYTES_IN_USE.load(Ordering::Relaxed);
    let total = BYTES_HELD.load(Ordering::Relaxed).max(used);
    HeapStatistics {
        bytes_total: total,
        chunks_used: BLOCKS.load(Ordering::Relaxed),
        bytes_used: used,
        chunks_free: 0,
        bytes_free: total - used,
    }
}

extern "C" fn default_zone() -> usize {
    static ZONE: OnceLock<usize> = OnceLock::new();
    *ZONE.get_or_init(|| {
        let introspection: [usize; 16] = [
            enumerate as usize,
            good_size as usize,
            check as usize,
            ignore as usize, // print
            ignore as usize, // log
            ignore as usize, // force_lock
            ignore as usize, // force_unlock
            statistics as usize,
            answer_no as usize, // zone_locked
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ];
        leak(Zone {
            reserved: [0; 2],
            size: zone_size as usize,
            malloc: zone_malloc as usize,
            calloc: zone_calloc as usize,
            valloc: zone_valloc as usize,
            free: zone_free as usize,
            realloc: zone_realloc as usize,
            destroy: ignore as usize,
            name: c"DefaultMallocZone".as_ptr() as usize,
            batch_malloc: batch_malloc as usize,
            batch_free: batch_free as usize,
            introspect: leak(introspection),
            version: ZONE_VERSION,
            memalign: zone_memalign as usize,
            free_definite_size: zone_free as usize,
            pressure_relief: answer_no as usize,
        })
    })
}

/// `malloc_create_zone`: a zone with the default one's functions, so that it can have its own name.
///
/// Destroying it does nothing: a game that frees its blocks that way keeps the memory.
unsafe extern "C" fn new_zone(_size: usize, _flags: u32) -> usize {
    let own: Zone = std::ptr::read(default_zone() as *const Zone);
    leak(Zone { name: 0, ..own })
}

unsafe extern "C" fn zone_name(zone: *const Zone) -> usize {
    (*zone).name
}

unsafe extern "C" fn set_zone_name(zone: *mut Zone, name: *const libc::c_char) {
    (*zone).name = if name.is_null() {
        0
    } else {
        leak_cstr(&std::ffi::CStr::from_ptr(name).to_string_lossy())
    };
}

/// `malloc_get_all_zones`: a list of the one zone every block is in.
unsafe extern "C" fn all_zones(_task: u32, _reader: usize, zones: *mut usize, count: *mut u32) -> i32 {
    static LIST: OnceLock<usize> = OnceLock::new();
    *zones = *LIST.get_or_init(|| leak([default_zone()]));
    *count = 1;
    0
}

/// `malloc_make_nonpurgeable`: 0 says that nothing was thrown away.
extern "C" fn stays() -> i32 {
    0
}

/// The zone of a block, or null for any other pointer.
extern "C" fn zone_of(pointer: *const libc::c_void) -> usize {
    if malloc_size(pointer) == 0 {
        0
    } else {
        default_zone()
    }
}

extern "C" fn zone_size(_zone: usize, pointer: *const libc::c_void) -> usize {
    malloc_size(pointer)
}

extern "C" fn zone_malloc(_zone: usize, size: usize) -> *mut libc::c_void {
    malloc(size)
}

extern "C" fn zone_calloc(_zone: usize, count: usize, size: usize) -> *mut libc::c_void {
    super::calloc(count, size)
}

extern "C" fn zone_valloc(_zone: usize, size: usize) -> *mut libc::c_void {
    super::valloc(size)
}

/// Also `free_definite_size`, whose size is not needed.
extern "C" fn zone_free(_zone: usize, pointer: *mut libc::c_void) {
    free(pointer);
}

extern "C" fn zone_realloc(_zone: usize, pointer: *mut libc::c_void, size: usize) -> *mut libc::c_void {
    super::realloc(pointer, size)
}

extern "C" fn zone_memalign(_zone: usize, alignment: usize, size: usize) -> *mut libc::c_void {
    super::aligned_alloc(alignment, size)
}

extern "C" fn batch_malloc(_zone: usize, size: usize, results: *mut *mut libc::c_void, count: u32) -> u32 {
    for index in 0..count {
        let block = malloc(size);
        if block.is_null() {
            return index;
        }
        unsafe { *results.add(index as usize) = block };
    }
    count
}

extern "C" fn batch_free(_zone: usize, pointers: *const *mut libc::c_void, count: u32) {
    for index in 0..count as usize {
        free(unsafe { *pointers.add(index) });
    }
}

/// Listing every block is not supported; callers are told it failed.
extern "C" fn enumerate() -> i32 {
    KERN_FAILURE
}

extern "C" fn good_size(_zone: usize, size: usize) -> usize {
    malloc_good_size(size)
}

/// "The heap is consistent" (there is no checker to say otherwise).
extern "C" fn check(_zone: usize) -> i32 {
    1
}

extern "C" fn statistics(_zone: usize, out: *mut ZoneStatistics) {
    if out.is_null() {
        return;
    }
    let used = BYTES_IN_USE.load(Ordering::Relaxed);
    unsafe {
        out.write(ZoneStatistics {
            blocks_in_use: BLOCKS.load(Ordering::Relaxed) as u32,
            size_in_use: used,
            max_size_in_use: MOST_BYTES_IN_USE.load(Ordering::Relaxed),
            size_allocated: BYTES_HELD.load(Ordering::Relaxed).max(used),
        })
    };
}

/// The default zone cannot be destroyed, locked by hand, or printed.
extern "C" fn ignore() {}

/// Not locked; nothing to give back under memory pressure.
extern "C" fn answer_no() -> usize {
    0
}
