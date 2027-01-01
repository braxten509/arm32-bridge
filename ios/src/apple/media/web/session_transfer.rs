//! One web transfer of a session: offline replay, live dispatch, suspendable limits, and resume retries.
//!
//! Used by `super::{connection, film_fetch, session, session_live, session_stream}` and
//! `crate::loader::android_http`. Uses `super::{conversation, redirects, session_control,
//! session_delivery, session_host_http, session_live, session_pieces, session_resume,
//! session_stream, session_upload}`, `gamebridge_offline`, and `connectivity`.
//!
//! Main parts, in order: `Policy`, `Limits`, `LiveOptions`, `Failure`, `WorkerGuard`, `start`,
//! `transfer`, and the live request entry points.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gamebridge_offline::{answer_global_with_fingerprint, global_mode, OfflineMode, Request, Response};

use super::conversation::{follow, Jar};
#[cfg(target_os = "android")]
use super::film_fetch;
use super::redirects::task_goes_on;
use super::session_control::{register_transfer, ActiveTransfer, StreamSink, TaskGate, TransferRegistration};
use super::session_delivery::{self, SuccessPath, TaskKind};
use super::session_live::transfer_live;
pub(super) use super::session_pieces::{
    read_up_to, save_protocol_download, stream_offline_data, temp_folder, transfer_offline_download, Download,
};
use super::session_resume::ResumeInfo;
use super::session_stream;
use super::session_upload::{UploadReader, UploadSource};
use crate::apple::services::connectivity;
use crate::apple_objects::runtime::Id;

const REQUEST_TIMEOUT: f64 = 60.0;
const RESOURCE_TIMEOUT: f64 = 604_800.0;
const MAX_SECONDS: f64 = i32::MAX as f64 / 1000.0;
pub(super) const CHUNK_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(super) struct Policy {
    pub(super) idle: Duration,
    pub(super) resource: Duration,
    waits: bool,
    pub(super) jar: Jar,
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub idle: Duration,
    pub resource: Duration,
}

impl Limits {
    #[cfg(target_os = "android")]
    pub(crate) fn legacy() -> Self {
        Self {
            idle: Duration::from_secs(20),
            resource: Duration::from_secs(MAX_SECONDS as u64),
        }
    }
}

/// Parameters for one live HTTP exchange executed via Android `OfflineIosHttp` or host `curl`.
#[derive(Clone, Copy, Default)]
pub struct LiveOptions<'a> {
    pub destination: Option<&'a Path>,
    pub spool_folder: Option<&'a Path>,
    pub task: usize,
    pub transfer_id: usize,
    pub stream_upload: bool,
    pub upload_length: i64,
    pub stream_response: bool,
    pub resume_offset: u64,
}

fn duration(value: f64, fallback: f64) -> Duration {
    let seconds = if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    };
    Duration::from_secs_f64(seconds.clamp(0.001, MAX_SECONDS))
}

impl Policy {
    pub(super) fn new(request: f64, resource: f64, explicit: Option<f64>, waits: bool, jar: Jar) -> Self {
        Self {
            idle: duration(explicit.unwrap_or(request), REQUEST_TIMEOUT),
            resource: duration(resource, RESOURCE_TIMEOUT),
            waits,
            jar,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Offline,
    Connect,
    Timeout,
    CreateFile,
    WriteFile,
    TooManyRedirects,
    Cancelled,
    UnknownHost,
    InsecureRedirect,
    TooLarge,
    BodyStreamExhausted,
    RestartFromZero,
}

impl Failure {
    /// A connection that failed while the phone has no network is told as "offline", as on the iPhone.
    pub(super) fn told(self) -> Self {
        match self {
            Self::Connect | Self::UnknownHost if connectivity::current() == connectivity::Path::Unavailable => {
                Self::Offline
            }
            other => other,
        }
    }

    pub(super) fn code(self) -> isize {
        match self {
            Self::Offline => -1009,
            Self::Connect | Self::RestartFromZero => -1004,
            Self::Timeout => -1001,
            Self::CreateFile => -3000,
            Self::WriteFile => -3003,
            Self::TooManyRedirects => -1007,
            Self::Cancelled => -999,
            Self::UnknownHost => -1003,
            Self::InsecureRedirect => -1022,
            Self::TooLarge => -1103,
            Self::BodyStreamExhausted => -1021,
        }
    }
}

/// Ensures any unexpected worker exit still resolves `worker_running` and pending cancel callbacks.
pub(super) struct WorkerGuard {
    task: Id,
    active: bool,
}

impl WorkerGuard {
    fn new(task: Id) -> Self {
        Self { task, active: true }
    }

    pub(super) fn set_task(&mut self, task: Id) {
        self.task = task;
    }

    pub(super) fn disarm(&mut self) {
        self.active = false;
    }
}

impl Drop for WorkerGuard {
    fn drop(&mut self) {
        if self.active {
            session_delivery::download_failed_with_resume(self.task, Failure::Connect, None);
        }
    }
}

pub(super) fn start(
    task: Id,
    kind: TaskKind,
    request: Request,
    upload_source: UploadSource,
    resume_info: Option<ResumeInfo>,
    gate: Arc<TaskGate>,
    policy: Policy,
) {
    if global_mode() == OfflineMode::Off {
        session_delivery::transfer_failed(task, Failure::Offline);
        return;
    }
    std::thread::spawn(move || {
        let mut guard = WorkerGuard::new(task);
        match transfer(
            &mut guard,
            task,
            kind,
            request,
            upload_source,
            resume_info,
            &gate,
            policy,
        ) {
            Ok(()) => guard.disarm(),
            Err((error, resume_bytes)) => {
                let target = guard.task;
                guard.disarm();
                session_delivery::download_failed_with_resume(target, error.told(), resume_bytes);
            }
        }
    });
}

fn validate_resume_info(resume_info: Option<ResumeInfo>) -> Option<ResumeInfo> {
    let info = resume_info?;
    if info.bytes_received == 0 {
        return None;
    }
    let actual = std::fs::metadata(&info.temp_file).ok()?.len();
    (actual == info.bytes_received).then_some(info)
}

fn strip_range_headers(request: &mut Request) {
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("Range") && !name.eq_ignore_ascii_case("If-Range"));
}

#[allow(clippy::too_many_arguments)]
fn transfer(
    guard: &mut WorkerGuard,
    task: Id,
    kind: TaskKind,
    mut request: Request,
    upload_source: UploadSource,
    resume_info: Option<ResumeInfo>,
    gate: &Arc<TaskGate>,
    policy: Policy,
) -> Result<(), (Failure, Option<Vec<u8>>)> {
    let started_mark = gate.active_now();
    let remaining = || gate.active_remaining_since(started_mark, policy.resource);
    let away = global_mode().reaches_internet() && connectivity::current() == connectivity::Path::Unavailable;
    if away && policy.waits {
        session_delivery::waiting_for_connectivity(task);
        connectivity::wait_for_change(remaining(), || gate.is_cancelled());
    }
    if !gate.wait_if_suspended() {
        return Err((Failure::Cancelled, None));
    }
    let resource = remaining();
    if resource.is_zero() {
        return Err((Failure::Timeout, None));
    }
    let resume_info = validate_resume_info(resume_info);
    let resume_offset = resume_info.as_ref().map_or(0, |info| info.bytes_received);
    if let Some(info) = &resume_info {
        strip_range_headers(&mut request);
        request
            .headers
            .push(("Range".into(), format!("bytes={}-", info.bytes_received)));
        if let Some(validator) = info.etag.as_deref().or(info.last_modified.as_deref()) {
            request.headers.push(("If-Range".into(), validator.into()));
        }
    }
    let limits = Limits {
        idle: policy.idle,
        resource,
    };
    let goes_on = |address: &str, answer: &Response, next: Request| {
        task_goes_on(task, address, answer, next, gate, started_mark, policy.resource)
    };
    let url_object = session_delivery::with_task(task, |record| record.url_object).unwrap_or(0);
    match global_mode() {
        OfflineMode::Off => Err((Failure::Offline, None)),
        OfflineMode::Offline => {
            let mut body_fingerprint = None;
            if !upload_source.is_empty() && request.body.is_empty() {
                let mut reader = UploadReader::new(
                    task,
                    gate.clone(),
                    upload_source,
                    started_mark,
                    policy.idle,
                    policy.resource,
                    true,
                );
                reader.prepare_attempt(false).map_err(|error| (error, None))?;
                let mut buffer = vec![0u8; CHUNK_BYTES];
                loop {
                    let count = reader.read_chunk(&mut buffer).map_err(|error| (error, None))?;
                    if count == 0 {
                        break;
                    }
                }
                let (hash, captured) = reader.take_sent_summary();
                body_fingerprint = hash;
                if !captured.is_empty() {
                    request.body = captured;
                }
            }
            let fingerprint_ref = body_fingerprint.as_deref();
            let ask = |asked: &Request| answer_global_with_fingerprint(asked, fingerprint_ref).ok_or(Failure::Offline);
            let answer = follow(&request, ask, goes_on).map_err(|error| (error, None))?;
            if kind == TaskKind::Download {
                match transfer_offline_download(
                    task,
                    &request,
                    answer,
                    resume_info,
                    gate,
                    started_mark,
                    policy.resource,
                ) {
                    Err((Failure::RestartFromZero, _)) => {
                        strip_range_headers(&mut request);
                        let fresh = follow(&request, ask, goes_on).map_err(|error| (error, None))?;
                        transfer_offline_download(task, &request, fresh, None, gate, started_mark, policy.resource)
                    }
                    other => other,
                }
            } else if session_delivery::streams_data_to_delegate(task) {
                stream_offline_data(task, url_object, &answer, gate, started_mark, policy.resource)
                    .map_err(|error| (error, None))
            } else {
                if session_delivery::worker_claim_success(task) == SuccessPath::Deliver {
                    session_stream::answer_arrived(task, Some(answer));
                }
                Ok(())
            }
        }
        OfflineMode::Record | OfflineMode::Online => match transfer_live(
            guard,
            task,
            kind,
            &request,
            upload_source,
            resume_info,
            resume_offset,
            gate,
            started_mark,
            policy,
            limits,
            url_object,
            &goes_on,
        ) {
            Err((Failure::RestartFromZero, _)) if kind == TaskKind::Download && resume_offset > 0 => {
                strip_range_headers(&mut request);
                let fresh_limits = Limits {
                    idle: policy.idle,
                    resource: gate.active_remaining_since(started_mark, policy.resource),
                };
                if fresh_limits.resource.is_zero() {
                    return Err((Failure::Timeout, None));
                }
                transfer_live(
                    guard,
                    task,
                    kind,
                    &request,
                    UploadSource::Empty,
                    None,
                    0,
                    gate,
                    started_mark,
                    policy,
                    fresh_limits,
                    url_object,
                    &goes_on,
                )
            }
            other => other,
        },
    }
}

/// Runs a live HTTP request for `film_fetch` or other non-session callers.
pub(super) fn live(request: &Request, limits: Limits, path: Option<&Path>, task: Id) -> Result<Response, Failure> {
    let spool_folder = temp_folder().ok();
    let options = LiveOptions {
        destination: path,
        spool_folder: spool_folder.as_deref(),
        task,
        ..LiveOptions::default()
    };
    #[cfg(target_os = "android")]
    {
        crate::doors::media::perform_live_http(request, limits, options)
    }
    #[cfg(not(target_os = "android"))]
    {
        super::session_host_http::live_curl(request, limits, options, None)
    }
}

/// Runs a live HTTP request with streaming hooks for `NSURLConnection`.
pub(super) fn live_for_connection(
    request: &Request,
    connection: Id,
    url_object: Id,
    gate: Arc<TaskGate>,
) -> Result<(Response, bool), Failure> {
    let limits = Limits {
        idle: Duration::from_secs(20),
        resource: Duration::from_secs(MAX_SECONDS as u64),
    };
    let started_mark = gate.active_now();
    let spool_folder = temp_folder().ok();
    let registration = register_transfer(Arc::new(ActiveTransfer {
        task: connection,
        gate: Some(gate),
        started_mark,
        resource_limit: limits.resource,
        upload: Mutex::new(None),
        sink: Mutex::new(StreamSink::Connection {
            connection,
            url_object,
            deliver_chunks: true,
        }),
        last_headers: Mutex::new(None),
        streamed_response: Mutex::new(false),
        resume_offset: 0,
        download_resumed: Mutex::new(false),
    }));
    let options = LiveOptions {
        destination: None,
        spool_folder: spool_folder.as_deref(),
        task: connection,
        transfer_id: registration.identifier,
        stream_upload: false,
        upload_length: 0,
        stream_response: true,
        resume_offset: 0,
    };
    let response = live_with_transfer(request, limits, options, &registration)?;
    let streamed = *registration
        .transfer
        .streamed_response
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Ok((response, streamed))
}

#[cfg(target_os = "android")]
pub(super) fn live_with_transfer(
    request: &Request,
    limits: Limits,
    options: LiveOptions<'_>,
    _registration: &TransferRegistration,
) -> Result<Response, Failure> {
    crate::doors::media::perform_live_http(request, limits, options)
}

#[cfg(not(target_os = "android"))]
pub(super) fn live_with_transfer(
    request: &Request,
    limits: Limits,
    options: LiveOptions<'_>,
    registration: &TransferRegistration,
) -> Result<Response, Failure> {
    super::session_host_http::live_curl(request, limits, options, Some(&registration.transfer))
}

/// Receives progress from Android after a download chunk reaches disk.
#[cfg(target_os = "android")]
pub fn android_progress(task: Id, count: u64, total: u64, expected: Option<u64>) -> bool {
    if let Some(most) = film_fetch::limit() {
        return total <= most;
    }
    if session_delivery::cancelled(task) {
        return false;
    }
    session_stream::download_progress(task, count, total, expected);
    true
}
