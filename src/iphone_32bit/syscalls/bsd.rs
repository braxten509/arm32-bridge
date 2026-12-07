//! Process, memory, time, signal, and sysctl BSD system calls for 32-bit Apple programs.
//!
//! Used by `super::apple_syscall` alongside `super::files`, `super::sockets`, and `super::mach`.
//! Uses `crate::android::system_calls` (forwarding guest memory mappings through `mmap64`,
//! `munmap`, and `mprotect` so the engine's mapped-region table stays accurate),
//! `crate::engine::runtime`, and host `libc`.
//!
//! Main parts, in order: Darwin syscall and ABI constants, `dispatch_bsd_syscall`, and private
//! process, memory-mapping, time, and sysctl helpers.

use crate::android::system_calls;
use crate::engine::memory;
use crate::engine::runtime::{self, mem, Args, Ret, Uc};

use super::{check_mapped, last_darwin_errno, SyscallOutcome};

const SYS_WAIT4: u32 = 7;
const SYS_GETPID: u32 = 20;
const SYS_GETUID: u32 = 24;
const SYS_GETEUID: u32 = 25;
const SYS_PTRACE: u32 = 26;
const SYS_KILL: u32 = 37;
const SYS_GETPPID: u32 = 39;
const SYS_GETEGID: u32 = 43;
const SYS_SIGACTION: u32 = 46;
const SYS_GETGID: u32 = 47;
const SYS_SIGPROCMASK: u32 = 48;
const SYS_SIGALTSTACK: u32 = 53;
const SYS_MSYNC: u32 = 65;
const SYS_MUNMAP: u32 = 73;
const SYS_MPROTECT: u32 = 74;
const SYS_MADVISE: u32 = 75;
const SYS_GETGROUPS: u32 = 79;
const SYS_GETPGRP: u32 = 81;
const SYS_SETITIMER: u32 = 83;
const SYS_GETITIMER: u32 = 86;
const SYS_GETDTABLESIZE: u32 = 89;
const SYS_SETPRIORITY: u32 = 96;
const SYS_GETPRIORITY: u32 = 100;
const SYS_GETTIMEOFDAY: u32 = 116;
const SYS_GETRUSAGE: u32 = 117;
const SYS_SETSID: u32 = 147;
const SYS_GETPGID: u32 = 151;
const SYS_CSOPS: u32 = 169;
const SYS_GETRLIMIT: u32 = 194;
const SYS_SETRLIMIT: u32 = 195;
const SYS_MMAP: u32 = 197;
const SYS_SYSCTL: u32 = 202;
const SYS_MLOCK: u32 = 203;
const SYS_MUNLOCK: u32 = 204;
const SYS_GETSID: u32 = 310;
const SYS_ISSETUGID: u32 = 327;
const SYS_KQUEUE: u32 = 362;
const SYS_KEVENT: u32 = 363;
const SYS_THREAD_SELFID: u32 = 372;
const SYS_WAIT4_NOCANCEL: u32 = 400;
const SYS_MSYNC_NOCANCEL: u32 = 405;

const DARWIN_EPERM: u32 = 1;
const DARWIN_ENOENT: u32 = 2;
const DARWIN_ENOMEM: u32 = 12;
const DARWIN_EFAULT: u32 = 14;
const DARWIN_EINVAL: u32 = 22;
const DARWIN_ENOSYS: u32 = 78;

const PT_DENY_ATTACH: u32 = 31;
const CS_OPS_STATUS: u32 = 0;
const CS_VALID: u32 = 1;

const DARWIN_MAP_SHARED: u32 = 0x1;
const DARWIN_MAP_PRIVATE: u32 = 0x2;
const DARWIN_MAP_FIXED: u32 = 0x10;
const DARWIN_MAP_ANON: u32 = 0x1000;

const SIGACTION_SIZE: u32 = 12;
const SIGALTSTACK_SIZE: u32 = 12;
const TIMEVAL_SIZE: u32 = 8;
const RLIMIT_SIZE: u32 = 16;
const RUSAGE_SIZE: u32 = 72;
const ITIMERVAL_SIZE: u32 = 16;
const KINFO_PROC_SIZE: usize = 492;
const SIMULATED_MEMORY_BYTES: u64 = 1 << 30;
const DEFAULT_OPEN_FILES: u32 = 1024;
const DEFAULT_RLIMIT_INFINITY: u64 = i64::MAX as u64;

/// Handles process, memory, signal, time, and sysctl BSD syscalls.
pub(super) fn dispatch_bsd_syscall(uc: &mut Uc, number: u32, args: [u32; 7]) -> Option<SyscallOutcome> {
    let outcome = match number {
        SYS_WAIT4 | SYS_WAIT4_NOCANCEL => syscall_wait4(args[0] as i32, args[1], args[2] as i32),
        SYS_GETPID => Ok((unsafe { libc::getpid() as u32 }, 0)),
        SYS_GETPPID => Ok((unsafe { libc::getppid() as u32 }, 0)),
        SYS_GETUID => Ok((unsafe { libc::getuid() }, 0)),
        SYS_GETEUID => Ok((unsafe { libc::geteuid() }, 0)),
        SYS_GETGID => Ok((unsafe { libc::getgid() }, 0)),
        SYS_GETEGID => Ok((unsafe { libc::getegid() }, 0)),
        SYS_GETPGRP => Ok((unsafe { libc::getpgrp() as u32 }, 0)),
        SYS_GETPGID => checked_i32(unsafe { libc::getpgid(args[0] as i32) }),
        SYS_GETSID => checked_i32(unsafe { libc::getsid(args[0] as i32) }),
        SYS_SETSID => checked_i32(unsafe { libc::setsid() }),
        SYS_ISSETUGID => Ok((0, 0)),
        SYS_GETDTABLESIZE => Ok((DEFAULT_OPEN_FILES, 0)),
        SYS_THREAD_SELFID => Ok((unsafe { libc::gettid() as u32 }, 0)),
        SYS_GETGROUPS => syscall_getgroups(args[0] as i32, args[1]),
        SYS_KILL => checked_i32(unsafe { libc::kill(args[0] as i32, args[1] as i32) }),
        SYS_PTRACE => {
            if args[0] == PT_DENY_ATTACH {
                Ok((0, 0))
            } else {
                Err(DARWIN_EPERM)
            }
        }
        SYS_CSOPS => syscall_csops(args[1], args[2], args[3]),
        SYS_SIGACTION => syscall_sigaction(args[2]),
        SYS_SIGPROCMASK => syscall_sigprocmask(args[2]),
        SYS_SIGALTSTACK => syscall_sigaltstack(args[1]),
        SYS_MMAP => syscall_mmap(uc, args),
        SYS_MUNMAP => syscall_munmap(uc, args[0], args[1]),
        SYS_MPROTECT => syscall_mprotect(uc, args[0], args[1], args[2]),
        SYS_MADVISE | SYS_MSYNC | SYS_MSYNC_NOCANCEL | SYS_MLOCK | SYS_MUNLOCK => Ok((0, 0)),
        SYS_GETTIMEOFDAY => syscall_gettimeofday(args[0], args[1]),
        SYS_GETRUSAGE => syscall_getrusage(args[0] as i32, args[1]),
        SYS_GETRLIMIT => syscall_getrlimit(args[0], args[1]),
        SYS_SETRLIMIT => check_mapped(args[1], RLIMIT_SIZE).map(|()| (0, 0)),
        SYS_GETPRIORITY => checked_i32(unsafe { libc::getpriority(args[0] as _, args[1]) }),
        SYS_SETPRIORITY => checked_i32(unsafe { libc::setpriority(args[0] as _, args[1], args[2] as i32) }),
        SYS_GETITIMER => syscall_getitimer(args[1]),
        SYS_SETITIMER => syscall_setitimer(args[2]),
        SYS_SYSCTL => syscall_sysctl(args[0], args[1], args[2], args[3]),
        SYS_KQUEUE | SYS_KEVENT => Err(DARWIN_ENOSYS),
        _ => return None,
    };
    Some(outcome)
}

fn checked_i32(result: i32) -> SyscallOutcome {
    if result < 0 {
        Err(last_darwin_errno())
    } else {
        Ok((result as u32, 0))
    }
}

fn syscall_wait4(pid: i32, status_address: u32, options: i32) -> SyscallOutcome {
    if status_address != 0 {
        check_mapped(status_address, 4)?;
    }
    let mut status = 0i32;
    let (result, errno) = runtime::without_gil(|| {
        let value = unsafe { libc::waitpid(pid, &mut status, options) };
        (value, last_darwin_errno())
    });
    if result < 0 {
        return Err(errno);
    }
    if status_address != 0 {
        check_mapped(status_address, 4)?;
        mem().write_u32(status_address, status as u32);
    }
    Ok((result as u32, 0))
}

fn syscall_getgroups(size: i32, list_address: u32) -> SyscallOutcome {
    if size < 0 {
        return Err(DARWIN_EINVAL);
    }
    if size == 0 {
        return checked_i32(unsafe { libc::getgroups(0, std::ptr::null_mut()) });
    }
    check_mapped(list_address, (size as u32).saturating_mul(4))?;
    let mut groups = vec![0u32; size as usize];
    let count = unsafe { libc::getgroups(size, groups.as_mut_ptr()) };
    if count < 0 {
        return Err(last_darwin_errno());
    }
    let memory = mem();
    for (index, group) in groups.iter().take(count as usize).enumerate() {
        memory.write_u32(list_address + index as u32 * 4, *group);
    }
    Ok((count as u32, 0))
}

fn syscall_csops(operation: u32, user_address: u32, user_size: u32) -> SyscallOutcome {
    if operation != CS_OPS_STATUS || user_size < 4 {
        return Err(DARWIN_EINVAL);
    }
    if user_address == 0 {
        return Err(DARWIN_EFAULT);
    }
    check_mapped(user_address, 4)?;
    mem().write_u32(user_address, CS_VALID);
    Ok((0, 0))
}

fn syscall_sigaction(old_action: u32) -> SyscallOutcome {
    if old_action != 0 {
        check_mapped(old_action, SIGACTION_SIZE)?;
        mem().write_bytes(old_action, &[0; SIGACTION_SIZE as usize]);
    }
    Ok((0, 0))
}

fn syscall_sigprocmask(old_set: u32) -> SyscallOutcome {
    if old_set != 0 {
        check_mapped(old_set, 4)?;
        mem().write_u32(old_set, 0);
    }
    Ok((0, 0))
}

fn syscall_sigaltstack(old_stack: u32) -> SyscallOutcome {
    if old_stack != 0 {
        check_mapped(old_stack, SIGALTSTACK_SIZE)?;
        mem().write_bytes(old_stack, &[0; SIGALTSTACK_SIZE as usize]);
    }
    Ok((0, 0))
}

/// Maps guest memory using Darwin protection/flag bits and a 64-bit byte offset via `mmap64`.
///
/// Clears any Darwin `VM_MAKE_TAG` descriptor to `-1` for anonymous mappings and records errno
/// in the guest thread's Darwin errno slot on failure.
pub fn map_darwin_memory(
    uc: &mut Uc,
    address: u32,
    length: u32,
    protection: u32,
    flags: u32,
    descriptor: u32,
    offset_low: u32,
    offset_high: u32,
) -> Ret {
    let linux_flags = convert_darwin_mmap_flags(flags);
    let Some(handler) = system_calls::handler_for("mmap64") else {
        write_darwin_errno(uc, DARWIN_ENOSYS);
        return Ret::U32(u32::MAX);
    };
    let scratch = runtime::heap().malloc(16);
    if scratch == 0 {
        write_darwin_errno(uc, DARWIN_ENOMEM);
        return Ret::U32(u32::MAX);
    }
    let normalized_descriptor = if linux_flags & libc::MAP_ANONYMOUS as u32 != 0 {
        u32::MAX
    } else {
        descriptor
    };
    let memory = mem();
    memory.write_u32(scratch, normalized_descriptor);
    memory.write_u32(scratch + 4, offset_low);
    memory.write_u32(scratch + 8, offset_high);
    write_darwin_errno(uc, 0);
    let result = handler(uc, &mut Args::new([address, length, protection, linux_flags], scratch));
    runtime::heap().free(scratch);
    result
}

fn write_darwin_errno(uc: &Uc, code: u32) {
    let errno_slot = uc.get_data().errno_slot;
    if errno_slot != 0 {
        mem().write_u32(errno_slot, code);
    }
}

/// Forwards `SYS_mmap` through `map_darwin_memory` so full 64-bit offsets and region tracking work.
fn syscall_mmap(uc: &mut Uc, args: [u32; 7]) -> SyscallOutcome {
    let result = map_darwin_memory(uc, args[0], args[1], args[2], args[3], args[4], args[5], args[6]);
    match result {
        Ret::U32(address) if address != u32::MAX => Ok((address, 0)),
        _ => {
            let errno_slot = uc.get_data().errno_slot;
            let recorded = if errno_slot != 0 { mem().read_u32(errno_slot) } else { 0 };
            Err(if recorded != 0 { recorded } else { DARWIN_ENOMEM })
        }
    }
}

fn convert_darwin_mmap_flags(darwin: u32) -> u32 {
    let mut linux = 0u32;
    if darwin & DARWIN_MAP_SHARED != 0 {
        linux |= libc::MAP_SHARED as u32;
    }
    if darwin & DARWIN_MAP_PRIVATE != 0 {
        linux |= libc::MAP_PRIVATE as u32;
    }
    if darwin & DARWIN_MAP_FIXED != 0 {
        linux |= libc::MAP_FIXED as u32;
    }
    if darwin & DARWIN_MAP_ANON != 0 {
        linux |= libc::MAP_ANONYMOUS as u32;
    }
    linux
}

fn syscall_munmap(uc: &mut Uc, address: u32, length: u32) -> SyscallOutcome {
    let Some(handler) = system_calls::handler_for("munmap") else {
        return Err(DARWIN_ENOSYS);
    };
    match handler(uc, &mut Args::new([address, length, 0, 0], 0)) {
        Ret::U32(0) => Ok((0, 0)),
        _ => Err(DARWIN_EINVAL),
    }
}

fn syscall_mprotect(uc: &mut Uc, address: u32, length: u32, protection: u32) -> SyscallOutcome {
    let Some(handler) = system_calls::handler_for("mprotect") else {
        return Err(DARWIN_ENOSYS);
    };
    match handler(uc, &mut Args::new([address, length, protection, 0], 0)) {
        Ret::U32(0) => Ok((0, 0)),
        _ => Err(DARWIN_EINVAL),
    }
}

fn syscall_gettimeofday(time_address: u32, zone_address: u32) -> SyscallOutcome {
    if time_address != 0 {
        check_mapped(time_address, TIMEVAL_SIZE)?;
    }
    if zone_address != 0 {
        check_mapped(zone_address, TIMEVAL_SIZE)?;
    }
    let mut now = libc::timeval { tv_sec: 0, tv_usec: 0 };
    if unsafe { libc::gettimeofday(&mut now, std::ptr::null_mut()) } < 0 {
        return Err(last_darwin_errno());
    }
    let memory = mem();
    if time_address != 0 {
        memory.write_u32(time_address, now.tv_sec as u32);
        memory.write_u32(time_address + 4, now.tv_usec as u32);
    }
    if zone_address != 0 {
        memory.write_u32(zone_address, 0);
        memory.write_u32(zone_address + 4, 0);
    }
    Ok((0, 0))
}

fn syscall_getrusage(who: i32, usage_address: u32) -> SyscallOutcome {
    check_mapped(usage_address, RUSAGE_SIZE)?;
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(who, &mut usage) } < 0 {
        return Err(last_darwin_errno());
    }
    let memory = mem();
    memory.write_bytes(usage_address, &[0; RUSAGE_SIZE as usize]);
    memory.write_u32(usage_address, usage.ru_utime.tv_sec as u32);
    memory.write_u32(usage_address + 4, usage.ru_utime.tv_usec as u32);
    memory.write_u32(usage_address + 8, usage.ru_stime.tv_sec as u32);
    memory.write_u32(usage_address + 12, usage.ru_stime.tv_usec as u32);
    memory.write_u32(usage_address + 16, usage.ru_maxrss as u32);
    Ok((0, 0))
}

fn syscall_getrlimit(resource: u32, limit_address: u32) -> SyscallOutcome {
    check_mapped(limit_address, RLIMIT_SIZE)?;
    let (current, maximum) = match resource {
        // RLIMIT_STACK (3)
        3 => (u64::from(runtime::MAIN_STACK_SIZE), u64::from(runtime::MAIN_STACK_SIZE)),
        // RLIMIT_NOFILE (8)
        8 => (u64::from(DEFAULT_OPEN_FILES), u64::from(DEFAULT_OPEN_FILES)),
        _ => (DEFAULT_RLIMIT_INFINITY, DEFAULT_RLIMIT_INFINITY),
    };
    let memory = mem();
    memory.write_u64(limit_address, current);
    memory.write_u64(limit_address + 8, maximum);
    Ok((0, 0))
}

fn syscall_getitimer(value_address: u32) -> SyscallOutcome {
    if value_address != 0 {
        check_mapped(value_address, ITIMERVAL_SIZE)?;
        mem().write_bytes(value_address, &[0; ITIMERVAL_SIZE as usize]);
    }
    Ok((0, 0))
}

fn syscall_setitimer(old_address: u32) -> SyscallOutcome {
    if old_address != 0 {
        check_mapped(old_address, ITIMERVAL_SIZE)?;
        mem().write_bytes(old_address, &[0; ITIMERVAL_SIZE as usize]);
    }
    Ok((0, 0))
}

fn syscall_sysctl(mib: u32, count: u32, old: u32, old_length: u32) -> SyscallOutcome {
    if count == 0 || count > 8 {
        return Err(DARWIN_EINVAL);
    }
    check_mapped(mib, count * 4)?;
    let memory = mem();
    let parts: Vec<i32> = (0..count).map(|i| memory.read_u32(mib + i * 4) as i32).collect();
    let answer: Vec<u8> = match parts.as_slice() {
        // CTL_KERN (1), KERN_PROC (14): zeroed kinfo_proc reports no attached debugger.
        [1, 14, ..] => vec![0u8; KINFO_PROC_SIZE],
        // CTL_KERN (1), KERN_OSTYPE (1)
        [1, 1] => b"Darwin\0".to_vec(),
        // CTL_KERN (1), KERN_OSRELEASE (2)
        [1, 2] => b"13.0.0\0".to_vec(),
        // CTL_HW (6), HW_MACHINE (1)
        [6, 1] => b"iPhone5,1\0".to_vec(),
        // CTL_HW (6), HW_NCPU (3) / HW_AVAILCPU (25)
        [6, 3] | [6, 25] => (std::thread::available_parallelism().map_or(2, |value| value.get()) as u32)
            .to_le_bytes()
            .to_vec(),
        // CTL_HW (6), HW_PAGESIZE (7)
        [6, 7] => memory::PAGE.to_le_bytes().to_vec(),
        // CTL_HW (6), HW_MEMSIZE (24)
        [6, 24] => SIMULATED_MEMORY_BYTES.to_le_bytes().to_vec(),
        // CTL_HW (6), HW_PHYSMEM (5) / HW_USERMEM (6)
        [6, 5] | [6, 6] => (SIMULATED_MEMORY_BYTES as u32).to_le_bytes().to_vec(),
        _ => return Err(DARWIN_ENOENT),
    };
    if old_length == 0 {
        return Ok((0, 0));
    }
    check_mapped(old_length, 4)?;
    if old == 0 {
        memory.write_u32(old_length, answer.len() as u32);
        return Ok((0, 0));
    }
    let capacity = memory.read_u32(old_length) as usize;
    if capacity < answer.len() {
        memory.write_u32(old_length, answer.len() as u32);
        return Err(DARWIN_ENOMEM);
    }
    check_mapped(old, answer.len() as u32)?;
    memory.write_bytes(old, &answer);
    memory.write_u32(old_length, answer.len() as u32);
    Ok((0, 0))
}
