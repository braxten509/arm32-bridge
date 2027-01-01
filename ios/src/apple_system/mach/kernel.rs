//! Apple Mach kernel calls: clocks, deadlines, host and task queries, and basic virtual memory.
//!
//! Used by `super::register`, `super::{dispatch, exceptions, exception_server, memory_mapping,
//! thread_state}`, `super::mach_tests`, `crate::apple_system::{groups, heap, timers}`. Uses
//! `crate::apple_system::{io, near, phone_models}`, `super::memory_mapping`, and `crate::loader::symbols`.
//!
//! Main parts, in order: Mach constants, `register`, clock and deadline helpers, virtual memory
//! stand-ins, and private Mach host and task query implementations.

use super::host::host_nanoseconds;
use super::loader_facts;
use super::memory_mapping::safe_read_overwrite;
use super::memory_regions::{pieces_of, reserve_at};
use crate::apple_system::{memory_maps, phone_models};
use crate::loader::symbols::{leak, Registry};

pub(super) const KERN_SUCCESS: i32 = 0;

const KERN_NO_SPACE: i32 = 3;
const KERN_FAILURE: i32 = 5;
const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
const BYTES_PER_KIBIBYTE: u64 = 1024;
const HOST_PAGE_BYTES: u64 = 4096;
pub(crate) const APPLE_PAGE_SIZE: usize = 16384;
const HOST_VM_INFO_FLAVOR: i32 = 2;
const HOST_VM_INFO_MAX_WORDS: usize = 15;
/// From before iOS 5, when the sizes in `TASK_BASIC_INFO_64` were still 32 bits wide.
const TASK_BASIC_INFO_NARROW_FLAVOR: i32 = 5;
const TASK_BASIC_INFO_64_FLAVOR: i32 = 18;
const TASK_LOADER_INFO_FLAVOR: i32 = 17;
const TASK_LOADER_INFO_WORDS: usize = 5;
const TASK_VM_INFO_FLAVOR: i32 = 22;
/// The 32-bit words of `task_vm_info` up to `limit_bytes_remaining`, the last field filled in.
const TASK_VM_INFO_WORDS: usize = 86;
/// The least room a caller must have: up to the resident size.
const TASK_VM_INFO_LEAST_WORDS: usize = 6;
/// Its 64-bit fields for memory in use: resident, its peak, internal, its peak, and `phys_footprint`.
const TASK_VM_INFO_IN_USE: [usize; 5] = [2, 3, 6, 7, 18];
/// Its field for what the app may still take, `limit_bytes_remaining`.
const TASK_VM_INFO_LEFT: usize = 42;
const MACH_TASK_BASIC_INFO_FLAVOR: i32 = 20;
const TASK_BASIC_INFO_NARROW_WORDS: usize = 8;
const TASK_BASIC_INFO_64_WORDS: usize = 10;
const MACH_TASK_BASIC_INFO_WORDS: usize = 12;
const KERN_INVALID_ARGUMENT: i32 = 4;
const VM_FLAGS_ANYWHERE: i32 = 1;
const VM_FLAGS_OVERWRITE: i32 = 0x4000;
const READ_AND_WRITE: i32 = libc::PROT_READ | libc::PROT_WRITE;
/// Darwin's `MAP_PRIVATE | MAP_ANON`.
const APPLE_MAP_PRIVATE_ANONYMOUS: i32 = 0x1002;
const VM_PROTECTION_MASK: i32 = 7;
pub(super) const MACH_TASK_SELF_PORT: u32 = 0x103;
const MACH_HOST_SELF_PORT: u32 = 0x203;
pub(super) const NDR_RECORD_BYTES: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];
const WALL_TIME_MINIMUM_NANOSECONDS: i64 = 1;
const WALL_TIME_FLOOR_RAW: u64 = (-2i64) as u64;
/// The top bit of a dispatch time that is not a `mach_absolute_time` one.
const NOT_ABSOLUTE_TIME: u64 = 1 << 63;
/// The bit next to it, set too in a wall-clock time.
const WALL_TIME: u64 = 1 << 62;

/// Registers Mach clock, host, task, and basic virtual memory symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("mach_absolute_time", mach_absolute_time as usize);
    registry.function("mach_timebase_info", mach_timebase_info as usize);
    registry.function("mach_wait_until", mach_wait_until as usize);
    registry.function("mach_host_self", mach_host_self as usize);
    registry.function("mach_thread_self", mach_thread_self as usize);
    registry.function("host_page_size", host_page_size as usize);
    registry.function("host_statistics", host_statistics as usize);
    registry.function("task_info", task_info as usize);
    registry.function("vm_allocate", vm_allocate as usize);
    registry.function("vm_deallocate", vm_deallocate as usize);
    registry.function("vm_protect", vm_protect as usize);
    registry.function("vm_read_overwrite", safe_read_overwrite as usize);
    registry.function("thread_policy_set", thread_policy_set as usize);
    registry.data("mach_task_self_", leak(MACH_TASK_SELF_PORT));
    registry.function("mach_task_self", own_task as usize);
    registry.function("mach_task_is_self", is_own_task as usize);
    registry.data("vm_page_size", leak(APPLE_PAGE_SIZE));
    registry.data("vm_kernel_page_size", leak(APPLE_PAGE_SIZE));
    registry.data("vm_page_mask", leak(APPLE_PAGE_SIZE - 1));
    registry.data("vm_kernel_page_mask", leak(APPLE_PAGE_SIZE - 1));
    registry.data("vm_page_shift", leak(APPLE_PAGE_SIZE.trailing_zeros()));
    registry.data("vm_kernel_page_shift", leak(APPLE_PAGE_SIZE.trailing_zeros()));
    registry.data("NDR_record", leak(NDR_RECORD_BYTES));
}

/// Current monotonic clock reading in nanoseconds.
pub fn now_nanos() -> u64 {
    let mut timestamp = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timestamp) };
    timestamp.tv_sec as u64 * NANOSECONDS_PER_SECOND + timestamp.tv_nsec as u64
}

/// Current wall-clock time in nanoseconds since the Unix epoch.
pub fn wall_nanos() -> u64 {
    let mut timestamp = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut timestamp) };
    timestamp.tv_sec as u64 * NANOSECONDS_PER_SECOND + timestamp.tv_nsec as u64
}

/// A dispatch time as a monotonic deadline (`None` means forever).
///
/// Apple's times are 0 (now), `~0` (forever), a `mach_absolute_time` value, or a wall-clock time
/// from `dispatch_walltime` stored negated. One with only its top bit set goes on counting while
/// the device sleeps (Swift's `Task.sleep`).
pub fn deadline_nanos(when: u64) -> Option<u64> {
    match when {
        0 => Some(now_nanos()),
        u64::MAX => None,
        _ if is_continuous(when) => {
            let left = (when & !NOT_ABSOLUTE_TIME).saturating_sub(host_nanoseconds(libc::CLOCK_BOOTTIME));
            Some(now_nanos().saturating_add(left))
        }
        _ if (when as i64) < 0 => {
            let wall = (when as i64).wrapping_neg() as u64;
            Some(now_nanos().saturating_add(wall.saturating_sub(wall_nanos())))
        }
        _ => Some(when),
    }
}

/// Whether a dispatch time counts from the device's start, with the time it slept.
pub(super) fn is_continuous(when: u64) -> bool {
    when & (NOT_ABSOLUTE_TIME | WALL_TIME) == NOT_ABSOLUTE_TIME
}

/// A continuous time moved by `delta`: "forever" past the clock's end, its first moment before its start.
pub(super) fn later_continuous(when: u64, delta: i64) -> u64 {
    match i128::from(when & !NOT_ABSOLUTE_TIME) + i128::from(delta) {
        time if time >= i128::from(WALL_TIME) => u64::MAX,
        time => NOT_ABSOLUTE_TIME | time.max(1) as u64,
    }
}

/// Apple's wall-clock dispatch time: nanoseconds since 1970, negated.
pub fn wall_time(nanoseconds: u64, delta: i64) -> u64 {
    let total = (nanoseconds as i64).saturating_add(delta);
    if total <= WALL_TIME_MINIMUM_NANOSECONDS {
        // -1 and -0 mean "forever" and "now" (Apple's rule).
        return if delta >= 0 { !0 } else { WALL_TIME_FLOOR_RAW };
    }
    total.wrapping_neg() as u64
}

/// Fresh memory in whole 16 KiB pages. At a fixed place it takes the room of other memory only with
/// `VM_FLAGS_OVERWRITE`.
pub(crate) extern "C" fn vm_allocate(_task: u32, address: *mut usize, size: usize, flags: i32) -> i32 {
    let Some(asked) = (unsafe { address.as_mut() }) else {
        return KERN_INVALID_ARGUMENT;
    };
    if size == 0 {
        *asked = 0;
        return KERN_SUCCESS;
    }
    if flags & VM_FLAGS_ANYWHERE != 0 {
        let place = memory_maps::ios_mmap(0, size, READ_AND_WRITE, APPLE_MAP_PRIVATE_ANONYMOUS, -1, 0);
        if place == libc::MAP_FAILED as usize {
            return KERN_NO_SPACE;
        }
        *asked = place;
        return KERN_SUCCESS;
    }
    let start = *asked & !(APPLE_PAGE_SIZE - 1);
    let Some(end) = asked
        .checked_add(size)
        .and_then(|end| end.checked_next_multiple_of(APPLE_PAGE_SIZE))
    else {
        return KERN_NO_SPACE;
    };
    if !reserve_at(start, end - start, flags & VM_FLAGS_OVERWRITE != 0) {
        return KERN_NO_SPACE;
    }
    let host_flags = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED;
    if unsafe { libc::mmap(start as *mut _, end - start, READ_AND_WRITE, host_flags, -1, 0) } == libc::MAP_FAILED {
        return KERN_NO_SPACE;
    }
    *asked = start;
    KERN_SUCCESS
}

/// `mach_task_self` as a function; games read the variable `mach_task_self_`.
extern "C" fn own_task() -> u32 {
    MACH_TASK_SELF_PORT
}

extern "C" fn is_own_task(task: u32) -> i32 {
    i32::from(task == MACH_TASK_SELF_PORT)
}

pub(super) extern "C" fn mach_host_self() -> u32 {
    MACH_HOST_SELF_PORT
}

pub(super) extern "C" fn mach_thread_self() -> u32 {
    unsafe { libc::gettid() as u32 }
}

pub(super) extern "C" fn mach_absolute_time() -> u64 {
    now_nanos()
}

extern "C" fn mach_timebase_info(info: *mut [u32; 2]) -> i32 {
    unsafe { *info = [1, 1] };
    KERN_SUCCESS
}

extern "C" fn mach_wait_until(deadline: u64) -> i32 {
    let target = libc::timespec {
        tv_sec: (deadline / NANOSECONDS_PER_SECOND) as i64,
        tv_nsec: (deadline % NANOSECONDS_PER_SECOND) as i64,
    };
    unsafe {
        libc::clock_nanosleep(
            libc::CLOCK_MONOTONIC,
            libc::TIMER_ABSTIME,
            &target,
            std::ptr::null_mut(),
        )
    };
    KERN_SUCCESS
}

extern "C" fn host_page_size(_host: u32, size: *mut usize) -> i32 {
    unsafe { *size = APPLE_PAGE_SIZE };
    KERN_SUCCESS
}

fn read_memory_info(key: &str) -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with(key))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|number| number.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * BYTES_PER_KIBIBYTE
}

/// Free, active, inactive and wired page counts of the simulated device.
pub(super) fn page_counts() -> [u32; 4] {
    let page = APPLE_PAGE_SIZE as u64;
    let total = phone_models::memory_bytes();
    let available = read_memory_info("MemAvailable:").min(total / 2);
    let free_pages = (available / page) as u32;
    let used_pages = ((total - available) / page) as u32;
    [free_pages, used_pages / 2, used_pages / 4, used_pages / 4]
}

/// `host_statistics(HOST_VM_INFO)`: page counts capped to the simulated device memory.
extern "C" fn host_statistics(_host: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32 {
    if flavor != HOST_VM_INFO_FLAVOR {
        crate::log!("host_statistics flavor {flavor}: not known");
        return KERN_FAILURE;
    }
    unsafe {
        let words = (*count as usize).min(HOST_VM_INFO_MAX_WORDS);
        std::ptr::write_bytes(info, 0, words);
        for (index, value) in page_counts().iter().enumerate().take(words) {
            *info.add(index) = *value;
        }
    }
    KERN_SUCCESS
}

/// `task_info`: fills in virtual and resident memory sizes for supported task flavors.
///
/// Only the flavor's own size is ever written, whatever room the caller claims: many games pass
/// `sizeof(info)`, four times the true count of 32-bit words, and their variable ends where Apple's answer does.
extern "C" fn task_info(_task: u32, flavor: i32, info: *mut u32, count: *mut u32) -> i32 {
    if info.is_null() || count.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    let room = unsafe { *count } as usize;
    let virtual_size = phone_models::memory_bytes();
    let mut words = [0u32; TASK_VM_INFO_WORDS];
    let (needed, filled) = match flavor {
        // suspend_count, then virtual and resident size; Apple packs them without a gap.
        TASK_BASIC_INFO_64_FLAVOR => {
            put_long(&mut words, 1, virtual_size);
            put_long(&mut words, 3, resident_bytes());
            (TASK_BASIC_INFO_64_WORDS, TASK_BASIC_INFO_64_WORDS)
        }
        TASK_BASIC_INFO_NARROW_FLAVOR => {
            words[1] = virtual_size.min(u64::from(u32::MAX)) as u32;
            words[2] = resident_bytes().min(u64::from(u32::MAX)) as u32;
            (TASK_BASIC_INFO_NARROW_WORDS, TASK_BASIC_INFO_NARROW_WORDS)
        }
        // virtual, resident and largest resident size.
        MACH_TASK_BASIC_INFO_FLAVOR => {
            let resident = resident_bytes();
            put_long(&mut words, 0, virtual_size);
            put_long(&mut words, 2, resident);
            put_long(&mut words, 4, resident);
            (MACH_TASK_BASIC_INFO_WORDS, MACH_TASK_BASIC_INFO_WORDS)
        }
        // As many of the fields as the caller has room for: each iOS version added some.
        TASK_VM_INFO_FLAVOR => {
            let resident = resident_bytes();
            put_long(&mut words, 0, virtual_size);
            // Word 2 is the number of regions, word 3 the page size.
            words[3] = APPLE_PAGE_SIZE as u32;
            for resident_field in TASK_VM_INFO_IN_USE {
                put_long(&mut words, resident_field * 2, resident);
            }
            let left = u64::from(page_counts()[0]) * APPLE_PAGE_SIZE as u64;
            put_long(&mut words, TASK_VM_INFO_LEFT * 2, left);
            (TASK_VM_INFO_LEAST_WORDS, room.min(TASK_VM_INFO_WORDS))
        }
        // TASK_DYLD_INFO: an address and a size, then 1 for "64-bit".
        TASK_LOADER_INFO_FLAVOR => {
            let (address, size) = loader_facts::address_and_size();
            put_long(&mut words, 0, address as u64);
            put_long(&mut words, 2, size as u64);
            words[4] = 1;
            (TASK_LOADER_INFO_WORDS, TASK_LOADER_INFO_WORDS)
        }
        _ => {
            crate::log!("task_info flavor {flavor}: not known");
            return KERN_FAILURE;
        }
    };
    if room < needed {
        return KERN_INVALID_ARGUMENT;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(words.as_ptr(), info, filled);
        *count = filled as u32;
    }
    KERN_SUCCESS
}

/// Puts a 64-bit value into `words`, its low half at `index`.
fn put_long(words: &mut [u32], index: usize, value: u64) {
    words[index] = value as u32;
    words[index + 1] = (value >> 32) as u32;
}

/// How much real memory this program uses now.
fn resident_bytes() -> u64 {
    std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .nth(1)
                .and_then(|number| number.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * HOST_PAGE_BYTES
}

pub(super) extern "C" fn vm_deallocate(_task: u32, address: usize, size: usize) -> i32 {
    memory_maps::ios_munmap(address, size);
    KERN_SUCCESS
}

/// Changes what every page the range touches may be used for. `maximum` sets the most they may ever
/// be used for instead, which takes away only what is beyond it.
pub(super) extern "C" fn vm_protect(_task: u32, address: usize, size: usize, maximum: i32, protection: i32) -> i32 {
    let protection = protection & VM_PROTECTION_MASK;
    if maximum != 0 && protection == VM_PROTECTION_MASK {
        return KERN_SUCCESS;
    }
    // A smaller page of the system's that starts past an iPhone's page is protected by itself.
    let page = memory_maps::host_page_bytes();
    let start = address & !(page - 1);
    let end = address.saturating_add(size);
    let end = if start.is_multiple_of(APPLE_PAGE_SIZE) {
        start + memory_maps::whole_pages(start, end - start)
    } else {
        end
    };
    let protect = |start: usize, end: usize, protection: i32| unsafe {
        libc::mprotect(start as *mut _, end - start, protection) == 0
    };
    let done = if maximum == 0 {
        protect(start, end, protection)
    } else {
        pieces_of(start, end)
            .iter()
            .filter(|piece| piece.protection & !protection != 0)
            .all(|piece| protect(piece.start, piece.end, piece.protection & protection))
    };
    if done {
        KERN_SUCCESS
    } else {
        KERN_FAILURE
    }
}

extern "C" fn thread_policy_set() -> i32 {
    KERN_SUCCESS
}
