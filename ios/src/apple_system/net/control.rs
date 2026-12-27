//! Apple descriptor control and readiness waiting (`ioctl`, `pipe`, `select`, `poll`).
//!
//! Used by `super::register` and `crate::iphone_32bit::net`. Uses `super::addresses::set_errno`,
//! `crate::apple_system::libc::variadic!` for the variadic `ioctl` trampoline,
//! `crate::apple_system::threads::blocking` for cancellable waits, and `crate::loader::symbols`.
//!
//! Main parts, in order: `ioctl` and poll bit constants, variadic `ioctl` trampoline, `register`,
//! crate-internal `ios_select` and `ios_poll`, and private conversion helpers.

use super::addresses::set_errno;
use crate::apple_system::signals::host_set;
use crate::apple_system::threads::blocking;
use crate::loader::symbols::Registry;
use std::time::{Duration, Instant};

const APPLE_FIONBIO: u64 = 0x8004_667E;
const APPLE_FIONREAD: u64 = 0x4004_667F;
const APPLE_FIOASYNC: u64 = 0x8004_667D;
const HOST_FIOASYNC: u64 = 0x5452;
const APPLE_FIOCLEX: u64 = 0x2000_6601;
const APPLE_FIONCLEX: u64 = 0x2000_6602;
const APPLE_FD_SETSIZE: i32 = 1024;
const APPLE_POLL_WRNORM: i16 = 0x4;

/// Poll event bits that differ between Apple and Linux: Apple `POLLWRNORM` is `POLLOUT` (4), `POLLWRBAND` is `0x100`.
const APPLE_POLL_EVENTS: [(i16, i16); 9] = [
    (0x1, libc::POLLIN),
    (0x2, libc::POLLPRI),
    (0x4, libc::POLLOUT),
    (0x8, libc::POLLERR),
    (0x10, libc::POLLHUP),
    (0x20, libc::POLLNVAL),
    (0x40, libc::POLLRDNORM),
    (0x80, libc::POLLRDBAND),
    (0x100, libc::POLLWRBAND),
];

crate::apple_system::libc::variadic!(ios_ioctl, 2, ios_ioctl_handler);

/// Registers `ioctl`, `pipe`, `select`, `poll`, and the `FD_SET` check.
pub(super) fn register(registry: &mut Registry) {
    registry.function("ioctl", ios_ioctl as usize);
    registry.function("pipe", libc::pipe as usize);
    registry.function("select", ios_select as usize);
    registry.function("select$DARWIN_EXTSN", ios_select_extended as usize);
    registry.function("select$DARWIN_EXTSN$NOCANCEL", ios_select_extended_nocancel as usize);
    registry.function("pselect", ios_pselect as usize);
    registry.function("poll", ios_poll as usize);
    registry.function("__darwin_check_fd_set_overflow", ios_check_fd_set as usize);
}

/// What `FD_SET` and its kin ask first: 1 to go on, 0 to leave the set alone because the
/// descriptor won't fit in it (unless the game was built for unlimited sets).
extern "C" fn ios_check_fd_set(descriptor: i32, _set: *const libc::fd_set, unlimited: i32) -> i32 {
    let fits = (0..APPLE_FD_SETSIZE).contains(&descriptor);
    i32::from(fits || (descriptor >= 0 && unlimited != 0))
}

/// Waits for descriptor readiness; Apple's `fd_set` bit layout matches the host's.
pub(crate) extern "C" fn ios_select(
    count: i32,
    read: *mut libc::fd_set,
    write: *mut libc::fd_set,
    error: *mut libc::fd_set,
    timeout: *const u8,
) -> i32 {
    // Darwin's fd_set holds 1024 descriptors; a count outside that returns EINVAL before touching sets.
    if !(0..=APPLE_FD_SETSIZE).contains(&count) {
        set_errno(libc::EINVAL);
        return -1;
    }
    let mut time = unsafe { host_time(timeout) };
    let time_pointer = time.as_mut().map_or(std::ptr::null_mut(), |value| value as *mut _);
    blocking(|| unsafe { libc::select(count, read, write, error, time_pointer) })
}

/// `select$DARWIN_EXTSN`: like `select`, but allows descriptor counts above 1024.
extern "C" fn ios_select_extended(
    count: i32,
    read: *mut libc::fd_set,
    write: *mut libc::fd_set,
    error: *mut libc::fd_set,
    timeout: *const u8,
) -> i32 {
    select_extended_impl(count, read, write, error, timeout, true)
}

/// `select$DARWIN_EXTSN$NOCANCEL`: extended `select` without thread cancellation checks.
extern "C" fn ios_select_extended_nocancel(
    count: i32,
    read: *mut libc::fd_set,
    write: *mut libc::fd_set,
    error: *mut libc::fd_set,
    timeout: *const u8,
) -> i32 {
    select_extended_impl(count, read, write, error, timeout, false)
}

fn select_extended_impl(
    count: i32,
    read: *mut libc::fd_set,
    write: *mut libc::fd_set,
    error: *mut libc::fd_set,
    timeout: *const u8,
    cancellable: bool,
) -> i32 {
    if count < 0 {
        set_errno(libc::EINVAL);
        return -1;
    }
    let mut time = unsafe { host_time(timeout) };
    if let Some(ref value) = time {
        if value.tv_sec < 0 || value.tv_usec < 0 || value.tv_usec >= 1_000_000 {
            set_errno(libc::EINVAL);
            return -1;
        }
    }
    if count <= APPLE_FD_SETSIZE {
        let time_pointer = time.as_mut().map_or(std::ptr::null_mut(), |value| value as *mut _);
        return if cancellable {
            blocking(|| unsafe { libc::select(count, read, write, error, time_pointer) })
        } else {
            unsafe { libc::select(count, read, write, error, time_pointer) }
        };
    }
    // For descriptor counts above 1024, translate the caller's bitsets to `ppoll` (microsecond precision).
    let read_words = read.cast::<u32>();
    let write_words = write.cast::<u32>();
    let error_words = error.cast::<u32>();
    let mut poll_entries = Vec::new();
    for descriptor in 0..count {
        let word = (descriptor as usize) / 32;
        let bit = 1u32 << ((descriptor as usize) % 32);
        let mut events = 0i16;
        unsafe {
            if !read_words.is_null() && (*read_words.add(word) & bit) != 0 {
                events |= libc::POLLIN;
            }
            if !write_words.is_null() && (*write_words.add(word) & bit) != 0 {
                events |= libc::POLLOUT;
            }
            if !error_words.is_null() && (*error_words.add(word) & bit) != 0 {
                events |= libc::POLLPRI;
            }
        }
        if events != 0 {
            poll_entries.push(libc::pollfd {
                fd: descriptor,
                events,
                revents: 0,
            });
        }
    }
    let deadline = time
        .map(|value| Instant::now() + Duration::new(value.tv_sec as u64, (value.tv_usec as u32).saturating_mul(1000)));
    loop {
        let remaining_spec = deadline.map(|limit| {
            let left = limit.saturating_duration_since(Instant::now());
            libc::timespec {
                tv_sec: left.as_secs() as libc::time_t,
                tv_nsec: left.subsec_nanos() as libc::c_long,
            }
        });
        let timeout_pointer = remaining_spec
            .as_ref()
            .map_or(std::ptr::null(), |spec| spec as *const _);
        let result = if cancellable {
            blocking(|| unsafe {
                libc::ppoll(
                    poll_entries.as_mut_ptr(),
                    poll_entries.len() as _,
                    timeout_pointer,
                    std::ptr::null(),
                )
            })
        } else {
            unsafe {
                libc::ppoll(
                    poll_entries.as_mut_ptr(),
                    poll_entries.len() as _,
                    timeout_pointer,
                    std::ptr::null(),
                )
            }
        };
        if result < 0 {
            return -1;
        }
        // Check EBADF before touching the caller's descriptor sets.
        if poll_entries.iter().any(|entry| entry.revents & libc::POLLNVAL != 0) {
            set_errno(libc::EBADF);
            return -1;
        }
        let mut ready_bits = 0i32;
        for entry in &poll_entries {
            if (entry.events & libc::POLLIN) != 0
                && (entry.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0
            {
                ready_bits += 1;
            }
            if (entry.events & libc::POLLOUT) != 0
                && (entry.revents & (libc::POLLOUT | libc::POLLHUP | libc::POLLERR)) != 0
            {
                ready_bits += 1;
            }
            if (entry.events & libc::POLLPRI) != 0 && (entry.revents & libc::POLLPRI) != 0 {
                ready_bits += 1;
            }
        }
        // If `ppoll` woke only on a non-selectable hangup (e.g. `POLLHUP` on an except-only fd),
        // drop that permanently hung-up except-only entry and keep waiting until real readiness or timeout.
        if result > 0 && ready_bits == 0 {
            let before = poll_entries.len();
            poll_entries.retain(|entry| entry.revents == 0);
            if deadline.is_some_and(|limit| Instant::now() >= limit) || poll_entries.len() == before {
                break;
            }
            continue;
        }
        let word_count = (count as usize).div_ceil(32);
        unsafe {
            if !read_words.is_null() {
                std::ptr::write_bytes(read_words, 0, word_count);
            }
            if !write_words.is_null() {
                std::ptr::write_bytes(write_words, 0, word_count);
            }
            if !error_words.is_null() {
                std::ptr::write_bytes(error_words, 0, word_count);
            }
            for entry in &poll_entries {
                let word = (entry.fd as usize) / 32;
                let bit = 1u32 << ((entry.fd as usize) % 32);
                if !read_words.is_null()
                    && (entry.events & libc::POLLIN) != 0
                    && (entry.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0
                {
                    *read_words.add(word) |= bit;
                }
                if !write_words.is_null()
                    && (entry.events & libc::POLLOUT) != 0
                    && (entry.revents & (libc::POLLOUT | libc::POLLHUP | libc::POLLERR)) != 0
                {
                    *write_words.add(word) |= bit;
                }
                if !error_words.is_null() && (entry.events & libc::POLLPRI) != 0 && (entry.revents & libc::POLLPRI) != 0
                {
                    *error_words.add(word) |= bit;
                }
            }
        }
        return ready_bits;
    }
    let word_count = (count as usize).div_ceil(32);
    unsafe {
        if !read_words.is_null() {
            std::ptr::write_bytes(read_words, 0, word_count);
        }
        if !write_words.is_null() {
            std::ptr::write_bytes(write_words, 0, word_count);
        }
        if !error_words.is_null() {
            std::ptr::write_bytes(error_words, 0, word_count);
        }
    }
    0
}

/// `select` with a time to the billionth, and other signals held back meanwhile.
extern "C" fn ios_pselect(
    count: i32,
    read: *mut libc::fd_set,
    write: *mut libc::fd_set,
    error: *mut libc::fd_set,
    timeout: *const libc::timespec,
    held_back: *const u32,
) -> i32 {
    if !(0..=APPLE_FD_SETSIZE).contains(&count) {
        set_errno(libc::EINVAL);
        return -1;
    }
    let mask = unsafe { held_back.as_ref() }.map(|&mask| host_set(mask & !crate::apple_system::signals::HOST_OWNED));
    let mask = mask.as_ref().map_or(std::ptr::null(), |mask| mask as *const _);
    blocking(|| unsafe { libc::pselect(count, read, write, error, timeout, mask) })
}

pub(crate) extern "C" fn ios_poll(descriptors: *mut libc::pollfd, count: u32, timeout: i32) -> i32 {
    let entries = if descriptors.is_null() {
        &mut [][..]
    } else {
        unsafe { std::slice::from_raw_parts_mut(descriptors, count as usize) }
    };
    let mut host: Vec<libc::pollfd> = entries
        .iter()
        .map(|entry| libc::pollfd {
            fd: entry.fd,
            events: host_poll_events(entry.events),
            revents: 0,
        })
        .collect();
    // A retry after our cancellation wake waits only for what remains of the timeout.
    let deadline = (timeout > 0).then(|| Instant::now() + Duration::from_millis(timeout as u64));
    let result = blocking(|| {
        let remaining = deadline.map_or(timeout, |limit| {
            limit.saturating_duration_since(Instant::now()).as_millis() as i32
        });
        unsafe { libc::poll(host.as_mut_ptr(), host.len() as _, remaining) }
    });
    for (entry, done) in entries.iter_mut().zip(&host) {
        entry.revents = apple_poll_events(done.revents);
    }
    result
}

#[no_mangle]
pub(crate) unsafe extern "C" fn ios_ioctl_handler(
    descriptor: i32,
    request: u64,
    variadic_arguments: *const u64,
) -> i32 {
    let argument = *variadic_arguments as usize;
    let host = match request {
        APPLE_FIONBIO => libc::FIONBIO as u64,
        APPLE_FIONREAD => libc::FIONREAD as u64,
        APPLE_FIOASYNC => HOST_FIOASYNC,
        APPLE_FIOCLEX => libc::FIOCLEX as u64,
        APPLE_FIONCLEX => libc::FIONCLEX as u64,
        _ => {
            crate::log!("ioctl request {request:#x}: not translated, refusing");
            set_errno(libc::ENOTTY);
            return -1;
        }
    };
    libc::ioctl(descriptor, host as _, argument)
}

/// Converts Apple's `timeval` (32-bit microseconds) into the host's `libc::timeval`.
unsafe fn host_time(apple: *const u8) -> Option<libc::timeval> {
    (!apple.is_null()).then(|| libc::timeval {
        tv_sec: (apple as *const i64).read_unaligned(),
        tv_usec: (apple.add(8) as *const i32).read_unaligned() as _,
    })
}

fn host_poll_events(apple: i16) -> i16 {
    APPLE_POLL_EVENTS
        .iter()
        .filter(|(apple_bit, _)| apple & apple_bit != 0)
        .fold(0, |events, (_, host_bit)| events | host_bit)
}

fn apple_poll_events(host: i16) -> i16 {
    let mut apple = APPLE_POLL_EVENTS
        .iter()
        .filter(|(_, host_bit)| host & host_bit != 0)
        .fold(0, |events, (apple_bit, _)| events | apple_bit);
    if host & libc::POLLWRNORM != 0 {
        apple |= APPLE_POLL_WRNORM;
    }
    apple
}
