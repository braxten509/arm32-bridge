//! The reading and writing behind `dispatch_io`, `dispatch_read` and `dispatch_write`.
//!
//! Each channel lane runs on a worker thread and reports to the game's handler on the queue the game
//! named (through a serial queue of the channel's when that one is concurrent). Used by
//! `super::channels`. Uses `super::{data_objects, queue_functions, queue_records, queues}` and `io`.
//!
//! Main parts, in order: constants, `Operation` and its parts, `Step` and `Meeting`, `start` and `refuse`, the read and
//! write loops, waiting, and delivery to the handler.

use super::blocks::{block_release, call_block, BlockHeader};
use super::channels::{self, Channel, ChannelState, Marks};
use super::dispatch::WORKERS;
use super::kernel::now_nanos;
use super::{data_objects, queue_functions, queue_records, queues};
use crate::apple::shared::counted;
use crate::apple_system::io;
use crate::apple_system::source_monitors::{wait_for_descriptor, Ready};
use std::sync::{Arc, Barrier, Mutex};

/// Most bytes moved by one system call.
const CHUNK_BYTES: usize = 256 * 1024;
const NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;
/// Darwin `O_NONBLOCK`, so that opening a pipe never waits for its other end.
const APPLE_OPEN_NONBLOCK: i32 = 0x4;

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Read,
    Write,
}

/// The game's handler: called with progress (`dispatch_io`) or once at the end.
#[derive(Clone, Copy)]
pub(super) enum Reply {
    Progress(usize),
    Once(usize),
}

pub(super) struct Operation {
    pub direction: Direction,
    offset: i64,
    length: usize,
    /// Held: what is to be written; unused for reads.
    data: usize,
    /// The queue the handler runs on; held.
    pub queue: usize,
    reply: Reply,
    /// The channel, held until the operation is over.
    pub channel_object: usize,
}

impl Operation {
    /// `data` comes with a reference the operation now owns.
    pub(super) fn new(
        direction: Direction,
        offset: i64,
        length: usize,
        data: usize,
        queue: usize,
        reply: Reply,
    ) -> Operation {
        let queue = if queue == 0 {
            queue_records::dispatch_get_global_queue(0, 0)
        } else {
            queue
        };
        counted::retain(queue);
        Operation {
            direction,
            offset,
            length,
            data,
            queue,
            reply,
            channel_object: 0,
        }
    }

    /// Whether the handler is called more than once (`dispatch_io`).
    pub(super) fn reports_progress(&self) -> bool {
        matches!(self.reply, Reply::Progress(_))
    }
}

/// What a lane has to do next.
pub(super) enum Step {
    Run(Operation),
    /// Waits for the other lane, to run a block while neither moves anything.
    Meet(Arc<Meeting>),
}

/// Where the two lanes of a channel meet.
pub(super) struct Meeting {
    /// The game's block, held, until it ran.
    block: Mutex<Option<usize>>,
    arrived: Barrier,
    /// The channel, held until the block ran.
    channel_object: usize,
}

impl Meeting {
    pub(super) fn new(block: usize, channel_object: usize) -> Meeting {
        Meeting {
            block: Mutex::new(Some(block)),
            arrived: Barrier::new(2),
            channel_object,
        }
    }

    /// The first to take the block runs it; the other goes on only after that.
    fn arrive(&self) {
        self.arrived.wait();
        let mut waiting = self.block.lock().unwrap();
        let Some(block) = waiting.take() else { return };
        if block != 0 {
            unsafe { call_block(block) };
            block_release(block as *mut BlockHeader);
        }
        drop(waiting);
        counted::release(self.channel_object);
    }
}

/// The number of bytes in a data object.
pub(super) fn size_of(data: usize) -> usize {
    data_objects::contiguous(data).1
}

/// Runs a lane's operations until it is empty.
pub(super) fn start(channel: Arc<Channel>, lane: usize) {
    WORKERS.run(Box::new(move || loop {
        let operation = {
            let mut state = channel.state.lock().unwrap();
            let next = state.lanes[lane].waiting.pop_front();
            if next.is_none() {
                state.lanes[lane].running = false;
            }
            next
        };
        match operation {
            None => return channels::finish_if_done(&channel),
            Some(Step::Run(operation)) => perform(&channel, operation),
            Some(Step::Meet(meeting)) => meeting.arrive(),
        }
    }));
}

/// Answers an operation that cannot start.
pub(super) fn refuse(operation: Operation, error: i32) {
    let data = match operation.direction {
        // A read that fails has no data at all.
        Direction::Read => 0,
        Direction::Write => counted::retain(operation.data),
    };
    deliver(&operation, true, data, error);
    end(operation);
}

/// Lets go of what an operation holds, after its last delivery.
fn end(operation: Operation) {
    counted::release(operation.data);
    counted::release(operation.queue);
    let reply = match operation.reply {
        Reply::Progress(block) | Reply::Once(block) => block,
    };
    // Behind the deliveries, which each hold the handler until they ran.
    block_release(reply as *mut BlockHeader);
    counted::release(operation.channel_object);
}

/// Opens a path channel's file the first time it is needed; returns the descriptor or an error.
pub(super) fn descriptor_of(state: &mut ChannelState, random: bool) -> Result<i32, i32> {
    if state.error != 0 {
        return Err(state.error);
    }
    if state.descriptor >= 0 {
        return Ok(state.descriptor);
    }
    let Some((path, flags, mode)) = &state.path else {
        return Err(io::apple_errno(libc::EBADF));
    };
    let mode = u64::from(*mode);
    let descriptor = unsafe { io::ios_open_impl(path.as_ptr().cast(), *flags | APPLE_OPEN_NONBLOCK, &mode) };
    if descriptor < 0 {
        state.error = unsafe { *io::error_location() };
        return Err(state.error);
    }
    channels::borrow(descriptor);
    state.descriptor = descriptor;
    if random {
        state.base_offset = 0;
    }
    Ok(descriptor)
}

fn perform(channel: &Channel, operation: Operation) {
    let opened = {
        let mut state = channel.state.lock().unwrap();
        let random = channel.random;
        descriptor_of(&mut state, random).map(|descriptor| (descriptor, state.base_offset))
    };
    let (descriptor, base) = match opened {
        Ok(opened) => opened,
        Err(error) => return refuse(operation, error),
    };
    let position = channel.random.then(|| base.saturating_add(operation.offset));
    match operation.direction {
        Direction::Read => read(channel, operation, descriptor, position),
        Direction::Write => write(channel, operation, descriptor, position),
    }
}

fn read(channel: &Channel, operation: Operation, descriptor: i32, position: Option<i64>) {
    let mut total = 0;
    // Read but not yet delivered.
    let mut pending: Vec<u8> = Vec::new();
    let mut reported = now_nanos();
    let error = loop {
        let (marks, event) = match ready_to_go(channel) {
            Some(settings) => settings,
            None => break io::apple_errno(libc::ECANCELED),
        };
        if total >= operation.length {
            break 0;
        }
        let high = match operation.reply {
            Reply::Progress(_) => marks.high,
            Reply::Once(_) => usize::MAX,
        };
        // The game may lower the high-water mark while bytes are already waiting.
        let room = high.saturating_sub(pending.len()).max(1);
        let wanted = (operation.length - total).min(CHUNK_BYTES).min(room);
        let start = pending.len();
        pending.resize(start + wanted, 0);
        let buffer = pending[start..].as_mut_ptr().cast();
        let count = unsafe {
            match position {
                Some(at) => libc::pread(descriptor, buffer, wanted, (at + total as i64) as libc::off_t),
                None => libc::read(descriptor, buffer, wanted),
            }
        };
        let failure = std::io::Error::last_os_error();
        pending.truncate(start + count.max(0) as usize);
        match count {
            0 => break 0,
            count if count > 0 => total += count as usize,
            _ => match failure.raw_os_error() {
                // `dispatch_read` hands over what is there instead of waiting for the rest.
                Some(libc::EAGAIN) if matches!(operation.reply, Reply::Once(_)) && total > 0 => break 0,
                Some(libc::EAGAIN) => wait(descriptor, libc::POLLIN, event, &marks, reported),
                Some(libc::EINTR) => {}
                code => break io::apple_errno(code.unwrap_or(libc::EIO)),
            },
        }
        if let Reply::Progress(_) = operation.reply {
            let due = marks.interval > 0 && now_nanos().saturating_sub(reported) >= marks.interval;
            let enough = !pending.is_empty() && (pending.len() >= marks.low.max(1) || pending.len() >= high);
            if total < operation.length && (enough || (due && (marks.strict || !pending.is_empty()))) {
                let data = data_objects::from_vector(std::mem::take(&mut pending));
                deliver(&operation, false, data, 0);
                reported = now_nanos();
            } else if due {
                // Nothing to tell: the next interval starts now.
                reported = now_nanos();
            }
        }
    };
    let data = if error != 0 && pending.is_empty() {
        0
    } else {
        data_objects::from_vector(pending)
    };
    deliver(&operation, true, data, error);
    end(operation);
}

fn write(channel: &Channel, operation: Operation, descriptor: i32, position: Option<i64>) {
    let (start, length) = data_objects::contiguous(operation.data);
    let mut written = 0;
    let mut reported_bytes = 0;
    let mut reported = now_nanos();
    let error = loop {
        let (marks, event) = match ready_to_go(channel) {
            Some(settings) => settings,
            None => break io::apple_errno(libc::ECANCELED),
        };
        if written >= length {
            break 0;
        }
        let wanted = (length - written).min(CHUNK_BYTES).min(marks.high);
        let bytes = (start + written) as *const libc::c_void;
        let count = unsafe {
            match position {
                Some(at) => libc::pwrite(descriptor, bytes, wanted, (at + written as i64) as libc::off_t),
                None => write_stream(descriptor, bytes, wanted),
            }
        };
        if count >= 0 {
            written += count as usize;
        } else {
            match std::io::Error::last_os_error().raw_os_error() {
                Some(libc::EAGAIN) => wait(descriptor, libc::POLLOUT, event, &marks, reported),
                Some(libc::EINTR) => {}
                code => break io::apple_errno(code.unwrap_or(libc::EIO)),
            }
        }
        if let Reply::Progress(_) = operation.reply {
            let due = marks.interval > 0 && now_nanos().saturating_sub(reported) >= marks.interval;
            let moved = written - reported_bytes;
            let enough = moved > 0 && moved >= marks.low.max(CHUNK_BYTES.min(marks.high));
            if written < length && (enough || (due && (marks.strict || moved > 0))) {
                let rest = data_objects::subrange(operation.data, written, length - written);
                deliver(&operation, false, rest, 0);
                reported_bytes = written;
                reported = now_nanos();
            } else if due {
                reported = now_nanos();
            }
        }
    };
    // Everything written: no data is handed back.
    let rest = if error == 0 {
        0
    } else {
        data_objects::subrange(operation.data, written, length - written)
    };
    deliver(&operation, true, rest, error);
    end(operation);
}

/// Writes to a socket or pipe without raising `SIGPIPE` for sockets.
unsafe fn write_stream(descriptor: i32, bytes: *const libc::c_void, count: usize) -> isize {
    let sent = libc::send(descriptor, bytes, count, libc::MSG_NOSIGNAL);
    if sent < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ENOTSOCK) {
        return libc::write(descriptor, bytes, count);
    }
    sent
}

/// Waits out a suspension; `None` once the channel is stopped.
fn ready_to_go(channel: &Channel) -> Option<(Marks, i32)> {
    let mut state = channel.state.lock().unwrap();
    while state.suspended > 0 && !state.stopped {
        state = channel.wake.wait(state).unwrap();
    }
    (!state.stopped).then_some((state.marks, state.stop_event))
}

/// Waits for the descriptor, the stop event or the next interval report.
fn wait(descriptor: i32, events: i16, event: i32, marks: &Marks, reported: u64) {
    let timeout = if marks.interval == 0 {
        -1
    } else {
        let left = reported.saturating_add(marks.interval).saturating_sub(now_nanos());
        (left / NANOSECONDS_PER_MILLISECOND).clamp(1, i32::MAX as u64) as i32
    };
    if let Ready::Woken = wait_for_descriptor(descriptor, events, event, timeout) {
        std::thread::yield_now();
    }
}

/// Sends one report to the handler; `data` (0: NULL) comes with a reference that is released after.
///
/// A `dispatch_read` or `dispatch_write` handler hears only of the end.
fn deliver(operation: &Operation, done: bool, data: usize, error: i32) {
    let reply = operation.reply;
    // `dispatch_read` hands over empty data, never NULL, when it has nothing.
    let data = match (reply, operation.direction) {
        (Reply::Once(_), Direction::Read) if data == 0 => counted::retain(data_objects::empty()),
        _ => data,
    };
    let block = match reply {
        Reply::Progress(block) | Reply::Once(block) => block,
    };
    let held = super::blocks::block_copy(block as *mut BlockHeader) as usize;
    let work = Box::new(move || {
        if held != 0 {
            let invoke = unsafe { (*(held as *const BlockHeader)).invoke };
            match reply {
                Reply::Progress(_) => {
                    let call: extern "C" fn(usize, bool, usize, i32) = unsafe { std::mem::transmute(invoke) };
                    call(held, done, data, error);
                }
                Reply::Once(_) => {
                    let call: extern "C" fn(usize, usize, i32) = unsafe { std::mem::transmute(invoke) };
                    call(held, data, error);
                }
            }
        }
        counted::release(data);
        block_release(held as *mut BlockHeader);
    });
    queues::send_copied(operation.queue, queue_functions::closure_block(work));
}
