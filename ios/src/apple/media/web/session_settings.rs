//! `NSURLSession` settings that are only remembered, uploads, and questions about its tasks.
//!
//! Used by `super::register`. Uses `super::{session, session_delivery}` (making tasks and listing them), `super::request`
//! through its methods, `crate::apple::core_data::{collections}`,
//! `crate::apple::shared::{object, properties, stored_settings}`, `crate::apple_objects::runtime`
//! .
//!
//! Main parts, in order: `register` with the three lists of settings, `fill_configuration`,
//! uploads and resumed downloads, and the methods that hand tasks to a block.

use std::path::PathBuf;

use super::session::{create_task_of, create_task_with};
use super::session_delivery::{cancel_producing_resume_data, on_queue, open_tasks, TaskKind};
use super::session_resume::decode_resume_data;
use super::session_upload::UploadSource;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::DoneBlock;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple::shared::stored_settings::{copy_settings, stored_settings, Setting};
use crate::apple_objects::runtime::{self, lock, Id, Sel};

const UPLOAD_TASK: &str = "NSURLSessionUploadTask";

const CONFIGURATION: &[(&str, Setting)] = &[
    ("identifier", Setting::Copied),
    ("isDiscretionary", Setting::Flag(false)),
    ("discretionary", Setting::Flag(false)),
    ("sessionSendsLaunchEvents", Setting::Flag(true)),
    ("shouldUseExtendedBackgroundIdleMode", Setting::Flag(false)),
    ("sharedContainerIdentifier", Setting::Copied),
    ("waitsForConnectivity", Setting::Flag(false)),
    ("allowsCellularAccess", Setting::Flag(true)),
    ("allowsExpensiveNetworkAccess", Setting::Flag(true)),
    ("allowsConstrainedNetworkAccess", Setting::Flag(true)),
    ("allowsUltraConstrainedNetworkAccess", Setting::Flag(false)),
    ("requiresDNSSECValidation", Setting::Flag(false)),
    ("enablesEarlyData", Setting::Flag(false)),
    ("usesClassicLoadingMode", Setting::Flag(true)),
    ("proxyConfigurations", Setting::Copied),
    ("networkServiceType", Setting::Integer(0)),
    ("multipathServiceType", Setting::Integer(0)),
    ("HTTPMaximumConnectionsPerHost", Setting::Integer(4)),
    ("HTTPShouldUsePipelining", Setting::Flag(false)),
    ("HTTPShouldSetCookies", Setting::Flag(true)),
    // `NSHTTPCookieAcceptPolicyOnlyFromMainDocumentDomain`.
    ("HTTPCookieAcceptPolicy", Setting::Integer(2)),
    ("HTTPCookieStorage", Setting::Object),
    ("URLCache", Setting::Object),
    ("URLCredentialStorage", Setting::Object),
    ("protocolClasses", Setting::Copied),
    ("connectionProxyDictionary", Setting::Copied),
    ("TLSMinimumSupportedProtocol", Setting::Integer(0)),
    ("TLSMaximumSupportedProtocol", Setting::Integer(0)),
    ("TLSMinimumSupportedProtocolVersion", Setting::Integer(0)),
    ("TLSMaximumSupportedProtocolVersion", Setting::Integer(0)),
];

const TASK: &[(&str, Setting)] = &[
    ("taskDescription", Setting::Copied),
    ("delegate", Setting::Object),
    ("earliestBeginDate", Setting::Copied),
    ("countOfBytesClientExpectsToSend", Setting::Integer(-1)),
    ("countOfBytesClientExpectsToReceive", Setting::Integer(-1)),
    ("priority", Setting::Single(0.5)),
    ("prefersIncrementalDelivery", Setting::Flag(true)),
];

/// Adds the settings and methods to the classes `super::session` made.
pub(super) fn register() {
    stored_settings(runtime::class_named("NSURLSessionConfiguration"), CONFIGURATION);
    stored_settings(runtime::class_named("NSURLSessionTask"), TASK);
    let session = runtime::class_named("NSURLSession");
    stored_settings(session, &[("sessionDescription", Setting::Copied)]);
    methods(
        session,
        &[
            ("uploadTaskWithRequest:fromData:", upload_data as usize),
            (
                "uploadTaskWithRequest:fromData:completionHandler:",
                upload_data_handler as usize,
            ),
            ("uploadTaskWithRequest:fromFile:", upload_file as usize),
            (
                "uploadTaskWithRequest:fromFile:completionHandler:",
                upload_file_handler as usize,
            ),
            ("uploadTaskWithStreamedRequest:", upload_streamed as usize),
            ("downloadTaskWithResumeData:", resume_download as usize),
            (
                "downloadTaskWithResumeData:completionHandler:",
                resume_download_handler as usize,
            ),
            ("getTasksWithCompletionHandler:", tasks_by_kind as usize),
            ("getAllTasksWithCompletionHandler:", all_tasks as usize),
            ("resetWithCompletionHandler:", nothing_left_to_do as usize),
            ("flushWithCompletionHandler:", nothing_left_to_do as usize),
        ],
    );
    methods(
        runtime::class_named("NSURLSessionDownloadTask"),
        &[("cancelByProducingResumeData:", cancel_with_resume_data as usize)],
    );
}

pub(super) fn copy_configuration(source: Id, destination: Id) {
    copy_settings(source, destination, CONFIGURATION);
}

/// Gives a new configuration the shared stores Apple's starts with.
pub(super) fn fill_configuration(configuration: Id) {
    let shared = [
        ("HTTPCookieStorage", "NSHTTPCookieStorage", "sharedHTTPCookieStorage"),
        ("URLCache", "NSURLCache", "sharedURLCache"),
    ];
    for (setting, class, method) in shared {
        let store = runtime::send(runtime::class_named(class), method, &[]);
        property_set_object(configuration, setting, store);
    }
}

// ----- Uploads and resumed downloads -----

/// A task that sends `request` with `body` in place of the request's own.
fn upload(session: Id, request: Id, body: Id, handler: usize) -> Id {
    let copied = runtime::send(request, "mutableCopy", &[]);
    runtime::send(copied, "setHTTPBody:", &[body]);
    let task = create_task_of(UPLOAD_TASK, session, copied, handler, TaskKind::Data);
    counted::release(copied);
    task
}

fn file_path(address: Id) -> Option<PathBuf> {
    if address == 0 {
        return None;
    }
    let path = string::get(runtime::send(address, "path", &[]));
    (!path.is_empty()).then(|| PathBuf::from(path))
}

extern "C" fn upload_data(this: Id, _: Sel, request: Id, body: Id) -> Id {
    upload(this, request, body, 0)
}

extern "C" fn upload_data_handler(this: Id, _: Sel, request: Id, body: Id, handler: usize) -> Id {
    upload(this, request, body, handler)
}

extern "C" fn upload_file(this: Id, _: Sel, request: Id, address: Id) -> Id {
    upload_file_with(this, request, address, 0)
}

extern "C" fn upload_file_handler(this: Id, _: Sel, request: Id, address: Id, handler: usize) -> Id {
    upload_file_with(this, request, address, handler)
}

fn upload_file_with(session: Id, request: Id, address: Id, handler: usize) -> Id {
    let source = match file_path(address) {
        Some(path) => UploadSource::File(path),
        None => UploadSource::Empty,
    };
    create_task_with(
        UPLOAD_TASK,
        session,
        request,
        handler,
        TaskKind::Data,
        Some(source),
        None,
    )
}

extern "C" fn upload_streamed(this: Id, _: Sel, request: Id) -> Id {
    let source = UploadSource::Stream {
        stream: 0,
        streamed_request: true,
        declared_length: None,
    };
    create_task_with(UPLOAD_TASK, this, request, 0, TaskKind::Data, Some(source), None)
}

extern "C" fn resume_download(this: Id, selector: Sel, resume_data: Id) -> Id {
    resume_download_handler(this, selector, resume_data, 0)
}

extern "C" fn resume_download_handler(this: Id, _: Sel, resume_data: Id, handler: usize) -> Id {
    let parsed = (resume_data != 0)
        .then(|| decode_resume_data(&data::bytes(resume_data)))
        .flatten();
    let Some(info) = parsed else {
        return create_task_of("NSURLSessionDownloadTask", this, 0, handler, TaskKind::Download);
    };
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[counted::autorelease(string::make(&info.url))],
    );
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]);
    create_task_with(
        "NSURLSessionDownloadTask",
        this,
        request,
        handler,
        TaskKind::Download,
        None,
        Some(info),
    )
}

extern "C" fn cancel_with_resume_data(this: Id, _: Sel, handler: usize) {
    cancel_producing_resume_data(this, handler);
}

// ----- Handing tasks to a block -----

/// Calls a game's block later, with up to three objects, on the session's own queue.
fn call_later(session: Id, block: usize, objects: &[Id]) {
    if let Some(done) = DoneBlock::new(block, objects) {
        on_queue(session, move || done.call());
    }
}

extern "C" fn tasks_by_kind(this: Id, _: Sel, block: usize) {
    let tasks = open_tasks(this);
    let of_class = |name: &str| {
        let class = runtime::class_named(name);
        let list: Vec<Id> = tasks
            .iter()
            .copied()
            .filter(|&task| lock().class_of(task) == class)
            .collect();
        counted::autorelease(collections::array_from(&list))
    };
    let lists = ["NSURLSessionDataTask", UPLOAD_TASK, "NSURLSessionDownloadTask"].map(of_class);
    call_later(this, block, &lists);
}

extern "C" fn all_tasks(this: Id, _: Sel, block: usize) {
    call_later(
        this,
        block,
        &[counted::autorelease(collections::array_from(&open_tasks(this)))],
    );
}

extern "C" fn nothing_left_to_do(this: Id, _: Sel, block: usize) {
    call_later(this, block, &[]);
}
