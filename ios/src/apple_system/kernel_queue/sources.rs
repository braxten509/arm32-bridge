//! What the queues ask of Linux: is a file ready, how much is there to read, and timers.
//!
//! Used by `super::queue` and `super::descriptors`. Uses `epoll`, `poll`, `timerfd` and `ioctl`.
//!
//! Main parts, in order: owned file numbers and counters, joining a signal's flags, timers with
//! Apple's units, the kinds of file, and how ready one is.

use super::{apple_errno, host_error, END_OF_FILE, READ};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

pub(super) const USER_TRIGGER: u32 = 0x0100_0000;
const USER_FLAGS: u32 = 0x00ff_ffff;
const USER_CONTROL: u32 = 0xc000_0000;
const USER_AND: u32 = 0x4000_0000;
const USER_OR: u32 = 0x8000_0000;
const USER_COPY: u32 = 0xc000_0000;

const TIMER_SECONDS: u32 = 1;
const TIMER_MICROSECONDS: u32 = 2;
const TIMER_NANOSECONDS: u32 = 4;
/// How late a timer may be, and how much it matters: `NOTE_LEEWAY`, `NOTE_CRITICAL`, `NOTE_BACKGROUND`.
const TIMER_HINTS: u32 = 0x70;
const TIMER_ABSOLUTE: u32 = 8;

pub(super) fn owned(descriptor: i32) -> Result<OwnedFd, i32> {
    if descriptor < 0 {
        Err(host_error())
    } else {
        Ok(unsafe { OwnedFd::from_raw_fd(descriptor) })
    }
}

pub(super) fn control(epoll: i32, operation: i32, descriptor: i32, mask: i32, token: u64) -> Result<(), i32> {
    let mut event = libc::epoll_event {
        events: mask as u32,
        u64: token,
    };
    if unsafe { libc::epoll_ctl(epoll, operation, descriptor, &mut event) } < 0 {
        Err(host_error())
    } else {
        Ok(())
    }
}

pub(super) fn counter(descriptor: i32) -> i64 {
    let mut value = 0u64;
    let result = unsafe { libc::read(descriptor, (&mut value as *mut u64).cast(), size_of::<u64>()) };
    if result == size_of::<u64>() as isize {
        value.min(i64::MAX as u64) as i64
    } else {
        0
    }
}

pub(super) fn merge_user(previous: u32, input: u32) -> u32 {
    let operand = input & USER_FLAGS;
    match input & USER_CONTROL {
        USER_AND => previous & operand,
        USER_OR => previous | operand,
        USER_COPY => operand,
        _ => previous,
    }
}

pub(super) fn timer(data: i64, flags: u32, oneshot: bool) -> Result<(OwnedFd, bool), i32> {
    let absolute = flags & TIMER_ABSOLUTE != 0;
    let units = match flags & !(TIMER_ABSOLUTE | TIMER_HINTS) {
        0 => 1_000i64,
        TIMER_SECONDS => 1,
        TIMER_MICROSECONDS => 1_000_000,
        TIMER_NANOSECONDS => 1_000_000_000,
        _ => return Err(libc::EINVAL),
    };
    if data < 0 {
        return Err(libc::EINVAL);
    }
    let first = libc::timespec {
        tv_sec: (data / units) as libc::time_t,
        // An all-zero it_value disarms the timer.
        tv_nsec: if data == 0 {
            1
        } else {
            (data % units * (1_000_000_000 / units)) as _
        },
    };
    let oneshot = absolute || oneshot;
    let settings = libc::itimerspec {
        it_value: first,
        it_interval: if oneshot {
            libc::timespec { tv_sec: 0, tv_nsec: 0 }
        } else {
            first
        },
    };
    let clock = if absolute {
        libc::CLOCK_REALTIME
    } else {
        libc::CLOCK_MONOTONIC
    };
    let mode = if absolute { libc::TFD_TIMER_ABSTIME } else { 0 };
    let descriptor = owned(unsafe { libc::timerfd_create(clock, libc::TFD_NONBLOCK | libc::TFD_CLOEXEC) })?;
    if unsafe { libc::timerfd_settime(descriptor.as_raw_fd(), mode, &settings, std::ptr::null_mut()) } < 0 {
        return Err(host_error());
    }
    Ok((descriptor, oneshot))
}

#[derive(Clone, Copy)]
pub(super) enum FileKind {
    Regular,
    Socket { listener: bool },
    Pipe,
    Other,
}

pub(super) fn status(descriptor: i32) -> Result<libc::stat, i32> {
    let mut status = std::mem::MaybeUninit::uninit();
    if unsafe { libc::fstat(descriptor, status.as_mut_ptr()) } < 0 {
        Err(host_error())
    } else {
        Ok(unsafe { status.assume_init() })
    }
}

pub(super) fn kind(descriptor: i32) -> Result<FileKind, i32> {
    Ok(match status(descriptor)?.st_mode & libc::S_IFMT {
        libc::S_IFREG => FileKind::Regular,
        libc::S_IFSOCK => FileKind::Socket {
            listener: socket_option(descriptor, libc::SO_ACCEPTCONN) == Some(1),
        },
        libc::S_IFIFO => FileKind::Pipe,
        _ => FileKind::Other,
    })
}

fn socket_option(descriptor: i32, option: i32) -> Option<i32> {
    let mut value = 0i32;
    let mut length = size_of::<i32>() as libc::socklen_t;
    let result = unsafe {
        libc::getsockopt(
            descriptor,
            libc::SOL_SOCKET,
            option,
            (&mut value as *mut i32).cast(),
            &mut length,
        )
    };
    (result == 0).then_some(value)
}

fn bytes_queued(descriptor: i32, request: libc::c_int) -> i64 {
    let mut bytes = 0i32;
    unsafe { libc::ioctl(descriptor, request as _, &mut bytes) };
    i64::from(bytes.max(0))
}

pub(super) fn socket_error(descriptor: i32, kind: FileKind) -> Option<u32> {
    if matches!(kind, FileKind::Socket { .. }) {
        socket_option(descriptor, libc::SO_ERROR)
            .filter(|&error| error != 0)
            .map(|error| apple_errno(error) as u32)
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Readiness {
    pub(super) data: i64,
    pub(super) flags: u16,
}

pub(super) fn readiness(descriptor: i32, kind: FileKind, filter: i16, mask: i32) -> Readiness {
    let read = filter == READ;
    let ended = mask & (libc::EPOLLHUP | libc::EPOLLERR) != 0 || read && mask & libc::EPOLLRDHUP != 0;
    let data = match (kind, read) {
        (FileKind::Regular, true) => {
            let position = unsafe { libc::lseek(descriptor, 0, libc::SEEK_CUR) };
            status(descriptor).map_or(0, |status| status.st_size.saturating_sub(position.max(0)).max(0) as i64)
        }
        (FileKind::Socket { listener: true }, true) => i64::from(mask & libc::EPOLLIN != 0),
        (FileKind::Socket { .. }, false) if !ended => {
            let capacity = socket_option(descriptor, libc::SO_SNDBUF).unwrap_or(0);
            i64::from(capacity)
                .saturating_sub(bytes_queued(descriptor, libc::TIOCOUTQ as i32))
                .max(0)
        }
        (FileKind::Pipe, false) if !ended => {
            let capacity = unsafe { libc::fcntl(descriptor, libc::F_GETPIPE_SZ) };
            i64::from(capacity)
                .saturating_sub(bytes_queued(descriptor, libc::FIONREAD as i32))
                .max(0)
        }
        (_, true) => bytes_queued(descriptor, libc::FIONREAD as i32),
        _ => 0,
    };
    Readiness {
        data,
        flags: if ended { END_OF_FILE } else { 0 },
    }
}

pub(super) fn condition(filter: i16) -> i32 {
    let ready = if filter == READ {
        libc::EPOLLIN | libc::EPOLLRDHUP
    } else {
        libc::EPOLLOUT
    };
    ready | libc::EPOLLHUP | libc::EPOLLERR
}

pub(super) fn current(descriptor: i32, filter: i16) -> i32 {
    let mut entry = libc::pollfd {
        fd: descriptor,
        events: condition(filter) as i16,
        revents: 0,
    };
    unsafe { libc::poll(&mut entry, 1, 0) };
    i32::from(entry.revents) & condition(filter)
}
