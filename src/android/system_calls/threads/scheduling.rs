//! Legacy bionic atomics, ARM32 thread-pointer/cacheflush helpers, and Linux scheduler calls.
//!
//! Used by `super::handler` to dispatch `__atomic_*`, `__set_tls`, `__set_tid_address`,
//! `cacheflush`, `__getcpu`, and `sched_*` / `__sched_*` calls. Uses `crate::engine::{memory,
//! runtime}`, `crate::translator`, and `super::{fail_with, EFAULT, EINVAL}`.
//!
//! ARM32 `cpu_set_t` is 4 bytes (32-bit words), whereas 64-bit Linux kernels require 8-byte word
//! multiples for `sched_getaffinity`; affinity helpers bridge between the two widths cleanly.
//!
//! Main parts, in order: constants, `handler` dispatch, and affinity/scheduler helpers.

use std::sync::atomic::Ordering;

use super::{fail_with, EFAULT, EINVAL};
use crate::engine::memory::layout;
use crate::engine::runtime::{self, heap, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;
use crate::translator;

const MIN_HOST_AFFINITY_BYTES: usize = 128;
const WORD_BYTES_32: usize = 4;
const WORD_BYTES_64: usize = 8;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // Legacy bionic ARM atomics (see bionic's atomics_arm.o).
        "__atomic_cmpxchg" => handler!(|uc, args| {
            let (expected, desired, address) = (args.u32(), args.u32(), args.u32());
            let swapped = mem()
                .atomic_u32(address)
                .compare_exchange(expected, desired, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok();
            Ret::U32(u32::from(!swapped))
        }),
        "__atomic_swap" => handler!(|uc, args| {
            let (desired, address) = (args.u32(), args.u32());
            Ret::U32(mem().atomic_u32(address).swap(desired, Ordering::SeqCst))
        }),
        "__atomic_inc" => handler!(|uc, args| {
            let address = args.u32();
            Ret::U32(mem().atomic_u32(address).fetch_add(1, Ordering::SeqCst))
        }),
        "__atomic_dec" => handler!(|uc, args| {
            let address = args.u32();
            Ret::U32(mem().atomic_u32(address).fetch_sub(1, Ordering::SeqCst))
        }),
        "__set_tls" => handler!(|uc, args| {
            let pointer = args.u32();
            runtime::set_thread_pointer(uc, pointer);
            Ret::U32(0)
        }),
        "__set_tid_address" => handler!(|uc, args| {
            let address = args.u32();
            let identity = &uc.get_data().identity;
            identity.clear_child_tid.store(address, Ordering::Release);
            let tid = identity.host_tid.load(Ordering::Acquire);
            Ret::U32(if tid != 0 {
                tid as u32
            } else {
                (unsafe { libc::gettid() }) as u32
            })
        }),
        // ARM Linux cacheflush(start, end, flags) (syscall 0x0f0002).
        "cacheflush" => handler!(|uc, args| {
            let (start, end, _flags) = (args.u32(), args.u32(), args.u32());
            if end < start {
                return fail_with(uc, EINVAL);
            }
            runtime::note_code_change(start, end);
            translator::invalidate(uc, start, end);
            Ret::U32(0)
        }),
        "__getcpu" => handler!(|uc, args| {
            let (cpu_out, node_out, _unused) = (args.u32(), args.u32(), args.u32());
            let mut cpu: libc::c_uint = 0;
            let mut node: libc::c_uint = 0;
            let result = unsafe {
                libc::syscall(
                    libc::SYS_getcpu,
                    &mut cpu as *mut libc::c_uint,
                    &mut node as *mut libc::c_uint,
                    std::ptr::null_mut::<libc::c_void>(),
                )
            };
            if result < 0 {
                return fail_with(uc, last_guest_errno());
            }
            if cpu_out != 0 {
                mem().write_u32(cpu_out, cpu);
            }
            if node_out != 0 {
                mem().write_u32(node_out, node);
            }
            Ret::U32(0)
        }),
        "sched_getcpu" => handler!(|uc, args| Ret::U32(unsafe { libc::sched_getcpu() } as u32)),
        // SCHED_OTHER (0) has only priority 0; SCHED_FIFO (1) and SCHED_RR (2) use 1-99.
        "sched_get_priority_max" => handler!(|uc, args| {
            let result = unsafe { libc::sched_get_priority_max(args.i32()) };
            checked_result(uc, result as i64)
        }),
        "sched_get_priority_min" => handler!(|uc, args| {
            let result = unsafe { libc::sched_get_priority_min(args.i32()) };
            checked_result(uc, result as i64)
        }),
        "sched_getaffinity" => handler!(|uc, args| {
            let (pid, size, mask) = (args.i32(), args.u32(), args.u32());
            match read_affinity(pid, size, mask) {
                Ok(copied) => {
                    if copied < size as usize {
                        unsafe {
                            std::ptr::write_bytes(mem().host(mask + copied as u32), 0, size as usize - copied);
                        }
                    }
                    Ret::U32(0)
                }
                Err(error) => fail_with(uc, error),
            }
        }),
        // Raw kernel syscall returns the byte count written to the guest CPU mask.
        "__sched_getaffinity" => handler!(|uc, args| {
            let (pid, size, mask) = (args.i32(), args.u32(), args.u32());
            match read_affinity(pid, size, mask) {
                Ok(copied) => Ret::U32(copied as u32),
                Err(error) => fail_with(uc, error),
            }
        }),
        // Guest threads are owned by the bridge; leave their host CPU affinity untouched.
        "sched_setaffinity" => handler!(|uc, args| Ret::U32(0)),
        "__sched_cpualloc" => handler!(|uc, args| {
            let count = args.u32();
            let Some(bytes) = count.checked_add(31).map(|rounded| (rounded >> 3) & !3) else {
                return Ret::U32(0);
            };
            Ret::U32(heap().malloc(bytes.max(1)))
        }),
        "__sched_cpufree" => handler!(|uc, args| {
            let pointer = args.u32();
            if pointer != 0 {
                heap().free(pointer);
            }
            Ret::Void
        }),
        "__sched_cpucount" => handler!(|uc, args| {
            let (size, set) = (args.u32(), args.u32());
            if set == 0 {
                return Ret::U32(0);
            }
            let words = size / WORD_BYTES_32 as u32;
            let mut total = 0u32;
            let memory = mem();
            for index in 0..words {
                total = total.wrapping_add(memory.read_u32(set + index * WORD_BYTES_32 as u32).count_ones());
            }
            Ret::U32(total)
        }),
        "sched_getscheduler" => handler!(|uc, args| {
            let result = unsafe { libc::sched_getscheduler(args.i32()) };
            checked_result(uc, result as i64)
        }),
        "sched_setscheduler" => handler!(|uc, args| {
            let (pid, policy, parameters) = (args.i32(), args.i32(), args.u32());
            if parameters == 0 {
                return fail_with(uc, EINVAL);
            }
            let host_parameters = libc::sched_param {
                sched_priority: mem().read_u32(parameters) as i32,
            };
            let result = unsafe { libc::sched_setscheduler(pid, policy, &host_parameters) };
            checked_result(uc, result as i64)
        }),
        "sched_getparam" => handler!(|uc, args| {
            let (pid, parameters) = (args.i32(), args.u32());
            if parameters == 0 {
                return fail_with(uc, EINVAL);
            }
            let mut host_parameters = libc::sched_param { sched_priority: 0 };
            let result = unsafe { libc::sched_getparam(pid, &mut host_parameters) };
            if result == 0 {
                mem().write_u32(parameters, host_parameters.sched_priority as u32);
            }
            checked_result(uc, result as i64)
        }),
        "sched_setparam" => handler!(|uc, args| {
            let (pid, parameters) = (args.i32(), args.u32());
            if parameters == 0 {
                return fail_with(uc, EINVAL);
            }
            let host_parameters = libc::sched_param {
                sched_priority: mem().read_u32(parameters) as i32,
            };
            let result = unsafe { libc::sched_setparam(pid, &host_parameters) };
            checked_result(uc, result as i64)
        }),
        "sched_rr_get_interval" => handler!(|uc, args| {
            let (pid, out) = (args.i32(), args.u32());
            if out == 0 {
                return fail_with(uc, EFAULT);
            }
            let mut quantum = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            let result = unsafe { libc::sched_rr_get_interval(pid, &mut quantum) };
            if result == 0 {
                mem().write_u32(out, quantum.tv_sec as u32);
                mem().write_u32(out + 4, quantum.tv_nsec as u32);
            }
            checked_result(uc, result as i64)
        }),
        _ => None,
    }
}

fn minimum_guest_affinity_bytes() -> usize {
    let max_cpu = std::fs::read_to_string("/sys/devices/system/cpu/possible")
        .ok()
        .and_then(|text| {
            text.trim()
                .split([',', '-'])
                .filter_map(|part| part.trim().parse::<usize>().ok())
                .max()
        })
        .unwrap_or(0);
    let cpu_count = max_cpu + 1;
    cpu_count.div_ceil(u32::BITS as usize) * WORD_BYTES_32
}

fn read_affinity(pid: i32, size: u32, mask: u32) -> Result<usize, u32> {
    let size = size as usize;
    let required_bytes = minimum_guest_affinity_bytes();
    if size < required_bytes || !size.is_multiple_of(WORD_BYTES_32) {
        return Err(EINVAL);
    }
    if mask == 0 || !layout().mapped(mask, u64::from(mask) + size as u64) {
        return Err(EFAULT);
    }
    let host_size = required_bytes.div_ceil(WORD_BYTES_64) * WORD_BYTES_64;
    let mut host_mask = vec![0u8; host_size.max(MIN_HOST_AFFINITY_BYTES)];
    let written = unsafe {
        libc::syscall(
            libc::SYS_sched_getaffinity,
            pid,
            host_mask.len(),
            host_mask.as_mut_ptr(),
        )
    };
    if written < 0 {
        return Err(last_guest_errno());
    }
    let written = (written as usize).min(host_mask.len());
    // Ensure every live CPU bit fits in the guest buffer (matching Linux's EINVAL when too small).
    if host_mask[size.min(written)..written].iter().any(|&byte| byte != 0) {
        return Err(EINVAL);
    }
    let copied = required_bytes.max(written.min(size));
    let mut guest_bytes = vec![0u8; copied];
    let present = written.min(copied);
    guest_bytes[..present].copy_from_slice(&host_mask[..present]);
    mem().write_bytes(mask, &guest_bytes);
    Ok(copied)
}

fn last_guest_errno() -> u32 {
    let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(EINVAL as i32);
    runtime::guest_errno(error) as u32
}

fn checked_result(uc: &Uc, result: i64) -> Ret {
    if result < 0 {
        return fail_with(uc, last_guest_errno());
    }
    Ret::U32(result as u32)
}
