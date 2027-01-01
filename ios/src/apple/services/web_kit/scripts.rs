//! Running a web view's scripts in our JavaScript engine: without a page tree, with the app's bridges.
//!
//! Used by `super::loading` for a shown page and `super` for registration. Uses `super::script_host`
//! (what scripts ask of the app), `media::javascript`'s C calls and dispatch queues.
//!
//! Main parts, in order: the session of a view, `register`, evaluating calls, running and answers.

mod engine;
pub(super) mod host;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::apple::core_data::{collections, data, string};
use crate::apple::screens::controls::{later, script_content};
use crate::apple::screens::web_pages;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach;

use super::loading::page_address;
use super::{pages, values, Kept};
pub(super) use engine::Outcome;
use engine::{Engine, Page};

/// `WKErrorJavaScriptExceptionOccurred` and `WKErrorJavaScriptResultTypeIsUnsupported`.
const SCRIPT_FAILED: isize = 4;
const UNSUPPORTED: isize = 5;
const SESSION: &str = "scriptSession";

/// The engines of each session object: one for each content world, used only on its queue.
static SESSIONS: Mutex<Option<HashMap<Id, Arc<Session>>>> = Mutex::new(None);

struct Session {
    queue: usize,
    engines: Mutex<HashMap<Id, Arc<Engine>>>,
}

fn session_of(view: Id) -> Arc<Session> {
    let holder = match property_get(view, SESSION) {
        Some(holder) if holder != 0 => holder as Id,
        _ => {
            let holder = super::new_of("GameBridgeScriptSession");
            counted::track(holder, end_session);
            property_set_object(view, SESSION, holder);
            counted::release(holder);
            holder
        }
    };
    let mut sessions = SESSIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    sessions
        .get_or_insert_with(HashMap::new)
        .entry(holder)
        .or_insert_with(|| {
            Arc::new(Session {
                queue: mach::dispatch_queue_create(0, 0),
                engines: Mutex::new(HashMap::new()),
            })
        })
        .clone()
}

fn end_session(holder: Id) {
    let ended = SESSIONS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|sessions| sessions.remove(&holder));
    drop(ended);
    runtime::object_finished(holder);
}

/// The page a view shows has changed, so its scripts start from nothing again.
fn forget_engines(view: Id) {
    let session = session_of(view);
    session
        .engines
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
}

pub(super) fn register() {
    define_class("GameBridgeScriptSession", "NSObject", 8);
    methods(
        runtime::class_named("WKWebView"),
        &[
            ("evaluateJavaScript:completionHandler:", evaluate as usize),
            (
                "evaluateJavaScript:inFrame:inContentWorld:completionHandler:",
                evaluate_in_world as usize,
            ),
            (
                "callAsyncJavaScript:arguments:inFrame:inContentWorld:completionHandler:",
                call_async as usize,
            ),
        ],
    );
}

/// A timer of the page's script has come due.
fn fire(view: Id, world: Id, timer: u64) {
    run(view, world, format!("__fire({timer});"), |_| {});
}

/// The `WKWebpagePreferences` a navigation is offered: a copy of the configuration's.
pub(super) fn page_preferences(view: Id) -> Id {
    let configuration = runtime::send(view, "configuration", &[]);
    let usual = runtime::send(configuration, "defaultWebpagePreferences", &[]);
    let copy = runtime::send(usual, "copy", &[]);
    counted::autorelease(copy)
}

pub(super) fn scripts_allowed(view: Id) -> bool {
    let configuration = runtime::send(view, "configuration", &[]);
    let preferences = runtime::send(configuration, "preferences", &[]);
    let page = runtime::send(configuration, "defaultWebpagePreferences", &[]);
    runtime::send(preferences, "javaScriptEnabled", &[]) & 0xFF != 0
        && runtime::send(page, "allowsContentJavaScript", &[]) & 0xFF != 0
}

/// What the engine needs to know of the page, read on the main thread.
fn page_of(view: Id, world: Id) -> Page {
    let title = property_get(view, "title").unwrap_or(0) as Id;
    let user_agent = runtime::send(view, "_userAgent", &[]);
    Page {
        view,
        world,
        address: page_address(view),
        title: string::get(title),
        user_agent: string::get(user_agent),
        handlers: script_content::handler_names(view, world),
    }
}

/// The engine of a world, made when first needed; only ever used on the session's queue.
fn engine_of(session: &Session, world: Id) -> Arc<Engine> {
    let mut engines = session.engines.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    engines.entry(world).or_insert_with(|| Arc::new(Engine::new())).clone()
}

/// Runs `script` in `world` and `frame_key`, then `done` with the outcome on the main thread.
fn run_in_frame(view: Id, world: Id, frame_key: String, script: String, done: impl FnOnce(Outcome) + Send + 'static) {
    if web_pages::is_open(view) {
        return pages::run(view, world, frame_key, script, done);
    }
    let session = session_of(view);
    let page = page_of(view, world);
    let engine = engine_of(&session, world);
    let kept = Kept::new(&[view, world]);
    let queue = session.queue;
    done_blocks::run(queue, move || {
        let outcome = engine.run(&page, &script);
        later(move || {
            let _kept = kept;
            let _session = session;
            done(outcome);
        });
    });
}

fn run(view: Id, world: Id, script: String, done: impl FnOnce(Outcome) + Send + 'static) {
    run_in_frame(view, world, "main".to_string(), script, done);
}

/// The scripts of a page that was just shown: the app's own at the start, the page's, then the end ones.
pub(super) fn page_shown(view: Id, kind: &str, bytes: &[u8]) {
    forget_engines(view);
    if !scripts_allowed(view) || !(kind.is_empty() || kind.contains("html")) {
        return;
    }
    let page = String::from_utf8_lossy(bytes).into_owned();
    let mut by_world: Vec<(Id, String)> = Vec::new();
    let mut add = |world: Id, text: &str| match by_world.iter_mut().find(|(known, _)| *known == world) {
        Some((_, script)) => {
            script.push_str(text);
            script.push_str("\n;\n");
        }
        None => by_world.push((world, format!("{text}\n;\n"))),
    };
    let user = script_content::scripts_of_view(view);
    let page_world = script_content::world_of_pages();
    for script in user.iter().filter(|script| !script.at_end) {
        add(script.world, &script.source);
    }
    for source in inline_scripts(&page) {
        add(page_world, &source);
    }
    for script in user.iter().filter(|script| script.at_end) {
        add(script.world, &script.source);
    }
    for (world, script) in by_world {
        let script = format!("{script}__loaded();");
        run(view, world, script, |outcome| {
            if let Outcome::Failed(message) = outcome {
                crate::log!("web view: a page script stopped: {message}");
            }
        });
    }
}

/// The text of the page's `<script>` parts that are not from another file.
fn inline_scripts(page: &str) -> Vec<String> {
    let lower = page.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(open) = lower[from..].find("<script") {
        let open = from + open;
        let Some(end_of_tag) = lower[open..].find('>') else {
            break;
        };
        let body = open + end_of_tag + 1;
        let Some(close) = lower[body..].find("</script") else {
            break;
        };
        let tag = &lower[open..body];
        let is_script = !tag.contains("src=") && (!tag.contains("type=") || tag.contains("javascript"));
        if is_script {
            found.push(page[body..body + close].to_string());
        }
        from = body + close;
    }
    found
}

// ----- Calls of the app -----

fn answer(handler: usize, outcome: Outcome) {
    if handler == 0 {
        return;
    }
    let (value, error) = match outcome {
        Outcome::Value(json) => (json.map_or(0, |json| value_of(&json)), 0),
        Outcome::Failed(message) => (
            0,
            script_error(SCRIPT_FAILED, "A JavaScript exception occurred", &message),
        ),
        Outcome::Unsupported => (
            0,
            super::error(
                super::ERROR_DOMAIN,
                UNSUPPORTED,
                "JavaScript execution returned a result of an unsupported type",
            ),
        ),
    };
    super::answer_later(handler, [value, error, 0], &[value, error]);
}

fn script_error(code: isize, text: &str, message: &str) -> Id {
    let mut pairs = vec![(super::text("NSLocalizedDescription"), super::text(text))];
    pairs.push((super::text("WKJavaScriptExceptionMessage"), super::text(message)));
    let info = collections::dictionary_from(&pairs);
    let error = runtime::send(
        runtime::class_named("NSError"),
        "errorWithDomain:code:userInfo:",
        &[super::text(super::ERROR_DOMAIN), code as usize, info],
    );
    counted::release(info);
    error
}

/// The object a JSON text describes; nothing for `undefined`.
pub(super) fn value_of(json: &str) -> Id {
    let held = data::make(json.as_bytes());
    let value = runtime::send(
        runtime::class_named("NSJSONSerialization"),
        "JSONObjectWithData:options:error:",
        &[held, 4, 0],
    );
    counted::release(held);
    value
}

/// An object as JSON text; `null` when it can't be written.
pub(super) fn json_of(value: Id) -> String {
    if value == 0 {
        return "null".to_string();
    }
    let holder = collections::array_from(&[value]);
    let class = runtime::class_named("NSJSONSerialization");
    let valid = runtime::send(class, "isValidJSONObject:", &[holder]) & 0xFF != 0;
    let written = if valid {
        runtime::send(class, "dataWithJSONObject:options:error:", &[holder, 0, 0])
    } else {
        0
    };
    counted::release(holder);
    if written == 0 {
        return "null".to_string();
    }
    let text = String::from_utf8_lossy(&data::bytes(written)).into_owned();
    text.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or("null")
        .to_string()
}

extern "C" fn evaluate(this: Id, _: Sel, script: Id, handler: usize) {
    evaluate_world(this, script, 0, script_content::world_of_pages(), handler);
}

extern "C" fn evaluate_in_world(this: Id, _: Sel, script: Id, frame: Id, world: Id, handler: usize) {
    let world = if world == 0 {
        script_content::world_of_pages()
    } else {
        world
    };
    evaluate_world(this, script, frame, world, handler);
}

fn evaluate_world(view: Id, script: Id, frame: Id, world: Id, handler: usize) {
    let block = handler_copy(handler);
    if !scripts_allowed(view) {
        let error = super::error(super::ERROR_DOMAIN, 1, "JavaScript is turned off for this web view");
        super::answer_later(block, [0, error, 0], &[error]);
        return release_copy(block);
    }
    let frame_key = values::frame_key_of(frame);
    run_in_frame(view, world, frame_key, string::get(script), move |outcome| {
        answer(block, outcome);
        release_copy(block);
    });
}

extern "C" fn call_async(this: Id, _: Sel, body: Id, arguments: Id, frame: Id, world: Id, handler: usize) {
    let mut names = Vec::new();
    let mut values = Vec::new();
    if arguments != 0 {
        for (name, value) in collections::dictionary_pairs(arguments) {
            names.push(string::get(name));
            values.push(json_of(value));
        }
    }
    let world = if world == 0 {
        script_content::world_of_pages()
    } else {
        world
    };
    let block = handler_copy(handler);
    let done = move |outcome| {
        answer(block, outcome);
        release_copy(block);
    };
    let (names, body, values) = (names.join(","), string::get(body), values.join(","));
    if web_pages::is_open(this) {
        let frame_key = values::frame_key_of(frame);
        return pages::call(this, world, frame_key, &names, &body, &values, done);
    }
    let script = format!("__await((async function({names}){{\n{body}\n}}).apply(null, [{values}]));");
    run(this, world, script, done);
}

/// A completion block kept while its script runs.
fn handler_copy(handler: usize) -> usize {
    mach::block_copy(handler as *mut mach::BlockHeader) as usize
}

fn release_copy(block: usize) {
    mach::block_release(block as *mut mach::BlockHeader);
}
