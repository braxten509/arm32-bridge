//! Smaller Mach and system calls.
//!
//! More clocks, processor caches, memory questions, and the calls on other programs that an iPhone's
//! sandbox refuses.
//!
//! Used by `super::register`. Uses `super::{kernel, memory_mapping, ports}` (memory and numbers),
//! `crate::apple_system::set_host_errno`, `crate::loader::symbols` and the host's `libc`.
//!
//! Main parts, in order: Mach's answers, `register`, clocks, caches, memory, and refusals.

use super::kernel::{self, APPLE_PAGE_SIZE};
use super::memory_mapping::safe_read_overwrite;
use crate::apple_system::set_host_errno;
use crate::loader::symbols::{leak, Registry};
use crate::loader::varargs;

const SUCCESS: i32 = 0;
const FAILURE: i32 = 5;
/// `BOOTSTRAP_UNKNOWN_SERVICE`: what looking for a system service gives when there is none.
const NO_SERVICE: i32 = 1102;
/// Apple's `msync` flags.
const APPLE_SYNC_LATER: i32 = 1;
const APPLE_SYNC_INVALIDATE: i32 = 2;
const APPLE_SYNC_NOW: i32 = 0x10;
/// `sys_cache_control`'s jobs: make new code visible, or write data back.
const PREPARE_CODE: i32 = 1;
const WRITE_BACK: i32 = 4;
const BILLION: u64 = 1_000_000_000;
/// The smallest cache line an ARM64 processor may have; stepping by it is right on every one.
const CACHE_LINE: usize = 16;

pub(super) fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "mach_continuous_time": continuous_time, "mach_continuous_approximate_time": continuous_time,
        "mach_approximate_time": kernel::mach_absolute_time, "mach_get_times": all_times, "sys_icache_invalidate": prepare_code,
        "sys_dcache_flush": write_back, "sys_cache_control": cache_job, "msync": synchronize, "mincore": which_pages,
        "minherit": succeed, "munlockall": succeed, "os_proc_available_memory": memory_left, "vm_read": read_memory,
        "mach_vm_read": read_memory, "vm_purgable_control": never_thrown_away,
        "mach_vm_purgable_control": never_thrown_away, "vm_statistics": fail, "host_processor_info": fail,
        "mach_error": print_error, "mach_init": succeed, "mig_get_reply_port": super::ports::own_reply_port,
        "mig_dealloc_reply_port": succeed, "mig_put_reply_port": succeed, "mach_port_names": fail,
        "bootstrap_look_up": no_service, "bootstrap_check_in": no_service, "bootstrap_register": no_service,
        "mach_msg_send": fail, "mach_msg_receive": fail, "task_for_pid": own_task_only, "pid_for_task": own_process,
        "task_suspend": fail, "task_resume": fail, "task_get_special_port": fail, "task_set_special_port": fail,
        "task_policy_set": succeed, "task_policy_get": fail, "thread_create_running": fail, "thread_terminate": fail,
        "thread_policy_get": fail, "thread_switch": give_way, "swtch_pri": give_way, "swtch": give_way,
        "getcontext": not_supported, "setcontext": not_supported, "makecontext": not_supported,
        "swapcontext": not_supported, "kqueue": not_supported, "kevent": not_supported, "kevent64": not_supported,
        "backtrace_from_fp": succeed, "backtrace_symbols_fd": succeed,
    );
    registry.data("bootstrap_port", leak(0u32));
}

extern "C" fn succeed() -> i32 {
    SUCCESS
}

extern "C" fn fail() -> i32 {
    FAILURE
}

extern "C" fn no_service() -> i32 {
    NO_SERVICE
}

/// Calls whose users all have another way: `kqueue` (then `poll`), and the old thread contexts.
extern "C" fn not_supported() -> i32 {
    set_host_errno(libc::ENOTSUP);
    -1
}

extern "C" fn give_way() -> i32 {
    unsafe { libc::sched_yield() };
    0
}

// ----- Clocks -----

/// The time since start-up, with the time asleep.
extern "C" fn continuous_time() -> u64 {
    let mut time = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) };
    time.tv_sec as u64 * BILLION + time.tv_nsec as u64
}

unsafe extern "C" fn all_times(absolute: *mut u64, continuous: *mut u64, wall: *mut libc::timespec) -> i32 {
    if !absolute.is_null() {
        *absolute = kernel::now_nanos();
    }
    if !continuous.is_null() {
        *continuous = continuous_time();
    }
    if !wall.is_null() {
        libc::clock_gettime(libc::CLOCK_REALTIME, wall);
    }
    SUCCESS
}

// ----- Processor caches -----

unsafe extern "C" fn prepare_code(start: usize, length: usize) {
    if length == 0 {
        return;
    }
    let end = start.saturating_add(length);
    let first = start & !(CACHE_LINE - 1);
    for line in (first..end).step_by(CACHE_LINE) {
        std::arch::asm!("dc cvau, {line}", line = in(reg) line, options(nostack, preserves_flags));
    }
    std::arch::asm!("dsb ish", options(nostack, preserves_flags));
    for line in (first..end).step_by(CACHE_LINE) {
        std::arch::asm!("ic ivau, {line}", line = in(reg) line, options(nostack, preserves_flags));
    }
    std::arch::asm!("dsb ish", "isb", options(nostack, preserves_flags));
}

unsafe extern "C" fn write_back(start: usize, length: usize) {
    if length == 0 {
        return;
    }
    let end = start.saturating_add(length);
    for line in (start & !(CACHE_LINE - 1)..end).step_by(CACHE_LINE) {
        std::arch::asm!("dc cvac, {line}", line = in(reg) line, options(nostack, preserves_flags));
    }
    std::arch::asm!("dsb ish", options(nostack, preserves_flags));
}

unsafe extern "C" fn cache_job(job: i32, start: usize, length: usize, _flags: u32) -> i32 {
    match job {
        PREPARE_CODE => prepare_code(start, length),
        WRITE_BACK => write_back(start, length),
        _ => return not_supported(),
    }
    0
}

// ----- Memory -----

unsafe extern "C" fn synchronize(start: *mut libc::c_void, length: usize, flags: i32) -> i32 {
    let pairs = [
        (APPLE_SYNC_LATER, libc::MS_ASYNC),
        (APPLE_SYNC_INVALIDATE, libc::MS_INVALIDATE),
        (APPLE_SYNC_NOW, libc::MS_SYNC),
    ];
    let mut host = pairs
        .iter()
        .filter(|(apple, _)| flags & apple != 0)
        .fold(0, |flags, (_, host)| flags | host);
    if flags & (APPLE_SYNC_LATER | APPLE_SYNC_NOW) == 0 {
        // Apple's default is to wait.
        host |= libc::MS_SYNC;
    }
    libc::msync(start, length, host)
}

/// `mincore`: one byte per 16 KiB page, all in memory.
unsafe extern "C" fn which_pages(start: usize, length: usize, out: *mut u8) -> i32 {
    if !start.is_multiple_of(APPLE_PAGE_SIZE) {
        set_host_errno(libc::EINVAL);
        return -1;
    }
    std::ptr::write_bytes(out, 1, length.div_ceil(APPLE_PAGE_SIZE));
    0
}

/// `os_proc_available_memory`: how much more the app may take before it is ended.
extern "C" fn memory_left() -> usize {
    kernel::page_counts()[0] as usize * APPLE_PAGE_SIZE
}

/// `vm_read`: a copy in fresh pages.
unsafe extern "C" fn read_memory(task: u32, from: usize, size: usize, out: *mut usize, count: *mut u32) -> i32 {
    const ANYWHERE: i32 = 1;
    let mut place = 0;
    let made = kernel::vm_allocate(task, &mut place, size, ANYWHERE);
    if made != SUCCESS {
        return made;
    }
    let mut copied = 0;
    let result = safe_read_overwrite(task, from, size, place, &mut copied);
    if result != SUCCESS {
        kernel::vm_deallocate(task, place, size);
        return result;
    }
    *out = place;
    *count = size as u32;
    SUCCESS
}

/// Memory that may be thrown away never is, so it was "not volatile" before.
unsafe extern "C" fn never_thrown_away(_task: u32, _start: usize, _control: i32, state: *mut i32) -> i32 {
    if !state.is_null() {
        *state = 0;
    }
    SUCCESS
}

// ----- Programs: only our own is there -----

unsafe extern "C" fn own_task_only(_from: u32, process: i32, out: *mut u32) -> i32 {
    if process != libc::getpid() {
        *out = 0;
        return FAILURE;
    }
    *out = kernel::MACH_TASK_SELF_PORT;
    SUCCESS
}

unsafe extern "C" fn own_process(task: u32, out: *mut i32) -> i32 {
    if task != kernel::MACH_TASK_SELF_PORT {
        *out = -1;
        return FAILURE;
    }
    *out = libc::getpid();
    SUCCESS
}

unsafe extern "C" fn print_error(text: *const libc::c_char, error: i32) {
    let text = String::from_utf8_lossy(varargs::null_terminated_bytes(text));
    crate::log!("{text} {error:#x}");
}
