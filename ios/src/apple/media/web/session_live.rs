//! Live HTTP execution path for `NSURLSession` data, upload, and resumable download tasks.
//!
//! Used by `super::session_transfer` in `Record` and `Online` modes. Coordinates `ActiveTransfer`
//! registration, streamed uploads with SHA-256 body fingerprinting for offline recording,
//! `BecomeDownload` / `BecomeStream` sink transitions, and download resume-data creation.
//!
//! Uses `super::{conversation, session, session_control, session_delivery, session_pieces,
//! session_resume, session_stream, session_transfer, session_upload, stream_task}` and
//! `gamebridge_offline`.
//!
//! Main parts, in order: `transfer_live`, download/data completion branches,
//! `record_with_sent_upload`, `prepare_live_options`, and `build_resume_if_allowed`.

use std::cell::Cell;
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gamebridge_offline::{global_mode, record_global_exchange_with_fingerprint, OfflineMode, Request, Response};

use super::conversation::{address_of, converse_asking};
use super::session::declared_content_length;
use super::session_control::{register_transfer, ActiveTransfer, StreamSink, TaskGate, TransferRegistration};
use super::session_delivery::{self, SuccessPath, TaskKind};
use super::session_pieces::{temp_folder, Download};
use super::session_resume::{can_resume, encode_resume_data, ResumeInfo};
use super::session_stream;
use super::session_transfer::{live_with_transfer, Failure, Limits, LiveOptions, Policy, WorkerGuard};
use super::session_upload::{UploadReader, UploadSource};
use super::stream_task;
use crate::apple_objects::runtime::Id;

#[allow(clippy::too_many_arguments)]
pub(super) fn transfer_live(
    guard: &mut WorkerGuard,
    task: Id,
    kind: TaskKind,
    request: &Request,
    upload_source: UploadSource,
    resume_info: Option<ResumeInfo>,
    resume_offset: u64,
    gate: &Arc<TaskGate>,
    started_mark: Duration,
    policy: Policy,
    limits: Limits,
    url_object: Id,
    goes_on: &impl Fn(&str, &Response, Request) -> Option<Request>,
) -> Result<(), (Failure, Option<Vec<u8>>)> {
    let spool_folder = temp_folder().ok();
    let stream_response = kind == TaskKind::Data && session_delivery::streams_data_to_delegate(task);
    let capture_body = global_mode() == OfflineMode::Record;
    let upload_reader = (!upload_source.is_empty()).then(|| {
        UploadReader::new(
            task,
            gate.clone(),
            upload_source,
            started_mark,
            policy.idle,
            policy.resource,
            capture_body,
        )
    });
    let sink = if stream_response {
        StreamSink::SessionData {
            task,
            url_object,
            deliver_chunks: true,
        }
    } else {
        StreamSink::None
    };
    let registration = register_transfer(Arc::new(ActiveTransfer {
        task,
        gate: Some(gate.clone()),
        started_mark,
        resource_limit: policy.resource,
        upload: Mutex::new(upload_reader),
        sink: Mutex::new(sink),
        last_headers: Mutex::new(None),
        streamed_response: Mutex::new(false),
        resume_offset,
        download_resumed: Mutex::new(false),
    }));
    if kind == TaskKind::Download {
        transfer_live_download(
            task,
            request,
            resume_info,
            resume_offset,
            gate,
            policy,
            limits,
            spool_folder.as_deref(),
            &registration,
            goes_on,
        )
    } else {
        transfer_live_data(
            guard,
            task,
            request,
            gate,
            policy,
            limits,
            spool_folder.as_deref(),
            stream_response,
            &registration,
            goes_on,
        )
    }
}

#[allow(clippy::too_many_arguments)]
fn transfer_live_download(
    task: Id,
    request: &Request,
    resume_info: Option<ResumeInfo>,
    resume_offset: u64,
    gate: &Arc<TaskGate>,
    policy: Policy,
    limits: Limits,
    spool_folder: Option<&Path>,
    registration: &TransferRegistration,
    goes_on: &impl Fn(&str, &Response, Request) -> Option<Request>,
) -> Result<(), (Failure, Option<Vec<u8>>)> {
    let attempt = Cell::new(0usize);
    let download = match resume_info.as_ref().filter(|info| info.bytes_received > 0) {
        Some(info) => Download::existing(info.temp_file.clone()),
        None => {
            let (download, file) = Download::new().map_err(|error| (error, None))?;
            drop(file);
            download
        }
    };
    let ask = |asked: &Request| {
        let current_attempt = attempt.get();
        attempt.set(current_attempt + 1);
        let options = prepare_live_options(
            asked,
            current_attempt,
            Some(download.path()),
            spool_folder,
            task,
            registration,
            false,
            resume_offset,
        )?;
        live_with_transfer(asked, limits, options, registration)
    };
    match converse_asking(request, policy.jar, ask, goes_on) {
        Ok(mut answer) => {
            let is_redirect_answer = matches!(answer.status, 301 | 302 | 303 | 307 | 308)
                && answer.header("Location").is_some_and(|value| !value.is_empty());
            if is_redirect_answer {
                let mut file = File::create(download.path()).map_err(|_| (Failure::WriteFile, None))?;
                let body = answer.materialized_body();
                file.write_all(&body).map_err(|_| (Failure::WriteFile, None))?;
                if let Some(spool) = answer.blob_path.take() {
                    let _ = std::fs::remove_file(spool);
                }
                answer.body.clear();
            }
            let length = std::fs::metadata(download.path())
                .map_err(|_| (Failure::WriteFile, None))?
                .len();
            answer.blob_path = Some(download.path().to_path_buf());
            match session_delivery::worker_claim_success(task) {
                SuccessPath::Deliver => {
                    record_with_sent_upload(request, registration, &answer);
                    session_stream::download_arrived(task, answer, download, length);
                    Ok(())
                }
                SuccessPath::ResumeCancel => {
                    let resume_bytes = build_resume_if_allowed(
                        request,
                        registration,
                        Some(&answer),
                        download,
                        gate,
                        Failure::Cancelled,
                    );
                    session_delivery::finish_resume_cancel(task, resume_bytes);
                    Ok(())
                }
                SuccessPath::Ignore => Ok(()),
            }
        }
        Err(Failure::RestartFromZero) => {
            if resume_offset > 0 {
                let _ = download.keep();
            }
            Err((Failure::RestartFromZero, None))
        }
        Err(failure) => {
            let resume_bytes = build_resume_if_allowed(request, registration, None, download, gate, failure);
            Err((failure, resume_bytes))
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn transfer_live_data(
    guard: &mut WorkerGuard,
    task: Id,
    request: &Request,
    gate: &Arc<TaskGate>,
    policy: Policy,
    limits: Limits,
    spool_folder: Option<&Path>,
    stream_response: bool,
    registration: &TransferRegistration,
    goes_on: &impl Fn(&str, &Response, Request) -> Option<Request>,
) -> Result<(), (Failure, Option<Vec<u8>>)> {
    let attempt = Cell::new(0usize);
    let ask = |asked: &Request| {
        let current_attempt = attempt.get();
        attempt.set(current_attempt + 1);
        let options = prepare_live_options(
            asked,
            current_attempt,
            None,
            spool_folder,
            task,
            registration,
            stream_response,
            0,
        )?;
        live_with_transfer(asked, limits, options, registration)
    };
    let outcome = converse_asking(request, policy.jar, ask, goes_on);
    let final_sink = {
        let mut sink = registration
            .transfer
            .sink
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut *sink, StreamSink::None)
    };
    match final_sink {
        StreamSink::SessionDownload {
            task: new_task,
            download,
            file,
            written,
            ..
        } => {
            drop(file);
            guard.set_task(new_task);
            match outcome {
                Ok(mut answer) => {
                    if let Some(spool) = answer.blob_path.take() {
                        let _ = std::fs::remove_file(spool);
                    }
                    answer.blob_path = Some(download.path().to_path_buf());
                    match session_delivery::worker_claim_success(new_task) {
                        SuccessPath::Deliver => {
                            record_with_sent_upload(request, registration, &answer);
                            session_stream::download_arrived(new_task, answer, download, written);
                            Ok(())
                        }
                        SuccessPath::ResumeCancel => {
                            let resume_bytes = build_resume_if_allowed(
                                request,
                                registration,
                                Some(&answer),
                                download,
                                gate,
                                Failure::Cancelled,
                            );
                            session_delivery::finish_resume_cancel(new_task, resume_bytes);
                            Ok(())
                        }
                        SuccessPath::Ignore => Ok(()),
                    }
                }
                Err(failure) => {
                    let resume_bytes = build_resume_if_allowed(request, registration, None, download, gate, failure);
                    Err((failure, resume_bytes))
                }
            }
        }
        StreamSink::SessionStream { task: new_task } => {
            guard.disarm();
            match outcome {
                Ok(answer) => {
                    if let Some(path) = answer.blob_path {
                        let _ = std::fs::remove_file(path);
                    }
                    stream_task::finish_converted_body(new_task, Ok(()));
                }
                Err(failure) => {
                    stream_task::finish_converted_body(new_task, Err(failure.told().code()));
                }
            }
            Ok(())
        }
        _ => {
            let answer = outcome.map_err(|error| (error, None))?;
            let spool = answer.blob_path.clone().map(Download::existing);
            let streamed = *registration
                .transfer
                .streamed_response
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if session_delivery::worker_claim_success(task) == SuccessPath::Deliver {
                record_with_sent_upload(request, registration, &answer);
                if streamed {
                    drop(spool);
                    session_stream::stream_finished(task);
                } else {
                    session_stream::answer_arrived_with_spool(task, Some(answer), spool);
                }
            }
            Ok(())
        }
    }
}

fn record_with_sent_upload(request: &Request, registration: &TransferRegistration, answer: &Response) {
    if global_mode() != OfflineMode::Record {
        return;
    }
    let summary = registration
        .transfer
        .upload
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .map(UploadReader::take_sent_summary);
    match summary {
        Some((fingerprint, captured)) => {
            if !captured.is_empty() && request.body.is_empty() {
                let mut recorded = request.clone();
                recorded.body = captured;
                let _ = record_global_exchange_with_fingerprint(&recorded, fingerprint, answer);
            } else {
                let _ = record_global_exchange_with_fingerprint(request, fingerprint, answer);
            }
        }
        None => {
            let _ = record_global_exchange_with_fingerprint(request, None, answer);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn prepare_live_options<'a>(
    asked: &Request,
    attempt: usize,
    destination: Option<&'a Path>,
    spool_folder: Option<&'a Path>,
    task: Id,
    registration: &TransferRegistration,
    stream_response: bool,
    resume_offset: u64,
) -> Result<LiveOptions<'a>, Failure> {
    let mut upload_guard = registration
        .transfer
        .upload
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (stream_upload, upload_length) = if let Some(reader) = upload_guard.as_mut() {
        if attempt > 0 && matches!(asked.method.as_str(), "GET" | "HEAD") {
            reader.clear_body();
            (false, 0)
        } else {
            if attempt > 0 {
                reader.update_declared_length(declared_content_length(asked));
            }
            reader.prepare_attempt(attempt > 0)?;
            let active = !reader.is_empty();
            let length = reader.known_length().map_or(-1, |value| value as i64);
            (active, length)
        }
    } else {
        (false, 0)
    };
    Ok(LiveOptions {
        destination,
        spool_folder,
        task,
        transfer_id: registration.identifier,
        stream_upload,
        upload_length,
        stream_response,
        resume_offset,
    })
}

fn build_resume_if_allowed(
    request: &Request,
    registration: &TransferRegistration,
    answer: Option<&Response>,
    download: Download,
    gate: &TaskGate,
    failure: Failure,
) -> Option<Vec<u8>> {
    let should_save = gate.wants_resume_data() || failure != Failure::Cancelled;
    if !should_save {
        return None;
    }
    let header_response = answer.cloned().or_else(|| {
        registration
            .transfer
            .last_headers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
            .map(|(status, headers)| Response::from_parts(status, headers, Vec::new()))
    })?;
    if !can_resume(&request.method, &header_response) {
        return None;
    }
    let bytes_received = std::fs::metadata(download.path()).ok()?.len();
    if bytes_received == 0 {
        return None;
    }
    let url = header_response.url.clone().unwrap_or_else(|| address_of(request));
    let info = ResumeInfo {
        url,
        temp_file: download.keep(),
        bytes_received,
        etag: header_response.header("ETag").map(str::to_string),
        last_modified: header_response.header("Last-Modified").map(str::to_string),
    };
    encode_resume_data(&info)
}
