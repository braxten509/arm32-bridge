//! `kqueue`, `kevent` and `kevent64`: waiting for sockets, files, timers and a program's own signals.
//!
//! Used by `crate::apple_system` (64-bit games) and `crate::iphone_32bit::net` (32-bit games), and by
//! `super::io` and `super::file_calls`, whose `close` and `dup` tell the queues. Uses `super::{io,
//! threads}` and Linux's `epoll`.
//!
//! Main parts, in order: Apple's numbers and the three event shapes, the calls, and `register`. `queue`
//! keeps what a queue watches, `sources` asks Linux, `descriptors` knows which number is which queue.

mod descriptors;
mod queue;
mod sources;

#[cfg(feature = "own_tests")]
#[path = "kernel_queue_tests.rs"]
mod kernel_queue_tests;

use super::{io::apple_errno, set_host_errno, threads};
use crate::loader::symbols::Registry;
use std::time::{Duration, Instant};

pub(crate) use descriptors::{close, duplicate, duplicate_to, open};
#[cfg(feature = "games_32_bit")]
pub(crate) use descriptors::{close_with, duplicate_to_with};

const READ: i16 = -1;
const WRITE: i16 = -2;
const TIMER: i16 = -7;
const USER: i16 = -10;
const ADD: u16 = 0x0001;
const DELETE: u16 = 0x0002;
const ENABLE: u16 = 0x0004;
const DISABLE: u16 = 0x0008;
const ONESHOT: u16 = 0x0010;
const CLEAR: u16 = 0x0020;
const RECEIPT: u16 = 0x0040;
const DISPATCH: u16 = 0x0080;
const ERROR: u16 = 0x4000;
const END_OF_FILE: u16 = 0x8000;
const IMMEDIATE: u32 = 1;
const ERRORS_ONLY: u32 = 2;

#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub(crate) struct Event {
    identifier: u64,
    filter: i16,
    flags: u16,
    filter_flags: u32,
    data: i64,
    user_data: u64,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct EventExtended {
    event: Event,
    extensions: [u64; 2],
}

#[derive(Clone, Copy)]
#[repr(C)]
pub(crate) struct EventNarrow {
    identifier: u32,
    filter: i16,
    flags: u16,
    filter_flags: u32,
    data: i32,
    user_data: u32,
}

const _: () = {
    assert!(size_of::<Event>() == 32);
    assert!(size_of::<EventExtended>() == 48);
    assert!(size_of::<EventNarrow>() == 20);
};

impl From<EventNarrow> for EventExtended {
    fn from(event: EventNarrow) -> Self {
        Event {
            identifier: event.identifier.into(),
            filter: event.filter,
            flags: event.flags,
            filter_flags: event.filter_flags,
            data: event.data.into(),
            user_data: event.user_data.into(),
        }
        .into()
    }
}

impl From<Event> for EventExtended {
    fn from(event: Event) -> Self {
        Self {
            event,
            extensions: [0; 2],
        }
    }
}

impl From<EventExtended> for Event {
    fn from(value: EventExtended) -> Self {
        value.event
    }
}

impl From<EventExtended> for EventNarrow {
    fn from(value: EventExtended) -> Self {
        let event = value.event;
        Self {
            identifier: event.identifier as u32,
            filter: event.filter,
            flags: event.flags,
            filter_flags: event.filter_flags,
            data: event.data as i32,
            user_data: event.user_data as u32,
        }
    }
}

pub(super) fn register(registry: &mut Registry) {
    registry.function("kqueue", open as usize);
    registry.function("kevent", event as usize);
    registry.function("kevent64", event_extended as usize);
}

unsafe extern "C" fn event(
    descriptor: i32,
    changes: *const Event,
    change_count: i32,
    events: *mut Event,
    event_count: i32,
    timeout: *const libc::timespec,
) -> i32 {
    event_call(
        descriptor,
        changes,
        change_count,
        events,
        event_count,
        0,
        read_timeout(timeout),
    )
}

pub(crate) unsafe extern "C" fn event_extended(
    descriptor: i32,
    changes: *const EventExtended,
    change_count: i32,
    events: *mut EventExtended,
    event_count: i32,
    flags: u32,
    timeout: *const libc::timespec,
) -> i32 {
    event_call(
        descriptor,
        changes,
        change_count,
        events,
        event_count,
        flags,
        read_timeout(timeout),
    )
}

#[cfg(any(feature = "games_32_bit", feature = "own_tests"))]
pub(crate) unsafe fn event_narrow(
    descriptor: i32,
    changes: *const EventNarrow,
    change_count: i32,
    events: *mut EventNarrow,
    event_count: i32,
    timeout: Option<libc::timespec>,
) -> i32 {
    event_call(descriptor, changes, change_count, events, event_count, 0, timeout)
}

unsafe fn read_timeout(timeout: *const libc::timespec) -> Option<libc::timespec> {
    (!timeout.is_null()).then(|| timeout.read_unaligned())
}

unsafe fn event_call<Layout: Copy + Into<EventExtended> + From<EventExtended>>(
    descriptor: i32,
    changes: *const Layout,
    change_count: i32,
    events: *mut Layout,
    event_count: i32,
    flags: u32,
    timeout: Option<libc::timespec>,
) -> i32 {
    let saved = host_error();
    match event_result(descriptor, changes, change_count, events, event_count, flags, timeout) {
        Ok(count) => {
            set_host_errno(saved);
            count
        }
        Err(error) => failure(error),
    }
}

unsafe fn event_result<Layout: Copy + Into<EventExtended> + From<EventExtended>>(
    descriptor: i32,
    changes: *const Layout,
    change_count: i32,
    events: *mut Layout,
    event_count: i32,
    flags: u32,
    timeout: Option<libc::timespec>,
) -> Result<i32, i32> {
    if change_count < 0 || event_count < 0 || flags & !(IMMEDIATE | ERRORS_ONLY) != 0 {
        return Err(libc::EINVAL);
    }
    if (change_count > 0 && changes.is_null()) || (event_count > 0 && events.is_null()) {
        return Err(libc::EFAULT);
    }
    let duration = timeout.map(duration).transpose()?;
    let duration = if flags & IMMEDIATE != 0 {
        Some(Duration::ZERO)
    } else {
        duration
    };
    if event_count != 0 {
        threads::cancel_point();
    }
    let started = Instant::now();
    let mut written = 0;
    let mut write_event = |event: EventExtended| {
        events.add(written as usize).write_unaligned(event.into());
        written += 1;
    };
    // Receipts may be written into the same array as the changes. At most one
    // receipt is written for each change, after the input entry has been copied.
    let ticket = descriptors::change(descriptor, |queue| {
        let mut receipts = 0;
        for index in 0..change_count as usize {
            let mut change = changes.add(index).read_unaligned().into();
            let result = queue.change(change);
            if result.is_err() || change.event.flags & RECEIPT != 0 {
                if receipts == event_count {
                    return Err(result.err().unwrap_or(libc::ENOMEM));
                }
                change.event.flags = ERROR;
                change.event.data = result.err().map_or(0, |error| i64::from(apple_errno(error)));
                write_event(change);
                receipts += 1;
            }
        }
        Ok(receipts)
    })?;
    if ticket.1 != 0 || event_count == 0 || flags & ERRORS_ONLY != 0 {
        return Ok(ticket.1);
    }
    loop {
        let (count, more) = descriptors::collect(ticket.0, event_count, &mut write_event)?;
        if count != 0 {
            return Ok(count);
        }
        if more {
            continue;
        }
        let remaining = || duration.map(|limit| limit.saturating_sub(started.elapsed()));
        if remaining() == Some(Duration::ZERO) {
            return Ok(0);
        }
        let result = threads::blocking(|| descriptors::wait(ticket.0, remaining()));
        match result {
            -1 => return Err(host_error()),
            0 => return Ok(0),
            _ => {}
        }
    }
}

fn duration(time: libc::timespec) -> Result<Duration, i32> {
    if time.tv_sec < 0 || !(0..1_000_000_000).contains(&time.tv_nsec) {
        return Err(libc::EINVAL);
    }
    Ok(Duration::new(time.tv_sec as u64, time.tv_nsec as u32))
}

fn host_error() -> i32 {
    unsafe { *super::host_errno() }
}

fn failure(error: i32) -> i32 {
    set_host_errno(error);
    -1
}
