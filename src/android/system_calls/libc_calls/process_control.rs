//! Process exit hooks, credentials, resource limits, `sysinfo`, `wait*`, and kernel controls.
//!
//! Used by `super::handler` to dispatch `_Exit`/`quick_exit`/`__libc_init`, user/group IDs,
//! `rlimit64`/`prlimit64`, `sysinfo`, `wait`/`waitpid`/`wait4`/`waitid`, and kernel control
//! syscalls. Uses `super::process_time::write_rusage32`, `super` helpers, and
//! `crate::engine::{log, runtime}`.
//!
//! Process-wide credentials use `libc`'s synchronized setters on glibc and bionic; `sysinfo`
//! scales memory fields like Linux `compat_sys_sysinfo` so >4 GiB devices fit in 32-bit longs.
//!
//! Main parts, in order: ABI types and constants, `handler` dispatch, and `wait*`/`rlimit64`/
//! `sysinfo`/exit-cleanup helpers.

use std::time::{Duration, Instant};

use super::process_time::write_rusage32;
use super::{blocking, checked, clear_errno, failed, host_text, last_errno, set_errno};
use crate::android::system_calls::signals;
use crate::engine::log;
use crate::engine::runtime::{
    call_guest, mem, shared, stop_with_fault, wait_until, ArgSource, GuestCpu, Handler, Ret, Uc, Wait,
};
use crate::handler;

const SYSINFO_GUEST_BYTES: usize = 64;
const SIGINFO_GUEST_BYTES: usize = 128;
const PRIORITY_KERNEL_BASE: i32 = 20;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct KernelRlimit64 {
    rlim_cur: u64,
    rlim_max: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct HostWaitSigInfo {
    si_signo: i32,
    si_errno: i32,
    si_code: i32,
    #[cfg(target_pointer_width = "64")]
    _pad: i32,
    si_pid: i32,
    si_uid: u32,
    si_status: i32,
    #[cfg(target_pointer_width = "64")]
    _status_pad: i32,
    si_utime: libc::c_long,
    si_stime: libc::c_long,
    #[cfg(target_pointer_width = "64")]
    _rest: [u8; 80],
    #[cfg(target_pointer_width = "32")]
    _rest: [u8; 96],
}

const _: () = assert!(std::mem::size_of::<HostWaitSigInfo>() == SIGINFO_GUEST_BYTES);

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // ---- exit, abort, CRT ----
        "_Exit" | "__exit" => handler!(|uc, args| {
            uc.get_data_mut().exit_code = Some(args.i32());
            uc.stop();
            Ret::Void
        }),
        "at_quick_exit" => handler!(|uc, args| {
            let function = args.u32();
            shared().state.at_quick_exit.push(function);
            Ret::U32(0)
        }),
        "quick_exit" => handler!(|uc, args| {
            let status = args.i32();
            let callbacks: Vec<u32> = std::mem::take(&mut shared().state.at_quick_exit);
            for function in callbacks.into_iter().rev() {
                if function != 0 {
                    let _ = call_guest(uc, function, &[]);
                }
            }
            uc.get_data_mut().exit_code = Some(status);
            uc.stop();
            Ret::Void
        }),
        "android_set_abort_message" => handler!(|uc, args| {
            let message_address = args.u32();
            if message_address == 0 {
                shared().state.abort_message = None;
            } else {
                let message = mem().string(message_address);
                log::line(&format!("[bridge] abort message: {message}"));
                shared().state.abort_message = Some(message);
            }
            Ret::Void
        }),
        "__libc_init" => handler!(|uc, args| {
            let (raw_arguments, _onexit, main_function, structors) = (args.u32(), args.u32(), args.u32(), args.u32());
            if main_function == 0 {
                stop_with_fault(uc, "__libc_init called with null entry point".into());
                return Ret::Void;
            }
            let fini_array = if structors != 0 {
                mem().read_u32(structors + 8)
            } else {
                0
            };
            shared().state.fini_array = fini_array;
            let (argc, argv, envp) = if raw_arguments != 0 {
                let count = mem().read_u32(raw_arguments);
                let argv = raw_arguments + 4;
                let envp = argv + (count + 1) * 4;
                (count, argv, envp)
            } else {
                (0, 0, 0)
            };
            match call_guest(uc, main_function, &[argc, argv, envp]) {
                Ok(code) => {
                    run_exit_callbacks(uc);
                    uc.get_data_mut().exit_code = Some(code as i32);
                }
                Err(error) => stop_with_fault(uc, error),
            }
            uc.stop();
            Ret::Void
        }),

        // ---- process IDs, priority, and credentials ----
        "__getpid" => handler!(|uc, args| Ret::U32(unsafe { libc::getpid() } as u32)),
        // Raw Linux getpriority syscall returns (20 - nice) in 1..=40 on success.
        "__getpriority" => handler!(|uc, args| {
            let (which, who) = (args.u32(), args.u32());
            clear_errno();
            let priority = unsafe { libc::getpriority(which as _, who as _) };
            if priority == -1 && last_errno() != 0 {
                return failed(uc, last_errno());
            }
            Ret::U32((PRIORITY_KERNEL_BASE - priority) as u32)
        }),
        "nice" => handler!(|uc, args| {
            let increment = args.i32();
            clear_errno();
            let result = unsafe { libc::nice(increment) };
            if result == -1 && last_errno() != 0 {
                return failed(uc, last_errno());
            }
            Ret::U32(result as u32)
        }),
        "getpgid" => handler!(|uc, args| checked(uc, unsafe { libc::getpgid(args.i32()) } as i64)),
        "setpgid" => handler!(|uc, args| {
            let (pid, group) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::setpgid(pid, group) } as i64)
        }),
        "getpgrp" => handler!(|uc, args| Ret::U32(unsafe { libc::getpgrp() } as u32)),
        "setpgrp" => handler!(|uc, args| checked(uc, unsafe { libc::setpgid(0, 0) } as i64)),
        "getsid" => handler!(|uc, args| checked(uc, unsafe { libc::getsid(args.i32()) } as i64)),
        "getresuid" => handler!(|uc, args| {
            let (real_out, effective_out, saved_out) = (args.u32(), args.u32(), args.u32());
            read_identity_triple(uc, libc::SYS_getresuid, real_out, effective_out, saved_out)
        }),
        "getresgid" => handler!(|uc, args| {
            let (real_out, effective_out, saved_out) = (args.u32(), args.u32(), args.u32());
            read_identity_triple(uc, libc::SYS_getresgid, real_out, effective_out, saved_out)
        }),
        "setuid" => handler!(|uc, args| checked(uc, unsafe { libc::setuid(args.u32()) } as i64)),
        "seteuid" => handler!(|uc, args| checked(uc, unsafe { libc::seteuid(args.u32()) } as i64)),
        "setreuid" => handler!(|uc, args| {
            let (real, effective) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::setreuid(real, effective) } as i64)
        }),
        "setresuid" => handler!(|uc, args| {
            let (real, effective, saved) = (args.u32(), args.u32(), args.u32());
            checked(uc, unsafe { libc::setresuid(real, effective, saved) } as i64)
        }),
        "setfsuid" => {
            handler!(|uc, args| { Ret::U32(unsafe { libc::syscall(libc::SYS_setfsuid, args.u32()) } as u32) })
        }
        "setgid" => handler!(|uc, args| checked(uc, unsafe { libc::setgid(args.u32()) } as i64)),
        "setegid" => handler!(|uc, args| checked(uc, unsafe { libc::setegid(args.u32()) } as i64)),
        "setregid" => handler!(|uc, args| {
            let (real, effective) = (args.u32(), args.u32());
            checked(uc, unsafe { libc::setregid(real, effective) } as i64)
        }),
        "setresgid" => handler!(|uc, args| {
            let (real, effective, saved) = (args.u32(), args.u32(), args.u32());
            checked(uc, unsafe { libc::setresgid(real, effective, saved) } as i64)
        }),
        "setfsgid" => {
            handler!(|uc, args| { Ret::U32(unsafe { libc::syscall(libc::SYS_setfsgid, args.u32()) } as u32) })
        }
        "getgroups" => handler!(|uc, args| {
            let (size, list_address) = (args.i32(), args.u32());
            if size < 0 {
                return failed(uc, libc::EINVAL);
            }
            if size == 0 {
                return checked(uc, unsafe { libc::getgroups(0, std::ptr::null_mut()) } as i64);
            }
            if list_address == 0 {
                return failed(uc, libc::EFAULT);
            }
            let mut groups = vec![0u32; size as usize];
            let count = unsafe { libc::getgroups(size, groups.as_mut_ptr()) };
            if count > 0 {
                let memory = mem();
                for (index, &group) in groups.iter().take(count as usize).enumerate() {
                    memory.write_u32(list_address + index as u32 * 4, group);
                }
            }
            checked(uc, count as i64)
        }),
        "setgroups" => handler!(|uc, args| {
            let (size, list_address) = (args.u32(), args.u32());
            if size > 0 && list_address == 0 {
                return failed(uc, libc::EFAULT);
            }
            let groups: Vec<u32> = (0..size)
                .map(|index| mem().read_u32(list_address + index * 4))
                .collect();
            let pointer = if groups.is_empty() {
                std::ptr::null()
            } else {
                groups.as_ptr()
            };
            checked(uc, unsafe { libc::setgroups(size as _, pointer) } as i64)
        }),

        // ---- limits and sysinfo ----
        "setrlimit" => handler!(|uc, args| {
            let (resource, limit_address) = (args.u32(), args.u32());
            if limit_address == 0 {
                return failed(uc, libc::EFAULT);
            }
            let widen = |value: u32| {
                if value == u32::MAX {
                    libc::RLIM_INFINITY
                } else {
                    value as libc::rlim_t
                }
            };
            let limit = libc::rlimit {
                rlim_cur: widen(mem().read_u32(limit_address)),
                rlim_max: widen(mem().read_u32(limit_address + 4)),
            };
            checked(uc, unsafe { libc::setrlimit(resource as _, &limit) } as i64)
        }),
        "getrlimit64" => handler!(|uc, args| {
            let (resource, out) = (args.u32(), args.u32());
            if out == 0 {
                return failed(uc, libc::EFAULT);
            }
            handle_prlimit64(uc, 0, resource, 0, out)
        }),
        "setrlimit64" => handler!(|uc, args| {
            let (resource, input) = (args.u32(), args.u32());
            if input == 0 {
                return failed(uc, libc::EFAULT);
            }
            handle_prlimit64(uc, 0, resource, input, 0)
        }),
        "prlimit64" => handler!(|uc, args| {
            let (pid, resource, new_limit, old_limit) = (args.i32(), args.u32(), args.u32(), args.u32());
            handle_prlimit64(uc, pid, resource, new_limit, old_limit)
        }),
        "sysinfo" => handler!(|uc, args| handle_sysinfo(uc, args.u32())),

        // ---- process spawning and waiting ----
        "vfork" | "clone" | "execv" | "execve" | "execvp" | "execvpe" | "execlp" | "execle" | "fexecve" | "daemon" => {
            handler!(|uc, args| failed(uc, libc::ENOSYS))
        }
        "wait" => handler!(|uc, args| handle_wait4(uc, -1, args.u32(), 0, 0)),
        "waitpid" => handler!(|uc, args| handle_wait4(uc, args.i32(), args.u32(), args.i32(), 0)),
        "wait4" => handler!(|uc, args| handle_wait4(uc, args.i32(), args.u32(), args.i32(), args.u32())),
        "waitid" => handler!(|uc, args| handle_waitid(uc, args.u32(), args.u32(), args.u32(), args.i32(), 0)),
        "__waitid" => {
            handler!(|uc, args| handle_waitid(uc, args.u32(), args.u32(), args.u32(), args.i32(), args.u32()))
        }

        // ---- kernel and privileged controls ----
        "acct" => handler!(|uc, args| {
            let path = args.u32();
            checked(uc, unsafe { libc::syscall(libc::SYS_acct, host_text(path)) } as i64)
        }),
        "capget" => handler!(|uc, args| {
            let (header, data) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_capget, mem().host_or_null(header), mem().host_or_null(data)) } as i64,
            )
        }),
        "capset" => handler!(|uc, args| {
            let (header, data) = (args.u32(), args.u32());
            checked(
                uc,
                unsafe { libc::syscall(libc::SYS_capset, mem().host_or_null(header), mem().host_or_null(data)) } as i64,
            )
        }),
        "klogctl" => handler!(|uc, args| {
            let (kind, buffer, length) = (args.i32(), args.u32(), args.i32());
            let pointer = host_text(buffer);
            blocking(uc, || unsafe { libc::syscall(libc::SYS_syslog, kind, pointer, length) }
                as i64)
        }),
        "personality" => handler!(|uc, args| {
            let persona = args.u32() as libc::c_ulong;
            checked(uc, unsafe { libc::syscall(libc::SYS_personality, persona) } as i64)
        }),
        "ptrace" | "__ptrace" | "reboot" | "__reboot" | "init_module" | "delete_module" | "swapon" | "swapoff" => {
            handler!(|uc, args| failed(uc, libc::EPERM))
        }
        "setns" => handler!(|uc, args| {
            let (fd, namespace_type) = (args.i32(), args.i32());
            checked(uc, unsafe { libc::syscall(libc::SYS_setns, fd, namespace_type) } as i64)
        }),
        "unshare" => {
            handler!(|uc, args| { checked(uc, unsafe { libc::syscall(libc::SYS_unshare, args.i32()) } as i64) })
        }
        _ => None,
    }
}

/// Runs thread-local destructors, registered `atexit` callbacks, and `fini_array` destructors.
pub(super) fn run_exit_callbacks(uc: &mut Uc) {
    let identity = std::sync::Arc::clone(&uc.get_data().identity);
    crate::android::system_calls::threads::run_thread_atexit(uc, &identity);
    let at_exit: Vec<(u32, u32)> = std::mem::take(&mut shared().state.at_exit);
    for (function, argument) in at_exit.into_iter().rev() {
        if function != 0 {
            let _ = call_guest(uc, function, &[argument]);
        }
    }
    let fini_array = std::mem::take(&mut shared().state.fini_array);
    if fini_array != 0 {
        let memory = mem();
        let mut entries = Vec::new();
        let mut offset = 0u32;
        loop {
            let entry = memory.read_u32(fini_array + offset * 4);
            if entry == 0 {
                break;
            }
            // Bionic API 21 `crtbegin` puts a leading `-1` sentinel before destructor entries.
            if entry != u32::MAX {
                entries.push(entry);
            }
            offset += 1;
        }
        for function in entries.into_iter().rev() {
            let _ = call_guest(uc, function, &[]);
        }
    }
}

fn read_identity_triple(
    uc: &Uc,
    syscall_number: libc::c_long,
    real_out: u32,
    effective_out: u32,
    saved_out: u32,
) -> Ret {
    if real_out == 0 || effective_out == 0 || saved_out == 0 {
        return failed(uc, libc::EFAULT);
    }
    let (mut real, mut effective, mut saved) = (0u32, 0u32, 0u32);
    let result = unsafe { libc::syscall(syscall_number, &mut real, &mut effective, &mut saved) };
    if result == 0 {
        let memory = mem();
        memory.write_u32(real_out, real);
        memory.write_u32(effective_out, effective);
        memory.write_u32(saved_out, saved);
    }
    checked(uc, result as i64)
}

fn handle_prlimit64(uc: &Uc, pid: i32, resource: u32, new_address: u32, old_address: u32) -> Ret {
    let new_limit = (new_address != 0).then(|| KernelRlimit64 {
        rlim_cur: mem().read_u64(new_address),
        rlim_max: mem().read_u64(new_address + 8),
    });
    let mut old_limit = KernelRlimit64::default();
    let new_pointer = new_limit.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let old_pointer = if old_address != 0 {
        std::ptr::from_mut(&mut old_limit)
    } else {
        std::ptr::null_mut()
    };
    let result = unsafe { libc::syscall(libc::SYS_prlimit64, pid, resource, new_pointer, old_pointer) };
    if result == 0 && old_address != 0 {
        mem().write_u64(old_address, old_limit.rlim_cur);
        mem().write_u64(old_address + 8, old_limit.rlim_max);
    }
    checked(uc, result as i64)
}

fn handle_sysinfo(uc: &Uc, out: u32) -> Ret {
    if out == 0 {
        return failed(uc, libc::EFAULT);
    }
    let mut info: libc::sysinfo = unsafe { std::mem::zeroed() };
    if unsafe { libc::sysinfo(&mut info) } != 0 {
        return checked(uc, -1);
    }
    // Scale memory counts like Linux's compat_sys_sysinfo so >4 GiB devices fit in 32-bit longs.
    let mut unit = u64::from(info.mem_unit.max(1));
    let mut memory_fields = [
        info.totalram as u64,
        info.freeram as u64,
        info.sharedram as u64,
        info.bufferram as u64,
        info.totalswap as u64,
        info.freeswap as u64,
        info.totalhigh as u64,
        info.freehigh as u64,
    ];
    while memory_fields.iter().any(|&value| value > u64::from(u32::MAX)) && unit < (1u64 << 31) {
        for value in &mut memory_fields {
            *value >>= 1;
        }
        unit <<= 1;
    }
    let memory = mem();
    unsafe { std::ptr::write_bytes(memory.host(out), 0, SYSINFO_GUEST_BYTES) };
    memory.write_u32(
        out,
        (info.uptime as i64).clamp(i32::MIN as i64, i32::MAX as i64) as i32 as u32,
    );
    for (index, &load) in info.loads.iter().enumerate() {
        memory.write_u32(
            out + 4 + index as u32 * 4,
            (load as u64).min(u64::from(u32::MAX)) as u32,
        );
    }
    memory.write_u32(out + 16, memory_fields[0] as u32);
    memory.write_u32(out + 20, memory_fields[1] as u32);
    memory.write_u32(out + 24, memory_fields[2] as u32);
    memory.write_u32(out + 28, memory_fields[3] as u32);
    memory.write_u32(out + 32, memory_fields[4] as u32);
    memory.write_u32(out + 36, memory_fields[5] as u32);
    memory.write_u16(out + 40, info.procs);
    memory.write_u32(out + 44, memory_fields[6] as u32);
    memory.write_u32(out + 48, memory_fields[7] as u32);
    memory.write_u32(out + 52, unit as u32);
    Ret::U32(0)
}

fn handle_wait4(uc: &Uc, pid: i32, status_out: u32, options: i32, rusage_out: u32) -> Ret {
    let mut status: i32 = 0;
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let status_pointer = if status_out != 0 {
        std::ptr::from_mut(&mut status)
    } else {
        std::ptr::null_mut()
    };
    let usage_pointer = if rusage_out != 0 {
        std::ptr::from_mut(&mut usage)
    } else {
        std::ptr::null_mut()
    };
    let nonblocking = (options & libc::WNOHANG) != 0;
    let wait_key = 4u64 << 32 | u64::from(uc.get_data().identity.handle);
    let result = loop {
        let reaped = unsafe { libc::wait4(pid, status_pointer, options | libc::WNOHANG, usage_pointer) };
        if reaped < 0 {
            set_errno(uc, last_errno());
            return Ret::U32(u32::MAX);
        }
        if reaped > 0 || nonblocking {
            break reaped;
        }
        let outcome = wait_until(wait_key, Some(Instant::now() + Duration::from_millis(10)), || true);
        if matches!(outcome, Wait::Interrupted) && !signals::last_signal_restarts(uc) {
            set_errno(uc, libc::EINTR);
            return Ret::U32(u32::MAX);
        }
    };
    if result > 0 {
        if status_out != 0 {
            mem().write_u32(status_out, status as u32);
        }
        if rusage_out != 0 {
            write_rusage32(rusage_out, &usage);
        }
    }
    Ret::U32(result as u32)
}

fn handle_waitid(uc: &Uc, id_type: u32, id: u32, info_out: u32, options: i32, rusage_out: u32) -> Ret {
    let mut host_info: HostWaitSigInfo = unsafe { std::mem::zeroed() };
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    let info_pointer = std::ptr::from_mut(&mut host_info);
    let usage_pointer = if rusage_out != 0 {
        std::ptr::from_mut(&mut usage)
    } else {
        std::ptr::null_mut()
    };
    let nonblocking = (options & libc::WNOHANG) != 0;
    let wait_key = 4u64 << 32 | u64::from(uc.get_data().identity.handle);
    loop {
        host_info = unsafe { std::mem::zeroed() };
        let code = unsafe {
            libc::syscall(
                libc::SYS_waitid,
                id_type,
                id,
                info_pointer,
                options | libc::WNOHANG,
                usage_pointer,
            )
        };
        if code < 0 {
            set_errno(uc, last_errno());
            return Ret::U32(u32::MAX);
        }
        if host_info.si_pid != 0 || nonblocking {
            break;
        }
        let outcome = wait_until(wait_key, Some(Instant::now() + Duration::from_millis(10)), || true);
        if matches!(outcome, Wait::Interrupted) && !signals::last_signal_restarts(uc) {
            set_errno(uc, libc::EINTR);
            return Ret::U32(u32::MAX);
        }
    }
    if info_out != 0 {
        let memory = mem();
        unsafe { std::ptr::write_bytes(memory.host(info_out), 0, SIGINFO_GUEST_BYTES) };
        memory.write_u32(info_out, host_info.si_signo as u32);
        memory.write_u32(info_out + 4, host_info.si_errno as u32);
        memory.write_u32(info_out + 8, host_info.si_code as u32);
        memory.write_u32(info_out + 12, host_info.si_pid as u32);
        memory.write_u32(info_out + 16, host_info.si_uid);
        memory.write_u32(info_out + 20, host_info.si_status as u32);
        memory.write_u32(info_out + 24, host_info.si_utime as i32 as u32);
        memory.write_u32(info_out + 28, host_info.si_stime as i32 as u32);
    }
    if rusage_out != 0 {
        write_rusage32(rusage_out, &usage);
    }
    Ret::U32(0)
}
