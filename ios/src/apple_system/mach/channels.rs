//! `dispatch_io` channels and `dispatch_read`/`dispatch_write`: creation, settings, closing and clean-up.
//!
//! Used by games, and by `crate::apple_system::timers` for `dispatch_suspend`/`resume` on a channel.
//! Uses `super::channel_transfers` for the reading and writing, `super::object_classes` for the
//! channel objects, `super::queues` for handlers, and `apple_system::io` for Darwin errors and `open`.
//!
//! A channel has one lane for reads and one for writes; each runs its operations in order. The
//! cleanup handler runs once, after the channel is closed or released and both lanes are empty.
//!
//! Main parts, in order: constants, `Channel` and its state, `register`, the functions other modules
//! use, the C entry points, then the descriptor helpers.

use super::blocks::{block_copy, block_release, BlockHeader};
use super::channel_transfers::{self, Direction, Meeting, Operation, Reply, Step};
use super::object_classes::{self, ObjectKind};
use super::{data_objects, queue_functions, queue_records, queues};
use crate::apple::shared::counted;
use crate::apple_system::{io, source_monitors};
use crate::loader::symbols::Registry;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

const DISPATCH_IO_STREAM: usize = 0;
const DISPATCH_IO_RANDOM: usize = 1;
/// `dispatch_io_close` flag: interrupt the operations still going.
const DISPATCH_IO_STOP: usize = 1;
/// `dispatch_io_set_interval` flag: report at every interval, even with nothing new.
const DISPATCH_IO_STRICT_INTERVAL: usize = 1;
/// Darwin `O_CREAT | O_TRUNC | O_EXCL`: what only the first opening of a file may do.
const FIRST_OPENING_FLAGS: i32 = 0x200 | 0x400 | 0x800;
/// Bytes gathered before a read handler hears of them, unless the game sets a low-water mark.
const DEFAULT_LOW_WATER: usize = 16 * 1024;

/// How much a channel's handlers hear at a time.
#[derive(Clone, Copy)]
pub(super) struct Marks {
    pub low: usize,
    pub high: usize,
    /// Nanoseconds between partial reports (0: none).
    pub interval: u64,
    pub strict: bool,
}

pub(super) struct Channel {
    pub random: bool,
    pub state: Mutex<ChannelState>,
    /// Signalled on resume and stop.
    pub wake: Condvar,
}

pub(super) struct ChannelState {
    /// -1 until a path channel is opened by its first operation.
    pub descriptor: i32,
    /// The path, Darwin open flags and mode of a channel made from a path.
    pub path: Option<(Vec<u8>, i32, u16)>,
    /// Where a random-access channel's offsets start.
    pub base_offset: i64,
    /// The Darwin error that makes every operation fail.
    pub error: i32,
    pub marks: Marks,
    /// Reads, then writes.
    pub lanes: [Lane; 2],
    pub suspended: u32,
    closed: bool,
    pub stopped: bool,
    /// The last reference was dropped.
    released: bool,
    /// (queue the game named, serial queue targeting it) for handlers on concurrent queues.
    ordered: Vec<(usize, usize)>,
    /// (queue, cleanup block) until it has been sent.
    cleanup: Option<(usize, usize)>,
    finished: bool,
    /// Wakes a lane waiting for its descriptor when the channel stops.
    pub stop_event: i32,
}

#[derive(Default)]
pub(super) struct Lane {
    pub waiting: VecDeque<Step>,
    pub running: bool,
}

static CHANNELS: Mutex<Option<HashMap<usize, Arc<Channel>>>> = Mutex::new(None);
/// Descriptors made non-blocking while channels use them: (users, flags to put back).
static DESCRIPTOR_USERS: Mutex<Option<HashMap<i32, (usize, i32)>>> = Mutex::new(None);

/// Registers `dispatch_io_*`, `dispatch_read` and `dispatch_write`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("dispatch_io_create", io_create as usize);
    registry.function("dispatch_io_create_with_path", io_create_with_path as usize);
    registry.function("dispatch_io_create_with_io", io_create_with_io as usize);
    registry.function("dispatch_io_read", io_read as usize);
    registry.function("dispatch_io_write", io_write as usize);
    registry.function("dispatch_io_barrier", io_barrier as usize);
    registry.function("dispatch_io_get_descriptor", io_descriptor as usize);
    registry.function("dispatch_io_close", io_close as usize);
    registry.function("dispatch_io_set_interval", io_set_interval as usize);
    registry.function("dispatch_io_set_low_water", io_set_low_water as usize);
    registry.function("dispatch_io_set_high_water", io_set_high_water as usize);
    registry.function("dispatch_read", read_once as usize);
    registry.function("dispatch_write", write_once as usize);
}

/// `dispatch_suspend` on a channel. False: not a channel.
pub(crate) fn suspend_channel(object: usize) -> bool {
    let Some(channel) = channel_of(object) else {
        return false;
    };
    channel.state.lock().unwrap().suspended += 1;
    true
}

/// `dispatch_resume` on a channel. False: not a channel.
pub(crate) fn resume_channel(object: usize) -> bool {
    let Some(channel) = channel_of(object) else {
        return false;
    };
    let mut state = channel.state.lock().unwrap();
    state.suspended = state.suspended.saturating_sub(1);
    channel.wake.notify_all();
    true
}

/// Sends the cleanup handler and lets go of the descriptor once nothing can use it any more.
pub(super) fn finish_if_done(channel: &Channel) {
    let (cleanup, descriptor, owned, event, error, ordered) = {
        let mut state = channel.state.lock().unwrap();
        let busy = state.lanes.iter().any(|lane| lane.running || !lane.waiting.is_empty());
        if state.finished || busy || !(state.closed || state.released) {
            return;
        }
        state.finished = true;
        state.closed = true;
        (
            state.cleanup.take(),
            std::mem::replace(&mut state.descriptor, -1),
            state.path.is_some(),
            std::mem::replace(&mut state.stop_event, -1),
            state.error,
            std::mem::take(&mut state.ordered),
        )
    };
    for (_, queue) in ordered {
        counted::release(queue);
    }
    if event >= 0 {
        unsafe { libc::close(event) };
    }
    if descriptor >= 0 {
        give_back(descriptor);
        // A descriptor the game passed in stays the game's; one opened from a path is ours.
        if owned {
            unsafe { libc::close(descriptor) };
        }
    }
    let Some((queue, block)) = cleanup else { return };
    if block != 0 {
        queue_functions::send_function(
            queue,
            Box::into_raw(Box::new((block, error))) as usize,
            run_cleanup as usize,
        );
    }
    counted::release(queue);
}

/// Makes a descriptor non-blocking for as long as a channel uses it, as libdispatch does.
pub(super) fn borrow(descriptor: i32) {
    let mut users = DESCRIPTOR_USERS.lock().unwrap();
    let users = users.get_or_insert_with(Default::default);
    let entry = users.entry(descriptor).or_insert_with(|| {
        let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFL) };
        if flags >= 0 {
            unsafe { libc::fcntl(descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK) };
        }
        (0, flags)
    });
    entry.0 += 1;
}

extern "C" fn run_cleanup(context: usize) {
    let (block, error) = *unsafe { Box::from_raw(context as *mut (usize, i32)) };
    let invoke: extern "C" fn(usize, i32) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    invoke(block, error);
    block_release(block as *mut BlockHeader);
}

fn give_back(descriptor: i32) {
    let mut users = DESCRIPTOR_USERS.lock().unwrap();
    let Some(users) = users.as_mut() else { return };
    let Some(entry) = users.get_mut(&descriptor) else {
        return;
    };
    entry.0 -= 1;
    if entry.0 == 0 {
        if entry.1 >= 0 {
            unsafe { libc::fcntl(descriptor, libc::F_SETFL, entry.1) };
        }
        users.remove(&descriptor);
    }
}

fn channel_of(object: usize) -> Option<Arc<Channel>> {
    CHANNELS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|channels| channels.get(&object).cloned())
}

/// What `fstat` says is wrong with using `descriptor` for this kind of channel, and where it stands.
fn check_descriptor(descriptor: i32, random: bool) -> (i32, i64) {
    let mut status: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(descriptor, &mut status) } != 0 {
        return (io::apple_errno(libc::EBADF), 0);
    }
    let kind = status.st_mode & libc::S_IFMT;
    if kind == libc::S_IFDIR {
        return (io::apple_errno(libc::EISDIR), 0);
    }
    if !random {
        return (0, 0);
    }
    if kind == libc::S_IFIFO || kind == libc::S_IFSOCK {
        return (io::apple_errno(libc::ESPIPE), 0);
    }
    (0, unsafe { libc::lseek(descriptor, 0, libc::SEEK_CUR) }.max(0))
}

/// Makes a channel object; `cleanup` is the game's block (0: none).
fn new_channel(
    random: bool,
    descriptor: i32,
    path: Option<(Vec<u8>, i32, u16)>,
    error: i32,
    queue: usize,
    cleanup: usize,
) -> usize {
    let (error, base_offset) = if error == 0 && path.is_none() {
        let checked = check_descriptor(descriptor, random);
        if checked.0 == 0 {
            borrow(descriptor);
        }
        checked
    } else {
        (error, 0)
    };
    let queue = if queue == 0 {
        queue_records::dispatch_get_global_queue(0, 0)
    } else {
        queue
    };
    counted::retain(queue);
    let channel = Arc::new(Channel {
        random,
        state: Mutex::new(ChannelState {
            descriptor: if error == 0 && path.is_none() { descriptor } else { -1 },
            path,
            base_offset,
            error,
            marks: Marks {
                low: DEFAULT_LOW_WATER,
                high: usize::MAX,
                interval: 0,
                strict: false,
            },
            lanes: Default::default(),
            suspended: 0,
            closed: false,
            stopped: false,
            released: false,
            ordered: Vec::new(),
            cleanup: Some((queue, block_copy(cleanup as *mut BlockHeader) as usize)),
            finished: false,
            stop_event: source_monitors::new_event(),
        }),
        wake: Condvar::new(),
    });
    let object = object_classes::new_object(ObjectKind::Channel);
    CHANNELS
        .lock()
        .unwrap()
        .get_or_insert_with(Default::default)
        .insert(object, channel);
    counted::track(object, last_release);
    object
}

/// Operations hold a reference, so at the last one the lanes are empty.
fn last_release(object: usize) {
    let removed = CHANNELS
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|channels| channels.remove(&object));
    if let Some(channel) = removed {
        channel.state.lock().unwrap().released = true;
        finish_if_done(&channel);
    }
}

extern "C" fn io_create(kind: usize, descriptor: i32, queue: usize, cleanup: usize) -> usize {
    if kind != DISPATCH_IO_STREAM && kind != DISPATCH_IO_RANDOM {
        return 0;
    }
    new_channel(kind == DISPATCH_IO_RANDOM, descriptor, None, 0, queue, cleanup)
}

/// The path must be absolute; the file is opened by the first operation.
extern "C" fn io_create_with_path(
    kind: usize,
    path: *const libc::c_char,
    flags: i32,
    mode: u16,
    queue: usize,
    cleanup: usize,
) -> usize {
    if (kind != DISPATCH_IO_STREAM && kind != DISPATCH_IO_RANDOM) || path.is_null() {
        return 0;
    }
    let path = unsafe { std::ffi::CStr::from_ptr(path) }.to_bytes_with_nul().to_vec();
    if path.first() != Some(&b'/') {
        return 0;
    }
    new_channel(
        kind == DISPATCH_IO_RANDOM,
        -1,
        Some((path, flags, mode)),
        0,
        queue,
        cleanup,
    )
}

/// A second channel on the same file; one made from a closed channel only reports `ECANCELED`.
extern "C" fn io_create_with_io(kind: usize, other: usize, queue: usize, cleanup: usize) -> usize {
    if kind != DISPATCH_IO_STREAM && kind != DISPATCH_IO_RANDOM {
        return 0;
    }
    let Some(other) = channel_of(other) else { return 0 };
    let (descriptor, mut path, error) = {
        let state = other.state.lock().unwrap();
        let error = if state.closed {
            io::apple_errno(libc::ECANCELED)
        } else {
            state.error
        };
        (state.descriptor, state.path.clone(), error)
    };
    // The file is open already: opening it again must not create or empty it.
    if let Some((_, flags, _)) = path.as_mut().filter(|_| descriptor >= 0) {
        *flags &= !FIRST_OPENING_FLAGS;
    }
    new_channel(kind == DISPATCH_IO_RANDOM, descriptor, path, error, queue, cleanup)
}

/// Queues an operation on a channel, or answers it at once if the channel can do nothing.
fn submit(object: usize, channel: &Arc<Channel>, mut operation: Operation) {
    counted::retain(object);
    operation.channel_object = object;
    // Progress reports must arrive in order, which a concurrent queue would not promise.
    if operation.reports_progress() && !queues::is_serial(operation.queue) {
        let ordered = ordered_queue(channel, operation.queue);
        counted::release(std::mem::replace(&mut operation.queue, ordered));
    }
    let lane = operation.direction as usize;
    let mut state = channel.state.lock().unwrap();
    let refused = if state.closed {
        io::apple_errno(libc::ECANCELED)
    } else {
        state.error
    };
    if refused != 0 {
        drop(state);
        return channel_transfers::refuse(operation, refused);
    }
    state.lanes[lane].waiting.push_back(Step::Run(operation));
    let start = !std::mem::replace(&mut state.lanes[lane].running, true);
    drop(state);
    if start {
        channel_transfers::start(channel.clone(), lane);
    }
}

/// The channel's serial queue in front of `target`, with a reference for the caller.
fn ordered_queue(channel: &Channel, target: usize) -> usize {
    let find = |state: &ChannelState| {
        state
            .ordered
            .iter()
            .find(|(other, _)| *other == target)
            .map(|&(_, queue)| queue)
    };
    if let Some(queue) = find(&channel.state.lock().unwrap()) {
        return counted::retain(queue);
    }
    // Made outside the lock: a new queue takes the runtime's lock.
    let made = queue_records::dispatch_queue_create(0, 0);
    queues::dispatch_set_target_queue(made, target);
    let mut state = channel.state.lock().unwrap();
    let queue = find(&state).unwrap_or_else(|| {
        state.ordered.push((target, made));
        made
    });
    counted::retain(queue)
}

extern "C" fn io_read(object: usize, offset: i64, length: usize, queue: usize, handler: usize) {
    let Some(channel) = channel_of(object) else {
        crate::log!("dispatch_io_read: not a channel");
        return;
    };
    let reply = Reply::Progress(block_copy(handler as *mut BlockHeader) as usize);
    let operation = Operation::new(Direction::Read, offset, length, data_objects::empty(), queue, reply);
    submit(object, &channel, operation);
}

extern "C" fn io_write(object: usize, offset: i64, data: usize, queue: usize, handler: usize) {
    let Some(channel) = channel_of(object) else {
        crate::log!("dispatch_io_write: not a channel");
        return;
    };
    let reply = Reply::Progress(block_copy(handler as *mut BlockHeader) as usize);
    let data = data_objects::concatenate(data, data_objects::empty());
    let length = channel_transfers::size_of(data);
    let operation = Operation::new(Direction::Write, offset, length, data, queue, reply);
    submit(object, &channel, operation);
}

/// Runs a block alone: after all that was asked for before it, and before all that comes later.
extern "C" fn io_barrier(object: usize, block: usize) {
    let Some(channel) = channel_of(object) else {
        crate::log!("dispatch_io_barrier: not a channel");
        return;
    };
    counted::retain(object);
    let meeting = Arc::new(Meeting::new(block_copy(block as *mut BlockHeader) as usize, object));
    let mut state = channel.state.lock().unwrap();
    let idle: Vec<usize> = (0..state.lanes.len())
        .filter(|&lane| {
            state.lanes[lane].waiting.push_back(Step::Meet(meeting.clone()));
            !std::mem::replace(&mut state.lanes[lane].running, true)
        })
        .collect();
    drop(state);
    for lane in idle {
        channel_transfers::start(channel.clone(), lane);
    }
}

/// The file a channel works on, or -1 when it is closed; one named by a path is opened for it.
extern "C" fn io_descriptor(object: usize) -> i32 {
    let Some(channel) = channel_of(object) else { return -1 };
    let mut state = channel.state.lock().unwrap();
    if state.closed {
        return -1;
    }
    channel_transfers::descriptor_of(&mut state, channel.random).unwrap_or(-1)
}

/// Runs one operation on a channel of its own, closed behind it.
fn once(descriptor: i32, operation: Operation) {
    let object = new_channel(false, descriptor, None, 0, 0, 0);
    let Some(channel) = channel_of(object) else { return };
    submit(object, &channel, operation);
    io_close(object, 0);
    counted::release(object);
}

extern "C" fn read_once(descriptor: i32, length: usize, queue: usize, handler: usize) {
    let reply = Reply::Once(block_copy(handler as *mut BlockHeader) as usize);
    let operation = Operation::new(Direction::Read, 0, length, data_objects::empty(), queue, reply);
    once(descriptor, operation);
}

extern "C" fn write_once(descriptor: i32, data: usize, queue: usize, handler: usize) {
    let reply = Reply::Once(block_copy(handler as *mut BlockHeader) as usize);
    let data = data_objects::concatenate(data, data_objects::empty());
    let length = channel_transfers::size_of(data);
    let operation = Operation::new(Direction::Write, 0, length, data, queue, reply);
    once(descriptor, operation);
}

/// No new operations are taken; with `DISPATCH_IO_STOP` the running ones end with `ECANCELED` too.
extern "C" fn io_close(object: usize, flags: usize) {
    let Some(channel) = channel_of(object) else { return };
    {
        let mut state = channel.state.lock().unwrap();
        state.closed = true;
        if flags & DISPATCH_IO_STOP != 0 && !state.finished {
            state.stopped = true;
            source_monitors::signal_event(state.stop_event);
            channel.wake.notify_all();
        }
    }
    finish_if_done(&channel);
}

fn change_marks(object: usize, change: impl FnOnce(&mut Marks)) {
    if let Some(channel) = channel_of(object) {
        change(&mut channel.state.lock().unwrap().marks);
    }
}

extern "C" fn io_set_interval(object: usize, interval: u64, flags: usize) {
    change_marks(object, |marks| {
        marks.interval = interval;
        marks.strict = flags & DISPATCH_IO_STRICT_INTERVAL != 0;
    });
}

extern "C" fn io_set_low_water(object: usize, low: usize) {
    change_marks(object, |marks| {
        marks.low = low;
        marks.high = marks.high.max(low);
    });
}

extern "C" fn io_set_high_water(object: usize, high: usize) {
    change_marks(object, |marks| {
        marks.high = high.max(1);
        marks.low = marks.low.min(marks.high);
    });
}
