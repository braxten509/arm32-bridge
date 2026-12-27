//! Off-lock `sec_protocol_options` verify and challenge block dispatchers for Network.framework.
//!
//! Used by `super::tls_transport` to invoke app-provided `sec_protocol_verify_t` and
//! `sec_protocol_challenge_t` blocks on their configured dispatch queues without holding any
//! connection mutex, returning the app's trust decision or `LocalIdentity`.
//!
//! Uses `super::{connections::ConnectionInner, support::dispatch_closure}`,
//! `crate::apple::core_data::security::{protocol_metadata, protocol_options, protocol_types}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime::Id`,
//! `crate::apple_system::{mach, secure_channel::LocalIdentity}`, and `libc`.
//!
//! Main parts, in order: heap block flag constants, `run_verify_block`, `request_challenge_identity`,
//! and the Objective-C completion block allocators.

use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::io::RawFd;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use super::connections::ConnectionInner;
use super::socket_helpers::DARWIN_ETIMEDOUT;
use super::support::{dispatch_closure, ERROR_DOMAIN_POSIX};
use crate::apple::core_data::security::protocol_metadata::create_sec_protocol_metadata;
use crate::apple::core_data::security::protocol_options::QueuedBlock;
use crate::apple::core_data::security::protocol_types::local_identity_from_sec_wrapper;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::io::apple_errno;
use crate::apple_system::mach::{self, BlockHeader, BLOCK_HAS_COPY_DISPOSE, MALLOC_BLOCK_CLASS};
use crate::apple_system::secure_channel::{ChannelError, LocalIdentity, ReadOutcome, SecureChannel};

const BLOCK_NEEDS_FREE: i32 = 1 << 24;
const BLOCK_INITIAL_REFCOUNT: i32 = 2;
const WIRE_BUFFER_BYTES: usize = 16384;
const HANDSHAKE_POLL_SLICE_MILLISECONDS: i32 = 250;

/// Non-ready exit reason from a TLS handshake I/O step.
pub(super) enum HandshakeStop {
    Cancelled,
    Failed { domain: i32, code: i32 },
}

impl From<HandshakeStop> for TlsHandshakeOutcome {
    fn from(stop: HandshakeStop) -> Self {
        match stop {
            HandshakeStop::Cancelled => Self::Cancelled,
            HandshakeStop::Failed { domain, code } => Self::Failed { domain, code },
        }
    }
}

/// Outcome of running a TLS handshake over a connected TCP socket.
pub(super) enum TlsHandshakeOutcome {
    Ready(NonBlockingTlsSocket),
    Cancelled,
    Failed { domain: i32, code: i32 },
}

/// Non-blocking TCP socket wrapped by a `SecureChannel`, implementing `Read` and `Write`.
pub(super) struct NonBlockingTlsSocket {
    pub(super) descriptor: RawFd,
    pub(super) channel: SecureChannel,
    pub(super) outgoing: Vec<u8>,
    pub(super) outgoing_offset: usize,
    pub(super) eof_reached: bool,
}

impl NonBlockingTlsSocket {
    pub(super) fn new(descriptor: RawFd, channel: SecureChannel) -> Self {
        Self {
            descriptor,
            channel,
            outgoing: Vec::new(),
            outgoing_offset: 0,
            eof_reached: false,
        }
    }

    pub(super) fn descriptor(&self) -> RawFd {
        self.descriptor
    }

    pub(super) fn has_pending_encrypted(&self) -> bool {
        self.outgoing_offset < self.outgoing.len() || self.channel.has_pending_encrypted()
    }

    pub(super) fn has_buffered_plain(&self) -> bool {
        self.channel.buffered_plain_bytes() > 0
    }

    pub(super) fn flush_encrypted(&mut self) -> io::Result<()> {
        let more = self.channel.take_encrypted();
        if !more.is_empty() {
            self.outgoing.extend_from_slice(&more);
        }
        while self.outgoing_offset < self.outgoing.len() {
            let remaining = &self.outgoing[self.outgoing_offset..];
            let sent = unsafe {
                libc::send(
                    self.descriptor,
                    remaining.as_ptr().cast(),
                    remaining.len(),
                    libc::MSG_DONTWAIT | libc::MSG_NOSIGNAL,
                )
            };
            if sent > 0 {
                self.outgoing_offset += sent as usize;
                continue;
            }
            if sent == 0 {
                return Err(io::Error::from_raw_os_error(libc::ECONNRESET));
            }
            let host_error = unsafe { *crate::apple_system::host_errno() };
            if host_error == libc::EINTR {
                continue;
            }
            return Err(io::Error::from_raw_os_error(host_error));
        }
        self.outgoing.clear();
        self.outgoing_offset = 0;
        Ok(())
    }

    pub(super) fn close_tls(&mut self) -> io::Result<()> {
        let _ = self.channel.close();
        self.flush_encrypted()
    }

    pub(super) fn pull_and_feed_wire(&mut self) -> io::Result<bool> {
        let mut wire = [0u8; WIRE_BUFFER_BYTES];
        let received = unsafe {
            libc::recv(
                self.descriptor,
                wire.as_mut_ptr().cast(),
                wire.len(),
                libc::MSG_DONTWAIT,
            )
        };
        if received > 0 {
            self.channel
                .feed_encrypted(&wire[..received as usize])
                .map_err(|_| io::Error::from_raw_os_error(libc::EPROTO))?;
            let _ = self.flush_encrypted();
            return Ok(true);
        }
        if received == 0 {
            self.eof_reached = true;
            self.channel.note_transport_eof();
            return Ok(false);
        }
        let host_error = unsafe { *crate::apple_system::host_errno() };
        Err(io::Error::from_raw_os_error(host_error))
    }

    /// Drains queued encrypted handshake records while accounting only for network poll time.
    pub(super) fn flush_during_handshake(
        &mut self,
        inner: &Arc<ConnectionInner>,
        network_budget: Duration,
        network_elapsed: &mut Duration,
    ) -> Result<(), HandshakeStop> {
        while self.has_pending_encrypted() {
            if is_cancelled(inner) {
                return Err(HandshakeStop::Cancelled);
            }
            match self.flush_encrypted() {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    poll_handshake_event(inner, self.descriptor, libc::POLLOUT, network_budget, network_elapsed)?;
                }
                Err(error) => {
                    return Err(HandshakeStop::Failed {
                        domain: ERROR_DOMAIN_POSIX,
                        code: apple_errno(error.raw_os_error().unwrap_or(libc::EIO)),
                    });
                }
            }
        }
        Ok(())
    }

    /// Reads encrypted handshake records from the socket while accounting only for network poll time.
    pub(super) fn read_during_handshake(
        &mut self,
        inner: &Arc<ConnectionInner>,
        network_budget: Duration,
        network_elapsed: &mut Duration,
    ) -> Result<(), HandshakeStop> {
        loop {
            if is_cancelled(inner) {
                return Err(HandshakeStop::Cancelled);
            }
            match self.pull_and_feed_wire() {
                Ok(true) => return Ok(()),
                Ok(false) => {
                    return Err(HandshakeStop::Failed {
                        domain: ERROR_DOMAIN_POSIX,
                        code: apple_errno(libc::ECONNRESET),
                    });
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    poll_handshake_event(inner, self.descriptor, libc::POLLIN, network_budget, network_elapsed)?;
                }
                Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                Err(error) => {
                    return Err(HandshakeStop::Failed {
                        domain: ERROR_DOMAIN_POSIX,
                        code: apple_errno(error.raw_os_error().unwrap_or(libc::EIO)),
                    });
                }
            }
        }
    }
}

fn poll_handshake_event(
    inner: &Arc<ConnectionInner>,
    descriptor: RawFd,
    events: i16,
    network_budget: Duration,
    network_elapsed: &mut Duration,
) -> Result<(), HandshakeStop> {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return Err(HandshakeStop::Cancelled);
    };
    if *network_elapsed >= network_budget {
        return Err(HandshakeStop::Failed {
            domain: ERROR_DOMAIN_POSIX,
            code: DARWIN_ETIMEDOUT,
        });
    }
    let remaining_millis = network_budget
        .saturating_sub(*network_elapsed)
        .as_millis()
        .min(HANDSHAKE_POLL_SLICE_MILLISECONDS as u128)
        .max(1) as i32;
    let mut entries = [
        libc::pollfd {
            fd: descriptor,
            events,
            revents: 0,
        },
        libc::pollfd {
            fd: pipe.read_descriptor(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let started = Instant::now();
    let ready = unsafe { libc::poll(entries.as_mut_ptr(), entries.len() as libc::nfds_t, remaining_millis) };
    *network_elapsed += started.elapsed();
    if ready < 0 {
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error != libc::EINTR {
            return Err(HandshakeStop::Failed {
                domain: ERROR_DOMAIN_POSIX,
                code: apple_errno(host_error),
            });
        }
    }
    if entries[1].revents != 0 {
        pipe.drain();
    }
    if is_cancelled(inner) {
        return Err(HandshakeStop::Cancelled);
    }
    Ok(())
}

impl Read for NonBlockingTlsSocket {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        loop {
            match self.channel.read_plain(output) {
                Ok(ReadOutcome::Data(count)) => {
                    let _ = self.flush_encrypted();
                    return Ok(count);
                }
                Ok(ReadOutcome::EndOfStream) => {
                    self.eof_reached = true;
                    return Ok(0);
                }
                Ok(ReadOutcome::WouldBlock) => {
                    if self.eof_reached {
                        return Err(io::Error::new(
                            ErrorKind::UnexpectedEof,
                            "TLS peer closed without close_notify",
                        ));
                    }
                    match self.pull_and_feed_wire() {
                        Ok(true) => continue,
                        Ok(false) => continue,
                        Err(error) if error.kind() == ErrorKind::Interrupted => continue,
                        Err(error) => return Err(error),
                    }
                }
                Err(ChannelError::ClosedAbort) => {
                    self.eof_reached = true;
                    return Err(io::Error::new(
                        ErrorKind::UnexpectedEof,
                        "TLS peer closed without close_notify",
                    ));
                }
                Err(_) => return Err(io::Error::from_raw_os_error(libc::EPROTO)),
            }
        }
    }
}

impl Write for NonBlockingTlsSocket {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        self.flush_encrypted()?;
        if input.is_empty() {
            return Ok(0);
        }
        let written = self
            .channel
            .write_plain(input)
            .map_err(|_| io::Error::from_raw_os_error(libc::EPROTO))?;
        let encrypted = self.channel.take_encrypted();
        if !encrypted.is_empty() {
            self.outgoing.extend_from_slice(&encrypted);
        }
        match self.flush_encrypted() {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => return Err(error),
        }
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flush_encrypted()
    }
}

#[repr(C)]
struct CompleteDescriptor {
    reserved: usize,
    size: usize,
    copy: extern "C" fn(*mut BlockHeader, *mut BlockHeader),
    dispose: extern "C" fn(*mut BlockHeader),
}

#[repr(C)]
struct BoolCompleteBlock {
    header: BlockHeader,
    waiter: *mut Arc<(Mutex<Option<bool>>, Condvar)>,
}

#[repr(C)]
struct IdentityCompleteBlock {
    header: BlockHeader,
    waiter: *mut Arc<(Mutex<Option<Id>>, Condvar)>,
}

/// Dispatches `verify_block` with `(metadata, sec_trust, complete_block)` and waits for its bool.
pub(super) fn run_verify_block(
    inner: &Arc<ConnectionInner>,
    verify_block: &Arc<QueuedBlock>,
    metadata_object: Id,
    sec_trust: Id,
) -> bool {
    let waiter = Arc::new((Mutex::new(None::<bool>), Condvar::new()));
    let complete_block = allocate_bool_complete_block(waiter.clone());
    if complete_block == 0 {
        return false;
    }
    if metadata_object != 0 {
        counted::retain(metadata_object);
    }
    if sec_trust != 0 {
        counted::retain(sec_trust);
    }
    let handler = verify_block.clone();
    dispatch_closure(verify_block.queue, move || {
        let invoke: extern "C" fn(usize, Id, Id, usize) =
            unsafe { std::mem::transmute((*(handler.block as *const BlockHeader)).invoke) };
        invoke(handler.block, metadata_object, sec_trust, complete_block);
        if metadata_object != 0 {
            counted::release(metadata_object);
        }
        if sec_trust != 0 {
            counted::release(sec_trust);
        }
        mach::block_release(complete_block as *mut BlockHeader);
    });

    let (lock, signal) = &*waiter;
    let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while guard.is_none() {
        if is_cancelled(inner) {
            return false;
        }
        let (next, _) = signal
            .wait_timeout(guard, Duration::from_millis(100))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next;
    }
    guard.unwrap_or(false)
}

/// Dispatches `challenge_block` and extracts the returned `LocalIdentity`, if any.
pub(super) fn request_challenge_identity(
    inner: &Arc<ConnectionInner>,
    challenge_block: &Arc<QueuedBlock>,
) -> Option<LocalIdentity> {
    let waiter = Arc::new((Mutex::new(None::<Id>), Condvar::new()));
    let complete_block = allocate_identity_complete_block(waiter.clone());
    if complete_block == 0 {
        return None;
    }
    let metadata_object = create_sec_protocol_metadata(Default::default());
    let handler = challenge_block.clone();
    dispatch_closure(challenge_block.queue, move || {
        let invoke: extern "C" fn(usize, Id, usize) =
            unsafe { std::mem::transmute((*(handler.block as *const BlockHeader)).invoke) };
        invoke(handler.block, metadata_object, complete_block);
        if metadata_object != 0 {
            counted::release(metadata_object);
        }
        mach::block_release(complete_block as *mut BlockHeader);
    });

    let (lock, signal) = &*waiter;
    let mut guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    while guard.is_none() {
        if is_cancelled(inner) {
            return None;
        }
        let (next, _) = signal
            .wait_timeout(guard, Duration::from_millis(100))
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard = next;
    }
    let sec_identity = guard.take().unwrap_or(0);
    if sec_identity == 0 {
        return None;
    }
    let extracted = local_identity_from_sec_wrapper(sec_identity);
    counted::release(sec_identity);
    extracted
}

fn is_cancelled(inner: &Arc<ConnectionInner>) -> bool {
    inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .cancelled
}

fn allocate_bool_complete_block(waiter: Arc<(Mutex<Option<bool>>, Condvar)>) -> usize {
    extern "C" fn invoke(block: *mut BoolCompleteBlock, trusted: bool) {
        let slot = unsafe { (*block).waiter };
        if !slot.is_null() {
            let shared = unsafe { &*slot };
            let mut guard = shared.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.is_none() {
                *guard = Some(trusted);
                shared.1.notify_all();
            }
        }
    }
    extern "C" fn copy(destination: *mut BlockHeader, source: *mut BlockHeader) {
        let source_block = source as *const BoolCompleteBlock;
        let dest_block = destination as *mut BoolCompleteBlock;
        unsafe {
            let cloned = (&*(*source_block).waiter).clone();
            (*dest_block).waiter = Box::into_raw(Box::new(cloned));
        }
    }
    extern "C" fn dispose(block: *mut BlockHeader) {
        let target = block as *mut BoolCompleteBlock;
        let pointer = unsafe { std::mem::replace(&mut (*target).waiter, std::ptr::null_mut()) };
        if !pointer.is_null() {
            drop(unsafe { Box::from_raw(pointer) });
        }
    }
    static DESCRIPTOR: CompleteDescriptor = CompleteDescriptor {
        reserved: 0,
        size: std::mem::size_of::<BoolCompleteBlock>(),
        copy,
        dispose,
    };
    let memory = unsafe { libc::malloc(std::mem::size_of::<BoolCompleteBlock>()) } as *mut BoolCompleteBlock;
    if memory.is_null() {
        return 0;
    }
    unsafe {
        std::ptr::write(
            memory,
            BoolCompleteBlock {
                header: BlockHeader {
                    isa: MALLOC_BLOCK_CLASS.load(std::sync::atomic::Ordering::Relaxed),
                    flags: BLOCK_NEEDS_FREE | BLOCK_HAS_COPY_DISPOSE | BLOCK_INITIAL_REFCOUNT,
                    reserved: 0,
                    invoke: invoke as usize,
                    descriptor: &DESCRIPTOR as *const CompleteDescriptor as *const [usize; 4],
                },
                waiter: Box::into_raw(Box::new(waiter)),
            },
        );
    }
    memory as usize
}

fn allocate_identity_complete_block(waiter: Arc<(Mutex<Option<Id>>, Condvar)>) -> usize {
    extern "C" fn invoke(block: *mut IdentityCompleteBlock, identity: Id) {
        let slot = unsafe { (*block).waiter };
        if !slot.is_null() {
            if identity != 0 {
                counted::retain(identity);
            }
            let shared = unsafe { &*slot };
            let mut guard = shared.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if guard.is_none() {
                *guard = Some(identity);
                shared.1.notify_all();
            } else if identity != 0 {
                counted::release(identity);
            }
        }
    }
    extern "C" fn copy(destination: *mut BlockHeader, source: *mut BlockHeader) {
        let source_block = source as *const IdentityCompleteBlock;
        let dest_block = destination as *mut IdentityCompleteBlock;
        unsafe {
            let cloned = (&*(*source_block).waiter).clone();
            (*dest_block).waiter = Box::into_raw(Box::new(cloned));
        }
    }
    extern "C" fn dispose(block: *mut BlockHeader) {
        let target = block as *mut IdentityCompleteBlock;
        let pointer = unsafe { std::mem::replace(&mut (*target).waiter, std::ptr::null_mut()) };
        if !pointer.is_null() {
            drop(unsafe { Box::from_raw(pointer) });
        }
    }
    static DESCRIPTOR: CompleteDescriptor = CompleteDescriptor {
        reserved: 0,
        size: std::mem::size_of::<IdentityCompleteBlock>(),
        copy,
        dispose,
    };
    let memory = unsafe { libc::malloc(std::mem::size_of::<IdentityCompleteBlock>()) } as *mut IdentityCompleteBlock;
    if memory.is_null() {
        return 0;
    }
    unsafe {
        std::ptr::write(
            memory,
            IdentityCompleteBlock {
                header: BlockHeader {
                    isa: MALLOC_BLOCK_CLASS.load(std::sync::atomic::Ordering::Relaxed),
                    flags: BLOCK_NEEDS_FREE | BLOCK_HAS_COPY_DISPOSE | BLOCK_INITIAL_REFCOUNT,
                    reserved: 0,
                    invoke: invoke as usize,
                    descriptor: &DESCRIPTOR as *const CompleteDescriptor as *const [usize; 4],
                },
                waiter: Box::into_raw(Box::new(waiter)),
            },
        );
    }
    memory as usize
}
