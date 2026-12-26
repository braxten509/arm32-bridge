//! What one queue watches, and which events are ready.
//!
//! Used by `super` and `super::descriptors`. Uses `super::sources` for everything asked of Linux.
//!
//! Main parts, in order: `Key`, `Record` (one filter), `FileWatch` (reading and writing one file),
//! timers and a program's own signals, and `Queue`. Its waiting list keeps events that did not fit in
//! the game's list for the next call.

use super::descriptors::Poller;
use super::sources::{self, FileKind, Readiness};
use super::{
    host_error, EventExtended, ADD, CLEAR, DELETE, DISABLE, DISPATCH, ENABLE, ONESHOT, READ, RECEIPT, TIMER, USER,
    WRITE,
};
use std::collections::{HashMap, VecDeque};
use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;

const BEHAVIOR: u16 = CLEAR | ONESHOT | DISPATCH;
const ACTIONS: u16 = ADD | DELETE | ENABLE | DISABLE | RECEIPT;
const TIMER_TOKEN: u64 = 1 << 63;
const BATCH: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key(u64, i16);

impl Key {
    fn from_event(event: EventExtended) -> Self {
        Self(event.event.identifier, event.event.filter)
    }
}

#[derive(Clone, Copy)]
struct Record {
    event: EventExtended,
    enabled: bool,
    pending: bool,
}

impl Record {
    fn new(mut event: EventExtended) -> Self {
        let enabled = event.event.flags & DISABLE == 0;
        event.event.flags &= BEHAVIOR;
        Self {
            event,
            enabled,
            pending: false,
        }
    }

    fn toggle(&mut self, flags: u16) {
        if flags & DISABLE != 0 {
            self.enabled = false;
        } else if flags & ENABLE != 0 {
            self.enabled = true;
        }
    }

    fn enqueue(&mut self, pending: &mut VecDeque<Key>) {
        if self.enabled && !self.pending {
            self.pending = true;
            pending.push_back(Key::from_event(self.event));
        }
    }
}

#[derive(Clone, Copy)]
struct FileFilter {
    record: Record,
    observed: Option<Readiness>,
    socket_error: u32,
}

struct FileWatch {
    descriptor: OwnedFd,
    kind: FileKind,
    read: Option<FileFilter>,
    write: Option<FileFilter>,
    resampled: bool,
}

impl FileWatch {
    fn filter(&mut self, filter: i16) -> &mut Option<FileFilter> {
        if filter == READ {
            &mut self.read
        } else {
            &mut self.write
        }
    }

    fn mask(&self) -> i32 {
        let mut mask = 0;
        if self.read.is_some_and(|filter| filter.record.enabled) {
            mask |= sources::condition(READ);
        }
        if self.write.is_some_and(|filter| filter.record.enabled) {
            mask |= sources::condition(WRITE);
        }
        mask
    }

    fn update(&mut self, epoll: i32, token: u64, before: i32) -> Result<(), i32> {
        let after = self.mask();
        if before == after || matches!(self.kind, FileKind::Regular) {
            return Ok(());
        }
        let edge_mask = |mask| if mask == 0 { 0 } else { mask | libc::EPOLLET };
        update_watch(
            epoll,
            self.descriptor.as_raw_fd(),
            token,
            edge_mask(before),
            edge_mask(after),
        )?;
        // Changing the mask can make an already-ready sibling appear again.
        self.resampled = before != 0 && after != 0;
        Ok(())
    }

    fn observe(&mut self, mask: i32, pending: &mut VecDeque<Key>) {
        let descriptor = self.descriptor.as_raw_fd();
        let error = if mask & libc::EPOLLERR != 0 {
            sources::socket_error(descriptor, self.kind)
        } else {
            None
        };
        let resampled = std::mem::take(&mut self.resampled);
        let mut observations = [None; 2];
        let mut changed = [false; 2];
        for (index, (kind, filter)) in [(READ, &mut self.read), (WRITE, &mut self.write)]
            .into_iter()
            .enumerate()
        {
            if let Some(filter) = filter.as_mut().filter(|filter| filter.record.enabled) {
                if let Some(error) = error {
                    filter.socket_error = error;
                }
                let ready = (mask & sources::condition(kind) != 0)
                    .then(|| sources::readiness(descriptor, self.kind, kind, mask));
                changed[index] = filter.observed != ready;
                observations[index] = ready;
                filter.observed = ready;
            }
        }
        // A shared epoll watch reports both ready directions without saying
        // which woke it. Use changes in readiness to distinguish them when possible.
        for (index, filter) in [&mut self.read, &mut self.write].into_iter().enumerate() {
            if let Some(filter) = filter {
                let edge = filter.record.event.event.flags & CLEAR != 0;
                let repeated_end = !changed[index] && observations[index].is_some_and(|ready| ready.flags != 0);
                let fresh = changed[index] || !resampled && !changed[1 - index];
                if observations[index].is_some() && (!edge || error.is_some() || !repeated_end && fresh) {
                    filter.record.enqueue(pending);
                }
            }
        }
    }
}

enum Source {
    Timer(OwnedFd),
    User { flags: u32, triggered: bool },
}

struct SoftwareFilter {
    record: Record,
    source: Source,
}

pub(super) struct Queue {
    pub(super) poller: Arc<Poller>,
    pub(super) handles: usize,
    files: HashMap<i32, FileWatch>,
    software: HashMap<(u64, i16), SoftwareFilter>,
    timers: HashMap<i32, u64>,
    pending: VecDeque<Key>,
    signalled: bool,
}

fn update_watch(epoll: i32, descriptor: i32, token: u64, before: i32, after: i32) -> Result<(), i32> {
    let operation = match (before, after) {
        (0, 0) => return Ok(()),
        (0, _) => libc::EPOLL_CTL_ADD,
        (_, 0) => libc::EPOLL_CTL_DEL,
        _ => libc::EPOLL_CTL_MOD,
    };
    sources::control(epoll, operation, descriptor, after, token)
}

impl Queue {
    pub(super) fn new(poller: Arc<Poller>) -> Self {
        Self {
            poller,
            handles: 1,
            files: HashMap::new(),
            software: HashMap::new(),
            timers: HashMap::new(),
            pending: VecDeque::new(),
            signalled: false,
        }
    }

    pub(super) fn refresh_wake(&mut self) {
        let ready = !self.pending.is_empty();
        if ready != self.signalled {
            self.poller.wake(ready);
            self.signalled = ready;
        }
    }

    pub(super) fn change(&mut self, event: EventExtended) -> Result<(), i32> {
        if event.event.flags & !(BEHAVIOR | ACTIONS) != 0 {
            return Err(libc::ENOTSUP);
        }
        match event.event.filter {
            READ | WRITE => self.change_file(event),
            TIMER | USER => self.change_software(event),
            _ => Err(libc::ENOTSUP),
        }
    }

    fn change_file(&mut self, event: EventExtended) -> Result<(), i32> {
        let key = Key::from_event(event);
        let descriptor = i32::try_from(key.0).map_err(|_| libc::EBADF)?;
        let flags = event.event.flags;
        let adding = flags & ADD != 0 && flags & DELETE == 0;
        let fresh = !self.files.contains_key(&descriptor);
        if fresh {
            if !adding {
                return Err(libc::ENOENT);
            }
            let kind = sources::kind(descriptor)?;
            let duplicate = sources::owned(unsafe { libc::fcntl(descriptor, libc::F_DUPFD_CLOEXEC, 0) })?;
            self.files.insert(
                descriptor,
                FileWatch {
                    descriptor: duplicate,
                    kind,
                    read: None,
                    write: None,
                    resampled: false,
                },
            );
        }
        let poller = self.poller.epoll.as_raw_fd();
        let watch = self.files.get_mut(&descriptor).ok_or(libc::EBADF)?;
        let before = watch.mask();
        let original = *watch.filter(key.1);
        if !adding && flags & (DELETE | ENABLE | DISABLE) == 0 {
            return original.map(|_| ()).ok_or(libc::ENOENT);
        }
        let updated = if adding {
            Some(FileFilter {
                record: Record::new(event),
                observed: None,
                socket_error: 0,
            })
        } else {
            let mut filter = original.ok_or(libc::ENOENT)?;
            let was_enabled = filter.record.enabled;
            filter.record.toggle(flags);
            // An already-enabled edge must not be replayed by another EV_ENABLE.
            if flags & DELETE == 0 && filter.record.enabled == was_enabled {
                return Ok(());
            }
            filter.record.pending = false;
            filter.observed = None;
            (flags & DELETE == 0).then_some(filter)
        };
        *watch.filter(key.1) = updated;
        if let Err(error) = watch.update(poller, key.0 + 1, before) {
            *watch.filter(key.1) = original;
            if fresh {
                self.files.remove(&descriptor);
            }
            return Err(error);
        }
        self.pending.retain(|&entry| entry != key);
        if watch.read.is_none() && watch.write.is_none() {
            self.files.remove(&descriptor);
        } else {
            let host = watch.descriptor.as_raw_fd();
            let regular = matches!(watch.kind, FileKind::Regular);
            // New filters can be active on a watch whose epoll mask did not change.
            if regular || (before == watch.mask() && sources::current(host, key.1) != 0) {
                if let Some(filter) = watch.filter(key.1) {
                    filter.record.enqueue(&mut self.pending);
                }
            }
        }
        Ok(())
    }

    fn change_software(&mut self, event: EventExtended) -> Result<(), i32> {
        let Key(identifier, filter) = Key::from_event(event);
        let key = (identifier, filter);
        let flags = event.event.flags;
        if flags & DELETE != 0 {
            return self.remove_software(key).then_some(()).ok_or(libc::ENOENT);
        }
        let epoll = self.poller.epoll.as_raw_fd();
        if flags & ADD != 0 {
            let mut record = Record::new(event);
            let source = if filter == TIMER {
                let (timer, oneshot) =
                    sources::timer(event.event.data, event.event.filter_flags, flags & ONESHOT != 0)?;
                record.event.event.flags |= CLEAR | if oneshot { ONESHOT } else { 0 };
                let descriptor = timer.as_raw_fd();
                if record.enabled {
                    update_watch(epoll, descriptor, TIMER_TOKEN | descriptor as u64, 0, libc::EPOLLIN)?;
                }
                Source::Timer(timer)
            } else {
                let (flags, triggered) = match self.software.get(&key).map(|entry| &entry.source) {
                    Some(Source::User { flags, triggered }) => (*flags, *triggered),
                    _ => (0, false),
                };
                Source::User { flags, triggered }
            };
            self.remove_software(key);
            if let Source::Timer(timer) = &source {
                self.timers.insert(timer.as_raw_fd(), identifier);
            }
            self.software.insert(key, SoftwareFilter { record, source });
        }
        let entry = self.software.get_mut(&key).ok_or(libc::ENOENT)?;
        let was_enabled = entry.record.enabled;
        entry.record.toggle(flags);
        match &mut entry.source {
            Source::Timer(timer) if was_enabled != entry.record.enabled => {
                let descriptor = timer.as_raw_fd();
                let before = if was_enabled { libc::EPOLLIN } else { 0 };
                let after = if entry.record.enabled { libc::EPOLLIN } else { 0 };
                if let Err(error) = update_watch(epoll, descriptor, TIMER_TOKEN | descriptor as u64, before, after) {
                    entry.record.enabled = was_enabled;
                    return Err(error);
                }
            }
            Source::User { flags, triggered } => {
                let input = event.event.filter_flags;
                *flags = sources::merge_user(*flags, input);
                *triggered |= input & sources::USER_TRIGGER != 0;
                if *triggered {
                    entry.record.enqueue(&mut self.pending);
                }
            }
            Source::Timer(_) => {}
        }
        if !entry.record.enabled && entry.record.pending {
            entry.record.pending = false;
            self.pending.retain(|&pending| pending != Key(identifier, filter));
        }
        Ok(())
    }

    fn remove_software(&mut self, key: (u64, i16)) -> bool {
        let Some(entry) = self.software.remove(&key) else {
            return false;
        };
        if let Source::Timer(timer) = entry.source {
            self.timers.remove(&timer.as_raw_fd());
        }
        if entry.record.pending {
            self.pending.retain(|&pending| pending != Key(key.0, key.1));
        }
        true
    }

    pub(super) fn forget_descriptor(&mut self, descriptor: i32) {
        if let Some(watch) = self.files.remove(&descriptor) {
            if watch.mask() != 0 && !matches!(watch.kind, FileKind::Regular) {
                let _ = sources::control(
                    self.poller.epoll.as_raw_fd(),
                    libc::EPOLL_CTL_DEL,
                    watch.descriptor.as_raw_fd(),
                    0,
                    0,
                );
            }
            self.pending.retain(|&Key(identifier, filter)| {
                identifier != descriptor as u64 || (filter != READ && filter != WRITE)
            });
            self.refresh_wake();
        }
    }

    pub(super) fn collect(&mut self, capacity: i32, mut write: impl FnMut(EventExtended)) -> Result<(i32, bool), i32> {
        let mut batch = [libc::epoll_event { events: 0, u64: 0 }; BATCH];
        let count = unsafe { libc::epoll_wait(self.poller.epoll.as_raw_fd(), batch.as_mut_ptr(), BATCH as i32, 0) };
        if count < 0 {
            return Err(host_error());
        }
        for event in &batch[..count as usize] {
            let token = event.u64;
            if token & TIMER_TOKEN != 0 {
                if let Some(identifier) = self.timers.get(&(token as i32)) {
                    if let Some(timer) = self.software.get_mut(&(*identifier, TIMER)) {
                        timer.record.enqueue(&mut self.pending);
                    }
                }
            } else if token != 0 {
                if let Some(watch) = self.files.get_mut(&((token - 1) as i32)) {
                    watch.observe(event.events as i32, &mut self.pending);
                }
            }
        }
        let mut written = 0;
        for _ in 0..self.pending.len() {
            if written == capacity {
                break;
            }
            let Some(key) = self.pending.pop_front() else {
                break;
            };
            if let Some(event) = self.deliver(key) {
                write(event);
                written += 1;
            }
        }
        self.refresh_wake();
        Ok((written, count == BATCH as i32))
    }

    fn deliver(&mut self, key: Key) -> Option<EventExtended> {
        let mut event = match key.1 {
            READ | WRITE => self.deliver_file(key)?,
            _ => self.deliver_software(key)?,
        };
        let flags = event.event.flags;
        if flags & (ONESHOT | DISPATCH) != 0 {
            let mut change = event;
            change.event.flags = if flags & ONESHOT != 0 { DELETE } else { DISABLE };
            let _ = self.change(change);
        }
        event.event.flags &= BEHAVIOR | super::END_OF_FILE;
        Some(event)
    }

    fn deliver_file(&mut self, key: Key) -> Option<EventExtended> {
        let watch = self.files.get_mut(&(key.0 as i32))?;
        let (descriptor, kind) = (watch.descriptor.as_raw_fd(), watch.kind);
        let filter = watch.filter(key.1).as_mut()?;
        filter.record.pending = false;
        if !filter.record.enabled {
            return None;
        }
        let mask = if matches!(kind, FileKind::Regular) {
            sources::condition(key.1) & (libc::EPOLLIN | libc::EPOLLOUT)
        } else {
            sources::current(descriptor, key.1)
        };
        let socket_error = std::mem::take(&mut filter.socket_error);
        if mask == 0 && socket_error == 0 {
            filter.observed = None;
            return None;
        }
        let mut event = filter.record.event;
        let ready = sources::readiness(descriptor, kind, key.1, mask);
        filter.observed = Some(ready);
        event.event.flags |= ready.flags | if socket_error != 0 { super::END_OF_FILE } else { 0 };
        event.event.data = ready.data;
        event.event.filter_flags = socket_error;
        if event.event.flags & (CLEAR | ONESHOT | DISPATCH) == 0 {
            filter.record.enqueue(&mut self.pending);
        }
        Some(event)
    }

    fn deliver_software(&mut self, key: Key) -> Option<EventExtended> {
        let entry = self.software.get_mut(&(key.0, key.1))?;
        let mut event = entry.record.event;
        entry.record.pending = false;
        if !entry.record.enabled {
            return None;
        }
        match &mut entry.source {
            Source::Timer(timer) => {
                event.event.data = sources::counter(timer.as_raw_fd());
                if event.event.data == 0 {
                    return None;
                }
            }
            Source::User { flags, triggered } => {
                event.event.filter_flags = *flags;
                if event.event.flags & CLEAR != 0 {
                    *triggered = false;
                    *flags = 0;
                } else if event.event.flags & (ONESHOT | DISPATCH) == 0 {
                    entry.record.enqueue(&mut self.pending);
                }
            }
        }
        Some(event)
    }
}
