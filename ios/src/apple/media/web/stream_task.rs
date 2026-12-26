//! `NSURLSessionStreamTask`: a raw TCP connection made through a URL session.
//!
//! Used by `super::register`, by `super::session` when a session is closed, and by
//! `super::session_delivery` for its errors. A real connection is made only in the
//! network-recording mode; otherwise every read and write fails with "not connected". There is no
//! TLS for raw streams and no `NSStream` sockets, so securing and capturing the streams fail.
//!
//! Uses `super::{session, session_metrics, transport}`, `crate::apple::core_data::{data,
//! run_loop, string}`, `crate::apple::services::extras`, `crate::apple::shared::{counted, object,
//! properties}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: error codes and the task table, `register`, creating tasks, the task
//! controls, queuing work, the connection's thread, and answering on the main thread.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use gamebridge_offline::{global_mode, OfflineMode};

use super::session::NEXT_TASK_ID;
use super::session_metrics;
use super::transport::offline_error;
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const INSTANCE_SIZE: usize = 8;
const STATE_RUNNING: usize = 0;
const STATE_SUSPENDED: usize = 1;
const STATE_CANCELING: usize = 2;
const STATE_COMPLETED: usize = 3;

/// `NSURLError` codes.
pub(super) const CANCELLED: isize = -999;
const TIMED_OUT: isize = -1001;
const CANNOT_FIND_HOST: isize = -1003;
pub(super) const CANNOT_CONNECT: isize = -1004;
const CONNECTION_LOST: isize = -1005;
pub(super) const NOT_CONNECTED: isize = -1009;
const SECURE_CONNECTION_FAILED: isize = -1200;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);

/// One thing the game asked of the connection, done in order.
enum Operation {
    Read {
        least: usize,
        most: usize,
        timeout: f64,
        handler: usize,
    },
    Write {
        bytes: Vec<u8>,
        timeout: f64,
        handler: usize,
    },
    CloseRead,
    CloseWrite,
    Secure,
    Capture,
}

struct StreamTask {
    session: Id,
    host: String,
    port: u16,
    identifier: usize,
    state: usize,
    cancelled: bool,
    /// The `NSURLError` code the task ended with.
    failure: Option<isize>,
    sent: i64,
    received: i64,
    closed_read: bool,
    closed_write: bool,
    queue: Option<Sender<Operation>>,
    /// Waiting for the connection's thread, which the first `resume` or `cancel` starts.
    waiting: Option<Receiver<Operation>>,
    /// A second handle on the socket, so `cancel` can interrupt a blocked read.
    socket: Option<TcpStream>,
}

static TASKS: Mutex<Option<HashMap<Id, StreamTask>>> = Mutex::new(None);

/// Registers `NSURLSessionStreamTask` and the session's two ways of making one.
pub(super) fn register() {
    methods(
        runtime::class_named("NSURLSession"),
        &[
            ("streamTaskWithHostName:port:", to_host as usize),
            ("streamTaskWithNetService:", to_service as usize),
        ],
    );
    let task = define_class("NSURLSessionStreamTask", "NSURLSessionTask", INSTANCE_SIZE);
    methods(
        task,
        &[
            ("resume", resume as usize),
            ("cancel", cancel as usize),
            ("suspend", suspend as usize),
            ("state", state as usize),
            ("taskIdentifier", identifier as usize),
            ("error", error as usize),
            ("countOfBytesSent", sent as usize),
            ("countOfBytesReceived", received as usize),
            (
                "readDataOfMinLength:maxLength:timeout:completionHandler:",
                read as usize,
            ),
            ("writeData:timeout:completionHandler:", write as usize),
            ("closeRead", close_read as usize),
            ("closeWrite", close_write as usize),
            ("startSecureConnection", secure as usize),
            ("stopSecureConnection", stop_secure as usize),
            ("captureStreams", capture as usize),
        ],
    );
}

fn table() -> MutexGuard<'static, Option<HashMap<Id, StreamTask>>> {
    TASKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `action` on a task, if `this` is one. `action` must not call the game.
fn with<R>(this: Id, action: impl FnOnce(&mut StreamTask) -> R) -> Option<R> {
    table().as_mut()?.get_mut(&this).map(action)
}

fn create(session: Id, host: String, port: isize) -> Id {
    let task = runtime::alloc_instance(runtime::class_named("NSURLSessionStreamTask"));
    let (queue, waiting) = channel();
    let made = StreamTask {
        session,
        host,
        port: u16::try_from(port).unwrap_or(0),
        identifier: NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed),
        state: STATE_SUSPENDED,
        cancelled: false,
        failure: None,
        sent: 0,
        received: 0,
        closed_read: false,
        closed_write: false,
        queue: Some(queue),
        waiting: Some(waiting),
        socket: None,
    };
    table().get_or_insert_with(HashMap::new).insert(task, made);
    task
}

extern "C" fn to_host(session: Id, _: Sel, host: Id, port: isize) -> Id {
    let host = match host {
        0 => String::new(),
        host => string::get(host),
    };
    create(session, host, port)
}

extern "C" fn to_service(session: Id, _: Sel, service: Id) -> Id {
    let (mut host, mut port) = (0, 0);
    if service != 0 {
        host = runtime::send(service, "hostName", &[]);
        port = runtime::send(service, "port", &[]) as isize;
    }
    let host = if host == 0 { String::new() } else { string::get(host) };
    create(session, host, port)
}

fn start_thread(this: Id) {
    let Some(Some((waiting, host, port))) = with(this, |task| {
        task.waiting
            .take()
            .map(|waiting| (waiting, task.host.clone(), task.port))
    }) else {
        return;
    };
    let started = std::thread::Builder::new()
        .name("ios-url-stream".into())
        .spawn(move || run(this, &host, port, waiting));
    if started.is_err() {
        finish(this, Some(CANNOT_CONNECT));
    }
}

extern "C" fn resume(this: Id, _: Sel) {
    let fresh = with(this, |task| {
        if task.state != STATE_SUSPENDED {
            return false;
        }
        task.state = STATE_RUNNING;
        task.waiting.is_some()
    });
    if fresh == Some(true) {
        session_metrics::note_start(this);
        start_thread(this);
    }
}

extern "C" fn cancel(this: Id, _: Sel) {
    let live = with(this, |task| {
        let live = task.state < STATE_CANCELING;
        if live {
            task.state = STATE_CANCELING;
            task.cancelled = true;
            task.queue = None;
            if let Some(socket) = &task.socket {
                let _ = socket.shutdown(Shutdown::Both);
            }
        }
        live
    });
    if live == Some(true) {
        start_thread(this);
    }
}

/// Cancels every stream task of an invalidated session.
pub(super) fn cancel_session(session: Id) {
    let tasks: Vec<Id> = table()
        .iter()
        .flatten()
        .filter(|(_, task)| task.session == session)
        .map(|(&this, _)| this)
        .collect();
    for this in tasks {
        cancel(this, 0);
    }
}

extern "C" fn suspend(this: Id, _: Sel) {
    with(this, |task| {
        if task.state == STATE_RUNNING {
            task.state = STATE_SUSPENDED;
        }
    });
}

extern "C" fn state(this: Id, _: Sel) -> usize {
    with(this, |task| task.state).unwrap_or(STATE_COMPLETED)
}

extern "C" fn identifier(this: Id, _: Sel) -> usize {
    with(this, |task| task.identifier).unwrap_or(0)
}

extern "C" fn error(this: Id, _: Sel) -> Id {
    with(this, |task| task.failure).flatten().map_or(0, url_error)
}

extern "C" fn sent(this: Id, _: Sel) -> i64 {
    with(this, |task| task.sent).unwrap_or(0)
}

extern "C" fn received(this: Id, _: Sel) -> i64 {
    with(this, |task| task.received).unwrap_or(0)
}

/// Queues an operation; one the task can no longer do is answered with the reason.
fn enqueue(this: Id, operation: Operation) {
    let refused = with(this, |task| match &task.queue {
        Some(queue) => queue.send(operation).err().map(|unsent| (unsent.0, task.failure)),
        None => Some((operation, task.failure)),
    });
    if let Some(Some((operation, failure))) = refused {
        refuse(operation, failure.unwrap_or(CANCELLED));
    }
}

fn keep_block(handler: usize) -> usize {
    match handler {
        0 => 0,
        handler => block_copy(handler as *mut BlockHeader) as usize,
    }
}

extern "C" fn read(this: Id, _: Sel, least: usize, most: usize, timeout: f64, handler: usize) {
    let handler = keep_block(handler);
    enqueue(
        this,
        Operation::Read {
            least,
            most,
            timeout,
            handler,
        },
    );
}

extern "C" fn write(this: Id, _: Sel, bytes: Id, timeout: f64, handler: usize) {
    let bytes = if bytes == 0 { Vec::new() } else { data::bytes(bytes) };
    let handler = keep_block(handler);
    enqueue(
        this,
        Operation::Write {
            bytes,
            timeout,
            handler,
        },
    );
}

extern "C" fn close_read(this: Id, _: Sel) {
    enqueue(this, Operation::CloseRead);
}

extern "C" fn close_write(this: Id, _: Sel) {
    enqueue(this, Operation::CloseWrite);
}

extern "C" fn secure(this: Id, _: Sel) {
    enqueue(this, Operation::Secure);
}

/// The stream is never secured here, so there is nothing to undo.
extern "C" fn stop_secure(_: Id, _: Sel) {}

extern "C" fn capture(this: Id, _: Sel) {
    enqueue(this, Operation::Capture);
}

fn connect(host: &str, port: u16) -> Result<TcpStream, isize> {
    if global_mode() != OfflineMode::Record {
        return Err(NOT_CONNECTED);
    }
    let addresses = (host, port).to_socket_addrs().map_err(|_| CANNOT_FIND_HOST)?;
    for address in addresses {
        if let Ok(socket) = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT) {
            return Ok(socket);
        }
    }
    Err(CANNOT_CONNECT)
}

/// The connection's thread: does the queued operations in order until the task ends.
fn run(this: Id, host: &str, port: u16, waiting: Receiver<Operation>) {
    let cancelled = || with(this, |task| task.cancelled).unwrap_or(true);
    let mut connection = if cancelled() {
        Err(CANCELLED)
    } else {
        connect(host, port)
    };
    if let Ok(socket) = &connection {
        let second = socket.try_clone().ok();
        with(this, |task| task.socket = second);
        if cancelled() {
            connection = Err(CANCELLED);
        }
    }
    if let Err(code) = connection {
        finish(this, Some(code));
    }
    for operation in waiting {
        // A task that already failed answers what was still queued with the same error.
        let failure = if cancelled() {
            Some(CANCELLED)
        } else {
            with(this, |task| task.failure).flatten()
        };
        match (&mut connection, failure) {
            (Ok(socket), None) => perform(this, socket, operation),
            (_, Some(code)) | (&mut Err(code), _) => refuse(operation, code),
        }
    }
    if cancelled() {
        finish(this, Some(CANCELLED));
    }
}

fn perform(this: Id, socket: &mut TcpStream, operation: Operation) {
    let limit = |timeout: f64| (timeout > 0.0).then(|| Duration::from_secs_f64(timeout.min(f64::from(u32::MAX))));
    let code_of = |failure: std::io::Error| match failure.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => TIMED_OUT,
        _ => CONNECTION_LOST,
    };
    let cancelled = || with(this, |task| task.cancelled).unwrap_or(true);
    match operation {
        Operation::Read {
            least,
            most,
            timeout,
            handler,
        } => {
            let _ = socket.set_read_timeout(limit(timeout));
            let mut bytes = Vec::new();
            let mut chunk = vec![0u8; 64 * 1024];
            let mut at_end = false;
            let mut failure = None;
            while bytes.len() < most && (bytes.len() < least || bytes.is_empty()) {
                let wanted = chunk.len().min(most - bytes.len());
                match socket.read(&mut chunk[..wanted]) {
                    Ok(0) => {
                        at_end = true;
                        break;
                    }
                    Ok(length) => bytes.extend_from_slice(&chunk[..length]),
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(error) => {
                        failure = Some(code_of(error));
                        break;
                    }
                }
            }
            if cancelled() {
                failure = Some(CANCELLED);
            }
            with(this, |task| task.received += bytes.len() as i64);
            answer_read(handler, bytes, at_end, failure);
        }
        Operation::Write {
            bytes,
            timeout,
            handler,
        } => {
            let _ = socket.set_write_timeout(limit(timeout));
            let failure = socket.write_all(&bytes).err().map(code_of);
            if failure.is_none() {
                with(this, |task| task.sent += bytes.len() as i64);
            }
            answer_write(handler, failure);
        }
        Operation::CloseRead => {
            let _ = socket.shutdown(Shutdown::Read);
            half_closed(this, true);
        }
        Operation::CloseWrite => {
            let _ = socket.shutdown(Shutdown::Write);
            half_closed(this, false);
        }
        Operation::Secure => {
            let _ = socket.shutdown(Shutdown::Both);
            finish(this, Some(SECURE_CONNECTION_FAILED));
        }
        Operation::Capture => {
            let _ = socket.shutdown(Shutdown::Both);
            finish(this, Some(CONNECTION_LOST));
        }
    }
}

pub(super) fn url_error(code: isize) -> Id {
    let description = match code {
        NOT_CONNECTED => return offline_error(),
        CANCELLED => "cancelled",
        TIMED_OUT => "The request timed out.",
        CANNOT_FIND_HOST => "A server with the specified hostname could not be found.",
        CANNOT_CONNECT => "Could not connect to the server.",
        SECURE_CONNECTION_FAILED => "A secure connection to the server cannot be made.",
        _ => "The network connection was lost.",
    };
    extras::error("NSURLErrorDomain", code, description)
}

fn later(action: impl FnOnce() + Send + 'static) {
    run_loop::post(Work::Native(Box::new(action)));
}

fn refuse(operation: Operation, code: isize) {
    match operation {
        Operation::Read { handler, .. } => answer_read(handler, Vec::new(), false, Some(code)),
        Operation::Write { handler, .. } => answer_write(handler, Some(code)),
        _ => {}
    }
}

fn answer_read(handler: usize, bytes: Vec<u8>, at_end: bool, failure: Option<isize>) {
    if handler == 0 {
        return;
    }
    later(move || {
        let received = if bytes.is_empty() && failure.is_some() {
            0
        } else {
            data::make(&bytes)
        };
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, received, usize::from(at_end), failure.map_or(0, url_error));
        // The handler retains the data if it keeps it.
        if received != 0 {
            counted::release(received);
        }
        block_release(handler as *mut BlockHeader);
    });
}

fn answer_write(handler: usize, failure: Option<isize>) {
    if handler == 0 {
        return;
    }
    later(move || {
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, failure.map_or(0, url_error));
        block_release(handler as *mut BlockHeader);
    });
}

/// Tells the delegate one direction closed; with both closed the task is complete.
fn half_closed(this: Id, reading: bool) {
    let Some((session, both)) = with(this, |task| {
        if reading {
            task.closed_read = true;
        } else {
            task.closed_write = true;
        }
        (task.session, task.closed_read && task.closed_write)
    }) else {
        return;
    };
    let message = if reading {
        "URLSession:readClosedForStreamTask:"
    } else {
        "URLSession:writeClosedForStreamTask:"
    };
    later(move || tell(session, message, &[session, this]));
    if both {
        finish(this, None);
    }
}

fn tell(session: Id, message: &str, arguments: &[Id]) {
    let delegate = property_get(session, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, arguments);
    }
}

/// Ends the task once: its state, then the delegate's completion message.
fn finish(this: Id, failure: Option<isize>) {
    let ended = with(this, |task| {
        if task.state == STATE_COMPLETED {
            return None;
        }
        task.state = STATE_COMPLETED;
        task.failure = failure;
        task.queue = None;
        task.socket = None;
        Some(task.session)
    });
    let Some(Some(session)) = ended else {
        return;
    };
    later(move || {
        session_metrics::report(session, this);
        let error = failure.map_or(0, url_error);
        tell(
            session,
            "URLSession:task:didCompleteWithError:",
            &[session, this, error],
        );
    });
}
