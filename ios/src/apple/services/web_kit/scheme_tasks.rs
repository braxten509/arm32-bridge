//! The app's own schemes: handlers on the configuration and the task each load hands them.
//!
//! Used by `super::loading` and `super` for registration. Uses `core_data::{collections, data, string}`
//! and `super::loading` to show what a handler gave.
//!
//! Main parts, in order: `register`, the configuration's handlers, starting and stopping tasks, and
//! the task's answers.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::Mutex;
use std::time::Duration;

use crate::apple::core_data::{collections, data, string};
use crate::apple::screens::controls::{later, tell};
use crate::apple::screens::web_pages::{self, Given, Part};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::loading::{self, Answer, Load};

const HANDLERS: &str = "schemeHandlers";
/// How long part of a page waits for the app.
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// The schemes WebKit keeps for itself.
const OWN_SCHEMES: [&str; 9] = ["http", "https", "file", "ftp", "about", "data", "blob", "ws", "wss"];

/// What a task gets its content for.
enum For {
    Load(Load),
    /// Part of a real page, whose viewer waits for it on a thread of its own.
    Part {
        view: Id,
        waiting: Sender<Given>,
    },
}

impl For {
    fn view(&self) -> Id {
        match self {
            For::Load(load) => load.view,
            For::Part { view, .. } => *view,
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
    crate::apple::shared::counted::release(held);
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

/// Hands a load to its scheme's handler.
pub(super) fn begin(load: Load) {
    let request = load.request;
    start(For::Load(load), request);
}

/// The content the app has for part of a page. Waits for the app, so never call it on the main thread.
pub(super) fn part(view: Id, part: &Part) -> Option<Given> {
    let (waiting, answer) = channel();
    let (address, method, headers) = (part.address.clone(), part.method.clone(), part.headers.clone());
    counted::retain(view);
    later(move || {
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
        start(For::Part { view, waiting }, request);
        counted::release(view);
    });
    answer.recv_timeout(LONGEST_WAIT).ok()
}

fn start(wanted: For, request: Id) {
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
}

/// Tells handlers to stop the tasks of a view that moved on; their answers no longer count.
pub(super) fn stop_all(view: Id) {
    let stopped: Vec<(Id, Id)> = {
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
            .filter_map(|id| tasks.remove(&id).map(|task| (id, task.handler)))
            .collect()
    };
    for (task, handler) in stopped {
        tell(handler, "webView:stopURLSchemeTask:", &[view, task]);
        runtime::send(task, "release", &[]);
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
    let known = {
        let mut tasks = tasks();
        match tasks.as_mut().and_then(|tasks| tasks.get_mut(&this)) {
            Some(task) => {
                let old = std::mem::replace(&mut task.response, runtime::send(response, "retain", &[]));
                Some(old)
            }
            None => None,
        }
    };
    match known {
        Some(0) => {}
        Some(old) => crate::apple::shared::counted::release(old),
        None => stopped_task("This task has already been stopped"),
    }
}

extern "C-unwind" fn received_data(this: Id, _: Sel, payload: Id) {
    let bytes = if payload == 0 { Vec::new() } else { data::bytes(payload) };
    let wrong = {
        let mut tasks = tasks();
        match tasks.as_mut().and_then(|tasks| tasks.get_mut(&this)) {
            Some(task) if task.response == 0 => Some("No response has been sent for this task"),
            Some(task) => {
                task.bytes.extend_from_slice(&bytes);
                None
            }
            None => Some("This task has already been stopped"),
        }
    };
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
    let response = crate::apple::shared::counted::autorelease(task.response);
    super::soon(&[response], move || {
        let bytes = task.bytes;
        match task.wanted {
            For::Load(load) => loading::respond(load, Answer { response, bytes }),
            For::Part { waiting, .. } => {
                let _ = waiting.send(web_pages::given_from(response, bytes));
            }
        }
        runtime::send(this, "release", &[]);
    });
}

extern "C-unwind" fn failed(this: Id, _: Sel, error: Id) {
    let Some(task) = take(this) else {
        return stopped_task("This task has already been stopped");
    };
    if task.response != 0 {
        crate::apple::shared::counted::release(task.response);
    }
    let domain = string::get(runtime::send(error, "domain", &[]));
    let code = runtime::send(error, "code", &[]) as isize;
    let text = string::get(runtime::send(error, "localizedDescription", &[]));
    super::soon(&[], move || {
        // A part of a page hears of it as its sender goes.
        if let For::Load(load) = task.wanted {
            loading::fail(load, &domain, code, &text);
        }
        runtime::send(this, "release", &[]);
    });
}
