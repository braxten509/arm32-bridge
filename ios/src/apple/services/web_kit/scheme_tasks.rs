//! The app's own schemes: handlers on the configuration and the streaming task each load hands them.
//!
//! Used by `super::loading` and `super::pages`, and by `super` for registration. Uses
//! `core_data::{collections, data, string}`, `screens::web_pages::{schemes, streams}` for streaming
//! with back-pressure and cancellation, and `super::loading` for main-frame loads.
//!
//! Main parts, in order: `register`, the configuration's handlers, starting and stopping tasks, and
//! the task's streaming/completion callbacks.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, data, string};
use crate::apple::screens::controls::{later, tell};
use crate::apple::screens::web_pages::{self, rewriting, schemes, streams, Part, Reply};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::loading::{self, Answer, Load};

const HANDLERS: &str = "schemeHandlers";
/// The schemes WebKit keeps for itself.
const OWN_SCHEMES: [&str; 9] = ["http", "https", "file", "ftp", "about", "data", "blob", "ws", "wss"];

/// Maximum buffered size for HTML/CSS/JS pre-delivery rewriting before falling back to passthrough.
const MAX_REWRITE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RewriteKind {
    None,
    Css,
    Html,
    JavaScript,
}

fn rewrite_kind_for(mime: &str, own_schemes: &[String]) -> RewriteKind {
    if own_schemes.is_empty() {
        return RewriteKind::None;
    }
    let lower = mime.to_ascii_lowercase();
    if lower.starts_with("text/css") {
        RewriteKind::Css
    } else if lower.starts_with("text/html") || lower.starts_with("application/xhtml+xml") {
        RewriteKind::Html
    } else if lower.starts_with("text/javascript")
        || lower.starts_with("application/javascript")
        || lower.starts_with("application/x-javascript")
        || lower.starts_with("text/ecmascript")
        || lower.starts_with("application/ecmascript")
    {
        RewriteKind::JavaScript
    } else {
        RewriteKind::None
    }
}

/// What a task gets its content for.
enum For {
    Load(Load),
    /// Part of a real page, streamed to Android's loader thread as `didReceiveResponse:` and
    /// `didReceiveData:` arrive.
    Stream {
        view: Id,
        sink: streams::StreamSink,
        /// HTML, CSS, and JS files buffer until `didFinish` so own-scheme URLs, CSP, and imports rewrite.
        rewrite: RewriteKind,
        buffered_head: Option<streams::StreamHead>,
        own_schemes: Vec<String>,
    },
}

impl For {
    fn view(&self) -> Id {
        match self {
            For::Load(load) => load.view,
            For::Stream { view, .. } => *view,
        }
    }
}

struct Task {
    wanted: For,
    handler: Id,
    response: Id,
    bytes: Vec<u8>,
}

static TASKS: Mutex<Option<HashMap<Id, Task>>> = Mutex::new(None);

fn tasks() -> std::sync::MutexGuard<'static, Option<HashMap<Id, Task>>> {
    TASKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    class_methods(
        runtime::class_named("WKWebView"),
        &[("handlesURLScheme:", handles_scheme as usize)],
    );
    methods(
        runtime::class_named("WKWebViewConfiguration"),
        &[
            ("setURLSchemeHandler:forURLScheme:", set_handler as usize),
            ("urlSchemeHandlerForURLScheme:", handler as usize),
        ],
    );
    let task = define_class("GameBridgeSchemeTask", "NSObject", 8);
    methods(
        task,
        &[
            ("request", request as usize),
            ("didReceiveResponse:", received_response as usize),
            ("didReceiveData:", received_data as usize),
            ("didFinish", finished as usize),
            ("didFailWithError:", failed as usize),
        ],
    );
}

extern "C" fn handles_scheme(_: Class, _: Sel, scheme: Id) -> bool {
    OWN_SCHEMES.contains(&string::get(scheme).to_ascii_lowercase().as_str())
}

fn key_of(scheme: &str) -> String {
    scheme.to_ascii_lowercase()
}

fn handler_pairs(configuration: Id) -> Vec<(Id, Id)> {
    match property_get(configuration, HANDLERS) {
        Some(known) if known != 0 => collections::dictionary_pairs(known as Id),
        _ => Vec::new(),
    }
}

/// Raises for WebKit's own schemes and for one that has a handler already.
extern "C-unwind" fn set_handler(this: Id, _: Sel, handler: Id, scheme: Id) {
    let wanted = key_of(&string::get(scheme));
    let mut pairs = handler_pairs(this);
    let taken = pairs.iter().any(|&(known, _)| string::get(known) == wanted);
    let valid = !wanted.is_empty()
        && wanted.starts_with(|first: char| first.is_ascii_alphabetic())
        && wanted
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "+-.".contains(character));
    if !valid || OWN_SCHEMES.contains(&wanted.as_str()) || (taken && handler != 0) {
        return collections::raise_named(
            "NSInvalidArgumentException",
            format!("'{wanted}' is not a URL scheme this configuration can take a handler for"),
        );
    }
    pairs.retain(|&(known, _)| string::get(known) != wanted);
    if handler != 0 {
        pairs.push((super::text(&wanted), handler));
    }
    let held = collections::dictionary_from(&pairs);
    property_set_object(this, HANDLERS, held);
    counted::release(held);
}

extern "C" fn handler(this: Id, _: Sel, scheme: Id) -> Id {
    let wanted = key_of(&string::get(scheme));
    handler_pairs(this)
        .into_iter()
        .find(|&(known, _)| string::get(known) == wanted)
        .map_or(0, |(_, handler)| handler)
}

/// The handler of a view's configuration for `scheme`, or 0.
pub(super) fn handler_for(view: Id, scheme: &str) -> Id {
    let configuration = runtime::send(view, "configuration", &[]);
    handler(configuration, 0, super::text(scheme))
}

/// The schemes a configuration has handlers for.
pub(super) fn schemes_of(configuration: Id) -> Vec<String> {
    let pairs = handler_pairs(configuration);
    pairs.into_iter().map(|(scheme, _)| string::get(scheme)).collect()
}

/// Hands a main-frame load to its scheme's handler.
pub(super) fn begin(load: Load) {
    let request = load.request;
    start(For::Load(load), request);
}

/// Streams a subresource from the app's scheme handler; blocks only until `didReceiveResponse:` or error.
///
/// Must run on Android's loader thread, never the game's main thread. If Android closes the stream
/// before `didFinish` / `didFailWithError:`, `webView:stopURLSchemeTask:` is invoked on the main thread.
pub(super) fn part(view: Id, part: &Part) -> Reply {
    let (address, method, headers, body) = (
        part.address.clone(),
        part.method.clone(),
        part.headers.clone(),
        part.body.clone(),
    );
    let task_id_slot = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let cancel_slot = task_id_slot.clone();
    let Some((stream_id, sink)) = streams::open_stream(part.token, move || {
        later(move || {
            let task = cancel_slot.load(std::sync::atomic::Ordering::Acquire);
            if task != 0 {
                cancel_task(task);
            }
        });
    }) else {
        return Reply::Failed;
    };
    counted::retain(view);
    later(move || {
        if sink.is_closed() {
            counted::release(view);
            return;
        }
        let request = runtime::send(
            runtime::class_named("NSMutableURLRequest"),
            "requestWithURL:",
            &[super::url_of(&address)],
        );
        runtime::send(request, "setHTTPMethod:", &[super::text(&method)]);
        for (name, value) in &headers {
            let words = [super::text(value), super::text(name)];
            runtime::send(request, "setValue:forHTTPHeaderField:", &words);
        }
        if !body.is_empty() {
            let payload = data::make(&body);
            runtime::send(request, "setHTTPBody:", &[payload]);
            counted::release(payload);
        }
        let configuration = runtime::send(view, "configuration", &[]);
        let own_schemes = schemes_of(configuration);
        let close_check = sink.clone();
        let task = start(
            For::Stream {
                view,
                sink,
                rewrite: RewriteKind::None,
                buffered_head: None,
                own_schemes,
            },
            request,
        );
        task_id_slot.store(task, std::sync::atomic::Ordering::Release);
        if close_check.is_closed() {
            cancel_task(task);
        }
        counted::release(view);
    });
    match streams::wait_for_head(stream_id) {
        streams::HeadOutcome::Ready(id, head) => Reply::Stream(id, head),
        streams::HeadOutcome::Failed(_) | streams::HeadOutcome::Cancelled => Reply::Failed,
    }
}

fn start(wanted: For, request: Id) -> Id {
    let url = runtime::send(request, "URL", &[]);
    let scheme = super::address_of(url);
    let scheme = scheme.split(':').next().unwrap_or("");
    let view = wanted.view();
    let handler = handler_for(view, scheme);
    let task = super::new_of("GameBridgeSchemeTask");
    property_set_object(task, "taskRequest", request);
    tasks().get_or_insert_with(HashMap::new).insert(
        task,
        Task {
            wanted,
            handler,
            response: 0,
            bytes: Vec::new(),
        },
    );
    tell(handler, "webView:startURLSchemeTask:", &[view, task]);
    task
}

/// Cancels a single still-active task on the main thread when Android closes its stream early.
fn cancel_task(task_id: Id) {
    let removed = tasks().as_mut().and_then(|tasks| tasks.remove(&task_id));
    let Some(task) = removed else {
        return;
    };
    let view = task.wanted.view();
    if task.response != 0 {
        counted::release(task.response);
    }
    tell(task.handler, "webView:stopURLSchemeTask:", &[view, task_id]);
    runtime::send(task_id, "release", &[]);
}

/// Tells handlers to stop the tasks of a view that moved on; their answers no longer count.
pub(super) fn stop_all(view: Id) {
    let stopped: Vec<(Id, Task)> = {
        let mut tasks = tasks();
        let Some(tasks) = tasks.as_mut() else {
            return;
        };
        let gone: Vec<Id> = tasks
            .iter()
            .filter(|(_, task)| task.wanted.view() == view)
            .map(|(&id, _)| id)
            .collect();
        gone.into_iter()
            .filter_map(|id| tasks.remove(&id).map(|task| (id, task)))
            .collect()
    };
    for (task_id, task) in stopped {
        if let For::Stream { sink, .. } = &task.wanted {
            sink.cancel_from_host();
        }
        if task.response != 0 {
            counted::release(task.response);
        }
        tell(task.handler, "webView:stopURLSchemeTask:", &[view, task_id]);
        runtime::send(task_id, "release", &[]);
    }
}

extern "C" fn request(this: Id, _: Sel) -> Id {
    property_get(this, "taskRequest").unwrap_or(0) as Id
}

/// WebKit raises when a stopped or finished task is answered.
fn stopped_task(wrong: &str) {
    collections::raise_named("NSInternalInconsistencyException", wrong.to_string());
}

extern "C-unwind" fn received_response(this: Id, _: Sel, response: Id) {
    let head = if response != 0 {
        Some(web_pages::head_from(response))
    } else {
        None
    };
    let retained = if response != 0 {
        runtime::send(response, "retain", &[])
    } else {
        0
    };
    let (known, stream_action) = {
        let mut tasks = tasks();
        match tasks.as_mut().and_then(|tasks| tasks.get_mut(&this)) {
            Some(task) => {
                let old = std::mem::replace(&mut task.response, retained);
                let action = match (&mut task.wanted, head) {
                    (
                        For::Stream {
                            sink,
                            rewrite,
                            buffered_head,
                            own_schemes,
                            ..
                        },
                        Some(head),
                    ) => {
                        let kind = rewrite_kind_for(&head.kind, own_schemes);
                        if kind != RewriteKind::None {
                            *rewrite = kind;
                            *buffered_head = Some(head);
                            None
                        } else {
                            Some((sink.clone(), head))
                        }
                    }
                    _ => None,
                };
                (Some(old), action)
            }
            None => (None, None),
        }
    };
    if let Some((sink, head)) = stream_action {
        sink.send_head(head);
    }
    match known {
        Some(0) => {}
        Some(old) => counted::release(old),
        None => {
            if retained != 0 {
                counted::release(retained);
            }
            stopped_task("This task has already been stopped");
        }
    }
}

extern "C-unwind" fn received_data(this: Id, _: Sel, payload: Id) {
    let bytes = if payload == 0 { Vec::new() } else { data::bytes(payload) };
    let (wrong, stream_flush) = {
        let mut tasks = tasks();
        match tasks.as_mut().and_then(|tasks| tasks.get_mut(&this)) {
            Some(task) if task.response == 0 => (Some("No response has been sent for this task"), None),
            Some(task) => match &mut task.wanted {
                For::Stream {
                    sink,
                    rewrite: RewriteKind::None,
                    ..
                } => (None, Some((sink.clone(), None, bytes))),
                For::Stream {
                    sink,
                    rewrite,
                    buffered_head,
                    ..
                } => {
                    if task.bytes.len().saturating_add(bytes.len()) > MAX_REWRITE_BYTES {
                        *rewrite = RewriteKind::None;
                        let head = buffered_head.take();
                        let mut existing = std::mem::take(&mut task.bytes);
                        existing.extend_from_slice(&bytes);
                        (None, Some((sink.clone(), head, existing)))
                    } else {
                        task.bytes.extend_from_slice(&bytes);
                        (None, None)
                    }
                }
                For::Load(_) => {
                    task.bytes.extend_from_slice(&bytes);
                    (None, None)
                }
            },
            None => (Some("This task has already been stopped"), None),
        }
    };
    if let Some((sink, head, chunk)) = stream_flush {
        if let Some(head) = head {
            sink.send_head(head);
        }
        sink.push_bytes(chunk);
    }
    if let Some(wrong) = wrong {
        stopped_task(wrong);
    }
}

fn take(task: Id) -> Option<Task> {
    tasks().as_mut().and_then(|tasks| tasks.remove(&task))
}

extern "C-unwind" fn finished(this: Id, _: Sel) {
    let Some(task) = take(this) else {
        return stopped_task("This task has already been stopped");
    };
    if task.response == 0 {
        return stopped_task("No response has been sent for this task");
    }
    match task.wanted {
        For::Load(load) => {
            let response = counted::autorelease(task.response);
            let bytes = task.bytes;
            super::soon(&[response], move || {
                loading::respond(load, Answer { response, bytes });
                runtime::send(this, "release", &[]);
            });
        }
        For::Stream {
            sink,
            rewrite,
            buffered_head,
            own_schemes,
            ..
        } => {
            if rewrite != RewriteKind::None {
                if let Some(mut head) = buffered_head {
                    let text = String::from_utf8_lossy(&task.bytes);
                    let rewritten = match rewrite {
                        RewriteKind::Css => schemes::rewrite_css_urls(&text, &own_schemes).into_bytes(),
                        RewriteKind::Html => rewriting::rewrite_html(&text, &own_schemes, true).into_bytes(),
                        RewriteKind::JavaScript => rewriting::rewrite_js_imports(&text, &own_schemes).into_bytes(),
                        RewriteKind::None => task.bytes,
                    };
                    head.headers
                        .retain(|(name, _)| !name.eq_ignore_ascii_case("Content-Length"));
                    head.headers
                        .push(("Content-Length".to_string(), rewritten.len().to_string()));
                    sink.send_head(head);
                    sink.push_bytes(rewritten);
                }
            }
            sink.finish();
            counted::release(task.response);
            super::soon(&[], move || {
                runtime::send(this, "release", &[]);
            });
        }
    }
}

extern "C-unwind" fn failed(this: Id, _: Sel, error: Id) {
    let Some(task) = take(this) else {
        return stopped_task("This task has already been stopped");
    };
    if task.response != 0 {
        counted::release(task.response);
    }
    let domain = string::get(runtime::send(error, "domain", &[]));
    let code = runtime::send(error, "code", &[]) as isize;
    let text = string::get(runtime::send(error, "localizedDescription", &[]));
    match task.wanted {
        For::Load(load) => {
            super::soon(&[], move || {
                loading::fail(load, &domain, code, &text);
                runtime::send(this, "release", &[]);
            });
        }
        For::Stream { sink, .. } => {
            sink.fail(text);
            super::soon(&[], move || {
                runtime::send(this, "release", &[]);
            });
        }
    }
}
