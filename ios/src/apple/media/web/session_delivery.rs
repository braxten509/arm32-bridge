//! Telling a game how its `NSURLSession` tasks go, in Apple's order and on the session's own queue.
//!
//! Used by `super::session`, which makes, starts and stops the tasks. Everything a game hears
//! runs on the queue the game gave, or else on a serial operation queue of the session's own,
//! one thing at a time and never on the main thread.
//!
//! Uses `super::{session_metrics, stream_task, transport, url_protocol}`, `make_callback`,
//! `crate::apple::core_data`, `crate::apple::shared`, `crate::apple_objects::runtime` and
//! `crate::apple_system::mach` blocks.
//!
//! Main parts, in order: the task table, the session's queue, the response, its data, the end of
//! a task, and closing a session.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, MutexGuard};

use gamebridge_offline::{global_mode, OfflineMode, Request, Response};

use super::session_progress::{self, change};
use super::session_transfer::{self, Download, Failure, Policy};
use super::stream_task::{url_error, CANCELLED, CANNOT_CONNECT, NOT_CONNECTED};
use super::transport::{build_ns_http_response, response_object};
use crate::apple::core_data::{data, operations, string};
use crate::apple::services::network::support::allocate_answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

pub(super) const TASK_STATE_RUNNING: usize = 0;
pub(super) const TASK_STATE_SUSPENDED: usize = 1;
pub(super) const TASK_STATE_CANCELING: usize = 2;
pub(super) const TASK_STATE_COMPLETED: usize = 3;

const QUEUE_KEY: &str = "delegateQueue";
const OWN_QUEUE_KEY: &str = "ownsDelegateQueue";
const DATA_CAME: &str = "URLSession:dataTask:didReceiveData:";
const DOWNLOADED: &str = "URLSession:downloadTask:didFinishDownloadingToURL:";
const ENDED: &str = "URLSession:task:didCompleteWithError:";
const WAITS: &str = "URLSession:taskIsWaitingForConnectivity:";
const BODY_SENT: &str = "URLSession:task:didSendBodyData:totalBytesSent:totalBytesExpectedToSend:";
const RESPONSE_MESSAGE: &str = "URLSession:dataTask:didReceiveResponse:completionHandler:";
const REDIRECTED: &str = "URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:";
/// `NSURLSessionResponseCancel`.
const ANSWER_CANCEL: usize = 0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskKind {
    Data,
    Download,
}

pub(super) struct TaskRecord {
    pub(super) session: Id,
    pub(super) request_object: Id,
    pub(super) url_object: Id,
    pub(super) parsed_request: Option<Request>,
    pub(super) policy: Policy,
    pub(super) unreported_bytes: u64,
    pub(super) completion_handler: usize,
    pub(super) kind: TaskKind,
    pub(super) identifier: usize,
    pub(super) state: usize,
    pub(super) started: bool,
    pub(super) cancelled: bool,
    pub(super) response_object: Id,
    pub(super) error_object: Id,
    pub(super) bytes_received: i64,
    pub(super) bytes_expected: i64,
    /// What came, while the game decides whether it wants it.
    pub(super) waiting_body: Option<Vec<u8>>,
    /// The game has heard of the end.
    pub(super) told: bool,
    /// What the game still has to hear, one at a time even on a queue that runs several.
    pub(super) news: VecDeque<Work>,
    pub(super) telling: bool,
}

static TASKS: Mutex<Option<HashMap<Id, TaskRecord>>> = Mutex::new(None);

/// Sessions that close once their last task has ended.
static CLOSING: Mutex<Option<HashSet<Id>>> = Mutex::new(None);

pub(super) fn add_task(task: Id, record: TaskRecord) {
    table().get_or_insert_with(HashMap::new).insert(task, record);
}

fn table() -> MutexGuard<'static, Option<HashMap<Id, TaskRecord>>> {
    TASKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `action` on a task's record, if there is one. `action` must not call the game.
pub(super) fn with_task<R>(task: Id, action: impl FnOnce(&mut TaskRecord) -> R) -> Option<R> {
    table().as_mut()?.get_mut(&task).map(action)
}

/// The tasks of `session` that have not ended, oldest first.
pub(super) fn open_tasks(session: Id) -> Vec<Id> {
    let table = table();
    let mut open: Vec<(usize, Id)> = table
        .iter()
        .flatten()
        .filter(|(_, record)| record.session == session && record.state != TASK_STATE_COMPLETED)
        .map(|(&task, record)| (record.identifier, task))
        .collect();
    open.sort_unstable();
    open.into_iter().map(|(_, task)| task).collect()
}

// ----- The session's queue -----

/// Gives a new session the queue it tells things on; `queue` is the game's own, or 0.
pub(super) fn set_queue(session: Id, queue: Id) {
    if queue != 0 {
        property_set_object(session, QUEUE_KEY, queue);
        return;
    }
    property_set(session, OWN_QUEUE_KEY, 1);
    make_own_queue(session);
}

fn make_own_queue(session: Id) -> Id {
    let own = runtime::send(runtime::class_named("NSOperationQueue"), "new", &[]);
    runtime::send(own, "setMaxConcurrentOperationCount:", &[1]);
    property_set_object(session, QUEUE_KEY, own);
    // The session holds its queue from here on.
    counted::release(own);
    own
}

pub(super) fn queue_of(session: Id) -> Id {
    match property_get(session, QUEUE_KEY).unwrap_or(0) as Id {
        0 if property_get(session, OWN_QUEUE_KEY) == Some(1) => make_own_queue(session),
        queue => queue,
    }
}

pub(super) type Work = Box<dyn FnOnce() + Send>;

/// Runs `work` later on the session's queue, after everything already waiting there.
///
/// A session made without a delegate queue has a serial queue of its own, which `delegateQueue`
/// answers, so that what an app adds there is in order with the session's callbacks.
///
/// During those callbacks `+[NSOperationQueue currentQueue]` is `nil`, as Apple's recorded answer says.
pub(super) fn on_queue(session: Id, work: impl FnOnce() + Send + 'static) {
    let queue = queue_of(session);
    if property_get(session, OWN_QUEUE_KEY) == Some(1) {
        super::connection_schedule::on_queue(queue, move || operations::without_current_queue(work));
    } else {
        super::connection_schedule::on_queue(queue, work);
    }
}

/// Runs `work` later on the queue of the task's session, once the task's earlier work is over.
pub(super) fn tell_later(task: Id, work: impl FnOnce() + Send + 'static) {
    let idle = with_task(task, |record| {
        record.news.push_back(Box::new(work));
        let idle = !std::mem::replace(&mut record.telling, true);
        idle.then_some(record.session)
    });
    if let Some(Some(session)) = idle {
        on_queue(session, move || tell_next(task));
    }
}

fn tell_next(task: Id) {
    if let Some(Some(work)) = with_task(task, |record| record.news.pop_front()) {
        work();
    }
    let more = with_task(task, |record| {
        record.telling = !record.news.is_empty();
        record.telling.then_some(record.session)
    });
    if let Some(Some(session)) = more {
        on_queue(session, move || tell_next(task));
    }
}

/// Who hears `message` about `task`: its own delegate if that one listens, or else the session's.
fn listener(session: Id, task: Id, message: &str) -> Id {
    let own = property_get(task, "delegate").unwrap_or(0) as Id;
    if own != 0 && runtime::responds(own, message) {
        own
    } else {
        delegate_of(session)
    }
}

fn delegate_of(session: Id) -> Id {
    property_get(session, "delegate").unwrap_or(0) as Id
}

fn tell(delegate: Id, message: &str, arguments: &[usize]) {
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, arguments);
    }
}

// ----- Answers that point elsewhere -----

/// The session of a task whose delegate wants to be asked about such an answer.
pub(super) fn redirect_listener(task: Id) -> Option<Id> {
    let session = with_task(task, |record| record.session)?;
    let configuration = property_get(session, "configuration").unwrap_or(0) as Id;
    // A background session follows every redirect without a question; only such a one has a name.
    if configuration != 0 && runtime::send(configuration, "identifier", &[]) != 0 {
        return None;
    }
    let delegate = listener(session, task, REDIRECTED);
    // A 32-bit game can't call a block of ours yet, so it isn't asked.
    let can_answer = crate::loader::try_loaded().is_some();
    (can_answer && delegate != 0 && runtime::responds(delegate, REDIRECTED)).then_some(session)
}

pub(super) fn tell_redirect(session: Id, task: Id, answer: Id, request: Id, block: usize) {
    tell(
        listener(session, task, REDIRECTED),
        REDIRECTED,
        &[session, task, answer, request, block],
    );
}

// ----- The response -----

/// The server's answer to `task` is here, or there is none.
pub(super) fn answer_arrived(task: Id, answer: Option<Response>) {
    let Some(address) = with_task(task, |record| record.url_object) else {
        return;
    };
    tell_later(task, move || match answer {
        Some(answer) => {
            let (response, body) = build_ns_http_response(address, &answer);
            tell_response(task, response, body, 0);
        }
        None => {
            let code = match global_mode() {
                OfflineMode::Record | OfflineMode::Online => CANNOT_CONNECT,
                _ => NOT_CONNECTED,
            };
            tell_response(task, 0, Vec::new(), url_error(code));
        }
    });
}

/// The game's own `NSURLProtocol` is done with `task`.
pub(super) fn protocol_answered(task: Id, response: Id, body: Vec<u8>, error: Id) {
    for object in [response, error] {
        if object != 0 {
            counted::keep(object);
        }
    }
    tell_later(task, move || {
        super::url_protocol::finish_protocol(task);
        tell_response(task, response, body, error);
    });
}

/// Tells about the response first. The game may stop the task there, or let its data come.
fn tell_response(task: Id, response: Id, body: Vec<u8>, error: Id) {
    let length = body.len() as i64;
    let keys = ["state", "response", "countOfBytesExpectedToReceive"];
    let running = change(task, &keys, |record| {
        if record.cancelled {
            return None;
        }
        if error == 0 {
            record.response_object = response;
            record.bytes_expected = length;
            record.waiting_body = Some(body);
        }
        let sent = record.parsed_request.as_ref().map_or(0, |request| request.body.len());
        Some((record.session, record.kind, record.completion_handler != 0, sent))
    });
    let Some(Some((session, kind, has_handler, sent))) = running else {
        for object in [response, error] {
            if object != 0 {
                counted::release(object);
            }
        }
        return;
    };
    if error != 0 {
        end(task, error, 0);
        return;
    }
    session_progress::show(task);
    if has_handler {
        give_data(task);
        return;
    }
    if sent != 0 {
        tell(
            listener(session, task, BODY_SENT),
            BODY_SENT,
            &[session, task, sent, sent, sent],
        );
    }
    let delegate = listener(session, task, RESPONSE_MESSAGE);
    // A 32-bit game can't call a block of ours yet, so it isn't asked: its data just comes.
    let can_answer = crate::loader::try_loaded().is_some();
    if kind == TaskKind::Data && can_answer && delegate != 0 && runtime::responds(delegate, RESPONSE_MESSAGE) {
        // Apple's task counts as held back until the game answers.
        change(task, &["state"], |record| {
            if !record.cancelled {
                record.state = TASK_STATE_SUSPENDED;
            }
        });
        let block = response_choice(task);
        runtime::send(delegate, RESPONSE_MESSAGE, &[session, task, response, block]);
        // The game made its own copy if it answers later.
        block_release(block as *mut BlockHeader);
    } else {
        give_data(task);
    }
}

/// The block a game calls with what to do after the response.
fn response_choice(task: Id) -> usize {
    allocate_answer_block(Box::new(move |answer| match answer {
        ANSWER_CANCEL => cancel(task),
        _ => tell_later(task, move || give_data(task)),
    }))
}

// ----- The data -----

/// Hands over what came, once, and ends the task.
fn give_data(task: Id) {
    let waiting = change(task, &["state", "countOfBytesReceived"], |record| {
        if record.cancelled {
            return None;
        }
        let body = record.waiting_body.take()?;
        record.state = TASK_STATE_RUNNING;
        record.bytes_received = body.len() as i64;
        let has_handler = record.completion_handler != 0;
        Some((record.session, record.kind, has_handler, body))
    });
    let Some(Some((session, kind, has_handler, body))) = waiting else {
        return;
    };
    session_progress::show(task);
    match kind {
        TaskKind::Data => {
            let content = data::make(&body);
            if !body.is_empty() && !has_handler {
                tell(listener(session, task, DATA_CAME), DATA_CAME, &[session, task, content]);
            }
            end(task, 0, content);
            counted::release(content);
        }
        TaskKind::Download => match session_transfer::save_protocol_download(&body) {
            Ok(file) => {
                let length = body.len();
                if length != 0 && !has_handler {
                    tell(
                        listener(session, task, DOWNLOAD_PROGRESS),
                        DOWNLOAD_PROGRESS,
                        &[session, task, length, length, length],
                    );
                }
                finish_download(task, file);
            }
            Err(error) => end(task, url_error(error.code()), 0),
        },
    }
}

const DOWNLOAD_PROGRESS: &str = "URLSession:downloadTask:didWriteData:totalBytesWritten:totalBytesExpectedToWrite:";

pub(super) fn cancelled(task: Id) -> bool {
    with_task(task, |record| record.cancelled || record.state == TASK_STATE_COMPLETED).unwrap_or(true)
}

pub(super) fn waiting_for_connectivity(task: Id) {
    tell_later(task, move || {
        if let Some(session) = with_task(task, |record| record.session).filter(|_| !cancelled(task)) {
            tell(listener(session, task, WAITS), WAITS, &[session, task]);
        }
    });
}

pub(super) fn transfer_failed(task: Id, error: Failure) {
    tell_later(task, move || {
        if !cancelled(task) {
            end(task, url_error(error.code()), 0);
        }
    });
}

/// Coalesces chunks when the game's delegate queue is busy.
pub(super) fn download_progress(task: Id, count: u64, total: u64, expected: Option<u64>) {
    let keys = ["countOfBytesExpectedToReceive", "countOfBytesReceived"];
    let offered = change(task, &keys, |record| {
        if record.cancelled || record.state == TASK_STATE_COMPLETED {
            return false;
        }
        let offer = record.completion_handler == 0 && record.unreported_bytes == 0;
        if record.completion_handler == 0 {
            record.unreported_bytes = record.unreported_bytes.saturating_add(count);
        }
        record.bytes_received = total as i64;
        record.bytes_expected = expected.map_or(-1, |length| length as i64);
        offer
    });
    session_progress::show(task);
    if offered == Some(true) {
        tell_later(task, move || {
            if let Some((session, count, total, expected)) = with_task(task, |record| {
                (
                    record.session,
                    std::mem::take(&mut record.unreported_bytes),
                    record.bytes_received,
                    record.bytes_expected,
                )
            })
            .filter(|_| !cancelled(task))
            {
                tell(
                    listener(session, task, DOWNLOAD_PROGRESS),
                    DOWNLOAD_PROGRESS,
                    &[session, task, count as usize, total as usize, expected as usize],
                );
            }
        });
    }
}

pub(super) fn download_arrived(task: Id, response: Response, file: Download, length: u64) {
    tell_later(task, move || {
        let Some(address) = with_task(task, |record| record.url_object).filter(|_| !cancelled(task)) else {
            return;
        };
        let response = response_object(address, &response, Some(length));
        let keys = ["response", "countOfBytesExpectedToReceive", "countOfBytesReceived"];
        change(task, &keys, |record| {
            record.response_object = response;
            record.bytes_expected = length as i64;
            record.bytes_received = length as i64;
        });
        session_progress::show(task);
        finish_download(task, file);
    });
}

fn finish_download(task: Id, file: Download) {
    let Some((session, has_handler)) =
        with_task(task, |record| (record.session, record.completion_handler != 0)).filter(|_| !cancelled(task))
    else {
        return;
    };
    let address = runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::make(&file.path().to_string_lossy())],
    );
    if !has_handler {
        tell(
            listener(session, task, DOWNLOADED),
            DOWNLOADED,
            &[session, task, address],
        );
    }
    end(task, 0, address);
    // The file remains valid through the delegate or completion handler.
    drop(file);
}

// ----- The end of a task -----

/// Stops a task; the game hears of it as an error, on the session's queue.
pub(super) fn cancel(task: Id) {
    let stopped = change(task, &["state"], |record| {
        if record.cancelled || record.state == TASK_STATE_COMPLETED {
            return None;
        }
        record.cancelled = true;
        record.state = TASK_STATE_CANCELING;
        record.waiting_body = None;
        Some(())
    });
    if stopped.flatten().is_none() {
        return;
    }
    crate::apple::services::connectivity::wake_waiters();
    super::url_protocol::cancel_protocol(task);
    tell_later(task, move || end(task, url_error(CANCELLED), 0));
}

/// Ends a task once: its handler hears of it, or else the session's delegate.
fn end(task: Id, error: Id, content: Id) {
    let ended = change(task, &["error", "state"], |record| {
        // A task stopped while its data was handed over still ends as stopped.
        if record.state == TASK_STATE_COMPLETED || (record.cancelled && error == 0) {
            return None;
        }
        record.state = TASK_STATE_COMPLETED;
        record.error_object = error;
        let handler = std::mem::take(&mut record.completion_handler);
        let response = if error == 0 { record.response_object } else { 0 };
        Some((record.session, handler, response))
    });
    let Some(Some((session, handler, response))) = ended else {
        return;
    };
    session_progress::show(task);
    super::session_metrics::report(session, task);
    if handler != 0 {
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, content, response, error);
        block_release(handler as *mut BlockHeader);
    } else {
        tell(listener(session, task, ENDED), ENDED, &[session, task, error]);
    }
    with_task(task, |record| record.told = true);
    close_if_done(session);
}

// ----- Closing a session -----

/// Closes `session` once its last task has ended, which may be now.
pub(super) fn close_when_done(session: Id) {
    CLOSING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashSet::new)
        .insert(session);
    close_if_done(session);
}

fn close_if_done(session: Id) {
    // While a task is still told about, its delegate must stay.
    let busy = |record: &TaskRecord| record.session == session && !record.told;
    if table().iter().flatten().any(|(_, record)| busy(record)) {
        return;
    }
    let closes = CLOSING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .is_some_and(|closing| closing.remove(&session));
    if !closes {
        return;
    }
    on_queue(session, move || {
        let delegate = delegate_of(session);
        if delegate != 0 {
            property_set(session, "delegate", 0);
            tell(delegate, "URLSession:didBecomeInvalidWithError:", &[session, 0]);
            runtime::send(delegate, "release", &[]);
        }
        // Nothing more runs on a queue of the session's own: let go of it, as the session itself
        // is never freed here. The running work holds it until it is over.
        if property_get(session, OWN_QUEUE_KEY) == Some(1) {
            property_set_object(session, QUEUE_KEY, 0);
        }
    });
}
