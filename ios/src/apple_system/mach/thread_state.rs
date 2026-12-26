//! Live Mach thread enumeration (`task_threads`), `thread_info`, `thread_abort`, and state control.
//!
//! Used by `super::register` and garbage collectors or crash reporters enumerating and suspending
//! threads. Uses `super::{internal_threads, kernel, ports}`, `crate::apple_system::suspend`, and
//! `crate::loader::symbols`.
//!
//! `task_threads` allocates the thread port array via `vm_allocate` so callers can release it with
//! `vm_deallocate`. `thread_suspend`, `thread_resume`, `thread_get_state`, and `thread_set_state`
//! are backed by `crate::apple_system::suspend`.
//!
//! Main parts, in order: Mach thread info constants, `ExtendedInfo`, `register`, C entry points,
//! and `/proc` helpers.

use super::internal_threads;
use super::kernel::{vm_allocate, KERN_SUCCESS};
use super::ports;
use crate::apple_system::suspend;
use crate::loader::symbols::Registry;

const KERN_INVALID_ARGUMENT: i32 = 4;
const KERN_TERMINATED: i32 = 37;
const VM_FLAGS_ANYWHERE: i32 = 1;

const THREAD_BASIC_INFO: i32 = 3;
const THREAD_BASIC_INFO_COUNT: u32 = 10;
const THREAD_IDENTIFIER_INFO: i32 = 4;
const THREAD_IDENTIFIER_INFO_COUNT: u32 = 6;
const THREAD_EXTENDED_INFO: i32 = 5;
/// `struct thread_extended_info`: two times, eight integers and a 64-byte name, in 32-bit words.
const THREAD_EXTENDED_INFO_COUNT: u32 = 28;
const THREAD_NAME_BYTES: usize = 64;
const THREAD_PRIORITY: i32 = 31;
const THREAD_MAXIMUM_PRIORITY: i32 = 63;
const NANOSECONDS_PER_MICROSECOND: u64 = 1000;

const POLICY_TIMESHARE: u32 = 1;
const THREAD_STATE_RUNNING: u32 = 1;
const THREAD_STATE_STOPPED: u32 = 2;
const MICROSECONDS_PER_SECOND: u64 = 1_000_000;

/// Darwin's `struct thread_extended_info`.
#[repr(C)]
struct ExtendedInfo {
    user_time: u64,
    system_time: u64,
    cpu_usage: i32,
    policy: i32,
    run_state: i32,
    flags: i32,
    sleep_time: i32,
    current_priority: i32,
    priority: i32,
    maximum_priority: i32,
    name: [u8; THREAD_NAME_BYTES],
}

/// More threads than an iPhone lets an app have (one page of the list).
const MOST_LISTED_THREADS: usize = 4096;
const DIRECTORY_ROOM_BYTES: usize = 4096;

/// What the system writes folder entries into; they start on 8 bytes.
#[repr(align(8))]
struct DirectoryRoom([u8; DIRECTORY_ROOM_BYTES]);

/// Registers Mach thread enumeration, suspend/resume, abort, state, and info symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("task_threads", task_threads as usize);
    registry.function("thread_suspend", suspend::thread_suspend as usize);
    registry.function("thread_resume", suspend::thread_resume as usize);
    registry.function("thread_abort", thread_abort as usize);
    // "Safely" leaves a half-done kernel call alone; ours only ever ends waits.
    registry.function("thread_abort_safely", thread_abort as usize);
    registry.function("thread_get_state", suspend::thread_get_state as usize);
    registry.function("thread_set_state", suspend::thread_set_state as usize);
    registry.function("thread_info", thread_info as usize);
}

/// Enumerates the game's live threads into a `vm_allocate`-backed array of Mach thread ports.
extern "C" fn task_threads(_task: u32, list_out: *mut *mut u32, count_out: *mut u32) -> i32 {
    if list_out.is_null() || count_out.is_null() {
        return KERN_INVALID_ARGUMENT;
    }
    // Straight into the result's own pages: a garbage collector asks this while it has the other
    // threads stopped, and one of those may be inside the allocator.
    let mut address = 0usize;
    let bytes = MOST_LISTED_THREADS * std::mem::size_of::<u32>();
    let status = vm_allocate(0, &mut address, bytes, VM_FLAGS_ANYWHERE);
    if status != KERN_SUCCESS {
        return status;
    }
    let threads = unsafe { std::slice::from_raw_parts_mut(address as *mut u32, MOST_LISTED_THREADS) };
    let mut count = list_threads(threads);
    if count == 0 {
        threads[0] = unsafe { libc::gettid() as u32 };
        count = 1;
    }
    unsafe {
        *list_out = address as *mut u32;
        *count_out = count as u32;
    }
    KERN_SUCCESS
}

/// Interrupts any blocking `mach_msg` wait on `target_thread`.
extern "C" fn thread_abort(target_thread: u32) -> i32 {
    let thread_id = target_thread as i32;
    if thread_id <= 0 {
        return KERN_INVALID_ARGUMENT;
    }
    if !suspend::alive(thread_id) {
        return KERN_TERMINATED;
    }
    ports::abort_thread_waits(target_thread);
    KERN_SUCCESS
}

/// Returns Mach `THREAD_BASIC_INFO`, `THREAD_IDENTIFIER_INFO`, or `THREAD_EXTENDED_INFO`.
extern "C" fn thread_info(target_thread: u32, flavor: i32, info_out: *mut u32, count_out: *mut u32) -> i32 {
    if info_out.is_null() || count_out.is_null() || target_thread == 0 {
        return KERN_INVALID_ARGUMENT;
    }
    let thread_id = target_thread as i32;
    if thread_id <= 0 {
        return KERN_INVALID_ARGUMENT;
    }
    if !suspend::alive(thread_id) {
        return KERN_TERMINATED;
    }
    let capacity = unsafe { *count_out };
    match flavor {
        THREAD_BASIC_INFO => {
            if capacity < THREAD_BASIC_INFO_COUNT {
                return KERN_INVALID_ARGUMENT;
            }
            let (user_microseconds, system_microseconds) = thread_cpu_microseconds(thread_id);
            let suspended = suspend::suspend_count(thread_id);
            let run_state = if suspended > 0 {
                THREAD_STATE_STOPPED
            } else {
                THREAD_STATE_RUNNING
            };
            let words = [
                (user_microseconds / MICROSECONDS_PER_SECOND) as u32,
                (user_microseconds % MICROSECONDS_PER_SECOND) as u32,
                (system_microseconds / MICROSECONDS_PER_SECOND) as u32,
                (system_microseconds % MICROSECONDS_PER_SECOND) as u32,
                0,
                POLICY_TIMESHARE,
                run_state,
                0,
                suspended,
                0,
            ];
            unsafe {
                std::ptr::copy_nonoverlapping(words.as_ptr(), info_out, words.len());
                *count_out = THREAD_BASIC_INFO_COUNT;
            }
            KERN_SUCCESS
        }
        THREAD_IDENTIFIER_INFO => {
            if capacity < THREAD_IDENTIFIER_INFO_COUNT {
                return KERN_INVALID_ARGUMENT;
            }
            let identifier = u64::from(target_thread);
            let words = [
                identifier as u32,
                (identifier >> 32) as u32,
                identifier as u32,
                (identifier >> 32) as u32,
                0,
                0,
            ];
            unsafe {
                std::ptr::copy_nonoverlapping(words.as_ptr(), info_out, words.len());
                *count_out = THREAD_IDENTIFIER_INFO_COUNT;
            }
            KERN_SUCCESS
        }
        THREAD_EXTENDED_INFO => {
            if capacity < THREAD_EXTENDED_INFO_COUNT {
                return KERN_INVALID_ARGUMENT;
            }
            let (user_microseconds, system_microseconds) = thread_cpu_microseconds(thread_id);
            let suspended = suspend::suspend_count(thread_id);
            let run_state = if suspended > 0 {
                THREAD_STATE_STOPPED
            } else {
                THREAD_STATE_RUNNING
            };
            let mut name = [0u8; THREAD_NAME_BYTES];
            if let Ok(text) = std::fs::read_to_string(format!("/proc/self/task/{thread_id}/comm")) {
                let trimmed = text.trim_end_matches('\n').as_bytes();
                let length = trimmed.len().min(THREAD_NAME_BYTES - 1);
                name[..length].copy_from_slice(&trimmed[..length]);
            }
            let info = ExtendedInfo {
                user_time: user_microseconds.saturating_mul(NANOSECONDS_PER_MICROSECOND),
                system_time: system_microseconds.saturating_mul(NANOSECONDS_PER_MICROSECOND),
                cpu_usage: 0,
                policy: POLICY_TIMESHARE as i32,
                run_state: run_state as i32,
                flags: 0,
                sleep_time: 0,
                current_priority: THREAD_PRIORITY,
                priority: THREAD_PRIORITY,
                maximum_priority: THREAD_MAXIMUM_PRIORITY,
                name,
            };
            unsafe {
                (info_out as *mut ExtendedInfo).write_unaligned(info);
                *count_out = THREAD_EXTENDED_INFO_COUNT;
            }
            KERN_SUCCESS
        }
        _ => {
            crate::log!("thread_info flavor {flavor}: not known");
            KERN_INVALID_ARGUMENT
        }
    }
}

/// Fills `threads` with the numbers of the game's live threads, sorted, without using the allocator.
/// Returns how many there are.
fn list_threads(threads: &mut [u32]) -> usize {
    let folder = unsafe {
        libc::open(
            c"/proc/self/task".as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if folder < 0 {
        return 0;
    }
    let mut count = 0;
    let mut room = DirectoryRoom([0; DIRECTORY_ROOM_BYTES]);
    loop {
        let read = unsafe { libc::syscall(libc::SYS_getdents64, folder, room.0.as_mut_ptr(), room.0.len()) };
        let Some(mut entries) = usize::try_from(read)
            .ok()
            .filter(|&read| read > 0)
            .map(|read| &room.0[..read])
        else {
            break;
        };
        // Each entry: its number and place (8 bytes each), its size (2), its kind (1), its name.
        while let Some(size) = entries
            .get(16..18)
            .map(|size| u16::from_ne_bytes([size[0], size[1]]) as usize)
        {
            let name = entries.get(19..size).unwrap_or_default();
            let digits = name.iter().take_while(|letter| letter.is_ascii_digit());
            let number = digits.fold(0u32, |number, digit| number * 10 + u32::from(digit - b'0'));
            if number != 0 && !internal_threads::is_internal(number as i32) && count < threads.len() {
                threads[count] = number;
                count += 1;
            }
            entries = entries.get(size.max(1)..).unwrap_or_default();
        }
    }
    unsafe { libc::close(folder) };
    threads[..count].sort_unstable();
    count
}

fn thread_cpu_microseconds(thread_id: i32) -> (u64, u64) {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/self/task/{thread_id}/stat")) else {
        return (0, 0);
    };
    let Some(after_comm) = stat.rsplit_once(')').map(|(_, rest)| rest) else {
        return (0, 0);
    };
    let mut fields = after_comm.split_whitespace();
    // Fields after ')': state(0), ppid(1), ..., utime(11), stime(12).
    let user_ticks = fields.nth(11).and_then(|text| text.parse::<u64>().ok()).unwrap_or(0);
    let system_ticks = fields.next().and_then(|text| text.parse::<u64>().ok()).unwrap_or(0);
    let ticks_per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
    (
        user_ticks.saturating_mul(MICROSECONDS_PER_SECOND) / ticks_per_second,
        system_ticks.saturating_mul(MICROSECONDS_PER_SECOND) / ticks_per_second,
    )
}
