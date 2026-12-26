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

use gamebridge_offline::{global_mode, OfflineMode};

use super::session_delivery::{
    add_task, answer_arrived, cancel, close_when_done, open_tasks, protocol_answered, queue_of, set_queue, with_task,
    TaskKind, TaskRecord, TASK_STATE_COMPLETED, TASK_STATE_RUNNING, TASK_STATE_SUSPENDED,
};
use super::transport::{execute_http, extract_ns_url_request};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_held};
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
        set_queue(instance, 0);
        instance
    })
}

extern "C" fn session_with_config(class: Class, selector: Sel, config: Id) -> Id {
    session_with_config_delegate(class, selector, config, 0, 0)
}

extern "C" fn session_with_config_delegate(class: Class, _selector: Sel, config: Id, delegate: Id, queue: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_held(instance, "configuration", config);
    property_set(instance, "delegate", delegate as u64);
    if delegate != 0 {
        runtime::send(delegate, "retain", &[]);
    }
    set_queue(instance, queue);
    instance
}

extern "C" fn session_configuration(this: Id, _selector: Sel) -> Id {
    property_get(this, "configuration").unwrap_or(0) as Id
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
    // The task may outlive what the game asked it with.
    for object in [request_object, url_object] {
        if object != 0 {
            counted::keep(object);
        }
    }
    add_task(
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
            waiting_body: None,
            told: false,
            news: VecDeque::new(),
            telling: false,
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
    let to_run = with_task(this, |record| {
        if record.started && record.state == TASK_STATE_SUSPENDED {
            record.state = TASK_STATE_RUNNING;
        }
        if record.started || record.cancelled {
            return None;
        }
        record.started = true;
        record.state = TASK_STATE_RUNNING;
        Some((record.request_object, record.parsed_request.clone()))
    });
    let Some(Some((request_object, request_to_run))) = to_run else {
        return;
    };
    super::session_metrics::note_start(this);

    if super::url_protocol::try_start_protocol(
        this,
        request_object,
        Box::new(move |response, body, error| protocol_answered(this, response, body, error)),
    ) {
        return;
    }

    let Some(parsed_request) = request_to_run else {
        answer_arrived(this, None);
        return;
    };

    if global_mode() == OfflineMode::Record {
        let _ = std::thread::Builder::new()
            .name("ios-url-session".into())
            .spawn(move || answer_arrived(this, execute_http(&parsed_request)));
    } else {
        answer_arrived(this, execute_http(&parsed_request));
    }
}

extern "C" fn task_cancel(this: Id, _selector: Sel) {
    cancel(this);
}

extern "C" fn task_suspend(this: Id, _selector: Sel) {
    with_task(this, |record| {
        if record.state == TASK_STATE_RUNNING {
            record.state = TASK_STATE_SUSPENDED;
        }
    });
}

extern "C" fn task_state(this: Id, _selector: Sel) -> usize {
    with_task(this, |record| record.state).unwrap_or(TASK_STATE_COMPLETED)
}

extern "C" fn task_identifier(this: Id, _selector: Sel) -> usize {
    with_task(this, |record| record.identifier).unwrap_or(0)
}

extern "C" fn task_request(this: Id, _selector: Sel) -> Id {
    with_task(this, |record| record.request_object).unwrap_or(0)
}

extern "C" fn task_response(this: Id, _selector: Sel) -> Id {
    with_task(this, |record| record.response_object).unwrap_or(0)
}

extern "C" fn task_error(this: Id, _selector: Sel) -> Id {
    with_task(this, |record| record.error_object).unwrap_or(0)
}

extern "C" fn task_bytes_received(this: Id, _selector: Sel) -> i64 {
    with_task(this, |record| record.bytes_received).unwrap_or(0)
}

extern "C" fn task_bytes_expected(this: Id, _selector: Sel) -> i64 {
    with_task(this, |record| record.bytes_expected).unwrap_or(-1)
}
