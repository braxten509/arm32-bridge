//! Raw ARM EABI Linux system calls and futex waits for 32-bit guest threads.
//!
//! Used by `super::handler` (`syscall`), `super::linux_syscall` re-export,
//! `crate::engine::runtime`, and `ios/src/guest32/`. Uses `super::sync` time helpers,
//! `crate::engine::{log, runtime}`, `crate::translator::invalidate`, and `gles::guest_pointer`.
//!
//! Main parts, in order: futex constants, public `linux_syscall` dispatch, libc `syscall`
//! handler wrapper, and `futex` wait/wake implementation.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, UNIX_EPOCH};

use super::super::{gles, libc_calls};
use super::sync::instant;
use super::{fail_with, EAGAIN, EFAULT, EINTR, EINVAL, ETIMEDOUT};
use crate::engine::log;
use crate::engine::memory::{self, layout, readable_region_end};
use crate::engine::runtime::{
    self, mem, wait_until_bitset, wake_on_bitset, without_gil, ArgSource, Handler, Ret, Uc, Wait,
};
use crate::handler;
use crate::translator;

const FUTEX_WAIT: u32 = 0;
const FUTEX_WAKE: u32 = 1;
const FUTEX_WAIT_BITSET: u32 = 9;
const FUTEX_WAKE_BITSET: u32 = 10;
const FUTEX_PRIVATE: u32 = 128;
const FUTEX_CLOCK_REALTIME: u32 = 256;

/// A Linux system call by its ARM EABI number, from libc's syscall() or a
/// raw `svc` in game code. Returns the kernel-style result (negative errno).
pub fn linux_syscall(uc: &mut Uc, number: u32, arguments: [u32; 6]) -> i64 {
    let [first, second, third, fourth, fifth, sixth] = arguments;
    match number {
        // munmap(address, length)
        91 => match libc_calls::unmap_guest_memory(uc, first, second) {
            Ok(()) => 0,
            Err(error) => -i64::from(error),
        },
        // mprotect(address, length, protection)
        125 => match libc_calls::protect_guest_memory(uc, first, second, third) {
            Ok(()) => 0,
            Err(error) => -i64::from(error),
        },
        // mremap(old_address, old_size, new_size, flags, new_address)
        163 => match libc_calls::remap_guest_memory(uc, first, second, third, fourth, fifth) {
            Ok(address) => i64::from(address),
            Err(error) => -i64::from(error),
        },
        // mmap2(address, length, protection, flags, fd, page_offset)
        192 => {
            let offset = u64::from(sixth) * u64::from(memory::PAGE);
            match libc_calls::map_guest_memory(uc, first, second, third, fourth, fifth as i32, offset) {
                Ok(address) => i64::from(address),
                Err(error) => -i64::from(error),
            }
        }
        // madvise(address, length, advice)
        220 => match libc_calls::advise_guest_memory(uc, first, second, third as i32) {
            Ok(()) => 0,
            Err(error) => -i64::from(error),
        },
        240 => futex(uc, first, second, third, fourth, sixth) as i64,
        224 => {
            let tid = uc.get_data().identity.host_tid.load(Ordering::Acquire);
            if tid != 0 {
                i64::from(tid)
            } else {
                (unsafe { libc::gettid() }) as i64
            }
        }
        256 => {
            uc.get_data().identity.clear_child_tid.store(first, Ordering::Release);
            let tid = uc.get_data().identity.host_tid.load(Ordering::Acquire);
            if tid != 0 {
                i64::from(tid)
            } else {
                (unsafe { libc::gettid() }) as i64
            }
        }
        20 => (unsafe { libc::getpid() }) as i64,
        158 => {
            without_gil(std::thread::yield_now);
            0
        }
        // sched_setaffinity: the guest's threads are the bridge's; leave their CPUs alone.
        241 => 0,
        // clock_gettime(clock, struct timespec *) with 32-bit fields.
        263 => {
            let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            if unsafe { libc::clock_gettime(first as i32, &mut now) } != 0 {
                return -(EINVAL as i64);
            }
            mem().write_u32(second, now.tv_sec as u32);
            mem().write_u32(second + 4, now.tv_nsec as u32);
            0
        }
        // getrandom(buffer, length, flags)
        384 => {
            let host = gles::guest_pointer(first);
            let got = unsafe { libc::getrandom(host, second as usize, third) };
            if got < 0 {
                -(EAGAIN as i64)
            } else {
                got as i64
            }
        }
        // memfd_create(name, flags)
        385 => {
            const MAX_MEMFD_NAME: usize = 249;
            if first == 0 {
                return -(EFAULT as i64);
            }
            let Some(end) = readable_region_end(first) else {
                return -(EFAULT as i64);
            };
            let limit = (end - first).min(MAX_MEMFD_NAME as u32 + 1) as usize;
            let memory = mem();
            let bytes = memory.bytes(first, limit);
            let Some(nul_index) = bytes.iter().position(|&byte| byte == 0) else {
                return -i64::from(if limit <= MAX_MEMFD_NAME {
                    libc::EFAULT
                } else {
                    libc::EINVAL
                });
            };
            let Ok(name) = std::ffi::CString::new(&bytes[..nul_index]) else {
                return -(EINVAL as i64);
            };
            let descriptor = unsafe { libc::memfd_create(name.as_ptr(), second) };
            if descriptor < 0 {
                let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL);
                -i64::from(error)
            } else {
                i64::from(descriptor)
            }
        }
        // ARM cacheflush(start, end, flags): code was written there (a JIT).
        0x000f_0002 => {
            // Unicorn engines see the change before translated code is dropped
            // (both happen before this thread or any other runs it again).
            runtime::note_code_change(first, second);
            translator::invalidate(uc, first, second);
            0
        }
        // ARM set_tls(pointer): updates guest TPIDRURO.
        0x000f_0005 => {
            runtime::set_thread_pointer(uc, first);
            0
        }
        _ => {
            log::line(&format!("[bridge] syscall {number} not handled; returning ENOSYS"));
            -38
        }
    }
}

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        // Raw system calls through libc's syscall(): -1 and errno on failure.
        "syscall" => handler!(|uc, args| {
            let number = args.u32();
            let arguments = [args.u32(), args.u32(), args.u32(), args.u32(), args.u32(), args.u32()];
            let result = linux_syscall(uc, number, arguments);
            if result < 0 {
                fail_with(uc, (-result) as u32)
            } else {
                Ret::U32(result as u32)
            }
        }),
        _ => None,
    }
}

/// futex(2) on a guest word. Returns the syscall result (negative errno on failure).
fn futex(uc: &Uc, address: u32, operation: u32, value: u32, timeout: u32, bitset_argument: u32) -> i32 {
    let _ = uc;
    if (address & 3) != 0 {
        return -(EINVAL as i32);
    }
    if !layout().mapped(address, u64::from(address) + 4) {
        return -(EFAULT as i32);
    }
    let command = operation & !(FUTEX_PRIVATE | FUTEX_CLOCK_REALTIME);
    match command {
        FUTEX_WAIT | FUTEX_WAIT_BITSET => {
            let bitset = if command == FUTEX_WAIT_BITSET {
                if bitset_argument == 0 {
                    return -(EINVAL as i32);
                }
                bitset_argument
            } else {
                u32::MAX
            };
            let deadline = if timeout == 0 {
                None
            } else {
                match read_futex_deadline(timeout, command == FUTEX_WAIT, operation & FUTEX_CLOCK_REALTIME != 0) {
                    Ok(until) => Some(until),
                    Err(error) => return -(error as i32),
                }
            };
            let word = mem().atomic_u32(address);
            match wait_until_bitset(address as u64, bitset, deadline, || {
                word.load(Ordering::Acquire) == value
            }) {
                Wait::Woken => 0,
                Wait::NotWaiting => -(EAGAIN as i32),
                Wait::TimedOut => -(ETIMEDOUT as i32),
                Wait::Interrupted => -(EINTR as i32),
            }
        }
        // Wakes up to `value` waiters and says how many it woke.
        FUTEX_WAKE | FUTEX_WAKE_BITSET => {
            let bitset = if command == FUTEX_WAKE_BITSET {
                if bitset_argument == 0 {
                    return -(EINVAL as i32);
                }
                bitset_argument
            } else {
                u32::MAX
            };
            wake_on_bitset(address as u64, value, bitset) as i32
        }
        _ => {
            log::line(&format!("[bridge] futex operation {operation} not handled"));
            -38 // ENOSYS
        }
    }
}

fn read_futex_deadline(timeout: u32, relative: bool, realtime: bool) -> Result<Instant, u32> {
    if !layout().mapped(timeout, u64::from(timeout) + 8) {
        return Err(EFAULT);
    }
    let seconds = mem().read_u32(timeout) as i32;
    let nanoseconds = mem().read_u32(timeout + 4) as i32;
    if seconds < 0 || !(0..1_000_000_000).contains(&nanoseconds) {
        return Err(EINVAL);
    }
    let amount = Duration::new(seconds as u64, nanoseconds as u32);
    if relative {
        Ok(Instant::now()
            .checked_add(amount)
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(60 * 60 * 24 * 365)))
    } else if realtime {
        let target = UNIX_EPOCH + amount;
        Ok(instant(target).unwrap_or_else(Instant::now))
    } else {
        let mut now = libc::timespec { tv_sec: 0, tv_nsec: 0 };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
        let current = Duration::new(now.tv_sec.max(0) as u64, now.tv_nsec.clamp(0, 999_999_999) as u32);
        let remaining = amount.saturating_sub(current);
        Ok(Instant::now()
            .checked_add(remaining)
            .unwrap_or_else(|| Instant::now() + Duration::from_secs(60 * 60 * 24 * 365)))
    }
}
