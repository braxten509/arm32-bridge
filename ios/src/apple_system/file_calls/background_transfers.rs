//! Reading and writing files while the game goes on: `aio_read` and the calls around it (`aio.h`).
//!
//! Used by `super::register`. Uses `crate::apple_system::{io, signal_calls}` for Apple's error numbers and signals,
//! and host `pread`, `pwrite` and `fsync`. Android has no such calls of its own.
//!
//! A game hands in a control block and later asks with the same block how it went. A few threads do the work, begun
//! in the order it was asked for. An `aio_fsync` waits for what was asked for before it on the same file.
//!
//! Main parts, in order: Apple's numbers and layouts, the list of requests, `register`, the C entry points, then the
//! threads' work.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::apple_system::{host_errno, io, set_host_errno, signal_calls};
use crate::loader::symbols::Registry;

const APPLE_OPEN_SYNC: i32 = 0x80;
const APPLE_OPEN_DATA_SYNC: i32 = 0x40_0000;

const LIST_NOTHING: i32 = 0;
const LIST_READ: i32 = 1;
const LIST_WRITE: i32 = 2;
const LIST_GO_ON: i32 = 1;
const LIST_WAIT: i32 = 2;
/// `AIO_LISTIO_MAX`.
const LIST_LONGEST: i32 = 16;

const CANCEL_ALL_DONE: i32 = 1;
const CANCEL_CANCELED: i32 = 2;
const CANCEL_NOT_CANCELED: i32 = 4;

const NOTIFY_BY_SIGNAL: i32 = 1;

/// How many transfers run at the same time.
const MOST_THREADS: usize = 4;

/// Apple's `struct sigevent`.
#[repr(C)]
#[derive(Clone, Copy)]
struct SignalEvent {
    notify: i32,
    signal: i32,
    value: usize,
    function: usize,
    attributes: usize,
}

/// Apple's `struct aiocb`.
#[repr(C)]
struct ControlBlock {
    descriptor: i32,
    offset: i64,
    buffer: usize,
    length: usize,
    priority: i32,
    event: SignalEvent,
    list_operation: i32,
}

const _: () = assert!(std::mem::size_of::<ControlBlock>() == 80);

#[derive(Clone, Copy, PartialEq)]
enum Operation {
    Read,
    Write,
    Sync,
}

#[derive(Clone, Copy, PartialEq)]
enum Progress {
    Waiting,
    Running,
    /// The call's answer and its error number, in the host's numbering.
    Done(isize, i32),
}

struct Request {
    operation: Operation,
    descriptor: i32,
    offset: i64,
    buffer: usize,
    length: usize,
    /// The signal to send when it is done, or 0.
    signal: i32,
    progress: Progress,
    /// The place in the order requests were made.
    turn: u64,
    list: Option<Arc<ListEnd>>,
}

/// A `lio_listio` that goes on without waiting: its signal comes once the last request is dropped.
struct ListEnd {
    signal: i32,
}

impl Drop for ListEnd {
    fn drop(&mut self) {
        send_signal(self.signal);
    }
}

#[derive(Default)]
struct Requests {
    /// By the address of the game's control block.
    all: HashMap<usize, Request>,
    turns: u64,
    threads: usize,
    idle: usize,
}

static REQUESTS: Mutex<Option<Requests>> = Mutex::new(None);
/// A request was added or one ended.
static CHANGED: Condvar = Condvar::new();
/// Whether the game ever asked for a transfer, so closing a file costs nothing in the others.
static USED: AtomicBool = AtomicBool::new(false);

type Guard = MutexGuard<'static, Option<Requests>>;

pub(super) fn register(registry: &mut Registry) {
    registry.function("aio_read", read_later as usize);
    registry.function("aio_write", write_later as usize);
    registry.function("aio_fsync", sync_later as usize);
    registry.function("aio_error", error_of as usize);
    registry.function("aio_return", take_answer as usize);
    registry.function("aio_suspend", wait_for_any as usize);
    registry.function("aio_cancel", cancel as usize);
    registry.function("lio_listio", start_list as usize);
}

unsafe extern "C" fn read_later(block: *const ControlBlock) -> i32 {
    answer(add(block, Operation::Read, None))
}

unsafe extern "C" fn write_later(block: *const ControlBlock) -> i32 {
    answer(add(block, Operation::Write, None))
}

unsafe extern "C" fn sync_later(kind: i32, block: *const ControlBlock) -> i32 {
    if kind != APPLE_OPEN_SYNC && kind != APPLE_OPEN_DATA_SYNC {
        return answer(Err(libc::EINVAL));
    }
    answer(add(block, Operation::Sync, None))
}

/// The error number of a request in Apple's numbering, 0 when it went well.
extern "C" fn error_of(block: usize) -> i32 {
    let mut guard = lock();
    match requests(&mut guard).all.get(&block).map(|request| request.progress) {
        Some(Progress::Done(_, error)) => io::apple_errno(error),
        Some(_) => io::apple_errno(libc::EINPROGRESS),
        None => answer(Err(libc::EINVAL)),
    }
}

/// What the finished call returned; the request is forgotten with that.
extern "C" fn take_answer(block: usize) -> isize {
    let mut guard = lock();
    let all = &mut requests(&mut guard).all;
    let Some(Progress::Done(result, error)) = all.get(&block).map(|request| request.progress) else {
        set_host_errno(libc::EINVAL);
        return -1;
    };
    all.remove(&block);
    if error != 0 {
        set_host_errno(error);
    }
    result
}

/// Waits until one of the requests is done, or the time is up.
unsafe extern "C" fn wait_for_any(blocks: *const usize, count: i32, timeout: *const libc::timespec) -> i32 {
    if blocks.is_null() || !(1..=LIST_LONGEST).contains(&count) {
        return answer(Err(libc::EINVAL));
    }
    let blocks = std::slice::from_raw_parts(blocks, count as usize);
    let end = timeout
        .as_ref()
        .map(|time| Instant::now() + Duration::new(time.tv_sec.max(0) as u64, time.tv_nsec.max(0) as u32));
    let mut guard = lock();
    loop {
        let all = &requests(&mut guard).all;
        let mut asked = blocks.iter().filter(|block| **block != 0);
        // A block nobody handed in counts as done: there is nothing to wait for.
        if asked.any(|block| !all.get(block).is_some_and(is_unfinished)) || blocks.iter().all(|block| *block == 0) {
            return 0;
        }
        let Some(end) = end else {
            guard = CHANGED.wait(guard).unwrap();
            continue;
        };
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return answer(Err(libc::EAGAIN));
        }
        guard = CHANGED.wait_timeout(guard, left).unwrap().0;
    }
}

/// Takes back requests nobody has begun: one, or all of a file.
extern "C" fn cancel(descriptor: i32, block: usize) -> i32 {
    if unsafe { libc::fcntl(descriptor, libc::F_GETFD) } < 0 {
        return -1;
    }
    if block != 0 {
        let mut guard = lock();
        let asked = requests(&mut guard).all.get(&block);
        if asked.is_none_or(|request| request.descriptor != descriptor) {
            return answer(Err(libc::EINVAL));
        }
    }
    match take_back(descriptor, block) {
        (_, true) => CANCEL_NOT_CANCELED,
        (true, _) => CANCEL_CANCELED,
        _ => CANCEL_ALL_DONE,
    }
}

/// Before a file closes: drops the requests nobody has begun and waits for the others.
///
/// Its number may name another file right after, which a late request would write into.
pub(crate) fn finish_before_close(descriptor: i32) {
    if !USED.load(Ordering::Acquire) {
        return;
    }
    take_back(descriptor, 0);
    let mut guard = lock();
    let uses = |request: &Request| request.descriptor == descriptor && is_unfinished(request);
    while requests(&mut guard).all.values().any(uses) {
        guard = CHANGED.wait(guard).unwrap();
    }
}

/// Cancels waiting requests of a file, or one of them; says whether it did, and whether one was already running.
fn take_back(descriptor: i32, block: usize) -> (bool, bool) {
    let mut taken_back = Vec::new();
    let mut running = false;
    {
        let mut guard = lock();
        let wanted = requests(&mut guard)
            .all
            .iter_mut()
            .filter(|(address, request)| request.descriptor == descriptor && (block == 0 || **address == block));
        for (_, request) in wanted {
            match request.progress {
                Progress::Waiting => {
                    request.progress = Progress::Done(-1, libc::ECANCELED);
                    taken_back.push((request.signal, request.list.take()));
                }
                Progress::Running => running = true,
                Progress::Done(..) => {}
            }
        }
    }
    CHANGED.notify_all();
    let canceled = !taken_back.is_empty();
    for (signal, list) in taken_back {
        send_signal(signal);
        drop(list);
    }
    (canceled, running)
}

/// Starts several requests at once, and waits for all of them when asked to.
unsafe extern "C" fn start_list(
    mode: i32,
    blocks: *const *const ControlBlock,
    count: i32,
    event: *const SignalEvent,
) -> i32 {
    if blocks.is_null() || !(1..=LIST_LONGEST).contains(&count) || !(LIST_GO_ON..=LIST_WAIT).contains(&mode) {
        return answer(Err(libc::EINVAL));
    }
    let blocks = std::slice::from_raw_parts(blocks, count as usize);
    let signal = if mode == LIST_WAIT {
        0
    } else {
        event.as_ref().map_or(0, signal_of)
    };
    let list = Arc::new(ListEnd { signal });
    let mut failure = None;
    for &block in blocks {
        let Some(asked) = block.as_ref() else {
            continue;
        };
        let started = match asked.list_operation {
            LIST_NOTHING => continue,
            LIST_READ => add(block, Operation::Read, Some(list.clone())),
            LIST_WRITE => add(block, Operation::Write, Some(list.clone())),
            _ => Err(libc::EINVAL),
        };
        failure = started.err().or(failure);
    }
    drop(list);
    if mode == LIST_WAIT {
        let mut guard = lock();
        while blocks.iter().any(|block| {
            requests(&mut guard)
                .all
                .get(&(*block as usize))
                .is_some_and(is_unfinished)
        }) {
            guard = CHANGED.wait(guard).unwrap();
        }
        let all = &requests(&mut guard).all;
        let failed = |block: &*const ControlBlock| {
            let progress = all.get(&(*block as usize)).map(|request| request.progress);
            matches!(progress, Some(Progress::Done(_, error)) if error != 0)
        };
        if blocks.iter().any(failed) {
            failure = failure.or(Some(libc::EIO));
        }
    }
    answer(failure.map_or(Ok(()), Err))
}

/// Puts a request on the list and sees to a thread for it, or says why not (a host error number).
unsafe fn add(block: *const ControlBlock, operation: Operation, list: Option<Arc<ListEnd>>) -> Result<(), i32> {
    let asked = block.as_ref().ok_or(libc::EINVAL)?;
    if operation != Operation::Sync
        && (asked.buffer == 0 || asked.offset < 0 || asked.length > i32::MAX as usize || asked.priority != 0)
    {
        return Err(libc::EINVAL);
    }
    let access = libc::fcntl(asked.descriptor, libc::F_GETFL);
    let refused = match operation {
        Operation::Read => libc::O_WRONLY,
        _ => libc::O_RDONLY,
    };
    if access < 0 || access & libc::O_ACCMODE == refused {
        return Err(libc::EBADF);
    }
    USED.store(true, Ordering::Release);
    let mut guard = lock();
    let requests = requests(&mut guard);
    if requests.all.get(&(block as usize)).is_some_and(is_unfinished) {
        return Err(libc::EAGAIN);
    }
    if requests.idle == 0 && requests.threads < MOST_THREADS {
        let started = std::thread::Builder::new().name("file transfers".into()).spawn(work);
        if started.is_ok() {
            requests.threads += 1;
        } else if requests.threads == 0 {
            return Err(libc::EAGAIN);
        }
    }
    requests.turns += 1;
    let request = Request {
        operation,
        descriptor: asked.descriptor,
        offset: asked.offset,
        buffer: asked.buffer,
        length: asked.length,
        signal: signal_of(&asked.event),
        progress: Progress::Waiting,
        turn: requests.turns,
        list,
    };
    requests.all.insert(block as usize, request);
    drop(guard);
    CHANGED.notify_all();
    Ok(())
}

/// One thread's life: it takes the request that waited longest, does it, and looks for the next.
fn work() {
    let mut guard = lock();
    loop {
        let Some(block) = next_request(requests(&mut guard)) else {
            requests(&mut guard).idle += 1;
            guard = CHANGED.wait(guard).unwrap();
            requests(&mut guard).idle -= 1;
            continue;
        };
        let Some(request) = requests(&mut guard).all.get_mut(&block) else {
            continue;
        };
        request.progress = Progress::Running;
        let (operation, descriptor, offset) = (request.operation, request.descriptor, request.offset);
        let (buffer, length) = (request.buffer as *mut libc::c_void, request.length);
        drop(guard);
        let (result, error) = transfer(operation, descriptor, buffer, length, offset);
        guard = lock();
        let end = requests(&mut guard).all.get_mut(&block).map(|request| {
            request.progress = Progress::Done(result, error);
            (request.signal, request.list.take())
        });
        drop(guard);
        CHANGED.notify_all();
        if let Some((signal, list)) = end {
            send_signal(signal);
            drop(list);
        }
        guard = lock();
    }
}

fn transfer(
    operation: Operation,
    descriptor: i32,
    buffer: *mut libc::c_void,
    length: usize,
    offset: i64,
) -> (isize, i32) {
    loop {
        let result = unsafe {
            match operation {
                Operation::Read => libc::pread(descriptor, buffer, length, offset as libc::off_t),
                Operation::Write => libc::pwrite(descriptor, buffer, length, offset as libc::off_t),
                Operation::Sync => libc::fsync(descriptor) as isize,
            }
        };
        let error = if result < 0 { unsafe { *host_errno() } } else { 0 };
        if error != libc::EINTR {
            return (result, error);
        }
    }
}

/// The waiting request asked for first, leaving out a sync whose file still has earlier work.
fn next_request(requests: &Requests) -> Option<usize> {
    let may_begin = |request: &Request| {
        request.operation != Operation::Sync
            || !requests.all.values().any(|other| {
                is_unfinished(other) && other.descriptor == request.descriptor && other.turn < request.turn
            })
    };
    requests
        .all
        .iter()
        .filter(|(_, request)| request.progress == Progress::Waiting && may_begin(request))
        .min_by_key(|(_, request)| request.turn)
        .map(|(block, _)| *block)
}

fn is_unfinished(request: &Request) -> bool {
    !matches!(request.progress, Progress::Done(..))
}

fn signal_of(event: &SignalEvent) -> i32 {
    if event.notify == NOTIFY_BY_SIGNAL {
        event.signal
    } else {
        0
    }
}

fn send_signal(signal: i32) {
    if signal != 0 {
        signal_calls::kill(unsafe { libc::getpid() }, signal);
    }
}

fn lock() -> Guard {
    REQUESTS.lock().unwrap()
}

fn requests(guard: &mut Guard) -> &mut Requests {
    guard.get_or_insert_with(Default::default)
}

/// 0, or -1 with the error number set.
fn answer(result: Result<(), i32>) -> i32 {
    match result {
        Ok(()) => 0,
        Err(error) => {
            set_host_errno(error);
            -1
        }
    }
}
