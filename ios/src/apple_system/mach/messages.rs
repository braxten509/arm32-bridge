//! Mach `mach_msg` and `mach_msg_overwrite` inter-thread message passing.
//!
//! Used by `super::register`, `super::exception_delivery`, and `super::exception_messages`.
//! Uses `super::ports` for the shared port table, queues, port sets, and wakeup condition variable,
//! and `super::{kernel, memory_mapping}` to copy out-of-line memory.
//!
//! Supports send, receive, combined send+receive RPC round-trips, port-set receives, millisecond
//! timeouts, `MACH_RCV_LARGE` peek semantics, and immediate `MACH_RCV_PORT_DIED` wakeups.
//!
//! Main parts, in order: Mach message constants, `MachMessageHeader`, `register` and internal RPC
//! helpers, `mach_msg`/`mach_msg_overwrite` C entry points, and private send, out-of-line copy and
//! receive helpers.

use super::exception_messages::read_u32;
use super::kernel::{vm_allocate, vm_deallocate, APPLE_PAGE_SIZE, KERN_SUCCESS};
use super::memory_mapping::safe_read_overwrite;
use super::ports::{
    self, port_hub, PortTable, MACH_MESSAGE_TYPE_COPY_SEND, MACH_MESSAGE_TYPE_MAKE_SEND,
    MACH_MESSAGE_TYPE_MAKE_SEND_ONCE, MACH_MESSAGE_TYPE_MOVE_SEND, MACH_MESSAGE_TYPE_MOVE_SEND_ONCE, MACH_PORT_DEAD,
    MACH_PORT_NULL,
};
use crate::loader::symbols::Registry;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

static NEXT_WATCHER_TOKEN: AtomicU64 = AtomicU64::new(1);

pub(super) const MACH_MSGH_BITS_REMOTE_MASK: u32 = 0x0000_001F;
pub(super) const MACH_MSGH_BITS_LOCAL_MASK: u32 = 0x0000_1F00;
pub(super) const MACH_MSGH_BITS_COMPLEX: u32 = 0x8000_0000;
const MACH_MSGH_BITS_LOCAL_SHIFT: u32 = 8;

const MACH_SEND_MESSAGE: u32 = 0x0000_0001;
const MACH_RECEIVE_MESSAGE: u32 = 0x0000_0002;
const MACH_RECEIVE_LARGE: u32 = 0x0000_0004;
const MACH_RECEIVE_TIMEOUT: u32 = 0x0000_0100;
const MACH_RECEIVE_INTERRUPT: u32 = 0x0000_0400;

const MACH_MESSAGE_SUCCESS: i32 = 0;
const MACH_SEND_INVALID_DATA: i32 = 0x1000_0002;
const MACH_SEND_INVALID_DEST: i32 = 0x1000_0003;
const MACH_SEND_MESSAGE_TOO_SMALL: i32 = 0x1000_0008;
const MACH_RECEIVE_INVALID_NAME: i32 = 0x1000_4002;
const MACH_RECEIVE_TIMED_OUT: i32 = 0x1000_4003;
const MACH_RECEIVE_TOO_LARGE: i32 = 0x1000_4004;
const MACH_RECEIVE_INTERRUPTED: i32 = 0x1000_4005;
const MACH_RECEIVE_PORT_DIED: i32 = 0x1000_4009;

const MESSAGE_HEADER_BYTES: usize = 24;
const MESSAGE_TRAILER_BYTES: usize = 8;

/// Descriptors of a complex message: the count after the header, each one's kind, and sizes.
const DESCRIPTOR_COUNT_BYTES: usize = 4;
const DESCRIPTOR_KIND_OFFSET: usize = 11;
const DESCRIPTOR_DEALLOCATE_OFFSET: usize = 8;
const DESCRIPTOR_LENGTH_OFFSET: usize = 12;
const PORT_DESCRIPTOR: u8 = 0;
const OUT_OF_LINE_DESCRIPTOR: u8 = 1;
const OUT_OF_LINE_PORTS_DESCRIPTOR: u8 = 2;
const OUT_OF_LINE_VOLATILE_DESCRIPTOR: u8 = 3;
const GUARDED_PORT_DESCRIPTOR: u8 = 4;
const PORT_DESCRIPTOR_BYTES: usize = 12;
const MEMORY_DESCRIPTOR_BYTES: usize = 16;
const VM_FLAGS_ANYWHERE: i32 = 1;

/// Darwin `mach_msg_header_t` (24 bytes on 64-bit ARM).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct MachMessageHeader {
    pub bits: u32,
    pub size: u32,
    pub remote_port: u32,
    pub local_port: u32,
    pub voucher_port: u32,
    pub identifier: i32,
}

/// Registers `mach_msg` and `mach_msg_overwrite`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("mach_msg", mach_message as usize);
    registry.function("mach_msg_overwrite", mach_message_overwrite as usize);
    registry.function("mach_msg_server", serve as usize);
    registry.function("mach_msg_server_once", serve_once as usize);
}

/// Builds `msgh_bits` from remote and local port dispositions.
pub(super) const fn message_bits(remote: u32, local: u32) -> u32 {
    (remote & MACH_MSGH_BITS_REMOTE_MASK) | ((local & MACH_MSGH_BITS_REMOTE_MASK) << MACH_MSGH_BITS_LOCAL_SHIFT)
}

/// Extracts the remote port disposition from `msgh_bits`.
pub(super) const fn remote_disposition(bits: u32) -> u32 {
    bits & MACH_MSGH_BITS_REMOTE_MASK
}

/// Registers `on_message` to be called when messages arrive on receive `port`.
///
/// Fires `on_message` immediately if messages are already queued; returns 0 if `port` is not live.
pub fn watch_port(port: u32, on_message: Arc<dyn Fn() + Send + Sync>) -> u64 {
    if port == MACH_PORT_NULL || port == MACH_PORT_DEAD {
        return 0;
    }
    let (token, has_queued) = {
        let mut table = port_hub().lock();
        let Some(record) = table.entries.get_mut(&port) else {
            return 0;
        };
        if !record.alive || !record.receive {
            return 0;
        }
        let token = NEXT_WATCHER_TOKEN.fetch_add(1, Ordering::Relaxed);
        record.watchers.push((token, on_message.clone()));
        (token, !record.queue.is_empty())
    };
    if has_queued {
        on_message();
    }
    token
}

/// Removes a watcher previously installed by [`watch_port`].
pub fn unwatch_port(port: u32, token: u64) {
    if token == 0 || port == MACH_PORT_NULL || port == MACH_PORT_DEAD {
        return;
    }
    let mut table = port_hub().lock();
    if let Some(record) = table.entries.get_mut(&port) {
        record.watchers.retain(|(entry, _)| *entry != token);
    }
}

/// Pops one queued Mach message from `port` without blocking.
pub fn try_receive_port_message(port: u32) -> Option<Vec<u8>> {
    if port == MACH_PORT_NULL || port == MACH_PORT_DEAD {
        return None;
    }
    let mut table = port_hub().lock();
    let record = table.entries.get_mut(&port)?;
    if !record.alive || !record.receive {
        return None;
    }
    record.queue.pop_front()
}

/// Reports whether receive `port` currently has at least one queued Mach message.
pub fn port_has_messages(port: u32) -> bool {
    if port == MACH_PORT_NULL || port == MACH_PORT_DEAD {
        return false;
    }
    let table = port_hub().lock();
    table
        .entries
        .get(&port)
        .is_some_and(|record| record.alive && record.receive && !record.queue.is_empty())
}

/// Enqueues a Mach message (`mach_msg_header_t` + payload) onto its `remote_port`.
pub fn send_port_message(bytes: &[u8]) -> i32 {
    enqueue_message_bytes(bytes)
}

/// Sends a Mach message to its `remote_port` and waits on `reply_port` for the reply.
pub(super) fn send_and_receive(request: &[u8], reply_port: u32, timeout: Duration) -> Result<Vec<u8>, i32> {
    let send_status = enqueue_message_bytes(request);
    if send_status != MACH_MESSAGE_SUCCESS {
        return Err(send_status);
    }
    receive_message_bytes(reply_port, Some(Instant::now() + timeout))
}

/// Lets a function of the game answer one message.
extern "C" fn serve_once(answer: extern "C" fn(*mut u8, *mut u8) -> i32, largest: u32, port: u32, options: u32) -> i32 {
    // Room for Apple's longest receipt after a message, which its senders may ask for.
    const TRAILER_ROOM: usize = 68;
    const NO_REPLY: i32 = -305;
    const RESULT_OFFSET: usize = 32;
    const COMPLEX: u32 = 1 << 31;
    let words = (largest as usize + TRAILER_ROOM).max(RESULT_OFFSET + 4).div_ceil(8);
    let (mut request, mut reply) = (vec![0u64; words], vec![0u64; words]);
    let size = (words * 8) as u32;
    let request_start = request.as_mut_ptr().cast::<u8>();
    let reply_start = reply.as_mut_ptr().cast::<u8>();
    let options = options & !(MACH_SEND_MESSAGE | MACH_RECEIVE_MESSAGE);
    let status = mach_message(request_start, MACH_RECEIVE_MESSAGE | options, 0, size, port, 0, 0);
    if status != MACH_MESSAGE_SUCCESS {
        return status;
    }
    answer(request_start, reply_start);
    // SAFETY: the reply holds at least a header and the result's word.
    let (header, result) = unsafe {
        let result = reply_start.add(RESULT_OFFSET).cast::<i32>().read();
        (*reply_start.cast::<MachMessageHeader>(), result)
    };
    let silent = header.bits & COMPLEX == 0 && result == NO_REPLY;
    if silent || header.remote_port == 0 {
        return MACH_MESSAGE_SUCCESS;
    }
    mach_message(reply_start, MACH_SEND_MESSAGE, header.size, 0, 0, 0, 0)
}

/// The same for as long as messages can be taken in.
extern "C" fn serve(answer: extern "C" fn(*mut u8, *mut u8) -> i32, largest: u32, port: u32, options: u32) -> i32 {
    loop {
        let status = serve_once(answer, largest, port, options);
        if status != MACH_MESSAGE_SUCCESS {
            return status;
        }
    }
}

extern "C" fn mach_message(
    message: *mut u8,
    option: u32,
    send_size: u32,
    receive_size: u32,
    receive_name: u32,
    timeout: u32,
    notify: u32,
) -> i32 {
    mach_message_overwrite(
        message,
        option,
        send_size,
        receive_size,
        receive_name,
        timeout,
        notify,
        std::ptr::null_mut(),
        0,
    )
}

#[allow(clippy::too_many_arguments)]
extern "C" fn mach_message_overwrite(
    message: *mut u8,
    option: u32,
    send_size: u32,
    receive_size: u32,
    receive_name: u32,
    timeout: u32,
    _notify: u32,
    receive_message: *mut u8,
    _receive_limit: u32,
) -> i32 {
    if option & MACH_SEND_MESSAGE != 0 {
        let size = send_size as usize;
        if message.is_null() {
            return MACH_SEND_INVALID_DATA;
        }
        if size < MESSAGE_HEADER_BYTES {
            return MACH_SEND_MESSAGE_TOO_SMALL;
        }
        let bytes = unsafe { std::slice::from_raw_parts(message, size) };
        let status = enqueue_message_bytes(bytes);
        if status != MACH_MESSAGE_SUCCESS {
            return status;
        }
    }
    if option & MACH_RECEIVE_MESSAGE != 0 {
        let target_buffer = if receive_message.is_null() {
            message
        } else {
            receive_message
        };
        if target_buffer.is_null() {
            return MACH_RECEIVE_INVALID_NAME;
        }
        let deadline = if option & MACH_RECEIVE_TIMEOUT != 0 {
            Some(Instant::now() + Duration::from_millis(u64::from(timeout)))
        } else {
            None
        };
        let receive = Receive {
            port: receive_name,
            size: receive_size as usize,
            deadline,
            keep_if_large: option & MACH_RECEIVE_LARGE != 0,
            interruptible: option & MACH_RECEIVE_INTERRUPT != 0,
        };
        return receive_into_buffer(&receive, target_buffer);
    }
    MACH_MESSAGE_SUCCESS
}

/// What one `mach_msg` receive asked for.
struct Receive {
    port: u32,
    size: usize,
    deadline: Option<Instant>,
    keep_if_large: bool,
    interruptible: bool,
}

/// How a receive ended: a whole message, the header of one too large, or a failure code.
enum Received {
    Whole(Vec<u8>),
    TooLarge(Vec<u8>),
    Failed(i32),
}

/// Converts sender port dispositions into the receiver's view and swaps remote/local ports.
fn translate_header_for_receiver(mut header: MachMessageHeader, size: u32) -> MachMessageHeader {
    let remote = header.bits & MACH_MSGH_BITS_REMOTE_MASK;
    let local = (header.bits & MACH_MSGH_BITS_LOCAL_MASK) >> MACH_MSGH_BITS_LOCAL_SHIFT;
    let map_disposition = |disposition: u32| match disposition {
        MACH_MESSAGE_TYPE_MAKE_SEND | MACH_MESSAGE_TYPE_COPY_SEND | MACH_MESSAGE_TYPE_MOVE_SEND => {
            MACH_MESSAGE_TYPE_MOVE_SEND
        }
        MACH_MESSAGE_TYPE_MAKE_SEND_ONCE | MACH_MESSAGE_TYPE_MOVE_SEND_ONCE => MACH_MESSAGE_TYPE_MOVE_SEND_ONCE,
        other => other,
    };
    let other_bits = header.bits & !(MACH_MSGH_BITS_REMOTE_MASK | MACH_MSGH_BITS_LOCAL_MASK);
    header.bits = other_bits | message_bits(map_disposition(local), map_disposition(remote));
    header.size = size;
    std::mem::swap(&mut header.remote_port, &mut header.local_port);
    header
}

pub(super) fn enqueue_message_bytes(bytes: &[u8]) -> i32 {
    if bytes.len() < MESSAGE_HEADER_BYTES {
        return MACH_SEND_MESSAGE_TOO_SMALL;
    }
    let header = unsafe { (bytes.as_ptr() as *const MachMessageHeader).read_unaligned() };
    let destination = header.remote_port;
    if destination == MACH_PORT_NULL || destination == MACH_PORT_DEAD {
        return MACH_SEND_INVALID_DEST;
    }
    let delivered_header = translate_header_for_receiver(header, bytes.len() as u32);
    let mut copy = bytes.to_vec();
    unsafe {
        (copy.as_mut_ptr() as *mut MachMessageHeader).write_unaligned(delivered_header);
    }
    if header.bits & MACH_MSGH_BITS_COMPLEX != 0 {
        if !ports::is_live_receive_port(destination) {
            return MACH_SEND_INVALID_DEST;
        }
        if !copy_out_of_line_memory(&mut copy) {
            return MACH_SEND_INVALID_DATA;
        }
    }
    let watchers: Vec<Arc<dyn Fn() + Send + Sync>> = {
        let hub = port_hub();
        let mut table = hub.lock();
        let Some(record) = table.entries.get_mut(&destination) else {
            return MACH_SEND_INVALID_DEST;
        };
        if !record.alive || !record.receive {
            return MACH_SEND_INVALID_DEST;
        }
        record.queue.push_back(copy);
        hub.announce();
        record.watchers.iter().map(|(_, callback)| callback.clone()).collect()
    };
    for callback in watchers {
        callback();
    }
    MACH_MESSAGE_SUCCESS
}

/// Gives the receiver its own copy of every out-of-line block, as Darwin does.
///
/// A receiver `vm_deallocate`s what it was sent: without a copy that would unmap the sender's
/// memory.
fn copy_out_of_line_memory(message: &mut [u8]) -> bool {
    let Some(descriptor_count) = read_u32(message, MESSAGE_HEADER_BYTES) else {
        return false;
    };
    let mut offset = MESSAGE_HEADER_BYTES + DESCRIPTOR_COUNT_BYTES;
    for _ in 0..descriptor_count {
        let Some(&kind) = message.get(offset + DESCRIPTOR_KIND_OFFSET) else {
            return false;
        };
        let unit_bytes = match kind {
            PORT_DESCRIPTOR => {
                offset += PORT_DESCRIPTOR_BYTES;
                continue;
            }
            GUARDED_PORT_DESCRIPTOR => {
                offset += MEMORY_DESCRIPTOR_BYTES;
                continue;
            }
            OUT_OF_LINE_DESCRIPTOR | OUT_OF_LINE_VOLATILE_DESCRIPTOR => 1,
            OUT_OF_LINE_PORTS_DESCRIPTOR => std::mem::size_of::<u32>(),
            _ => return false,
        };
        let Some(length) = read_u32(message, offset + DESCRIPTOR_LENGTH_OFFSET) else {
            return false;
        };
        let mut address = [0u8; 8];
        address.copy_from_slice(&message[offset..offset + 8]);
        let source = u64::from_le_bytes(address) as usize;
        let size = length as usize * unit_bytes;
        let mut copied = 0usize;
        if source != 0 && size != 0 {
            let room = size.next_multiple_of(APPLE_PAGE_SIZE);
            if vm_allocate(0, &mut copied, room, VM_FLAGS_ANYWHERE) != KERN_SUCCESS {
                return false;
            }
            let mut read = 0usize;
            if safe_read_overwrite(0, source, size, copied, &mut read) != KERN_SUCCESS {
                vm_deallocate(0, copied, room);
                return false;
            }
            if message[offset + DESCRIPTOR_DEALLOCATE_OFFSET] != 0 {
                vm_deallocate(0, source, size);
            }
        }
        message[offset..offset + 8].copy_from_slice(&(copied as u64).to_le_bytes());
        offset += MEMORY_DESCRIPTOR_BYTES;
    }
    true
}

fn peek_ready_port(table: &PortTable, receive_name: u32) -> Result<Option<(u32, usize)>, i32> {
    let Some(record) = table.entries.get(&receive_name) else {
        return Err(MACH_RECEIVE_PORT_DIED);
    };
    if !record.alive {
        return Err(MACH_RECEIVE_PORT_DIED);
    }
    if record.receive {
        return Ok(record.queue.front().map(|queued| (receive_name, queued.len())));
    }
    if record.port_set {
        for &member in &record.members {
            if let Some(member_record) = table.entries.get(&member) {
                if let Some(queued) = member_record.queue.front() {
                    return Ok(Some((member, queued.len())));
                }
            }
        }
        return Ok(None);
    }
    Err(MACH_RECEIVE_INVALID_NAME)
}

fn receive_message_bytes(receive_name: u32, deadline: Option<Instant>) -> Result<Vec<u8>, i32> {
    if receive_name == MACH_PORT_NULL || receive_name == MACH_PORT_DEAD {
        return Err(MACH_RECEIVE_INVALID_NAME);
    }
    let hub = port_hub();
    let mut table = hub.lock();
    if !table
        .entries
        .get(&receive_name)
        .is_some_and(|record| record.alive && (record.receive || record.port_set))
    {
        return Err(MACH_RECEIVE_INVALID_NAME);
    }
    loop {
        match peek_ready_port(&table, receive_name) {
            Err(code) => return Err(code),
            Ok(Some((source_port, _))) => {
                if let Some(message) = table
                    .entries
                    .get_mut(&source_port)
                    .and_then(|record| record.queue.pop_front())
                {
                    return Ok(message);
                }
            }
            Ok(None) => {}
        }
        match deadline {
            Some(limit) => {
                let Some(remaining) = limit.checked_duration_since(Instant::now()) else {
                    return Err(MACH_RECEIVE_TIMED_OUT);
                };
                if remaining.is_zero() {
                    return Err(MACH_RECEIVE_TIMED_OUT);
                }
                table = hub.wait(table, Some(remaining));
            }
            None => {
                table = hub.wait(table, None);
            }
        }
    }
}

/// Takes the message and copies it to the game's buffer with no lock held.
fn receive_into_buffer(receive: &Receive, target: *mut u8) -> i32 {
    match take_message(receive) {
        Received::Failed(code) => code,
        Received::TooLarge(header) => {
            if receive.size >= MESSAGE_HEADER_BYTES && header.len() >= MESSAGE_HEADER_BYTES {
                unsafe { std::ptr::copy_nonoverlapping(header.as_ptr(), target, MESSAGE_HEADER_BYTES) };
            }
            MACH_RECEIVE_TOO_LARGE
        }
        Received::Whole(message) => {
            unsafe {
                std::ptr::copy_nonoverlapping(message.as_ptr(), target, message.len());
                let trailer = target.add(message.len()) as *mut [u32; 2];
                trailer.write_unaligned([0, MESSAGE_TRAILER_BYTES as u32]);
            }
            MACH_MESSAGE_SUCCESS
        }
    }
}

/// Waits for a message on the port or port set, honouring the timeout and `thread_abort`.
fn take_message(receive: &Receive) -> Received {
    if receive.port == MACH_PORT_NULL || receive.port == MACH_PORT_DEAD {
        return Received::Failed(MACH_RECEIVE_INVALID_NAME);
    }
    let thread_id = unsafe { libc::gettid() as u32 };
    let hub = port_hub();
    let mut table = hub.lock();
    if !table
        .entries
        .get(&receive.port)
        .is_some_and(|record| record.alive && (record.receive || record.port_set))
    {
        return Received::Failed(MACH_RECEIVE_INVALID_NAME);
    }
    table.receiving_threads.insert(thread_id);
    let received = loop {
        // Without `MACH_RCV_INTERRUPT` Apple's library simply starts the receive again.
        if table.aborted_threads.remove(&thread_id) && receive.interruptible {
            break Received::Failed(MACH_RECEIVE_INTERRUPTED);
        }
        match peek_ready_port(&table, receive.port) {
            Err(code) => break Received::Failed(code),
            Ok(Some((source_port, length))) => {
                let too_large = receive.size < length + MESSAGE_TRAILER_BYTES;
                let Some(record) = table.entries.get_mut(&source_port) else {
                    break Received::Failed(MACH_RECEIVE_PORT_DIED);
                };
                let message = if too_large && receive.keep_if_large {
                    record.queue.front().cloned()
                } else {
                    record.queue.pop_front()
                };
                match message {
                    Some(bytes) if too_large => break Received::TooLarge(bytes),
                    Some(bytes) => break Received::Whole(bytes),
                    None => {}
                }
            }
            Ok(None) => {}
        }
        match receive.deadline {
            Some(limit) => {
                let remaining = limit.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    break Received::Failed(MACH_RECEIVE_TIMED_OUT);
                }
                table = hub.wait(table, Some(remaining));
            }
            None => {
                table = hub.wait(table, None);
            }
        }
    };
    table.receiving_threads.remove(&thread_id);
    table.aborted_threads.remove(&thread_id);
    received
}
