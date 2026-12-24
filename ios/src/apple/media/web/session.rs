//! `NSURLSession`, `NSURLSessionConfiguration`, and data/download task stand-ins.
//!
//! Used by `super::register` to support modern iOS 7+ networking (`NSURLSessionDataTask`,
//! `NSURLSessionDownloadTask`, delegate callbacks, and completion blocks) across 64-bit and 32-bit
//! iPhone games via `super::transport`.
//!
//! Main parts, in order: task state constants and table, `register`, configuration and session
//! constructors, task creation methods, and `resume`/`cancel` execution & callback delivery.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use gamebridge_offline::{global_mode, OfflineMode, Request, Response};

use super::super::media::make_callback;
use super::transport::{build_ns_http_response, execute_http, extract_ns_url_request, offline_error};
use crate::apple::core_data::{data, foundation, run_loop, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_held};
use crate::apple::shared::stubs::return_nothing;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const TASK_STATE_RUNNING: usize = 0;
const TASK_STATE_SUSPENDED: usize = 1;
const TASK_STATE_CANCELING: usize = 2;
const TASK_STATE_COMPLETED: usize = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TaskKind {
    Data,
    Download,
}

struct TaskRecord {
    session: Id,
    request_object: Id,
    url_object: Id,
    parsed_request: Option<Request>,
    completion_handler: usize,
    kind: TaskKind,
    identifier: usize,
    state: usize,
    started: bool,
    cancelled: bool,
    response_object: Id,
    error_object: Id,
    bytes_received: i64,
    bytes_expected: i64,
}

struct TaskDelivery {
    task: Id,
    response: Option<Response>,
}

pub(super) static NEXT_TASK_ID: AtomicUsize = AtomicUsize::new(1);

fn tasks() -> &'static Mutex<HashMap<Id, TaskRecord>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, TaskRecord>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `NSURLSessionConfiguration`, `NSURLSession`, and `NSURLSessionTask` subclasses.
pub(super) fn register() {
    let config = define_class("NSURLSessionConfiguration", "NSObject", 8);
    class_methods(
        config,
        &[
            ("defaultSessionConfiguration", config_default as usize),
            ("ephemeralSessionConfiguration", config_default as usize),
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
            ("finishTasksAndInvalidate", return_nothing as usize),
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
            ("currentRequest", task_request as usize),
            ("response", task_response as usize),
            ("error", task_error as usize),
            ("countOfBytesReceived", task_bytes_received as usize),
            ("countOfBytesExpectedToReceive", task_bytes_expected as usize),
        ],
    );
    let _ = define_class("NSURLSessionDataTask", "NSURLSessionTask", 8);
    let _ = define_class("NSURLSessionDownloadTask", "NSURLSessionTask", 8);
    let _ = define_class("NSURLSessionUploadTask", "NSURLSessionDataTask", 8);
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

extern "C" fn config_background(class: Class, selector: Sel, identifier: Id) -> Id {
    let configuration = config_default(class, selector);
    runtime::send(configuration, "setIdentifier:", &[identifier]);
    configuration
}

extern "C" fn config_copy(this: Id, _selector: Sel, _zone: usize) -> Id {
    this
}

extern "C" fn session_shared(class: Class, _selector: Sel) -> Id {
    static SHARED: OnceLock<Id> = OnceLock::new();
    *SHARED.get_or_init(|| {
        let instance = runtime::alloc_instance(class);
        let config = config_default(runtime::class_named("NSURLSessionConfiguration"), 0);
        property_set(instance, "configuration", config as u64);
        instance
    })
}

extern "C" fn session_with_config(class: Class, _selector: Sel, config: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_held(instance, "configuration", config);
    instance
}

extern "C" fn session_with_config_delegate(class: Class, _selector: Sel, config: Id, delegate: Id, _queue: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_held(instance, "configuration", config);
    property_set(instance, "delegate", delegate as u64);
    if delegate != 0 {
        runtime::send(delegate, "retain", &[]);
    }
    instance
}

extern "C" fn session_configuration(this: Id, _selector: Sel) -> Id {
    property_get(this, "configuration").unwrap_or(0) as Id
}

extern "C" fn session_delegate(this: Id, _selector: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn session_invalidate_cancel(this: Id, _selector: Sel) {
    super::stream_task::cancel_session(this);
    let delegate = property_get(this, "delegate").unwrap_or(0) as Id;
    if delegate != 0 {
        property_set(this, "delegate", 0);
        runtime::send(delegate, "release", &[]);
    }
    let mut handlers_to_release = Vec::new();
    {
        let mut table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
        for record in table.values_mut() {
            if record.session == this {
                record.cancelled = true;
                record.state = TASK_STATE_CANCELING;
                if record.completion_handler != 0 {
                    handlers_to_release.push(record.completion_handler);
                    record.completion_handler = 0;
                }
            }
        }
    }
    for handler in handlers_to_release {
        block_release(handler as *mut BlockHeader);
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

/// The tasks of `session` that have not ended.
pub(super) fn open_tasks(session: Id) -> Vec<Id> {
    let table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
    let mut open: Vec<(usize, Id)> = table
        .iter()
        .filter(|(_, record)| record.session == session && record.state != TASK_STATE_COMPLETED)
        .map(|(&task, record)| (record.identifier, task))
        .collect();
    open.sort_unstable();
    open.into_iter().map(|(_, task)| task).collect()
}

pub(super) fn create_task_of(class_name: &str, session: Id, request_object: Id, handler: usize, kind: TaskKind) -> Id {
    let task_id = runtime::alloc_instance(runtime::class_named(class_name));
    let copied_handler = if handler == 0 {
        0
    } else {
        block_copy(handler as *mut BlockHeader) as usize
    };
    let extracted = extract_ns_url_request(request_object);
    let (url_object, parsed_request) = match extracted {
        Some((url, request)) => (url, Some(request)),
        None => (0, None),
    };
    let identifier = NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed);
    tasks().lock().unwrap_or_else(|poison| poison.into_inner()).insert(
        task_id,
        TaskRecord {
            session,
            request_object,
            url_object,
            parsed_request,
            completion_handler: copied_handler,
            kind,
            identifier,
            state: TASK_STATE_SUSPENDED,
            started: false,
            cancelled: false,
            response_object: 0,
            error_object: 0,
            bytes_received: 0,
            bytes_expected: -1,
        },
    );
    task_id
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
    let (request_object, request_to_run) = {
        let mut table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(record) = table.get_mut(&this) else {
            return;
        };
        if record.started || record.cancelled {
            return;
        }
        record.started = true;
        record.state = TASK_STATE_RUNNING;
        (record.request_object, record.parsed_request.clone())
    };
    super::session_metrics::note_start(this);

    if super::url_protocol::try_start_protocol(
        this,
        request_object,
        Box::new(move |response_object, body, error_object| {
            if response_object != 0 {
                crate::apple::shared::counted::keep(response_object);
            }
            if error_object != 0 {
                crate::apple::shared::counted::keep(error_object);
            }
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                deliver_protocol_task(this, response_object, body, error_object);
                if response_object != 0 {
                    crate::apple::shared::counted::release(response_object);
                }
                if error_object != 0 {
                    crate::apple::shared::counted::release(error_object);
                }
            })));
        }),
    ) {
        return;
    }

    let Some(parsed_request) = request_to_run else {
        post_task_delivery(this, None);
        return;
    };

    if global_mode() == OfflineMode::Record {
        let _ = std::thread::Builder::new()
            .name("ios-url-session".into())
            .spawn(move || {
                let response = execute_http(&parsed_request);
                post_task_delivery(this, response);
            });
    } else {
        let response = execute_http(&parsed_request);
        post_task_delivery(this, response);
    }
}

extern "C" fn task_cancel(this: Id, _selector: Sel) {
    let handler_to_release = {
        let mut table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(record) = table.get_mut(&this) else {
            return;
        };
        record.cancelled = true;
        record.state = TASK_STATE_CANCELING;
        let handler = record.completion_handler;
        record.completion_handler = 0;
        handler
    };
    if handler_to_release != 0 {
        block_release(handler_to_release as *mut BlockHeader);
    }
    super::url_protocol::cancel_protocol(this);
}

extern "C" fn task_suspend(this: Id, _selector: Sel) {
    let mut table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(record) = table.get_mut(&this) {
        if record.state == TASK_STATE_RUNNING {
            record.state = TASK_STATE_SUSPENDED;
        }
    }
}

extern "C" fn task_state(this: Id, _selector: Sel) -> usize {
    tasks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&this)
        .map_or(TASK_STATE_COMPLETED, |record| record.state)
}

extern "C" fn task_identifier(this: Id, _selector: Sel) -> usize {
    tasks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&this)
        .map_or(0, |record| record.identifier)
}

extern "C" fn task_request(this: Id, _selector: Sel) -> Id {
    tasks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&this)
        .map_or(0, |record| record.request_object)
}

extern "C" fn task_response(this: Id, _selector: Sel) -> Id {
    tasks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&this)
        .map_or(0, |record| record.response_object)
}

extern "C" fn task_error(this: Id, _selector: Sel) -> Id {
    tasks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&this)
        .map_or(0, |record| record.error_object)
}

extern "C" fn task_bytes_received(this: Id, _selector: Sel) -> i64 {
    tasks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&this)
        .map_or(0, |record| record.bytes_received)
}

extern "C" fn task_bytes_expected(this: Id, _selector: Sel) -> i64 {
    tasks()
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .get(&this)
        .map_or(-1, |record| record.bytes_expected)
}

fn post_task_delivery(task: Id, response: Option<Response>) {
    let payload = Box::into_raw(Box::new(TaskDelivery { task, response })) as usize;
    run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_task)));
}

fn deliver_task(raw: usize) {
    let delivery = unsafe { Box::from_raw(raw as *mut TaskDelivery) };
    let task = delivery.task;
    let snapshot = {
        let mut table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(record) = table.get_mut(&task) else {
            return;
        };
        let handler = record.completion_handler;
        record.completion_handler = 0;
        if record.cancelled {
            record.state = TASK_STATE_COMPLETED;
            drop(table);
            if handler != 0 {
                block_release(handler as *mut BlockHeader);
            }
            return;
        }
        (
            record.session,
            record.url_object,
            record.kind,
            record.identifier,
            handler,
        )
    };
    let (session, url_object, kind, identifier, handler) = snapshot;

    let (ns_response, payload_object, ns_error, byte_count) = match delivery.response {
        Some(response) => {
            let (http_response, body) = build_ns_http_response(url_object, &response);
            let length = body.len() as i64;
            match kind {
                TaskKind::Data => (http_response, data::make(&body), 0, length),
                TaskKind::Download => {
                    let temporary_folder = format!("{}/tmp", foundation::home());
                    let _ = std::fs::create_dir_all(&temporary_folder);
                    let file_path = format!("{temporary_folder}/gb-download-{identifier}.bin");
                    let _ = std::fs::write(&file_path, &body);
                    let file_url = runtime::send(
                        runtime::class_named("NSURL"),
                        "fileURLWithPath:",
                        &[string::make(&file_path)],
                    );
                    (http_response, file_url, 0, length)
                }
            }
        }
        None => (0, 0, offline_error(), 0),
    };

    {
        let mut table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(record) = table.get_mut(&task) {
            record.response_object = ns_response;
            record.error_object = ns_error;
            record.bytes_received = byte_count;
            record.bytes_expected = byte_count;
            record.state = TASK_STATE_COMPLETED;
        }
    }

    finish_task_callbacks(session, task, kind, handler, payload_object, ns_response, ns_error);
}

fn finish_task_callbacks(
    session: Id,
    task: Id,
    kind: TaskKind,
    handler: usize,
    payload_object: Id,
    ns_response: Id,
    ns_error: Id,
) {
    super::session_metrics::report(session, task);
    if handler != 0 {
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, payload_object, ns_response, ns_error);
        block_release(handler as *mut BlockHeader);
        return;
    }
    let delegate = property_get(session, "delegate").unwrap_or(0) as Id;
    if delegate == 0 {
        return;
    }
    runtime::send(delegate, "retain", &[]);
    if ns_error == 0 && payload_object != 0 {
        let selector = match kind {
            TaskKind::Data => "URLSession:dataTask:didReceiveData:",
            TaskKind::Download => "URLSession:downloadTask:didFinishDownloadingToURL:",
        };
        if runtime::responds(delegate, selector) {
            runtime::send(delegate, selector, &[session, task, payload_object]);
        }
    }
    if runtime::responds(delegate, "URLSession:task:didCompleteWithError:") {
        runtime::send(
            delegate,
            "URLSession:task:didCompleteWithError:",
            &[session, task, ns_error],
        );
    }
    runtime::send(delegate, "release", &[]);
}

fn deliver_protocol_task(task: Id, ns_response: Id, body: Vec<u8>, ns_error: Id) {
    super::url_protocol::finish_protocol(task);
    let snapshot = {
        let mut table = tasks().lock().unwrap_or_else(|poison| poison.into_inner());
        let Some(record) = table.get_mut(&task) else {
            return;
        };
        let handler = record.completion_handler;
        record.completion_handler = 0;
        if record.cancelled {
            record.state = TASK_STATE_COMPLETED;
            drop(table);
            if handler != 0 {
                block_release(handler as *mut BlockHeader);
            }
            return;
        }
        let length = if ns_error == 0 { body.len() as i64 } else { 0 };
        if ns_response != 0 {
            crate::apple::shared::counted::keep(ns_response);
        }
        if ns_error != 0 {
            crate::apple::shared::counted::keep(ns_error);
        }
        let previous_response = std::mem::replace(&mut record.response_object, ns_response);
        let previous_error = std::mem::replace(&mut record.error_object, ns_error);
        record.bytes_received = length;
        record.bytes_expected = length;
        record.state = TASK_STATE_COMPLETED;
        (
            record.session,
            record.kind,
            record.identifier,
            handler,
            previous_response,
            previous_error,
        )
    };
    let (session, kind, identifier, handler, previous_response, previous_error) = snapshot;
    for old in [previous_response, previous_error] {
        if old != 0 {
            crate::apple::shared::counted::release(old);
        }
    }
    let payload_object = if ns_error != 0 {
        0
    } else if matches!(kind, TaskKind::Data) {
        data::make(&body)
    } else {
        let temporary_folder = format!("{}/tmp", foundation::home());
        let _ = std::fs::create_dir_all(&temporary_folder);
        let file_path = format!("{temporary_folder}/gb-download-{identifier}.bin");
        let _ = std::fs::write(&file_path, &body);
        runtime::send(
            runtime::class_named("NSURL"),
            "fileURLWithPath:",
            &[string::make(&file_path)],
        )
    };
    finish_task_callbacks(session, task, kind, handler, payload_object, ns_response, ns_error);
}
