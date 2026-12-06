//! Android API 28 random, vectored I/O, sync, quota, VM, limit, and clock-tuning handlers.
//!
//! Used by `super::handler` to dispatch `getrandom`, `getentropy`, `preadv*`, `pwritev*`,
//! `syncfs`, `sync_file_range`, `quotactl`, `prlimit`, `process_vm_readv`/`writev`,
//! `adjtimex`, `clock_adjtime`, and `clock_getcpuclockid`. Uses `super::files_directories`
//! (`read_iovec_array`) and `crate::engine::runtime`.
//!
//! Translates 32-bit ARM `struct rlimit` (8 bytes), `struct iovec` (8 bytes), and 128-byte
//! `struct timex` to host 64-bit Linux kernel structures, releasing the guest lock around calls
//! that may block.
//!
//! Main parts, in order: host ABI constants/structs, `handler` dispatch, and vectored-I/O,
//! process-VM, rlimit, and timex helpers.

use super::modern_io::read_iovec_array;
use super::{blocking, checked, failed, host_text, last_errno, set_errno};
use crate::engine::memory::layout;
use crate::engine::runtime::{self, mem, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

const MAX_GETENTROPY_BYTES: u32 = 256;
const MAX_IOVEC_COUNT: usize = 1024;
const GUEST_TIMEX_BYTES: u64 = 128;

/// Host 64-bit kernel `struct rlimit64` (`SYS_prlimit64`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HostRlimit64 {
    current: u64,
    maximum: u64,
}

/// Host 64-bit kernel `struct timex` (208 bytes on Linux x86_64 and aarch64).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct HostTimex {
    modes: u32,
    padding_zero: u32,
    offset: i64,
    frequency: i64,
    maximum_error: i64,
    estimated_error: i64,
    status: i32,
    padding_one: i32,
    constant: i64,
    precision: i64,
    tolerance: i64,
    time_seconds: i64,
    time_microseconds: i64,
    tick: i64,
    pps_frequency: i64,
    jitter: i64,
    shift: i32,
    padding_two: i32,
    stability: i64,
    jitter_count: i64,
    calibration_count: i64,
    error_count: i64,
    stability_count: i64,
    tai_offset: i32,
    reserved: [i32; 11],
}

extern "C" {
    fn preadv(fd: libc::c_int, vector: *const libc::iovec, count: libc::c_int, offset: libc::off_t) -> libc::ssize_t;
    fn pwritev(fd: libc::c_int, vector: *const libc::iovec, count: libc::c_int, offset: libc::off_t) -> libc::ssize_t;
    fn syncfs(fd: libc::c_int) -> libc::c_int;
    fn sync_file_range(
        fd: libc::c_int,
        offset: libc::off64_t,
        byte_count: libc::off64_t,
        flags: libc::c_uint,
    ) -> libc::c_int;
    fn clock_getcpuclockid(pid: libc::pid_t, clock_id: *mut libc::clockid_t) -> libc::c_int;
}

/// Dispatches random, vectored I/O, sync, quota, limit, process-VM, and clock-tuning calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "getrandom" => handler!(|uc, args| {
            let (buffer, length, flags) = (args.u32(), args.u32(), args.u32());
            if length > 0 && !layout().mapped(buffer, u64::from(buffer) + u64::from(length)) {
                return failed(uc, libc::EFAULT);
            }
            let host_pointer = mem().host_or_null(buffer) as usize;
            blocking(
                uc,
                move || unsafe { libc::syscall(libc::SYS_getrandom, host_pointer, length as usize, flags) } as i64,
            )
        }),
        "getentropy" => handler!(|uc, args| {
            let (buffer, length) = (args.u32(), args.u32());
            if length > MAX_GETENTROPY_BYTES {
                return failed(uc, libc::EIO);
            }
            if length > 0 && !layout().mapped(buffer, u64::from(buffer) + u64::from(length)) {
                return failed(uc, libc::EFAULT);
            }
            let host_base = mem().host_or_null(buffer) as usize;
            blocking(uc, move || {
                let mut filled = 0usize;
                let target = length as usize;
                while filled < target {
                    let got = unsafe { libc::syscall(libc::SYS_getrandom, host_base + filled, target - filled, 0u32) };
                    if got > 0 {
                        filled += got as usize;
                        continue;
                    }
                    if got < 0 && last_errno() == libc::EINTR {
                        continue;
                    }
                    return -1;
                }
                0
            })
        }),
        "preadv" => handler!(|uc, args| {
            let (fd, vector, count, offset) = (args.i32(), args.u32(), args.i32(), args.i32());
            positioned_vector_io(uc, fd, vector, count, i64::from(offset), false)
        }),
        "preadv64" => handler!(|uc, args| {
            let (fd, vector, count, offset) = (args.i32(), args.u32(), args.i32(), args.i64());
            positioned_vector_io(uc, fd, vector, count, offset, false)
        }),
        "pwritev" => handler!(|uc, args| {
            let (fd, vector, count, offset) = (args.i32(), args.u32(), args.i32(), args.i32());
            positioned_vector_io(uc, fd, vector, count, i64::from(offset), true)
        }),
        "pwritev64" => handler!(|uc, args| {
            let (fd, vector, count, offset) = (args.i32(), args.u32(), args.i32(), args.i64());
            positioned_vector_io(uc, fd, vector, count, offset, true)
        }),
        "syncfs" => handler!(|uc, args| {
            let fd = args.i32();
            blocking(uc, move || unsafe { syncfs(fd) } as i64)
        }),
        "sync_file_range" => handler!(|uc, args| {
            let (fd, offset, byte_count, flags) = (args.i32(), args.i64(), args.i64(), args.u32());
            blocking(uc, move || unsafe { sync_file_range(fd, offset, byte_count, flags) }
                as i64)
        }),
        "quotactl" => handler!(|uc, args| {
            let (command, special, id, address) = (args.i32(), args.u32(), args.i32(), args.u32());
            checked(uc, unsafe {
                libc::syscall(
                    libc::SYS_quotactl,
                    command,
                    host_text(special),
                    id,
                    mem().host_or_null(address),
                )
            } as i64)
        }),
        "prlimit" => handler!(|uc, args| {
            let (pid, resource, new_limit, old_limit) = (args.i32(), args.i32(), args.u32(), args.u32());
            handle_prlimit32(uc, pid, resource, new_limit, old_limit)
        }),
        "process_vm_readv" => handler!(|uc, args| {
            let (pid, local_vector, local_count, remote_vector, remote_count, flags) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_process_vm_io(
                uc,
                pid,
                local_vector,
                local_count,
                remote_vector,
                remote_count,
                flags,
                false,
            )
        }),
        "process_vm_writev" => handler!(|uc, args| {
            let (pid, local_vector, local_count, remote_vector, remote_count, flags) =
                (args.i32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32());
            handle_process_vm_io(
                uc,
                pid,
                local_vector,
                local_count,
                remote_vector,
                remote_count,
                flags,
                true,
            )
        }),
        "adjtimex" => handler!(|uc, args| handle_timex_call(uc, None, args.u32())),
        "clock_adjtime" => handler!(|uc, args| {
            let (clock_id, timex_address) = (args.i32(), args.u32());
            handle_timex_call(uc, Some(clock_id), timex_address)
        }),
        "clock_getcpuclockid" => handler!(|uc, args| {
            let (pid, clock_out) = (args.i32(), args.u32());
            if !layout().mapped(clock_out, u64::from(clock_out) + 4) {
                return Ret::U32(runtime::guest_errno(libc::EFAULT) as u32);
            }
            let mut host_clock: libc::clockid_t = 0;
            let status = unsafe { clock_getcpuclockid(pid as libc::pid_t, &mut host_clock) };
            if status == 0 {
                mem().write_u32(clock_out, host_clock as u32);
            }
            Ret::U32(runtime::guest_errno(status) as u32)
        }),
        _ => None,
    }
}

fn positioned_vector_io(uc: &Uc, fd: i32, vector: u32, count: i32, offset: i64, write: bool) -> Ret {
    let parts = match read_iovec_array(vector, count) {
        Ok(parts) => parts,
        Err(error) => return failed(uc, error),
    };
    if !write {
        for part in &parts {
            crate::engine::write_watch::prepare_kernel_write(part.iov_base as usize, part.iov_len);
        }
    }
    let (result, error) = without_gil(|| {
        let moved = if write {
            unsafe { pwritev(fd, parts.as_ptr(), parts.len() as i32, offset as libc::off_t) }
        } else {
            unsafe { preadv(fd, parts.as_ptr(), parts.len() as i32, offset as libc::off_t) }
        };
        (moved as i64, last_errno())
    });
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as i32 as u32)
}

fn handle_prlimit32(uc: &Uc, pid: i32, resource: i32, new_limit: u32, old_limit: u32) -> Ret {
    let memory = mem();
    let host_new = if new_limit != 0 {
        if !layout().mapped(new_limit, u64::from(new_limit) + 8) {
            return failed(uc, libc::EFAULT);
        }
        let widen = |value: u32| if value == u32::MAX { u64::MAX } else { u64::from(value) };
        Some(HostRlimit64 {
            current: widen(memory.read_u32(new_limit)),
            maximum: widen(memory.read_u32(new_limit + 4)),
        })
    } else {
        None
    };
    if old_limit != 0 && !layout().mapped(old_limit, u64::from(old_limit) + 8) {
        return failed(uc, libc::EFAULT);
    }
    let mut host_old = HostRlimit64::default();
    let new_pointer = host_new.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let old_pointer = if old_limit != 0 {
        std::ptr::from_mut(&mut host_old)
    } else {
        std::ptr::null_mut()
    };
    let status = unsafe { libc::syscall(libc::SYS_prlimit64, pid, resource, new_pointer, old_pointer) };
    if status == 0 && old_limit != 0 {
        let narrow = |value: u64| {
            if value == u64::MAX {
                u32::MAX
            } else {
                value.min(u64::from(u32::MAX) - 1) as u32
            }
        };
        memory.write_u32(old_limit, narrow(host_old.current));
        memory.write_u32(old_limit + 4, narrow(host_old.maximum));
    }
    checked(uc, status as i64)
}

#[allow(clippy::too_many_arguments)]
fn handle_process_vm_io(
    uc: &Uc,
    pid: i32,
    local_vector: u32,
    local_count: u32,
    remote_vector: u32,
    remote_count: u32,
    flags: u32,
    write: bool,
) -> Ret {
    if local_count as usize > MAX_IOVEC_COUNT || remote_count as usize > MAX_IOVEC_COUNT {
        return failed(uc, libc::EINVAL);
    }
    let local = match read_iovec_array(local_vector, local_count as i32) {
        Ok(parts) => parts,
        Err(error) => return failed(uc, error),
    };
    if !write {
        for part in &local {
            crate::engine::write_watch::prepare_kernel_write(part.iov_base as usize, part.iov_len);
        }
    }
    let same_process = pid == unsafe { libc::getpid() };
    let remote = if same_process {
        match read_iovec_array(remote_vector, remote_count as i32) {
            Ok(parts) => parts,
            Err(error) => return failed(uc, error),
        }
    } else {
        if remote_count > 0 && !layout().mapped(remote_vector, u64::from(remote_vector) + u64::from(remote_count) * 8) {
            return failed(uc, libc::EFAULT);
        }
        let memory = mem();
        (0..remote_count)
            .map(|index| libc::iovec {
                iov_base: memory.read_u32(remote_vector + index * 8) as usize as *mut libc::c_void,
                iov_len: memory.read_u32(remote_vector + index * 8 + 4) as usize,
            })
            .collect()
    };
    let (result, error) = without_gil(|| {
        let syscall_number = if write {
            libc::SYS_process_vm_writev
        } else {
            libc::SYS_process_vm_readv
        };
        let moved = unsafe {
            libc::syscall(
                syscall_number,
                pid,
                local.as_ptr(),
                local.len(),
                remote.as_ptr(),
                remote.len(),
                flags as usize,
            )
        };
        (moved as i64, last_errno())
    });
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as i32 as u32)
}

fn handle_timex_call(uc: &Uc, clock_id: Option<i32>, address: u32) -> Ret {
    if !layout().mapped(address, u64::from(address) + GUEST_TIMEX_BYTES) {
        return failed(uc, libc::EFAULT);
    }
    let mut host = read_guest_timex(address);
    let status = match clock_id {
        Some(clock) => unsafe { libc::syscall(libc::SYS_clock_adjtime, clock, &mut host as *mut HostTimex) },
        None => unsafe { libc::syscall(libc::SYS_adjtimex, &mut host as *mut HostTimex) },
    };
    if status >= 0 {
        write_guest_timex(address, &host);
    }
    checked(uc, status as i64)
}

fn read_guest_timex(address: u32) -> HostTimex {
    let memory = mem();
    let signed = |offset: u32| i64::from(memory.read_u32(address + offset) as i32);
    HostTimex {
        modes: memory.read_u32(address),
        offset: signed(4),
        frequency: signed(8),
        maximum_error: signed(12),
        estimated_error: signed(16),
        status: memory.read_u32(address + 20) as i32,
        constant: signed(24),
        precision: signed(28),
        tolerance: signed(32),
        time_seconds: signed(36),
        time_microseconds: signed(40),
        tick: signed(44),
        pps_frequency: signed(48),
        jitter: signed(52),
        shift: memory.read_u32(address + 56) as i32,
        stability: signed(60),
        jitter_count: signed(64),
        calibration_count: signed(68),
        error_count: signed(72),
        stability_count: signed(76),
        tai_offset: memory.read_u32(address + 80) as i32,
        ..HostTimex::default()
    }
}

fn write_guest_timex(address: u32, host: &HostTimex) {
    let memory = mem();
    let clamp = |value: i64| value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32 as u32;
    memory.write_u32(address, host.modes);
    memory.write_u32(address + 4, clamp(host.offset));
    memory.write_u32(address + 8, clamp(host.frequency));
    memory.write_u32(address + 12, clamp(host.maximum_error));
    memory.write_u32(address + 16, clamp(host.estimated_error));
    memory.write_u32(address + 20, host.status as u32);
    memory.write_u32(address + 24, clamp(host.constant));
    memory.write_u32(address + 28, clamp(host.precision));
    memory.write_u32(address + 32, clamp(host.tolerance));
    memory.write_u32(address + 36, clamp(host.time_seconds));
    memory.write_u32(address + 40, clamp(host.time_microseconds));
    memory.write_u32(address + 44, clamp(host.tick));
    memory.write_u32(address + 48, clamp(host.pps_frequency));
    memory.write_u32(address + 52, clamp(host.jitter));
    memory.write_u32(address + 56, host.shift as u32);
    memory.write_u32(address + 60, clamp(host.stability));
    memory.write_u32(address + 64, clamp(host.jitter_count));
    memory.write_u32(address + 68, clamp(host.calibration_count));
    memory.write_u32(address + 72, clamp(host.error_count));
    memory.write_u32(address + 76, clamp(host.stability_count));
    memory.write_u32(address + 80, host.tai_offset as u32);
}
