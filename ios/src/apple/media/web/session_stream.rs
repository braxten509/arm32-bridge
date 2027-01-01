//! Streamed data chunks, `BecomeDownload`/`BecomeStream` conversions, and upload/download progress.
//!
//! Used by `super::{session, session_control, session_delivery, session_host_http, session_pieces,
//! session_transfer, session_upload}`. Runs callbacks on the task's session queue via
//! `super::session_delivery`.
//!
//! Uses `super::{session, session_delivery, session_pieces, session_progress, session_transfer,
//! stream_task, transport, url_protocol}`, `crate::apple::core_data::{data, string}`,
//! `crate::apple::services::network::support`, `crate::apple::shared::{counted, properties}`,
//! `crate::apple_objects::runtime`, and `mach`.
//!
//! Main parts, in order: `HeaderAction`, streamed response headers and chunks, buffered and spooled
//! response delivery, and upload/download progress and completion notifications.

use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

use gamebridge_offline::{global_mode, OfflineMode, Response};

use super::session;
use super::session_delivery::{
    cancel, cancelled, claim_finishing, end, listener, notify_chunk_drained, release_converted_task, table, tell,
    tell_later, wait_for_chunk_slot_timeout, with_task, TaskKind, TASK_STATE_COMPLETED, TASK_STATE_RUNNING,
    TASK_STATE_SUSPENDED,
};
use super::session_pieces::Download;
use super::session_progress::{self, change};
pub(super) use super::session_progress::{download_progress, download_resumed, upload_progress};
use super::session_transfer::{self, Failure};
use super::stream_task::{self, url_error, CANNOT_CONNECT, NOT_CONNECTED};
use super::transport::{build_ns_http_response, data_from_response, response_object};
use crate::apple::core_data::{data, string};
use crate::apple::services::network::support::allocate_answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

const DATA_CAME: &str = "URLSession:dataTask:didReceiveData:";
const DOWNLOADED: &str = "URLSession:downloadTask:didFinishDownloadingToURL:";
const DOWNLOAD_PROGRESS: &str = "URLSession:downloadTask:didWriteData:totalBytesWritten:totalBytesExpectedToWrite:";
const BODY_SENT: &str = "URLSession:task:didSendBodyData:totalBytesSent:totalBytesExpectedToSend:";
const RESPONSE_MESSAGE: &str = "URLSession:dataTask:didReceiveResponse:completionHandler:";
const BECOME_DOWNLOAD: &str = "URLSession:dataTask:didBecomeDownloadTask:";
const BECOME_STREAM: &str = "URLSession:dataTask:didBecomeStreamTask:";
/// `NSURLSessionResponseDisposition` values from Foundation.
const ANSWER_CANCEL: usize = 0;
const ANSWER_BECOME_DOWNLOAD: usize = 2;
const ANSWER_BECOME_STREAM: usize = 3;
/// Bounds how many unread streamed chunks wait on a slow delegate queue (~1 MB at 64 KB each).
const MAX_PENDING_CHUNKS: usize = 16;
const WAIT_POLL: Duration = Duration::from_millis(50);

/// How a streamed response continues after `URLSession:dataTask:didReceiveResponse:completionHandler:`.
pub(super) enum HeaderAction {
    AllowData { deliver_chunks: bool },
    BecomeDownload { new_task: Id },
    BecomeStream { new_task: Id },
}

// ----- Streamed data task delivery -----

/// Delivers response headers for a streamed data task and waits for the delegate's disposition.
///
/// The wait is bounded by the remaining `timeoutIntervalForResource` on the active clock and wakes
/// immediately on cancel or session invalidation. `BecomeDownload` / `BecomeStream` create and notify
/// the delegate of the new task before releasing the header wait.
pub(super) fn stream_headers_arrived(
    task: Id,
    address: Id,
    answer: &Response,
    expected: Option<u64>,
    started_mark: Duration,
    resource_limit: Duration,
) -> Result<HeaderAction, Failure> {
    let Some(gate) = with_task(task, |record| record.gate.clone()) else {
        return Err(Failure::Cancelled);
    };
    if !gate.wait_if_suspended() {
        return Err(Failure::Cancelled);
    }
    let answer = answer.clone();
    let (sender, receiver) = channel::<Result<HeaderAction, Failure>>();
    tell_later(task, move || {
        let response = response_object(address, &answer, expected);
        let keys = ["state", "response", "countOfBytesExpectedToReceive"];
        let running = change(task, &keys, |record| {
            if record.cancelled || record.converted {
                return None;
            }
            record.response_object = response;
            record.bytes_expected = expected.map_or(-1, |length| length as i64);
            let sent = if record.bytes_sent == 0 && record.bytes_expected_to_send > 0 {
                record.bytes_sent = record.bytes_expected_to_send;
                record.bytes_sent as usize
            } else {
                0
            };
            Some((record.session, record.completion_handler != 0, sent))
        });
        let Some(Some((session, has_handler, sent))) = running else {
            counted::release(response);
            let _ = sender.send(Err(Failure::Cancelled));
            return;
        };
        property_set_object(task, "response", response);
        counted::release(response);
        session_progress::show(task);
        if has_handler {
            let _ = sender.send(Ok(HeaderAction::AllowData { deliver_chunks: false }));
            return;
        }
        if sent != 0 {
            tell(
                listener(session, task, BODY_SENT),
                BODY_SENT,
                &[session, task, sent, sent, sent],
            );
        }
        let deliver_chunks = has_data_delegate(session, task);
        let delegate = listener(session, task, RESPONSE_MESSAGE);
        let can_answer = crate::loader::try_loaded().is_some();
        if can_answer && delegate != 0 && runtime::responds(delegate, RESPONSE_MESSAGE) {
            change(task, &["state"], |record| {
                if !record.cancelled {
                    record.waiting_response_choice = true;
                    record.state = TASK_STATE_SUSPENDED;
                }
            });
            let block = allocate_answer_block(Box::new(move |choice| {
                let outcome = match choice {
                    ANSWER_CANCEL => {
                        cancel(task);
                        Err(Failure::Cancelled)
                    }
                    ANSWER_BECOME_DOWNLOAD => convert_to_download(session, task),
                    ANSWER_BECOME_STREAM => convert_to_stream(session, task),
                    _ => {
                        change(task, &["state"], |record| {
                            record.waiting_response_choice = false;
                            if !record.cancelled && !record.user_suspended {
                                record.state = TASK_STATE_RUNNING;
                            }
                        });
                        Ok(HeaderAction::AllowData { deliver_chunks })
                    }
                };
                let _ = sender.send(outcome);
            }));
            runtime::send(delegate, RESPONSE_MESSAGE, &[session, task, response, block]);
            block_release(block as *mut BlockHeader);
        } else {
            let _ = sender.send(Ok(HeaderAction::AllowData { deliver_chunks }));
        }
    });
    loop {
        if gate.is_cancelled() {
            return Err(Failure::Cancelled);
        }
        let remaining = gate.active_remaining_since(started_mark, resource_limit);
        if remaining.is_zero() {
            return Err(Failure::Timeout);
        }
        match receiver.recv_timeout(remaining.min(WAIT_POLL)) {
            Ok(outcome) => {
                if gate.is_cancelled() {
                    return Err(Failure::Cancelled);
                }
                return outcome;
            }
            Err(RecvTimeoutError::Disconnected) => return Err(Failure::Cancelled),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

fn has_data_delegate(session: Id, task: Id) -> bool {
    let delegate = listener(session, task, DATA_CAME);
    delegate != 0 && runtime::responds(delegate, DATA_CAME)
}

fn convert_to_download(session: Id, old_task: Id) -> Result<HeaderAction, Failure> {
    let Some(new_task) = session::create_converted_download_task(old_task) else {
        return Err(Failure::Cancelled);
    };
    release_converted_task(old_task);
    tell(
        listener(session, old_task, BECOME_DOWNLOAD),
        BECOME_DOWNLOAD,
        &[session, old_task, new_task],
    );
    Ok(HeaderAction::BecomeDownload { new_task })
}

fn convert_to_stream(session: Id, old_task: Id) -> Result<HeaderAction, Failure> {
    let Some((gate, http_key)) = with_task(old_task, |record| {
        if record.cancelled || record.converted {
            None
        } else {
            Some((record.gate.clone(), record.http_key))
        }
    })
    .flatten() else {
        return Err(Failure::Cancelled);
    };
    let new_task = stream_task::create_converted_stream_task(session, old_task, gate, http_key);
    release_converted_task(old_task);
    tell(
        listener(session, old_task, BECOME_STREAM),
        BECOME_STREAM,
        &[session, old_task, new_task],
    );
    Ok(HeaderAction::BecomeStream { new_task })
}

/// Counts received bytes when the delegate does not implement `didReceiveData:`, skipping data work.
pub(super) fn stream_bytes_counted(task: Id, count: usize) -> Result<(), Failure> {
    let ok = with_task(task, |record| {
        if record.cancelled || record.converted || record.state == TASK_STATE_COMPLETED {
            return false;
        }
        record.bytes_received = record.bytes_received.saturating_add(count as i64);
        true
    })
    .unwrap_or(false);
    if !ok {
        return Err(Failure::Cancelled);
    }
    session_progress::show(task);
    Ok(())
}

/// Hands one streamed piece of a data task's body to `URLSession:dataTask:didReceiveData:`.
pub(super) fn stream_chunk_arrived(
    task: Id,
    chunk: Vec<u8>,
    started_mark: Duration,
    resource_limit: Duration,
) -> Result<(), Failure> {
    if chunk.is_empty() {
        return if cancelled(task) {
            Err(Failure::Cancelled)
        } else {
            Ok(())
        };
    }
    let mut guard = table();
    loop {
        let Some(record) = guard.as_mut().and_then(|tasks| tasks.get_mut(&task)) else {
            return Err(Failure::Cancelled);
        };
        if record.cancelled || record.converted || record.state == TASK_STATE_COMPLETED {
            return Err(Failure::Cancelled);
        }
        if record.pending_chunks < MAX_PENDING_CHUNKS {
            record.pending_chunks += 1;
            break;
        }
        let remaining = record.gate.active_remaining_since(started_mark, resource_limit);
        if remaining.is_zero() {
            return Err(Failure::Timeout);
        }
        guard = wait_for_chunk_slot_timeout(guard, remaining.min(WAIT_POLL));
    }
    drop(guard);
    tell_later(task, move || {
        let info = change(task, &["countOfBytesReceived"], |record| {
            record.pending_chunks = record.pending_chunks.saturating_sub(1);
            notify_chunk_drained();
            if record.cancelled || record.converted || record.state == TASK_STATE_COMPLETED {
                return None;
            }
            record.bytes_received = record.bytes_received.saturating_add(chunk.len() as i64);
            Some((record.session, record.completion_handler != 0))
        });
        let Some(Some((session, has_handler))) = info else {
            return;
        };
        session_progress::show(task);
        if !has_handler {
            let content = data::make(&chunk);
            tell(listener(session, task, DATA_CAME), DATA_CAME, &[session, task, content]);
            counted::release(content);
        }
    });
    Ok(())
}

/// Completes a data task whose headers and chunks were streamed directly to its delegate.
pub(super) fn stream_finished(task: Id) {
    tell_later(task, move || {
        if claim_finishing(task) {
            end(task, 0, 0);
        }
    });
}

// ----- Buffered and spooled responses -----

/// The server's answer to `task` is here, or there is none.
pub(super) fn answer_arrived(task: Id, answer: Option<Response>) {
    answer_arrived_with_spool(task, answer, None);
}

/// Delivers a response whose body may live in an RAII temp spool file that deletes itself on drop.
pub(super) fn answer_arrived_with_spool(task: Id, answer: Option<Response>, spool_file: Option<Download>) {
    let Some(address) = with_task(task, |record| record.url_object) else {
        drop(spool_file);
        return;
    };
    tell_later(task, move || match answer {
        Some(answer) => {
            if let Some(spool) = spool_file {
                let length = std::fs::metadata(spool.path()).ok().map(|metadata| metadata.len());
                let response = response_object(address, &answer, length);
                tell_spooled_response(task, response, answer, spool, length);
            } else {
                let (response, body) = build_ns_http_response(address, &answer);
                tell_response(task, response, body, 0);
            }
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

fn tell_spooled_response(task: Id, response: Id, answer: Response, spool: Download, length: Option<u64>) {
    let keys = ["state", "response", "countOfBytesExpectedToReceive"];
    let running = change(task, &keys, |record| {
        if record.cancelled || record.converted {
            return None;
        }
        record.response_object = response;
        record.bytes_expected = length.map_or(-1, |value| value as i64);
        record.waiting_spool = Some((answer, spool));
        Some(record.completion_handler != 0)
    });
    if running.flatten().is_none() {
        counted::release(response);
        return;
    }
    property_set_object(task, "response", response);
    counted::release(response);
    session_progress::show(task);
    give_data(task);
}

fn tell_response(task: Id, response: Id, body: Vec<u8>, error: Id) {
    let length = body.len() as i64;
    let keys = ["state", "response", "countOfBytesExpectedToReceive"];
    let running = change(task, &keys, |record| {
        if record.cancelled || record.converted {
            return None;
        }
        if error == 0 {
            record.response_object = response;
            record.bytes_expected = length;
            record.waiting_body = Some(body);
        }
        let sent = if record.bytes_sent == 0 && record.bytes_expected_to_send > 0 {
            record.bytes_sent = record.bytes_expected_to_send;
            record.bytes_sent as usize
        } else {
            0
        };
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
        property_set_object(task, "error", error);
        counted::release(error);
        if claim_finishing(task) {
            end(task, error, 0);
        }
        return;
    }
    property_set_object(task, "response", response);
    counted::release(response);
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
    let can_answer = crate::loader::try_loaded().is_some();
    if kind == TaskKind::Data && can_answer && delegate != 0 && runtime::responds(delegate, RESPONSE_MESSAGE) {
        change(task, &["state"], |record| {
            if !record.cancelled {
                record.waiting_response_choice = true;
                record.state = TASK_STATE_SUSPENDED;
            }
        });
        let block = response_choice(session, task);
        runtime::send(delegate, RESPONSE_MESSAGE, &[session, task, response, block]);
        block_release(block as *mut BlockHeader);
    } else {
        give_data(task);
    }
}

fn response_choice(session: Id, task: Id) -> usize {
    allocate_answer_block(Box::new(move |answer| match answer {
        ANSWER_CANCEL => cancel(task),
        ANSWER_BECOME_DOWNLOAD => {
            let body = with_task(task, |record| record.waiting_body.take()).flatten();
            if let Ok(HeaderAction::BecomeDownload { new_task }) = convert_to_download(session, task) {
                let bytes = body.unwrap_or_default();
                tell_later(new_task, move || deliver_buffered_download(new_task, &bytes));
            }
        }
        ANSWER_BECOME_STREAM => {
            let body = with_task(task, |record| record.waiting_body.take()).flatten();
            if let Ok(HeaderAction::BecomeStream { new_task }) = convert_to_stream(session, task) {
                let bytes = body.unwrap_or_default();
                if !bytes.is_empty() {
                    let _ = stream_task::push_converted_bytes(new_task, bytes);
                }
                stream_task::finish_converted_body(new_task, Ok(()));
            }
        }
        _ => {
            with_task(task, |record| record.waiting_response_choice = false);
            tell_later(task, move || give_data(task));
        }
    }))
}

fn deliver_buffered_download(task: Id, body: &[u8]) {
    let Some(session) = with_task(task, |record| record.session).filter(|_| !cancelled(task)) else {
        return;
    };
    match session_transfer::save_protocol_download(body) {
        Ok(file) => {
            let length = body.len();
            change(task, &["countOfBytesReceived"], |record| {
                record.bytes_received = length as i64;
            });
            session_progress::show(task);
            if length != 0 {
                tell(
                    listener(session, task, DOWNLOAD_PROGRESS),
                    DOWNLOAD_PROGRESS,
                    &[session, task, length, length, length],
                );
            }
            finish_download(task, file);
        }
        Err(error) => {
            if claim_finishing(task) {
                end(task, url_error(error.code()), 0);
            }
        }
    }
}

fn give_data(task: Id) {
    let waiting = change(task, &["state", "countOfBytesReceived"], |record| {
        if record.cancelled || record.converted || record.finishing {
            return None;
        }
        if let Some((answer, spool)) = record.waiting_spool.take() {
            record.state = TASK_STATE_RUNNING;
            return Some((
                record.session,
                record.kind,
                record.completion_handler != 0,
                None,
                Some((answer, spool)),
            ));
        }
        let body = record.waiting_body.take()?;
        record.state = TASK_STATE_RUNNING;
        record.bytes_received = body.len() as i64;
        Some((
            record.session,
            record.kind,
            record.completion_handler != 0,
            Some(body),
            None,
        ))
    });
    let Some(Some((session, kind, has_handler, body, spooled))) = waiting else {
        return;
    };
    if let Some((answer, spool)) = spooled {
        let built = data_from_response(&answer);
        drop(spool);
        if !claim_finishing(task) {
            if let Ok(content) = built {
                counted::release(content);
            }
            return;
        }
        match built {
            Ok(content) => {
                let length = data::bytes(content).len() as i64;
                change(task, &["countOfBytesReceived"], |record| {
                    record.bytes_received = length;
                    if record.bytes_expected < 0 {
                        record.bytes_expected = length;
                    }
                });
                session_progress::show(task);
                end(task, 0, content);
                counted::release(content);
            }
            Err(failure) => end(task, url_error(failure.code()), 0),
        }
        return;
    }
    let body = body.unwrap_or_default();
    session_progress::show(task);
    match kind {
        TaskKind::Data => {
            if !claim_finishing(task) {
                return;
            }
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
            Err(error) => {
                if claim_finishing(task) {
                    end(task, url_error(error.code()), 0);
                }
            }
        },
    }
}

// ----- Download completion -----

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
        property_set_object(task, "response", response);
        counted::release(response);
        session_progress::show(task);
        finish_download(task, file);
    });
}

fn finish_download(task: Id, file: Download) {
    if !claim_finishing(task) {
        return;
    }
    let Some((session, has_handler)) = with_task(task, |record| (record.session, record.completion_handler != 0))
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
    drop(file);
}
