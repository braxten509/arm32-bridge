//! `NSURLSession`, `NSURLSessionConfiguration`, and data/download task stand-ins.
//!
//! Used by `super::register` to support modern iOS 7+ networking (`NSURLSessionDataTask`,
//! `NSURLSessionDownloadTask`, delegate callbacks, and completion blocks) across 64-bit and 32-bit
//! iPhone games via `super::transport`. `super::session_delivery` tells the game how a task goes.
//!
//! Main parts, in order: `register`, configuration and session constructors, task creation
//! methods, and starting, stopping and asking a task.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use super::redirects::CURRENT_REQUEST;
use super::session_control::TaskGate;
use super::session_delivery::{
    add_task, cancel, close_when_done, open_tasks, queue_of, resume_suspended, set_queue, suspend, with_task, TaskKind,
    TaskRecord, TASK_STATE_COMPLETED, TASK_STATE_RUNNING, TASK_STATE_SUSPENDED,
};
use super::session_progress::change;
use super::session_resume::ResumeInfo;
use super::session_stream::{answer_arrived, protocol_answered};
use super::session_transfer::CHUNK_BYTES;
use super::session_upload::UploadSource;
use super::transport::extract_ns_url_request_parts;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{self, define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, BlockHeader};

pub(super) static NEXT_TASK_ID: AtomicUsize = AtomicUsize::new(1);

/// Registers `NSURLSessionConfiguration`, `NSURLSession`, and `NSURLSessionTask` subclasses.
pub(super) fn register() {
    let config = define_class("NSURLSessionConfiguration", "NSObject", 8);
    class_methods(
        config,
        &[
            ("defaultSessionConfiguration", config_default as usize),
            ("ephemeralSessionConfiguration", config_ephemeral as usize),
            (
                "backgroundSessionConfigurationWithIdentifier:",
                config_background as usize,
            ),
        ],
    );
    methods(
        config,
        &[
            ("timeoutIntervalForRequest", config_request_timeout as usize),
            ("setTimeoutIntervalForRequest:", config_set_request_timeout as usize),
            ("timeoutIntervalForResource", config_resource_timeout as usize),
            ("setTimeoutIntervalForResource:", config_set_resource_timeout as usize),
            ("HTTPAdditionalHeaders", config_headers as usize),
            ("setHTTPAdditionalHeaders:", config_set_headers as usize),
            ("requestCachePolicy", config_cache_policy as usize),
            ("setRequestCachePolicy:", config_set_cache_policy as usize),
            ("copyWithZone:", config_copy as usize),
        ],
    );

    let session = define_class("NSURLSession", "NSObject", 8);
    class_methods(
        session,
        &[
            ("sharedSession", session_shared as usize),
            ("sessionWithConfiguration:", session_with_config as usize),
            (
                "sessionWithConfiguration:delegate:delegateQueue:",
                session_with_config_delegate as usize,
            ),
        ],
    );
    methods(
        session,
        &[
            ("configuration", session_configuration as usize),
            ("delegate", session_delegate as usize),
            ("delegateQueue", session_queue as usize),
            ("dataTaskWithURL:", session_data_task_url as usize),
            (
                "dataTaskWithURL:completionHandler:",
                session_data_task_url_handler as usize,
            ),
            ("dataTaskWithRequest:", session_data_task_request as usize),
            (
                "dataTaskWithRequest:completionHandler:",
                session_data_task_request_handler as usize,
            ),
            ("downloadTaskWithURL:", session_download_task_url as usize),
            (
                "downloadTaskWithURL:completionHandler:",
                session_download_task_url_handler as usize,
            ),
            ("downloadTaskWithRequest:", session_download_task_request as usize),
            (
                "downloadTaskWithRequest:completionHandler:",
                session_download_task_request_handler as usize,
            ),
            ("invalidateAndCancel", session_invalidate_cancel as usize),
            ("finishTasksAndInvalidate", session_finish_invalidate as usize),
        ],
    );

    let task = define_class("NSURLSessionTask", "NSObject", 8);
    methods(
        task,
        &[
            ("resume", task_resume as usize),
            ("cancel", task_cancel as usize),
            ("suspend", task_suspend as usize),
            ("state", task_state as usize),
            ("taskIdentifier", task_identifier as usize),
            ("originalRequest", task_request as usize),
            ("currentRequest", task_current_request as usize),
            ("response", task_response as usize),
            ("error", task_error as usize),
        ],
    );
    let data_task = define_class("NSURLSessionDataTask", "NSURLSessionTask", 8);
    let download_task = define_class("NSURLSessionDownloadTask", "NSURLSessionTask", 8);
    let upload_task = define_class("NSURLSessionUploadTask", "NSURLSessionDataTask", 8);
    for class in [task, data_task, download_task, upload_task] {
        counted::count_class(class);
    }
}

define_property!(
    config_request_timeout,
    config_set_request_timeout,
    "requestTimeout",
    f64,
    60.0
);
define_property!(
    config_resource_timeout,
    config_set_resource_timeout,
    "resourceTimeout",
    f64,
    604800.0
);
define_property!(config_headers, config_set_headers, "headers", copy, 0);

extern "C" fn config_cache_policy(this: Id, _selector: Sel) -> usize {
    property_get(this, "cachePolicy").unwrap_or(0) as usize
}

extern "C" fn config_set_cache_policy(this: Id, _selector: Sel, policy: usize) {
    property_set(this, "cachePolicy", policy as u64);
}

extern "C" fn config_default(class: Class, _selector: Sel) -> Id {
    let configuration = runtime::alloc_instance(class);
    super::session_settings::fill_configuration(configuration);
    configuration
}

/// Keeps its cookies to itself.
extern "C" fn config_ephemeral(class: Class, selector: Sel) -> Id {
    let configuration = config_default(class, selector);
    let storage = runtime::alloc_instance(runtime::class_named("NSHTTPCookieStorage"));
    runtime::send(configuration, "setHTTPCookieStorage:", &[storage]);
    configuration
}

extern "C" fn config_background(class: Class, selector: Sel, identifier: Id) -> Id {
    let configuration = config_default(class, selector);
    runtime::send(configuration, "setIdentifier:", &[identifier]);
    configuration
}

extern "C" fn config_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    let copy = runtime::alloc_instance(runtime::class_named("NSURLSessionConfiguration"));
    super::session_settings::copy_configuration(this, copy);
    for key in ["requestTimeout", "resourceTimeout", "cachePolicy"] {
        if let Some(value) = property_get(this, key) {
            property_set(copy, key, value);
        }
    }
    crate::apple::shared::properties::property_set_object(copy, "headers", config_headers(this, 0));
    copy
}

extern "C" fn session_shared(class: Class, _selector: Sel) -> Id {
    static SHARED: OnceLock<Id> = OnceLock::new();
    *SHARED.get_or_init(|| {
        let instance = runtime::alloc_instance(class);
        let config = config_default(runtime::class_named("NSURLSessionConfiguration"), 0);
        property_set(instance, "configuration", config as u64);
        set_queue(instance, 0);
        instance
    })
}

extern "C" fn session_with_config(class: Class, selector: Sel, config: Id) -> Id {
    session_with_config_delegate(class, selector, config, 0, 0)
}

extern "C" fn session_with_config_delegate(class: Class, _selector: Sel, config: Id, delegate: Id, queue: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    let config = if config == 0 {
        config_default(runtime::class_named("NSURLSessionConfiguration"), 0)
    } else {
        runtime::send(config, "copy", &[])
    };
    property_set(instance, "configuration", config as u64);
    property_set(instance, "delegate", delegate as u64);
    if delegate != 0 {
        runtime::send(delegate, "retain", &[]);
    }
    set_queue(instance, queue);
    instance
}

extern "C" fn session_configuration(this: Id, _selector: Sel) -> Id {
    let config = configuration_of(this);
    let copy = runtime::send(config, "copy", &[]);
    counted::autorelease(copy)
}

fn configuration_of(session: Id) -> Id {
    property_get(session, "configuration").unwrap_or(0) as Id
}

extern "C" fn session_delegate(this: Id, _selector: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn session_queue(this: Id, _selector: Sel) -> Id {
    queue_of(this)
}

/// Whether `session` is the shared one, which can't be closed.
fn is_shared(session: Id) -> bool {
    session == session_shared(runtime::class_named("NSURLSession"), 0)
}

extern "C" fn session_invalidate_cancel(this: Id, _selector: Sel) {
    if is_shared(this) {
        return;
    }
    super::stream_task::cancel_session(this);
    for task in open_tasks(this) {
        cancel(task);
    }
    close_when_done(this);
}

extern "C" fn session_finish_invalidate(this: Id, _selector: Sel) {
    if !is_shared(this) {
        close_when_done(this);
    }
}

fn make_request_from_url(url: Id) -> Id {
    runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url])
}

fn create_task(session: Id, request_object: Id, handler: usize, kind: TaskKind) -> Id {
    let class_name = match kind {
        TaskKind::Data => "NSURLSessionDataTask",
        TaskKind::Download => "NSURLSessionDownloadTask",
    };
    create_task_of(class_name, session, request_object, handler, kind)
}

/// Adds what the session sends with every request; the request's own headers go first.
fn add_configured_headers(request: &mut gamebridge_offline::Request, configuration: Id) {
    let extra = if configuration == 0 {
        0
    } else {
        config_headers(configuration, 0)
    };
    if extra == 0 {
        return;
    }
    for (name, value) in collections::dictionary_pairs(extra) {
        let name = string::get(name);
        let known = request.headers.iter().any(|(own, _)| own.eq_ignore_ascii_case(&name));
        if !name.is_empty() && !known {
            request.headers.push((name, string::get(value)));
        }
    }
}

pub(super) fn create_task_of(class_name: &str, session: Id, request_object: Id, handler: usize, kind: TaskKind) -> Id {
    create_task_with(class_name, session, request_object, handler, kind, None, None)
}

pub(super) fn declared_content_length(request: &gamebridge_offline::Request) -> Option<u64> {
    request.header("Content-Length")?.trim().parse::<u64>().ok()
}

pub(super) fn create_task_with(
    class_name: &str,
    session: Id,
    request_object: Id,
    handler: usize,
    kind: TaskKind,
    explicit_upload: Option<UploadSource>,
    resume_info: Option<ResumeInfo>,
) -> Id {
    let task_id = runtime::alloc_instance(runtime::class_named(class_name));
    counted::track_and_free(task_id, properties::forget);
    let copied_handler = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    let extracted = extract_ns_url_request_parts(request_object);
    let (url_object, parsed_request, upload_source) = match extracted {
        Some((url, mut request, body_stream)) => {
            add_configured_headers(&mut request, configuration_of(session));
            let declared_length = declared_content_length(&request);
            let upload = match explicit_upload {
                Some(UploadSource::Stream {
                    stream,
                    streamed_request,
                    declared_length: None,
                }) => {
                    request.body.clear();
                    UploadSource::Stream {
                        stream,
                        streamed_request,
                        declared_length,
                    }
                }
                Some(source) => {
                    request.body.clear();
                    source
                }
                None if request.body.len() > CHUNK_BYTES => UploadSource::Bytes(std::mem::take(&mut request.body)),
                None if !request.body.is_empty() => UploadSource::Empty,
                None => match body_stream {
                    Some(stream) => {
                        counted::keep(stream);
                        UploadSource::Stream {
                            stream,
                            streamed_request: false,
                            declared_length,
                        }
                    }
                    None => UploadSource::Empty,
                },
            };
            (url, Some(request), upload)
        }
        None => (0, None, explicit_upload.unwrap_or(UploadSource::Empty)),
    };
    let bytes_expected_to_send = if !upload_source.is_empty() {
        upload_source.known_length().map_or(-1, |length| length as i64)
    } else {
        parsed_request.as_ref().map_or(0, |request| request.body.len() as i64)
    };
    let identifier = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
    if url_object != 0 {
        counted::keep(url_object);
    }
    let config = configuration_of(session);
    let policy = super::session_transfer::Policy::new(
        config_request_timeout(config, 0),
        config_resource_timeout(config, 0),
        super::request::explicit_timeout(request_object),
        runtime::send(config, "waitsForConnectivity", &[]) & 0xFF != 0,
        super::conversation::Jar::of(config, request_object),
    );
    add_task(
        task_id,
        TaskRecord {
            session,
            http_key: task_id,
            request_object,
            url_object,
            parsed_request,
            upload_source,
            resume_info,
            gate: TaskGate::new(),
            policy,
            unreported_bytes: 0,
            completion_handler: copied_handler,
            resume_data_handlers: Vec::new(),
            kind,
            identifier,
            state: TASK_STATE_SUSPENDED,
            started: false,
            worker_running: false,
            worker_owns_cancel: false,
            finishing: false,
            converted: false,
            user_suspended: false,
            waiting_response_choice: false,
            cancelled: false,
            response_object: 0,
            error_object: 0,
            bytes_received: 0,
            bytes_expected: -1,
            bytes_sent: 0,
            bytes_expected_to_send,
            waiting_body: None,
            waiting_spool: None,
            pending_chunks: 0,
            told: false,
            news: VecDeque::new(),
            telling: false,
        },
        true,
    );
    counted::autorelease(task_id)
}

/// Creates a running `NSURLSessionDownloadTask` taking over the body of a converted data task.
pub(super) fn create_converted_download_task(from_task: Id) -> Option<Id> {
    let copied = with_task(from_task, |record| {
        if record.cancelled || record.converted {
            return None;
        }
        Some((
            record.session,
            record.http_key,
            record.request_object,
            record.url_object,
            record.gate.clone(),
            record.policy,
            record.worker_running,
            record.response_object,
            record.bytes_expected,
            record.bytes_sent,
            record.bytes_expected_to_send,
        ))
    })
    .flatten()?;
    let (
        session,
        http_key,
        request_object,
        url_object,
        gate,
        policy,
        worker_running,
        response_object,
        bytes_expected,
        bytes_sent,
        bytes_expected_to_send,
    ) = copied;
    let task_id = runtime::alloc_instance(runtime::class_named("NSURLSessionDownloadTask"));
    counted::track_and_free(task_id, properties::forget);
    let identifier = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
    if url_object != 0 {
        counted::keep(url_object);
    }
    if let Some(current) = property_get(from_task, CURRENT_REQUEST).filter(|&value| value != 0) {
        property_set_object(task_id, CURRENT_REQUEST, current as Id);
    }
    if let Some(description) = property_get(from_task, "taskDescription").filter(|&value| value != 0) {
        property_set_object(task_id, "taskDescription", description as Id);
    }
    if let Some(delegate) = property_get(from_task, "delegate").filter(|&value| value != 0) {
        property_set_object(task_id, "delegate", delegate as Id);
    }
    if response_object != 0 {
        property_set_object(task_id, "response", response_object);
    }
    // Single session reference (refcount = 1 from track_and_free); delegate retains if it keeps it.
    add_task(
        task_id,
        TaskRecord {
            session,
            http_key,
            request_object,
            url_object,
            parsed_request: None,
            upload_source: UploadSource::Empty,
            resume_info: None,
            gate,
            policy,
            unreported_bytes: 0,
            completion_handler: 0,
            resume_data_handlers: Vec::new(),
            kind: TaskKind::Download,
            identifier,
            state: TASK_STATE_RUNNING,
            started: true,
            worker_running,
            worker_owns_cancel: false,
            finishing: false,
            converted: false,
            user_suspended: false,
            waiting_response_choice: false,
            cancelled: false,
            response_object,
            error_object: 0,
            bytes_received: 0,
            bytes_expected,
            bytes_sent,
            bytes_expected_to_send,
            waiting_body: None,
            waiting_spool: None,
            pending_chunks: 0,
            told: false,
            news: VecDeque::new(),
            telling: false,
        },
        false,
    );
    Some(task_id)
}

extern "C" fn session_data_task_url(this: Id, _selector: Sel, url: Id) -> Id {
    create_task(this, make_request_from_url(url), 0, TaskKind::Data)
}

extern "C" fn session_data_task_url_handler(this: Id, _selector: Sel, url: Id, handler: usize) -> Id {
    create_task(this, make_request_from_url(url), handler, TaskKind::Data)
}

extern "C" fn session_data_task_request(this: Id, _selector: Sel, request: Id) -> Id {
    create_task(this, request, 0, TaskKind::Data)
}

extern "C" fn session_data_task_request_handler(this: Id, _selector: Sel, request: Id, handler: usize) -> Id {
    create_task(this, request, handler, TaskKind::Data)
}

extern "C" fn session_download_task_url(this: Id, _selector: Sel, url: Id) -> Id {
    create_task(this, make_request_from_url(url), 0, TaskKind::Download)
}

extern "C" fn session_download_task_url_handler(this: Id, _selector: Sel, url: Id, handler: usize) -> Id {
    create_task(this, make_request_from_url(url), handler, TaskKind::Download)
}

extern "C" fn session_download_task_request(this: Id, _selector: Sel, request: Id) -> Id {
    create_task(this, request, 0, TaskKind::Download)
}

extern "C" fn session_download_task_request_handler(this: Id, _selector: Sel, request: Id, handler: usize) -> Id {
    create_task(this, request, handler, TaskKind::Download)
}

extern "C" fn task_resume(this: Id, _selector: Sel) {
    let was_started = with_task(this, |record| record.started).unwrap_or(true);
    if was_started {
        resume_suspended(this);
        return;
    }
    let to_run = change(this, &["state"], |record| {
        if record.started || record.cancelled || record.finishing {
            return None;
        }
        record.started = true;
        record.user_suspended = false;
        record.state = TASK_STATE_RUNNING;
        record.gate.resume();
        Some((
            record.request_object,
            record.parsed_request.take(),
            std::mem::replace(&mut record.upload_source, UploadSource::Empty),
            record.resume_info.take(),
            record.gate.clone(),
            record.kind,
            record.policy,
        ))
    });
    let Some(Some((request_object, request_to_run, upload_source, resume_info, gate, kind, policy))) = to_run else {
        return;
    };
    super::session_metrics::note_start(this);

    if resume_info.is_none()
        && !upload_source.is_streamed()
        && super::url_protocol::try_start_protocol(
            this,
            request_object,
            Box::new(move |response, body, error| protocol_answered(this, response, body, error)),
        )
    {
        return;
    }

    let Some(parsed_request) = request_to_run else {
        answer_arrived(this, None);
        return;
    };

    with_task(this, |record| record.worker_running = true);
    super::session_transfer::start(this, kind, parsed_request, upload_source, resume_info, gate, policy);
}

extern "C" fn task_cancel(this: Id, _selector: Sel) {
    cancel(this);
}

extern "C" fn task_suspend(this: Id, _selector: Sel) {
    suspend(this);
}

extern "C" fn task_state(this: Id, _selector: Sel) -> usize {
    with_task(this, |record| record.state).unwrap_or(TASK_STATE_COMPLETED)
}

extern "C" fn task_identifier(this: Id, _selector: Sel) -> usize {
    with_task(this, |record| record.identifier)
        .unwrap_or_else(|| property_get(this, "taskIdentifier").unwrap_or(0) as usize)
}

/// The first request, or the one a redirect led to.
extern "C" fn task_current_request(this: Id, selector: Sel) -> Id {
    match property_get(this, CURRENT_REQUEST).unwrap_or(0) as Id {
        0 => task_request(this, selector),
        current => current,
    }
}

extern "C" fn task_request(this: Id, _selector: Sel) -> Id {
    with_task(this, |record| record.request_object)
        .unwrap_or_else(|| property_get(this, "originalRequest").unwrap_or(0) as Id)
}

extern "C" fn task_response(this: Id, _selector: Sel) -> Id {
    with_task(this, |record| record.response_object)
        .unwrap_or_else(|| property_get(this, "response").unwrap_or(0) as Id)
}

extern "C" fn task_error(this: Id, _selector: Sel) -> Id {
    with_task(this, |record| record.error_object).unwrap_or_else(|| property_get(this, "error").unwrap_or(0) as Id)
}
