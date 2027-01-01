//! `NSURLSession` task lifecycle, delegate queue serialization, suspend/resume, and cleanup.
//!
//! Used by `super::{session, session_control, session_settings, session_stream, session_transfer}`.
//! Runs all task callbacks in order on the session's delegate queue (or a serial queue of its own).
//!
//! State transitions, gate transitions, and final completion ownership are decided under the single
//! `TASKS` lock so suspend/resume and cancel-with-resume-data never race. Finished task records are
//! dropped once the last callback returns and the session releases its one task reference.
//!
//! Main parts, in order: the task table and cleanup, the session's queue, delegate lookups,
//! worker completion claims, suspend/resume/cancel, and closing a session.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

use gamebridge_offline::{Request, Response};

use super::session_control::TaskGate;
use super::session_pieces::Download;
use super::session_progress::{self, change};
use super::session_resume::{error_with_resume_data, ResumeInfo};
use super::session_transfer::Failure;
use super::session_upload::UploadSource;
use super::stream_task::{url_error, CANCELLED};
use crate::apple::core_data::{data, operations};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

pub(super) const TASK_STATE_RUNNING: usize = 0;
pub(super) const TASK_STATE_SUSPENDED: usize = 1;
pub(super) const TASK_STATE_CANCELING: usize = 2;
pub(super) const TASK_STATE_COMPLETED: usize = 3;

const QUEUE_KEY: &str = "delegateQueue";
const OWN_QUEUE_KEY: &str = "ownsDelegateQueue";
const ENDED: &str = "URLSession:task:didCompleteWithError:";
const WAITS: &str = "URLSession:taskIsWaitingForConnectivity:";
const NEED_BODY_STREAM: &str = "URLSession:task:needNewBodyStream:";
const REDIRECTED: &str = "URLSession:task:willPerformHTTPRedirection:newRequest:completionHandler:";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskKind {
    Data,
    Download,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SuccessPath {
    Deliver,
    ResumeCancel,
    Ignore,
}

pub(super) struct TaskRecord {
    pub(super) session: Id,
    pub(super) http_key: Id,
    pub(super) request_object: Id,
    pub(super) url_object: Id,
    pub(super) parsed_request: Option<Request>,
    pub(super) upload_source: UploadSource,
    pub(super) resume_info: Option<ResumeInfo>,
    pub(super) gate: Arc<TaskGate>,
    pub(super) policy: super::session_transfer::Policy,
    pub(super) unreported_bytes: u64,
    pub(super) completion_handler: usize,
    pub(super) resume_data_handlers: Vec<usize>,
    pub(super) kind: TaskKind,
    pub(super) identifier: usize,
    pub(super) state: usize,
    pub(super) started: bool,
    pub(super) worker_running: bool,
    pub(super) worker_owns_cancel: bool,
    pub(super) finishing: bool,
    pub(super) converted: bool,
    pub(super) user_suspended: bool,
    pub(super) waiting_response_choice: bool,
    pub(super) cancelled: bool,
    pub(super) response_object: Id,
    pub(super) error_object: Id,
    pub(super) bytes_received: i64,
    pub(super) bytes_expected: i64,
    pub(super) bytes_sent: i64,
    pub(super) bytes_expected_to_send: i64,
    /// What came, while the game decides whether it wants it.
    pub(super) waiting_body: Option<Vec<u8>>,
    /// RAII spooled temp file for large completion-handler responses (deletes itself on drop).
    pub(super) waiting_spool: Option<(Response, Download)>,
    pub(super) pending_chunks: usize,
    /// The game has heard of the end.
    pub(super) told: bool,
    /// What the game still has to hear, one at a time even on a queue that runs several.
    pub(super) news: VecDeque<Work>,
    pub(super) telling: bool,
}

impl Drop for TaskRecord {
    fn drop(&mut self) {
        if self.url_object != 0 {
            counted::release(self.url_object);
            self.url_object = 0;
        }
        if self.completion_handler != 0 {
            block_release(self.completion_handler as *mut BlockHeader);
            self.completion_handler = 0;
        }
        for handler in self.resume_data_handlers.drain(..) {
            if handler != 0 {
                block_release(handler as *mut BlockHeader);
            }
        }
        self.waiting_spool = None;
    }
}

static TASKS: Mutex<Option<HashMap<Id, TaskRecord>>> = Mutex::new(None);
static CHUNK_DRAINED: Condvar = Condvar::new();
/// Sessions that close once their last task has ended.
static CLOSING: Mutex<Option<HashSet<Id>>> = Mutex::new(None);

pub(super) fn add_task(task: Id, record: TaskRecord, retain_for_session: bool) {
    if retain_for_session {
        counted::keep(task);
    }
    property_set(task, "taskIdentifier", record.identifier as u64);
    property_set(task, "session", record.session as u64);
    property_set_object(task, "originalRequest", record.request_object);
    property_set(task, "countOfBytesExpectedToSend", record.bytes_expected_to_send as u64);
    property_set(task, "countOfBytesExpectedToReceive", record.bytes_expected as u64);
    table().get_or_insert_with(HashMap::new).insert(task, record);
}

pub(super) fn table() -> MutexGuard<'static, Option<HashMap<Id, TaskRecord>>> {
    TASKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn wait_for_chunk_slot_timeout(
    guard: MutexGuard<'static, Option<HashMap<Id, TaskRecord>>>,
    wait: Duration,
) -> MutexGuard<'static, Option<HashMap<Id, TaskRecord>>> {
    let (guard, _) = CHUNK_DRAINED
        .wait_timeout(guard, wait)
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard
}

pub(super) fn notify_chunk_drained() {
    CHUNK_DRAINED.notify_all();
}

/// Runs `action` on a task's record, if there is one. `action` must not call the game.
pub(super) fn with_task<R>(task: Id, action: impl FnOnce(&mut TaskRecord) -> R) -> Option<R> {
    table().as_mut()?.get_mut(&task).map(action)
}

/// Removes a finished task's record, persists queryable metadata, and releases the session's reference.
fn release_finished_task(task: Id) {
    let removed = table().as_mut().and_then(|tasks| tasks.remove(&task));
    CHUNK_DRAINED.notify_all();
    if let Some(record) = removed {
        property_set(task, "countOfBytesReceived", record.bytes_received as u64);
        property_set(task, "countOfBytesExpectedToReceive", record.bytes_expected as u64);
        property_set(task, "countOfBytesSent", record.bytes_sent as u64);
        property_set(task, "countOfBytesExpectedToSend", record.bytes_expected_to_send as u64);
        if record.response_object != 0 {
            property_set_object(task, "response", record.response_object);
        }
        if record.error_object != 0 {
            property_set_object(task, "error", record.error_object);
        }
        drop(record);
        counted::release(task);
    }
}

/// Retires a data task converted into a download or stream task without firing `didCompleteWithError:`.
pub(super) fn release_converted_task(task: Id) {
    let removed = table().as_mut().and_then(|tasks| {
        if let Some(record) = tasks.get_mut(&task) {
            record.converted = true;
            record.worker_running = false;
            record.finishing = true;
            record.told = true;
            record.state = TASK_STATE_COMPLETED;
        }
        tasks.remove(&task)
    });
    CHUNK_DRAINED.notify_all();
    if let Some(record) = removed {
        let session = record.session;
        property_set(task, "countOfBytesReceived", record.bytes_received as u64);
        property_set(task, "countOfBytesExpectedToReceive", record.bytes_expected as u64);
        property_set(task, "countOfBytesSent", record.bytes_sent as u64);
        property_set(task, "countOfBytesExpectedToSend", record.bytes_expected_to_send as u64);
        if record.response_object != 0 {
            property_set_object(task, "response", record.response_object);
        }
        drop(record);
        counted::release(task);
        close_if_done(session);
    }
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
        if record.user_suspended && !record.cancelled {
            return None;
        }
        let idle = !std::mem::replace(&mut record.telling, true);
        idle.then_some(record.session)
    });
    if let Some(Some(session)) = idle {
        on_queue(session, move || tell_next(task));
    }
}

fn tell_next(task: Id) {
    let next = with_task(task, |record| {
        if record.user_suspended && !record.cancelled {
            record.telling = false;
            return None;
        }
        record.news.pop_front()
    });
    if let Some(Some(work)) = next {
        work();
    }
    let more = with_task(task, |record| {
        if record.user_suspended && !record.cancelled {
            record.telling = false;
            return None;
        }
        record.telling = !record.news.is_empty();
        record.telling.then_some(record.session)
    });
    if let Some(Some(session)) = more {
        on_queue(session, move || tell_next(task));
    }
}

/// Who hears `message` about `task`: its own delegate if that one listens, or else the session's.
pub(super) fn listener(session: Id, task: Id, message: &str) -> Id {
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

pub(super) fn tell(delegate: Id, message: &str, arguments: &[usize]) {
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, arguments);
    }
}

// ----- Delegate lookups -----

/// The session of a task whose delegate wants to be asked about a redirect.
pub(super) fn redirect_listener(task: Id) -> Option<Id> {
    let session = with_task(task, |record| record.session)?;
    let configuration = property_get(session, "configuration").unwrap_or(0) as Id;
    if configuration != 0 && runtime::send(configuration, "identifier", &[]) != 0 {
        return None;
    }
    let delegate = listener(session, task, REDIRECTED);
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

/// The session of a task whose delegate provides fresh upload streams via `needNewBodyStream:`.
pub(super) fn body_stream_listener(task: Id) -> Option<Id> {
    let session = with_task(task, |record| record.session)?;
    let delegate = listener(session, task, NEED_BODY_STREAM);
    let can_answer = crate::loader::try_loaded().is_some();
    (can_answer && delegate != 0 && runtime::responds(delegate, NEED_BODY_STREAM)).then_some(session)
}

pub(super) fn tell_need_body_stream(session: Id, task: Id, block: usize) {
    tell(
        listener(session, task, NEED_BODY_STREAM),
        NEED_BODY_STREAM,
        &[session, task, block],
    );
}

/// Whether `task` is a data task without a completion handler that should receive streamed headers/chunks.
pub(super) fn streams_data_to_delegate(task: Id) -> bool {
    with_task(task, |record| {
        record.kind == TaskKind::Data && record.completion_handler == 0
    })
    .unwrap_or(false)
}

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

// ----- Worker completion ownership -----

/// Atomically ends the worker phase for a successful transfer and decides who finishes the task.
pub(super) fn worker_claim_success(task: Id) -> SuccessPath {
    with_task(task, |record| {
        record.worker_running = false;
        if record.converted {
            return SuccessPath::Ignore;
        }
        if record.cancelled {
            if record.worker_owns_cancel && !record.finishing {
                record.finishing = true;
                return SuccessPath::ResumeCancel;
            }
            return SuccessPath::Ignore;
        }
        if record.finishing {
            SuccessPath::Ignore
        } else {
            SuccessPath::Deliver
        }
    })
    .unwrap_or(SuccessPath::Ignore)
}

/// Claims final callback delivery right before `didFinishDownloadingToURL:` / `end` runs.
pub(super) fn claim_finishing(task: Id) -> bool {
    with_task(task, |record| {
        if record.cancelled || record.finishing || record.converted || record.state == TASK_STATE_COMPLETED {
            return false;
        }
        record.finishing = true;
        true
    })
    .unwrap_or(false)
}

pub(super) fn transfer_failed(task: Id, error: Failure) {
    download_failed_with_resume(task, error, None);
}

/// Atomically finishes a failed or resume-cancelled worker transfer under the `TASKS` lock.
pub(super) fn download_failed_with_resume(task: Id, error: Failure, resume_bytes: Option<Vec<u8>>) {
    let action = with_task(task, |record| {
        record.worker_running = false;
        if record.converted || record.finishing || record.state == TASK_STATE_COMPLETED {
            return 0u8;
        }
        if record.worker_owns_cancel {
            record.finishing = true;
            return 1u8;
        }
        if record.cancelled {
            return 0u8;
        }
        record.finishing = true;
        2u8
    })
    .unwrap_or(0);
    match action {
        1 => finish_resume_cancel(task, resume_bytes),
        2 => {
            tell_later(task, move || {
                let error_object = match resume_bytes.as_deref() {
                    Some(bytes) => error_with_resume_data(error.code(), bytes),
                    None => url_error(error.code()),
                };
                end(task, error_object, 0);
            });
        }
        _ => {}
    }
}

// ----- Suspend, resume, cancel, and end -----

/// Pauses reading and holds delegate callbacks until `resume_suspended` or `cancel`.
pub(super) fn suspend(task: Id) {
    change(task, &["state"], |record| {
        if record.cancelled || record.finishing || record.state == TASK_STATE_COMPLETED {
            return;
        }
        record.user_suspended = true;
        if record.state == TASK_STATE_RUNNING {
            record.state = TASK_STATE_SUSPENDED;
        }
        record.gate.suspend();
    });
}

/// Wakes a suspended task's reader and drains any callbacks held while suspended.
pub(super) fn resume_suspended(task: Id) {
    let drain = change(task, &["state"], |record| {
        if record.cancelled || record.finishing || record.state == TASK_STATE_COMPLETED || !record.user_suspended {
            return None;
        }
        record.user_suspended = false;
        if !record.waiting_response_choice {
            record.state = TASK_STATE_RUNNING;
        }
        record.gate.resume();
        (!record.news.is_empty() && !std::mem::replace(&mut record.telling, true)).then_some(record.session)
    })
    .flatten();
    if let Some(session) = drain {
        on_queue(session, move || tell_next(task));
    }
}

/// Stops a task; the game hears of it as an error, on the session's queue.
pub(super) fn cancel(task: Id) {
    let http_key = change(task, &["state"], |record| {
        if record.cancelled || record.finishing || record.converted || record.state == TASK_STATE_COMPLETED {
            return None;
        }
        record.cancelled = true;
        record.finishing = true;
        record.user_suspended = false;
        record.state = TASK_STATE_CANCELING;
        record.waiting_body = None;
        record.waiting_spool = None;
        record.gate.cancel(false);
        Some(record.http_key)
    })
    .flatten();
    let Some(http_key) = http_key else {
        return;
    };
    wake_after_cancel(task, http_key);
    tell_later(task, move || end(task, url_error(CANCELLED), 0));
}

/// Cancels a download task and delivers resume data to `handler` when the server allows ranges.
pub(super) fn cancel_producing_resume_data(task: Id, handler: usize) {
    enum Action {
        HandlerOnly(Id),
        InterruptWorker(Id),
        FinishNow(Id),
        AlreadyWaitingWorker,
    }
    let copied = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    let decision = change(task, &["state"], |record| {
        if record.state == TASK_STATE_COMPLETED || record.converted || record.finishing {
            return Action::HandlerOnly(record.session);
        }
        if record.worker_owns_cancel {
            if copied != 0 {
                record.resume_data_handlers.push(copied);
            }
            return Action::AlreadyWaitingWorker;
        }
        if record.cancelled {
            return Action::HandlerOnly(record.session);
        }
        record.cancelled = true;
        record.user_suspended = false;
        record.state = TASK_STATE_CANCELING;
        record.waiting_body = None;
        record.waiting_spool = None;
        if copied != 0 {
            record.resume_data_handlers.push(copied);
        }
        if record.kind == TaskKind::Download && record.started && record.worker_running {
            record.worker_owns_cancel = true;
            record.gate.cancel(true);
            Action::InterruptWorker(record.http_key)
        } else {
            record.finishing = true;
            record.gate.cancel(false);
            Action::FinishNow(record.http_key)
        }
    });
    match decision {
        Some(Action::InterruptWorker(http_key)) => wake_after_cancel(task, http_key),
        Some(Action::FinishNow(http_key)) => {
            wake_after_cancel(task, http_key);
            finish_resume_cancel(task, None);
        }
        Some(Action::AlreadyWaitingWorker) => {}
        Some(Action::HandlerOnly(session)) => invoke_resume_handler_later(session, copied, None),
        None => {
            let session = property_get(task, "session").unwrap_or(0) as Id;
            invoke_resume_handler_later(session, copied, None);
        }
    }
}

fn wake_after_cancel(task: Id, http_key: Id) {
    CHUNK_DRAINED.notify_all();
    #[cfg(target_os = "android")]
    crate::doors::media::cancel_live_http(http_key);
    #[cfg(not(target_os = "android"))]
    let _ = http_key;
    crate::apple::services::connectivity::wake_waiters();
    super::url_protocol::cancel_protocol(task);
}

/// Completes a download cancelled via `cancelByProducingResumeData:`.
pub(super) fn finish_resume_cancel(task: Id, resume_bytes: Option<Vec<u8>>) {
    tell_later(task, move || {
        let handlers = with_task(task, |record| std::mem::take(&mut record.resume_data_handlers)).unwrap_or_default();
        let resume_data = resume_bytes.as_deref().map(data::make).unwrap_or(0);
        for handler in handlers {
            if handler != 0 {
                let header = handler as *const BlockHeader;
                let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
                invoke(handler, resume_data);
                block_release(handler as *mut BlockHeader);
            }
        }
        let error = match resume_bytes.as_deref() {
            Some(bytes) => error_with_resume_data(CANCELLED, bytes),
            None => url_error(CANCELLED),
        };
        if resume_data != 0 {
            counted::release(resume_data);
        }
        end(task, error, 0);
    });
}

fn invoke_resume_handler_later(session: Id, handler: usize, resume_bytes: Option<Vec<u8>>) {
    if handler == 0 {
        return;
    }
    on_queue(session, move || {
        let resume_data = resume_bytes.as_deref().map(data::make).unwrap_or(0);
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, resume_data);
        if resume_data != 0 {
            counted::release(resume_data);
        }
        block_release(handler as *mut BlockHeader);
    });
}

/// Ends a task once: its handler hears of it, or else the session's delegate, then drops its record.
pub(super) fn end(task: Id, error: Id, content: Id) {
    let ended = change(task, &["error", "state"], |record| {
        if record.state == TASK_STATE_COMPLETED || record.converted || (record.cancelled && error == 0) {
            return None;
        }
        record.state = TASK_STATE_COMPLETED;
        record.finishing = true;
        record.error_object = error;
        let handler = std::mem::take(&mut record.completion_handler);
        let response = if error == 0 { record.response_object } else { 0 };
        Some((record.session, handler, response))
    });
    let Some(Some((session, handler, response))) = ended else {
        return;
    };
    if error != 0 {
        property_set_object(task, "error", error);
    }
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
    release_finished_task(task);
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
        if property_get(session, OWN_QUEUE_KEY) == Some(1) {
            property_set_object(session, QUEUE_KEY, 0);
        }
    });
}
