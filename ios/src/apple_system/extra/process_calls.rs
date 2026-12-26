//! Apple process, clock, descriptor duplication, priority, and BSD `syscall` entry points.
//!
//! Used by `extra::register` to provide `_exit`, `clock_gettime`, `clock_getres`, `dup`, `nice`, and `syscall`
//! with Darwin clock identifiers, nice-value tracking, and Darwin ARM64 variadic syscall dispatch, and the calls
//! that start another program (`system`, `fork`, `popen`, `execv` and others), which an iPhone refuses.
//!
//! Uses `crate::apple_system::{file_calls, host_errno, io, libc, net, priority,
//! system_information, threads, user_accounts}`, `crate::loader::{report, symbols}`, and host
//! `libc`.
//!
//! Main parts, in order: Darwin syscall number constants, unsupported-syscall log state and
//! the syscall return pair, `register`, the refused calls, the six C entry points, and the private pipe, entropy
//! and logging helpers.

use std::collections::HashSet;
use std::sync::Mutex;

use gamebridge_offline::socket_http;

use crate::apple_system::{
    file_calls, host_errno, io, mach, memory_maps, net, priority, system_information, threads, user_accounts,
};
use crate::loader::report;
use crate::loader::symbols::Registry;

const DARWIN_SYS_EXIT: i32 = 1;
const DARWIN_SYS_READ: i32 = 3;
const DARWIN_SYS_WRITE: i32 = 4;
const DARWIN_SYS_OPEN: i32 = 5;
const DARWIN_SYS_CLOSE: i32 = 6;
const DARWIN_SYS_GETPID: i32 = 20;
const DARWIN_SYS_GETUID: i32 = 24;
const DARWIN_SYS_GETEUID: i32 = 25;
const DARWIN_SYS_ACCESS: i32 = 33;
const DARWIN_SYS_GETPPID: i32 = 39;
const DARWIN_SYS_DUP: i32 = 41;
const DARWIN_SYS_PIPE: i32 = 42;
const DARWIN_SYS_GETEGID: i32 = 43;
const DARWIN_SYS_GETGID: i32 = 47;
const DARWIN_SYS_IOCTL: i32 = 54;
const DARWIN_SYS_MUNMAP: i32 = 73;
const DARWIN_SYS_MPROTECT: i32 = 74;
const DARWIN_SYS_DUP2: i32 = 90;
const DARWIN_SYS_FCNTL: i32 = 92;
const DARWIN_SYS_FSYNC: i32 = 95;
const DARWIN_SYS_GETTIMEOFDAY: i32 = 116;
const DARWIN_SYS_PREAD: i32 = 153;
const DARWIN_SYS_PWRITE: i32 = 154;
const DARWIN_SYS_MMAP: i32 = 197;
const DARWIN_SYS_LSEEK: i32 = 199;
const DARWIN_SYS_FTRUNCATE: i32 = 201;
const DARWIN_SYS_SYSCTL: i32 = 202;
const DARWIN_SYS_STAT64: i32 = 338;
const DARWIN_SYS_FSTAT64: i32 = 339;
const DARWIN_SYS_LSTAT64: i32 = 340;
const DARWIN_SYS_THREAD_SELFID: i32 = 372;
const DARWIN_SYS_GETENTROPY: i32 = 500;

const MAXIMUM_ENTROPY_BYTES: usize = 256;

static UNSUPPORTED_SYSCALLS: Mutex<Option<HashSet<i32>>> = Mutex::new(None);

/// The two registers a Darwin system call answers in (`x0`, `x1`); only `pipe` uses the second.
#[repr(C)]
struct SyscallAnswer {
    first: isize,
    second: isize,
}

crate::apple_system::libc::variadic!(ios_syscall, 1, ios_syscall_impl);

/// Registers `_exit`, `clock_gettime`, `clock_getres`, `dup`, `nice`, and `syscall`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("_exit", ios_immediate_exit as usize);
    registry.function("clock_gettime", ios_clock_gettime as usize);
    registry.function("clock_getres", ios_clock_resolution as usize);
    registry.function("dup", ios_dup as usize);
    registry.function("nice", ios_nice as usize);
    registry.function("syscall", ios_syscall as usize);
    registry.function("system", ios_system as usize);
    registry.function("fork", refuse_program as usize);
    registry.function("vfork", refuse_program as usize);
    registry.function("execv", refuse_program as usize);
    registry.function("execve", refuse_program as usize);
    registry.function("execvp", refuse_program as usize);
    registry.function("popen", ios_popen as usize);
    registry.function("posix_spawn", ios_spawn as usize);
    registry.function("posix_spawnp", ios_spawn as usize);
}

/// An iPhone's sandbox lets no app start a program: there is no shell (`system(NULL)` is 0), commands get `EPERM`.
extern "C" fn ios_system(command: usize) -> i32 {
    if command == 0 {
        0
    } else {
        refuse_program()
    }
}

extern "C" fn refuse_program() -> i32 {
    super::set_errno(libc::EPERM);
    -1
}

/// `popen`: no stream.
extern "C" fn ios_popen() -> usize {
    super::set_errno(libc::EPERM);
    0
}

/// `posix_spawn` gives the error number itself.
extern "C" fn ios_spawn() -> i32 {
    libc::EPERM
}

/// Ends the process without running C `atexit` handlers while flushing the bridge summary.
extern "C" fn ios_immediate_exit(status: i32) -> ! {
    report::finish(status)
}

/// Reads a Darwin clock into `timestamp`, translating Darwin clock IDs to Linux/Android IDs.
extern "C" fn ios_clock_gettime(clock_identifier: i32, timestamp: *mut libc::timespec) -> i32 {
    if timestamp.is_null() {
        super::set_errno(libc::EFAULT);
        return -1;
    }
    let Some(host_clock) = mach::host_clock(clock_identifier as u32) else {
        super::set_errno(libc::EINVAL);
        return -1;
    };
    unsafe { libc::clock_gettime(host_clock, timestamp) }
}

/// How fine a Darwin clock counts.
extern "C" fn ios_clock_resolution(clock_identifier: i32, resolution: *mut libc::timespec) -> i32 {
    let Some(host_clock) = mach::host_clock(clock_identifier as u32) else {
        super::set_errno(libc::EINVAL);
        return -1;
    };
    unsafe { libc::clock_getres(host_clock, resolution) }
}

/// Duplicates `old_descriptor`, preserving errno on failure and offline-socket tracking on success.
extern "C" fn ios_dup(old_descriptor: i32) -> i32 {
    let result = crate::apple_system::kernel_queue::duplicate(old_descriptor, || unsafe { libc::dup(old_descriptor) });
    if result >= 0 {
        socket_http::duplicate_offline_socket(old_descriptor, result);
    }
    result
}

/// Adjusts the process nice value through the shared Darwin priority table.
extern "C" fn ios_nice(increment: i32) -> i32 {
    priority::adjust_nice(increment)
}

/// Dispatches Darwin BSD `syscall(number, ...)` calls using ARM64 stack-passed variadic slots.
#[no_mangle]
unsafe extern "C" fn ios_syscall_impl(number: i32, arguments: *const u64) -> SyscallAnswer {
    if number == DARWIN_SYS_PIPE {
        return pipe_in_registers();
    }
    let argument = |index: usize| *arguments.add(index);
    let first = match number {
        DARWIN_SYS_EXIT => report::finish(argument(0) as i32),
        DARWIN_SYS_READ => threads::ios_read(
            argument(0) as i32,
            argument(1) as *mut libc::c_void,
            argument(2) as usize,
        ),
        DARWIN_SYS_WRITE => threads::ios_write(
            argument(0) as i32,
            argument(1) as *const libc::c_void,
            argument(2) as usize,
        ),
        DARWIN_SYS_OPEN => {
            io::ios_open_impl(argument(0) as *const libc::c_char, argument(1) as i32, arguments.add(2)) as isize
        }
        DARWIN_SYS_CLOSE => io::ios_close(argument(0) as i32) as isize,
        DARWIN_SYS_GETPID => libc::getpid() as isize,
        DARWIN_SYS_GETUID | DARWIN_SYS_GETEUID | DARWIN_SYS_GETGID | DARWIN_SYS_GETEGID => {
            user_accounts::MOBILE_ID as isize
        }
        DARWIN_SYS_ACCESS => io::ios_access(argument(0) as *const libc::c_char, argument(1) as i32) as isize,
        DARWIN_SYS_GETPPID => libc::getppid() as isize,
        DARWIN_SYS_DUP => ios_dup(argument(0) as i32) as isize,
        DARWIN_SYS_IOCTL => net::ios_ioctl_handler(argument(0) as i32, argument(1), arguments.add(2)) as isize,
        DARWIN_SYS_MUNMAP => memory_maps::ios_munmap(argument(0) as usize, argument(1) as usize) as isize,
        DARWIN_SYS_MPROTECT => libc::mprotect(
            argument(0) as *mut libc::c_void,
            argument(1) as usize,
            argument(2) as i32,
        ) as isize,
        DARWIN_SYS_DUP2 => file_calls::ios_dup2(argument(0) as i32, argument(1) as i32) as isize,
        DARWIN_SYS_FCNTL => io::ios_fcntl_impl(argument(0) as i32, argument(1) as i32, arguments.add(2)) as isize,
        DARWIN_SYS_FSYNC => threads::ios_fsync(argument(0) as i32) as isize,
        DARWIN_SYS_GETTIMEOFDAY => {
            libc::gettimeofday(argument(0) as *mut libc::timeval, argument(1) as *mut libc::timezone) as isize
        }
        DARWIN_SYS_PREAD => file_calls::ios_pread(
            argument(0) as i32,
            argument(1) as *mut libc::c_void,
            argument(2) as usize,
            argument(3) as i64,
        ),
        DARWIN_SYS_PWRITE => threads::blocking(|| {
            libc::pwrite(
                argument(0) as i32,
                argument(1) as *const libc::c_void,
                argument(2) as usize,
                argument(3) as libc::off_t,
            )
        }),
        DARWIN_SYS_MMAP => memory_maps::ios_mmap(
            argument(0) as usize,
            argument(1) as usize,
            argument(2) as i32,
            argument(3) as i32,
            argument(4) as i32,
            argument(5) as i64,
        ) as isize,
        DARWIN_SYS_LSEEK => libc::lseek(argument(0) as i32, argument(1) as libc::off_t, argument(2) as i32) as isize,
        DARWIN_SYS_FTRUNCATE => libc::ftruncate(argument(0) as i32, argument(1) as libc::off_t) as isize,
        DARWIN_SYS_SYSCTL => system_information::ios_sysctl(
            argument(0) as *const i32,
            argument(1) as u32,
            argument(2) as *mut u8,
            argument(3) as *mut usize,
            argument(4) as usize,
            argument(5) as usize,
        ) as isize,
        DARWIN_SYS_STAT64 => io::ios_stat(argument(0) as *const libc::c_char, argument(1) as *mut u8) as isize,
        DARWIN_SYS_FSTAT64 => io::ios_fstat(argument(0) as i32, argument(1) as *mut u8) as isize,
        DARWIN_SYS_LSTAT64 => io::ios_lstat(argument(0) as *const libc::c_char, argument(1) as *mut u8) as isize,
        DARWIN_SYS_THREAD_SELFID => libc::gettid() as isize,
        DARWIN_SYS_GETENTROPY => fill_entropy(argument(0) as *mut u8, argument(1) as usize) as isize,
        _ => {
            log_unsupported_syscall(number);
            super::set_errno(libc::ENOSYS);
            -1
        }
    };
    SyscallAnswer { first, second: 0 }
}

/// Darwin's `pipe` system call takes no argument: it answers the read end in `x0` and the write
/// end in `x1`, and the C library's `pipe` is what stores them in the caller's array.
unsafe fn pipe_in_registers() -> SyscallAnswer {
    let mut descriptors = [-1i32; 2];
    if libc::pipe(descriptors.as_mut_ptr()) != 0 {
        return SyscallAnswer { first: -1, second: 0 };
    }
    SyscallAnswer {
        first: descriptors[0] as isize,
        second: descriptors[1] as isize,
    }
}

pub(crate) unsafe fn fill_entropy(buffer: *mut u8, length: usize) -> i32 {
    if length > MAXIMUM_ENTROPY_BYTES {
        super::set_errno(libc::EINVAL);
        return -1;
    }
    if buffer.is_null() && length != 0 {
        super::set_errno(libc::EFAULT);
        return -1;
    }
    let mut filled = 0usize;
    while filled < length {
        let written = libc::getrandom(buffer.add(filled) as *mut libc::c_void, length - filled, 0);
        if written < 0 {
            if *host_errno() == libc::EINTR {
                continue;
            }
            return -1;
        }
        if written == 0 {
            super::set_errno(libc::EIO);
            return -1;
        }
        filled += written as usize;
    }
    0
}

fn log_unsupported_syscall(number: i32) {
    let mut seen = UNSUPPORTED_SYSCALLS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if seen.get_or_insert_with(HashSet::new).insert(number) {
        crate::log!("syscall {number}: not translated, answered ENOSYS");
    }
}
