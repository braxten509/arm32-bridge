//! Which file numbers are queues, and what closing or copying a watched file number does.
//!
//! Used by the calls in `super` and by the bridge's own `close` and `dup`. Uses `super::queue` and
//! `super::sources`.
//!
//! The table holds its lock while a number is closed or given out again, so that a queue never watches
//! a new file under an old number. Threads that wait keep only the Linux poller alive.

use super::{failure, host_error, queue::Queue, sources};
use crate::apple_system::{near::Quiet, set_host_errno};
use std::collections::HashMap;
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

static ANY_QUEUE: AtomicBool = AtomicBool::new(false);
static TABLE: Mutex<Option<Table>> = Mutex::new(None);

#[derive(Default)]
struct Table {
    next_identifier: u64,
    handles: HashMap<i32, u64>,
    queues: HashMap<u64, Queue>,
}

pub(super) struct Poller {
    pub(super) epoll: OwnedFd,
    signal: OwnedFd,
}

impl Poller {
    fn new() -> Result<Self, i32> {
        let epoll = sources::owned(unsafe { libc::epoll_create1(libc::EPOLL_CLOEXEC) })?;
        let signal = sources::owned(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })?;
        sources::control(
            epoll.as_raw_fd(),
            libc::EPOLL_CTL_ADD,
            signal.as_raw_fd(),
            libc::EPOLLIN,
            0,
        )?;
        Ok(Self { epoll, signal })
    }

    pub(super) fn wake(&self, ready: bool) {
        let descriptor = self.signal.as_raw_fd();
        let saved = host_error();
        if ready {
            let value = 1u64;
            unsafe { libc::write(descriptor, (&value as *const u64).cast(), size_of::<u64>()) };
        } else {
            sources::counter(descriptor);
        }
        set_host_errno(saved);
    }
}

fn locked() -> (Quiet, MutexGuard<'static, Option<Table>>) {
    let quiet = Quiet::new();
    (quiet, TABLE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

pub(crate) extern "C" fn open() -> i32 {
    let poller = match Poller::new() {
        Ok(poller) => Arc::new(poller),
        Err(error) => return failure(error),
    };
    let (_quiet, mut table) = locked();
    let descriptor = unsafe { libc::fcntl(poller.epoll.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 0) };
    if descriptor < 0 {
        return descriptor;
    }
    let saved = host_error();
    let table = table.get_or_insert_with(Table::default);
    // Host library calls can close a descriptor without going through our shim.
    // A new descriptor must never inherit the old queue or its watches.
    table.forget(descriptor);
    table.next_identifier += 1;
    let identifier = table.next_identifier;
    table.handles.insert(descriptor, identifier);
    table.queues.insert(identifier, Queue::new(poller));
    ANY_QUEUE.store(true, Ordering::Release);
    set_host_errno(saved);
    descriptor
}

pub(crate) fn close(descriptor: i32) -> i32 {
    close_with(descriptor, || unsafe { libc::close(descriptor) })
}

pub(crate) fn close_with<ResultValue>(descriptor: i32, work: impl FnOnce() -> ResultValue) -> ResultValue {
    if !ANY_QUEUE.load(Ordering::Acquire) {
        return work();
    }
    let (_quiet, mut table) = locked();
    let saved = host_error();
    if let Some(table) = table.as_mut() {
        table.forget(descriptor);
    }
    set_host_errno(saved);
    work()
}

/// Copies a descriptor through dup or one of the F_DUPFD commands.
pub(crate) fn duplicate(source: i32, work: impl FnOnce() -> i32) -> i32 {
    if !ANY_QUEUE.load(Ordering::Acquire) {
        return work();
    }
    let (_quiet, mut table) = locked();
    let result = work();
    if let Some(table) = table.as_mut().filter(|_| result >= 0) {
        let saved = host_error();
        table.forget(result);
        table.copy_handle(source, result);
        set_host_errno(saved);
    }
    result
}

/// Replaces a descriptor atomically with respect to queue calls.
pub(crate) fn duplicate_to(source: i32, destination: i32) -> i32 {
    duplicate_to_with(source, destination, || unsafe { libc::dup2(source, destination) })
}

pub(crate) fn duplicate_to_with(source: i32, destination: i32, work: impl FnOnce() -> i32) -> i32 {
    if source == destination || !ANY_QUEUE.load(Ordering::Acquire) {
        return work();
    }
    let (_quiet, mut table) = locked();
    let result = work();
    let saved = host_error();
    if let Some(table) = table.as_mut().filter(|_| result >= 0) {
        table.forget(destination);
        table.copy_handle(source, destination);
    }
    set_host_errno(saved);
    result
}

impl Table {
    fn copy_handle(&mut self, source: i32, destination: i32) {
        if let Some(&identifier) = self.handles.get(&source) {
            self.handles.insert(destination, identifier);
            if let Some(queue) = self.queues.get_mut(&identifier) {
                queue.handles += 1;
            }
            ANY_QUEUE.store(true, Ordering::Release);
        }
    }

    fn forget(&mut self, descriptor: i32) {
        if let Some(identifier) = self.handles.remove(&descriptor) {
            if let Some(queue) = self.queues.get_mut(&identifier) {
                queue.handles -= 1;
                if queue.handles == 0 {
                    queue.poller.wake(true);
                    self.queues.remove(&identifier);
                }
            }
            ANY_QUEUE.store(!self.handles.is_empty(), Ordering::Release);
        }
        for queue in self.queues.values_mut() {
            queue.forget_descriptor(descriptor);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Ticket {
    identifier: u64,
}

impl Table {
    fn get(&mut self, ticket: Ticket) -> Option<&mut Queue> {
        self.queues.get_mut(&ticket.identifier)
    }
}

pub(super) fn change(descriptor: i32, work: impl FnOnce(&mut Queue) -> Result<i32, i32>) -> Result<(Ticket, i32), i32> {
    let (_quiet, mut table) = locked();
    let table = table.as_mut().ok_or(libc::EBADF)?;
    let identifier = *table.handles.get(&descriptor).ok_or(libc::EBADF)?;
    let queue = table.queues.get_mut(&identifier).ok_or(libc::EBADF)?;
    // The eventfd is private, so a recycled number cannot refer to an epoll
    // instance with this watch, even when something outside our close hook shut it.
    if sources::control(
        descriptor,
        libc::EPOLL_CTL_MOD,
        queue.poller.signal.as_raw_fd(),
        libc::EPOLLIN,
        0,
    )
    .is_err()
    {
        table.forget(descriptor);
        return Err(libc::EBADF);
    }
    let result = work(queue);
    queue.refresh_wake();
    Ok((Ticket { identifier }, result?))
}

pub(super) fn collect(ticket: Ticket, count: i32, write: impl FnMut(super::EventExtended)) -> Result<(i32, bool), i32> {
    let (_quiet, mut table) = locked();
    let queue = table.as_mut().and_then(|table| table.get(ticket)).ok_or(libc::EBADF)?;
    queue.collect(count, write)
}

pub(super) fn wait(ticket: Ticket, remaining: Option<Duration>) -> i32 {
    let poller = {
        let (_quiet, mut table) = locked();
        table
            .as_mut()
            .and_then(|table| table.get(ticket))
            .map(|queue| Arc::clone(&queue.poller))
    };
    let Some(poller) = poller else {
        return failure(libc::EBADF);
    };
    let mut entry = libc::pollfd {
        fd: poller.epoll.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let timeout = remaining.map(|time| libc::timespec {
        tv_sec: time.as_secs() as libc::time_t,
        tv_nsec: time.subsec_nanos().into(),
    });
    let timeout = timeout.as_ref().map_or(std::ptr::null(), std::ptr::from_ref);
    let result = unsafe { libc::ppoll(&mut entry, 1, timeout, std::ptr::null()) };
    let saved = host_error();
    drop(poller);
    set_host_errno(saved);
    result
}
