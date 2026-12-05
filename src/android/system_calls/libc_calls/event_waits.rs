//! Convert ARM32 epoll, ppoll, and pselect arguments for a 64-bit Linux kernel.
//! The libc dispatcher uses these handlers for public calls and their raw syscall variants.
//! Each wait copies the required mask and timeout, releases the guest lock, and returns ready
//! descriptors in the guest's layout. Only raw syscalls update their timeout argument.

use super::{checked, failed, last_errno, set_errno};
use crate::engine::memory::layout;
use crate::engine::runtime::{mem, without_gil, ArgSource, Handler, Ret, Uc};
use crate::handler;

const KERNEL_MASK_BYTES: u32 = 8;
const GUEST_EPOLL_EVENT_BYTES: u32 = 16;
const EPOLL_BATCH: usize = 4096;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "epoll_create" => handler!(|uc, args| checked(uc, unsafe { libc::epoll_create(args.i32()) } as i64)),
        "epoll_create1" => handler!(|uc, args| checked(uc, unsafe { libc::epoll_create1(args.i32()) } as i64)),
        "epoll_ctl" => handler!(|uc, args| {
            let (epoll_fd, operation, fd, address) = (args.i32(), args.i32(), args.i32(), args.u32());
            let mut event = (operation != libc::EPOLL_CTL_DEL && address != 0).then(|| libc::epoll_event {
                events: mem().read_u32(address),
                u64: mem().read_u64(address + 8),
            });
            checked(uc, unsafe {
                libc::epoll_ctl(
                    epoll_fd,
                    operation,
                    fd,
                    event.as_mut().map_or(std::ptr::null_mut(), std::ptr::from_mut),
                )
            } as i64)
        }),
        "epoll_wait" | "epoll_pwait" | "epoll_pwait64" | "__epoll_pwait" => handler!(|uc, args| {
            let (epoll_fd, out, count, timeout) = (args.i32(), args.u32(), args.i32(), args.i32());
            let name = uc.get_data().current_call;
            let mask = if name == "epoll_wait" { 0 } else { args.u32() };
            let size = match name {
                "__epoll_pwait" => Some(args.u32()),
                "epoll_pwait64" => Some(KERNEL_MASK_BYTES),
                _ => None,
            };
            let mask = match signal_mask(mask, size) {
                Ok(mask) => mask,
                Err(error) => return failed(uc, error),
            };
            wait_epoll(uc, epoll_fd, out, count, timeout, mask)
        }),
        "ppoll" | "ppoll64" | "__ppoll" => handler!(|uc, args| {
            let (fds, count, timeout, mask) = (args.u32(), args.u32(), args.u32(), args.u32());
            let call = uc.get_data().current_call;
            let raw = call == "__ppoll";
            let raw_size = match call {
                "__ppoll" => Some(args.u32()),
                "ppoll64" => Some(KERNEL_MASK_BYTES),
                _ => None,
            };
            ppoll_descriptors(uc, fds, count, timeout, mask, raw, raw_size)
        }),
        "pselect" | "pselect64" | "__pselect6" => handler!(|uc, args| {
            let count = args.i32();
            let addresses = [args.u32(), args.u32(), args.u32()];
            let (timeout, mask_argument) = (args.u32(), args.u32());
            let call = uc.get_data().current_call;
            let raw = call == "__pselect6";
            let mask = if raw && mask_argument != 0 {
                signal_mask(mem().read_u32(mask_argument), Some(mem().read_u32(mask_argument + 4)))
            } else if call == "pselect64" {
                signal_mask(mask_argument, Some(KERNEL_MASK_BYTES))
            } else {
                signal_mask(mask_argument, None)
            };
            match mask {
                Ok(mask) => wait_select(uc, count, addresses, timeout, raw, mask),
                Err(error) => failed(uc, error),
            }
        }),
        _ => None,
    }
}

pub(super) fn ppoll_descriptors(
    uc: &Uc,
    fds: u32,
    count: u32,
    timeout: u32,
    mask_address: u32,
    write_back: bool,
    raw_mask_size: Option<u32>,
) -> Ret {
    let mask = match signal_mask(mask_address, raw_mask_size) {
        Ok(mask) => mask,
        Err(error) => return failed(uc, error),
    };
    let fds = mem().host_or_null(fds).cast::<libc::pollfd>();
    timed_wait(uc, timeout, write_back, |time| unsafe {
        libc::syscall(
            libc::SYS_ppoll,
            fds,
            count as usize,
            time,
            mask_pointer(&mask),
            KERNEL_MASK_BYTES as usize,
        )
    })
}

fn signal_mask(address: u32, raw_size: Option<u32>) -> Result<Option<u64>, i32> {
    if address == 0 {
        return Ok(None);
    }
    match raw_size {
        None => Ok(Some(u64::from(mem().read_u32(address)))),
        Some(KERNEL_MASK_BYTES) => Ok(Some(mem().read_u64(address))),
        Some(_) => Err(libc::EINVAL),
    }
}

fn mask_pointer(mask: &Option<u64>) -> *const u64 {
    mask.as_ref().map_or(std::ptr::null(), std::ptr::from_ref)
}

fn wait_epoll(uc: &Uc, epoll_fd: i32, out: u32, count: i32, timeout: i32, mask: Option<u64>) -> Ret {
    if count <= 0 || count > i32::MAX / GUEST_EPOLL_EVENT_BYTES as i32 {
        return failed(uc, libc::EINVAL);
    }
    if out == 0 {
        return failed(uc, libc::EFAULT);
    }
    // epoll may return fewer than count events. Bound scratch space for very large maxima.
    let capacity = (count as usize).min(EPOLL_BATCH);
    let mut events = vec![libc::epoll_event { events: 0, u64: 0 }; capacity];
    let (result, error) = without_gil(|| {
        let ready = unsafe {
            libc::syscall(
                libc::SYS_epoll_pwait,
                epoll_fd,
                events.as_mut_ptr(),
                capacity as i32,
                timeout,
                mask_pointer(&mask),
                KERNEL_MASK_BYTES as usize,
            )
        };
        (ready, last_errno())
    });
    if result < 0 {
        return failed(uc, error);
    }
    for (index, event) in events.iter().take(result as usize).enumerate() {
        let entry = out + index as u32 * GUEST_EPOLL_EVENT_BYTES;
        mem().write_u32(entry, event.events);
        mem().write_u64(entry + 8, event.u64);
    }
    Ret::U32(result as u32)
}

fn timed_wait(uc: &Uc, timeout: u32, write_back: bool, call: impl FnOnce(*mut libc::timespec) -> libc::c_long) -> Ret {
    let mut time = (timeout != 0).then(|| libc::timespec {
        tv_sec: mem().read_u32(timeout) as i32 as libc::time_t,
        tv_nsec: mem().read_u32(timeout + 4) as i32 as libc::c_long,
    });
    let (result, error) = without_gil(|| {
        let pointer = time.as_mut().map_or(std::ptr::null_mut(), std::ptr::from_mut);
        (call(pointer), last_errno())
    });
    if let Some(time) = time.filter(|_| write_back) {
        mem().write_u32(timeout, time.tv_sec as u32);
        mem().write_u32(timeout + 4, time.tv_nsec as u32);
    }
    if result < 0 {
        set_errno(uc, error);
    }
    Ret::U32(result as u32)
}

fn wait_select(uc: &Uc, count: i32, addresses: [u32; 3], timeout: u32, raw: bool, mask: Option<u64>) -> Ret {
    if count < 0 {
        return failed(uc, libc::EINVAL);
    }
    // Linux clamps nfds to its descriptor table, whose size is a multiple of 64.
    // If both ABIs round up to the same byte count, let the kernel clamp and copy.
    let mask_argument = [mask_pointer(&mask) as usize, KERNEL_MASK_BYTES as usize];
    let select = |count: i32, pointers: [*mut u64; 3], time: *mut libc::timespec| unsafe {
        libc::syscall(
            libc::SYS_pselect6,
            count,
            pointers[0],
            pointers[1],
            pointers[2],
            time,
            mask_argument.as_ptr(),
        )
    };
    let word_bits = u64::BITS as i32;
    let last_bits = count % word_bits;
    if last_bits == 0 || last_bits > u32::BITS as i32 || addresses == [0; 3] {
        let pointers = addresses.map(|address| mem().host_or_null(address).cast());
        return timed_wait(uc, timeout, raw, |time| select(count, pointers, time));
    }

    // A final 32-bit half-word needs host padding. For large requests, FDSize is
    // the kernel table capacity, including empty slots (RLIMIT_NOFILE is a different limit).
    // A live highest fd also proves the whole requested range is already in the table.
    let count = if count <= word_bits || unsafe { libc::fcntl(count - 1, libc::F_GETFD) } >= 0 {
        count
    } else {
        let status = match std::fs::read_to_string("/proc/thread-self/status")
            .or_else(|_| std::fs::read_to_string("/proc/self/status"))
        {
            Ok(status) => status,
            Err(error) => return failed(uc, error.raw_os_error().unwrap_or(libc::EIO)),
        };
        let capacity = status
            .lines()
            .find_map(|line| line.strip_prefix("FDSize:")?.trim().parse::<i32>().ok());
        match capacity {
            Some(capacity) => count.min(capacity),
            None => return failed(uc, libc::EIO),
        }
    };
    let bytes = (count as usize).div_ceil(u32::BITS as usize) * size_of::<u32>();
    if addresses
        .iter()
        .any(|&address| address != 0 && !layout().mapped(address, u64::from(address) + bytes as u64))
    {
        return failed(uc, libc::EFAULT);
    }
    let mut sets = addresses.map(|address| {
        let mut words = Vec::<u64>::new();
        if address != 0 {
            words.resize(bytes.div_ceil(8), 0);
            unsafe { std::ptr::copy_nonoverlapping(mem().host(address), words.as_mut_ptr().cast(), bytes) };
        }
        words
    });
    let pointers = sets.each_mut().map(|set| {
        if set.is_empty() {
            std::ptr::null_mut()
        } else {
            set.as_mut_ptr()
        }
    });
    let result = timed_wait(uc, timeout, raw, |time| select(count, pointers, time));
    if !matches!(result, Ret::U32(u32::MAX)) {
        for (address, words) in addresses.into_iter().zip(sets) {
            if address != 0 {
                unsafe { std::ptr::copy_nonoverlapping(words.as_ptr().cast(), mem().host(address), bytes) };
            }
        }
    }
    result
}
