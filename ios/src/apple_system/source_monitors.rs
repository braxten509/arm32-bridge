//! What feeds dispatch sources from outside: timers, descriptors, watched files and processes.
//!
//! Used by `super::sources` (which starts a monitor when a source is activated) and by
//! `super::mach::channel_transfers` (waiting on a descriptor that can be interrupted). Uses
//! `super::timers`, `poll`, `eventfd` and `inotify`, all of which Linux and Android both have.
//!
//! Each monitored source has one thread. It looks only while the source is active, not suspended,
//! has a handler and has nothing undelivered, which gives the level-triggered behaviour of kqueue.
//!
//! Main parts, in order: constants, the waiting and event helpers, `start`, then the descriptor,
//! file and process monitors.

use super::sources::{self, Kind, Source, PROCESS_EXIT};
use std::sync::MutexGuard;
use std::time::Duration;

/// How often a regular file at its end, or another process, is looked at again.
const RECHECK_MILLISECONDS: i32 = 50;
/// Space reported for a descriptor whose free buffer room cannot be asked.
const DEFAULT_WRITE_SPACE: u64 = 4096;
/// Bytes of an `inotify_event` before its name.
const WATCH_EVENT_HEADER: usize = 16;
const WATCH_BUFFER_BYTES: usize = 4096;
/// `DISPATCH_VNODE_*` bits.
const VNODE_DELETE: u64 = 0x1;
const VNODE_WRITE: u64 = 0x2;
const VNODE_EXTEND: u64 = 0x4;
const VNODE_ATTRIB: u64 = 0x8;
const VNODE_LINK: u64 = 0x10;
const VNODE_RENAME: u64 = 0x20;
const VNODE_REVOKE: u64 = 0x40;

/// What ended a wait for a descriptor.
pub(crate) enum Ready {
    /// The descriptor's `poll` result bits.
    Descriptor(i16),
    Woken,
    TimedOut,
}

/// Waits for `events` on `descriptor` (-1: none) or for the `wake` event (-1: none).
pub(crate) fn wait_for_descriptor(descriptor: i32, events: i16, wake: i32, timeout_milliseconds: i32) -> Ready {
    let mut watched = [
        libc::pollfd {
            fd: descriptor,
            events,
            revents: 0,
        },
        libc::pollfd {
            fd: wake,
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let count = unsafe {
        libc::poll(
            watched.as_mut_ptr(),
            watched.len() as libc::nfds_t,
            timeout_milliseconds,
        )
    };
    if count == 0 {
        Ready::TimedOut
    } else if count < 0 || watched[1].revents != 0 {
        Ready::Woken
    } else {
        Ready::Descriptor(watched[0].revents)
    }
}

/// A new event that `wait_for_descriptor` can be woken by.
pub(crate) fn new_event() -> i32 {
    unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) }
}

pub(crate) fn signal_event(event: i32) {
    let one = 1u64;
    unsafe { libc::write(event, &one as *const u64 as *const libc::c_void, 8) };
}

fn clear_event(event: i32) {
    let mut count = 0u64;
    unsafe { libc::read(event, &mut count as *mut u64 as *mut libc::c_void, 8) };
}

/// Starts whatever feeds a source that has just been activated.
pub(super) fn start(source: &'static Source) {
    match source.kind {
        Kind::Timer => {
            std::thread::spawn(move || super::timers::timer_thread(source));
        }
        Kind::Read | Kind::Write => {
            let event = attach_event(source);
            std::thread::spawn(move || watch_descriptor(source, event));
        }
        Kind::Vnode => watch_file(source),
        // Another process can only be seen ending; this one never ends while it looks.
        Kind::Process if source.handle != std::process::id() as usize && source.mask & PROCESS_EXIT != 0 => {
            let event = attach_event(source);
            std::thread::spawn(move || watch_process(source, event));
        }
        // No Mach messages are ever sent here, and memory pressure is not reported to games.
        Kind::MachSend | Kind::MachReceive | Kind::MemoryPressure => {
            crate::log!("dispatch source: a Mach port or memory pressure source never fires here");
        }
        Kind::Process | Kind::Signal | Kind::DataAdd | Kind::DataOr | Kind::DataReplace => {}
    }
}

fn attach_event(source: &Source) -> i32 {
    let event = new_event();
    source.state.lock().unwrap().wake_descriptor = event;
    event
}

/// Closes the event under the lock, so nobody signals a reused descriptor number.
fn detach_event(source: &Source, event: i32) {
    let mut state = source.state.lock().unwrap();
    state.wake_descriptor = -1;
    unsafe { libc::close(event) };
}

/// Sleeps until the source wants to hear of something; false once it is cancelled.
fn wait_until_wanted(source: &Source) -> bool {
    let mut state: MutexGuard<'_, _> = source.state.lock().unwrap();
    loop {
        if state.cancelled {
            return false;
        }
        if state.runnable() && state.handler != 0 && state.pending.is_none() && !state.scheduled {
            return true;
        }
        state = source.wake.wait(state).unwrap();
    }
}

fn report(source: &'static Source, value: u64) {
    let mut state = source.state.lock().unwrap();
    if !state.cancelled {
        sources::merge(source, &mut state, value);
        sources::schedule(source, &mut state);
    }
}

fn watch_descriptor(source: &'static Source, event: i32) {
    let descriptor = source.handle as i32;
    let reading = source.kind == Kind::Read;
    let events = if reading { libc::POLLIN } else { libc::POLLOUT };
    while wait_until_wanted(source) {
        // A regular file always polls ready: it has something only before its end.
        if let Some(left) = reading.then(|| bytes_left_in_file(descriptor)).flatten() {
            if left > 0 {
                report(source, left);
            } else if let Ready::Woken = wait_for_descriptor(-1, 0, event, RECHECK_MILLISECONDS) {
                clear_event(event);
            }
            continue;
        }
        match wait_for_descriptor(descriptor, events, event, -1) {
            Ready::Woken => clear_event(event),
            Ready::TimedOut => {}
            Ready::Descriptor(result) if result & libc::POLLNVAL != 0 => {
                // Not an open descriptor: nothing can come from it.
                wait_for_descriptor(-1, 0, event, RECHECK_MILLISECONDS);
                clear_event(event);
            }
            Ready::Descriptor(_) => {
                let value = if reading {
                    readable_bytes(descriptor)
                } else {
                    writable_space(descriptor)
                };
                report(source, value);
            }
        }
    }
    detach_event(source, event);
}

fn file_status(descriptor: i32) -> Option<libc::stat> {
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    (unsafe { libc::fstat(descriptor, &mut status) } == 0).then_some(status)
}

/// For a regular file, the bytes between its position and its end.
fn bytes_left_in_file(descriptor: i32) -> Option<u64> {
    let status = file_status(descriptor)?;
    if status.st_mode & libc::S_IFMT != libc::S_IFREG {
        return None;
    }
    let position = unsafe { libc::lseek(descriptor, 0, libc::SEEK_CUR) };
    Some((status.st_size - position.max(0)).max(0) as u64)
}

fn waiting_bytes(descriptor: i32) -> Option<u64> {
    let mut count: libc::c_int = 0;
    let answered = unsafe { libc::ioctl(descriptor, libc::FIONREAD as _, &mut count) } == 0;
    answered.then_some(count.max(0) as u64)
}

/// What a read source reports: the bytes waiting (0 at end of stream), or 1 for a listening socket.
fn readable_bytes(descriptor: i32) -> u64 {
    match waiting_bytes(descriptor) {
        Some(0) | None if is_listening(descriptor) => 1,
        count => count.unwrap_or(1),
    }
}

fn socket_option(descriptor: i32, option: i32) -> Option<i32> {
    let mut value: libc::c_int = 0;
    let mut length = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
    let answered = unsafe {
        libc::getsockopt(
            descriptor,
            libc::SOL_SOCKET,
            option,
            &mut value as *mut libc::c_int as *mut libc::c_void,
            &mut length,
        )
    } == 0;
    answered.then_some(value)
}

fn is_listening(descriptor: i32) -> bool {
    socket_option(descriptor, libc::SO_ACCEPTCONN).is_some_and(|value| value != 0)
}

/// What a write source reports: the room left in the socket's or pipe's buffer.
fn writable_space(descriptor: i32) -> u64 {
    let room = if let Some(size) = socket_option(descriptor, libc::SO_SNDBUF) {
        let mut queued: libc::c_int = 0;
        unsafe { libc::ioctl(descriptor, libc::TIOCOUTQ as _, &mut queued) };
        i64::from(size) - i64::from(queued)
    } else {
        let size = unsafe { libc::fcntl(descriptor, libc::F_GETPIPE_SZ) };
        if size > 0 {
            i64::from(size) - waiting_bytes(descriptor).unwrap_or(0) as i64
        } else {
            return DEFAULT_WRITE_SPACE;
        }
    };
    room.max(1) as u64
}

/// Watches the file behind a descriptor; the watch is set before this returns, so nothing is missed.
fn watch_file(source: &'static Source) {
    let descriptor = source.handle as i32;
    let path = format!("/proc/self/fd/{descriptor}\0");
    let changes = libc::IN_MODIFY
        | libc::IN_ATTRIB
        | libc::IN_MOVE_SELF
        | libc::IN_DELETE_SELF
        | libc::IN_CREATE
        | libc::IN_DELETE
        | libc::IN_MOVED_FROM
        | libc::IN_MOVED_TO;
    let watcher = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    let watched = watcher >= 0 && unsafe { libc::inotify_add_watch(watcher, path.as_ptr().cast(), changes) } >= 0;
    let Some(status) = file_status(descriptor).filter(|_| watched) else {
        crate::log!("dispatch vnode source: can't watch descriptor {descriptor}");
        if watcher >= 0 {
            unsafe { libc::close(watcher) };
        }
        return;
    };
    let event = attach_event(source);
    std::thread::spawn(move || follow_file(source, watcher, event, status));
}

fn follow_file(source: &'static Source, watcher: i32, event: i32, mut last: libc::stat) {
    while wait_until_wanted(source) {
        match wait_for_descriptor(watcher, libc::POLLIN, event, -1) {
            Ready::Woken => clear_event(event),
            Ready::TimedOut => {}
            Ready::Descriptor(_) => {
                let flags = file_changes(source.handle as i32, watcher, &mut last) & source.mask as u64;
                if flags != 0 {
                    report(source, flags);
                }
            }
        }
    }
    unsafe { libc::close(watcher) };
    detach_event(source, event);
}

/// Turns the waiting `inotify` events, and what `fstat` shows changed, into `DISPATCH_VNODE_*` bits.
fn file_changes(descriptor: i32, watcher: i32, last: &mut libc::stat) -> u64 {
    let mut buffer = [0u8; WATCH_BUFFER_BYTES];
    let mut seen = 0u32;
    let mut subfolder = false;
    loop {
        let count = unsafe { libc::read(watcher, buffer.as_mut_ptr().cast(), buffer.len()) };
        if count <= 0 {
            break;
        }
        let mut offset = 0;
        while offset + WATCH_EVENT_HEADER <= count as usize {
            let word = |at: usize| u32::from_ne_bytes(buffer[at..at + 4].try_into().unwrap_or_default());
            let mask = word(offset + 4);
            let entries = libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO;
            subfolder |= mask & libc::IN_ISDIR != 0 && mask & entries != 0;
            seen |= mask;
            offset += WATCH_EVENT_HEADER + word(offset + 12) as usize;
        }
    }
    let now = file_status(descriptor);
    let mut flags = 0;
    if seen & (libc::IN_CREATE | libc::IN_DELETE | libc::IN_MOVED_FROM | libc::IN_MOVED_TO) != 0 {
        flags |= VNODE_WRITE;
    }
    if subfolder {
        flags |= VNODE_LINK;
    }
    if seen & libc::IN_MODIFY != 0 {
        flags |= VNODE_WRITE;
        if now.is_some_and(|status| status.st_size > last.st_size) {
            flags |= VNODE_EXTEND;
        }
    }
    if seen & libc::IN_ATTRIB != 0 {
        match now {
            Some(status) if status.st_nlink == 0 => flags |= VNODE_DELETE,
            Some(status) if status.st_nlink != last.st_nlink => flags |= VNODE_LINK,
            _ => flags |= VNODE_ATTRIB,
        }
    }
    if seen & libc::IN_MOVE_SELF != 0 {
        flags |= VNODE_RENAME;
    }
    if seen & libc::IN_DELETE_SELF != 0 {
        flags |= VNODE_DELETE;
    }
    if seen & libc::IN_UNMOUNT != 0 {
        flags |= VNODE_REVOKE;
    }
    if let Some(status) = now {
        *last = status;
    }
    flags
}

/// Reports `DISPATCH_PROC_EXIT` once the process no longer exists.
fn watch_process(source: &'static Source, event: i32) {
    let process = source.handle as libc::pid_t;
    while wait_until_wanted(source) {
        let gone = unsafe { libc::kill(process, 0) } != 0 && unsafe { *super::host_errno() } == libc::ESRCH;
        if gone {
            unsafe { *super::host_errno() = 0 };
            report(source, PROCESS_EXIT as u64);
            break;
        }
        std::thread::sleep(Duration::from_millis(RECHECK_MILLISECONDS as u64));
    }
    detach_event(source, event);
}
