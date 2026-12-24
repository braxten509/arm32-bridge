//! Apple Mach kernel calls: clocks, deadlines, host and task queries, virtual memory, and ports.
//!
//! Used by `super::register`, `super::dispatch`, `super::mach_tests`, `crate::apple_system::groups`,
//! `crate::apple_system::timers`, and `crate::apple_system::heap`. Uses `crate::apple_system::{io,
//! near}` for virtual memory mapping and `crate::loader::symbols` for registration.
//!
//! Main parts, in order: Mach constants, clock and deadline helpers, virtual memory stand-ins,
//! `register`, and private Mach host, task, port, and refused-call implementations.

use crate::apple_system::{io, near};
use crate::loader::symbols::{leak, Registry};

pub(super) const KERN_SUCCESS: i32 = 0;

const KERN_NO_SPACE: i32 = 3;
const KERN_FAILURE: i32 = 5;
const KERN_INVALID_RIGHT: i32 = 17;
const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
const BYTES_PER_KIBIBYTE: u64 = 1024;
const HOST_PAGE_BYTES: u64 = 4096;
pub(crate) const APPLE_PAGE_SIZE: usize = 16384;
const REPORTED_MEMORY_BYTES: u64 = 1 << 30;
const HOST_VM_INFO_FLAVOR: i32 = 2;
const HOST_VM_INFO_MAX_WORDS: usize = 15;
const TASK_BASIC_INFO_64_FLAVOR: i32 = 5;
const TASK_BASIC_INFO_64_ALT_FLAVOR: i32 = 18;
const MACH_TASK_BASIC_INFO_FLAVOR: i32 = 20;
const TASK_BASIC_INFO_MIN_BYTES: usize = 24;
const VM_FLAGS_ANYWHERE: i32 = 1;
const VM_PROTECTION_MASK: i32 = 7;
const MACH_TASK_SELF_PORT: u32 = 0x103;
const MACH_HOST_SELF_PORT: u32 = 0x203;
const MACH_PORT_RIGHT_SEND: u32 = 0;
const MACH_PORT_RIGHT_DEAD_NAME: u32 = 4;
const NDR_RECORD_BYTES: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];
const WALL_TIME_MINIMUM_NANOSECONDS: i64 = 1;
const WALL_TIME_FLOOR_RAW: u64 = (-2i64) as u64;

macro_rules! refused_mach_calls {
    ($(($symbol:literal, $name:ident)),* $(,)?) => {
        $(
            extern "C" fn $name() -> i32 {
                crate::log!(concat!(
                    $symbol,
                    ": refused (crash reporting and Mach ports are not supported)"
                ));
                KERN_FAILURE
            }
        )*
    };
}

/// Registers Mach clock, host, task, virtual memory, and port symbols.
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
    registry.function("vm_read_overwrite", vm_read_overwrite as usize);
    registry.function("thread_policy_set", thread_policy_set as usize);
    registry.function("mach_port_deallocate", mach_port_deallocate as usize);
    registry.function("mach_port_mod_refs", mach_port_modify_references as usize);
    let refused: [(&str, usize); 16] = [
        ("mach_port_allocate", mach_port_allocate as usize),
        ("mach_port_insert_right", mach_port_insert_right as usize),
        ("mach_port_move_member", mach_port_move_member as usize),
        (
            "mach_port_request_notification",
            mach_port_request_notification as usize,
        ),
        ("mach_msg", mach_message as usize),
        ("task_get_exception_ports", task_get_exception_ports as usize),
        ("task_swap_exception_ports", task_swap_exception_ports as usize),
        ("thread_get_exception_ports", thread_get_exception_ports as usize),
        ("thread_swap_exception_ports", thread_swap_exception_ports as usize),
        ("task_threads", task_threads as usize),
        ("thread_info", thread_info as usize),
        ("exception_raise", exception_raise as usize),
        ("exception_raise_state", exception_raise_state as usize),
        (
            "exception_raise_state_identity",
            exception_raise_state_identity as usize,
        ),
        ("vm_map", vm_map as usize),
        ("mach_make_memory_entry_64", mach_make_memory_entry_64 as usize),
    ];
    for (symbol, address) in refused {
        registry.function(symbol, address);
    }
    registry.data("mach_task_self_", leak(MACH_TASK_SELF_PORT));
    registry.data("vm_page_size", leak(APPLE_PAGE_SIZE));
    registry.data("vm_kernel_page_size", leak(APPLE_PAGE_SIZE));
    registry.data("vm_page_mask", leak(APPLE_PAGE_SIZE - 1));
    registry.data("vm_kernel_page_mask", leak(APPLE_PAGE_SIZE - 1));
    registry.data("vm_page_shift", leak(APPLE_PAGE_SIZE.trailing_zeros()));
    registry.data("vm_kernel_page_shift", leak(APPLE_PAGE_SIZE.trailing_zeros()));
    registry.data("NDR_record", leak(NDR_RECORD_BYTES));
}

/// Current monotonic clock reading in nanoseconds.
pub(crate) fn now_nanos() -> u64 {
    let mut timestamp = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut timestamp) };
    timestamp.tv_sec as u64 * NANOSECONDS_PER_SECOND + timestamp.tv_nsec as u64
}

/// Current wall-clock time in nanoseconds since the Unix epoch.
pub(crate) fn wall_nanos() -> u64 {
    let mut timestamp = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut timestamp) };
    timestamp.tv_sec as u64 * NANOSECONDS_PER_SECOND + timestamp.tv_nsec as u64
}

/// A dispatch time as a monotonic deadline (`None` means forever).
///
/// Apple's times are 0 (now), `~0` (forever), a `mach_absolute_time` value, or a wall-clock time
/// from `dispatch_walltime` stored negated.
pub(crate) fn deadline_nanos(when: u64) -> Option<u64> {
    match when {
        0 => Some(now_nanos()),
        u64::MAX => None,
        _ if (when as i64) < 0 => {
            let wall = (when as i64).wrapping_neg() as u64;
            Some(now_nanos().saturating_add(wall.saturating_sub(wall_nanos())))
        }
        _ => Some(when),
    }
}

/// Apple's wall-clock dispatch time: nanoseconds since 1970, negated.
pub(crate) fn wall_time(nanoseconds: u64, delta: i64) -> u64 {
    let total = (nanoseconds as i64).saturating_add(delta);
    if total <= WALL_TIME_MINIMUM_NANOSECONDS {
        // -1 and -0 mean "forever" and "now" (Apple's rule).
        return if delta >= 0 { !0 } else { WALL_TIME_FLOOR_RAW };
    }
    total.wrapping_neg() as u64
}

/// Allocates 16 KiB-aligned anonymous memory, preferring the near address range when movable.
pub(crate) extern "C" fn vm_allocate(_task: u32, address: *mut usize, size: usize, flags: i32) -> i32 {
    unsafe {
        let fixed = flags & VM_FLAGS_ANYWHERE == 0;
        if !fixed {
            if let Some(near_address) = near::map(size, libc::PROT_READ | libc::PROT_WRITE, APPLE_PAGE_SIZE) {
                *address = near_address;
                return KERN_SUCCESS;
            }
        }
        let requested = if fixed { *address } else { 0 };
        let extra = if fixed { 0 } else { APPLE_PAGE_SIZE };
        let raw = libc::mmap(
            requested as *mut _,
            size + extra,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | if fixed { libc::MAP_FIXED } else { 0 },
            -1,
            0,
        );
        if raw == libc::MAP_FAILED {
            return KERN_NO_SPACE;
        }
        let raw_address = raw as usize;
        let alignment_mask = APPLE_PAGE_SIZE - 1;
        let aligned = (raw_address + alignment_mask) & !alignment_mask;
        if !fixed {
            if aligned > raw_address {
                libc::munmap(raw_address as *mut _, aligned - raw_address);
            }
            let tail = raw_address + size + extra - (aligned + size);
            if tail > 0 {
                libc::munmap((aligned + size) as *mut _, tail);
            }
        }
        *address = aligned;
    }
    KERN_SUCCESS
}

pub(super) extern "C" fn mach_host_self() -> u32 {
    MACH_HOST_SELF_PORT
}

pub(super) extern "C" fn mach_thread_self() -> u32 {
    unsafe { libc::gettid() as u32 }
}

extern "C" fn mach_absolute_time() -> u64 {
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
    let total = REPORTED_MEMORY_BYTES;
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
extern "C" fn task_info(_task: u32, flavor: i32, info: *mut u8, count: *mut u32) -> i32 {
    let resident = std::fs::read_to_string("/proc/self/statm")
        .ok()
        .and_then(|text| {
            text.split_whitespace()
                .nth(1)
                .and_then(|number| number.parse::<u64>().ok())
        })
        .unwrap_or(0)
        * HOST_PAGE_BYTES;
    unsafe {
        let bytes = (*count as usize) * std::mem::size_of::<u32>();
        std::ptr::write_bytes(info, 0, bytes);
        match flavor {
            // TASK_BASIC_INFO_64 (5) on 64-bit: suspend_count i32, virtual u64, resident u64.
            TASK_BASIC_INFO_64_FLAVOR | TASK_BASIC_INFO_64_ALT_FLAVOR if bytes >= TASK_BASIC_INFO_MIN_BYTES => {
                *(info.add(8) as *mut u64) = REPORTED_MEMORY_BYTES;
                *(info.add(16) as *mut u64) = resident;
            }
            // MACH_TASK_BASIC_INFO (20): virtual u64, resident u64, resident max u64.
            MACH_TASK_BASIC_INFO_FLAVOR if bytes >= TASK_BASIC_INFO_MIN_BYTES => {
                *(info as *mut u64) = REPORTED_MEMORY_BYTES;
                *(info.add(8) as *mut u64) = resident;
                *(info.add(16) as *mut u64) = resident;
            }
            _ => {
                crate::log!("task_info flavor {flavor}: not known");
                return KERN_FAILURE;
            }
        }
    }
    KERN_SUCCESS
}

extern "C" fn vm_deallocate(_task: u32, address: usize, size: usize) -> i32 {
    io::ios_munmap(address, size);
    KERN_SUCCESS
}

extern "C" fn vm_protect(_task: u32, address: usize, size: usize, _set_max: i32, protection: i32) -> i32 {
    if unsafe { libc::mprotect(address as *mut _, size, protection & VM_PROTECTION_MASK) } == 0 {
        KERN_SUCCESS
    } else {
        KERN_FAILURE
    }
}

extern "C" fn vm_read_overwrite(_task: u32, address: usize, size: usize, data: usize, out_size: *mut usize) -> i32 {
    unsafe {
        std::ptr::copy(address as *const u8, data as *mut u8, size);
        *out_size = size;
    }
    KERN_SUCCESS
}

refused_mach_calls!(
    ("mach_port_allocate", mach_port_allocate),
    ("mach_port_insert_right", mach_port_insert_right),
    ("mach_port_move_member", mach_port_move_member),
    ("mach_port_request_notification", mach_port_request_notification),
    ("mach_msg", mach_message),
    ("task_get_exception_ports", task_get_exception_ports),
    ("task_swap_exception_ports", task_swap_exception_ports),
    ("thread_get_exception_ports", thread_get_exception_ports),
    ("thread_swap_exception_ports", thread_swap_exception_ports),
    ("task_threads", task_threads),
    ("thread_info", thread_info),
    ("exception_raise", exception_raise),
    ("exception_raise_state", exception_raise_state),
    ("exception_raise_state_identity", exception_raise_state_identity),
    ("vm_map", vm_map),
    ("mach_make_memory_entry_64", mach_make_memory_entry_64),
);

/// Every port name we hand out (task, host, threads) is a plain send right with nothing behind it,
/// so letting go of one always works (as it does on Apple for `MACH_PORT_NULL` and `MACH_PORT_DEAD`).
extern "C" fn mach_port_deallocate(_task: u32, _name: u32) -> i32 {
    KERN_SUCCESS
}

/// Only send rights (and dead names) exist here; no receive rights or sets are ever made.
extern "C" fn mach_port_modify_references(_task: u32, _name: u32, right: u32, _delta: i32) -> i32 {
    match right {
        MACH_PORT_RIGHT_SEND | MACH_PORT_RIGHT_DEAD_NAME => KERN_SUCCESS,
        _ => KERN_INVALID_RIGHT,
    }
}

extern "C" fn thread_policy_set() -> i32 {
    KERN_SUCCESS
}
