//! Real pages in a `WKWebView`: showing them in the phone's viewer, and what their news mean to the app.
//!
//! Used by `super::loading` (which hands a page over once the app agreed to it) and `super::scripts`.
//! Uses `screens::web_pages` (the viewer), `super::{content_rules, cookies, history, loading,
//! scheme_tasks, scripts}`. Without a viewer nothing here runs, and pages stay text.
//!
//! Main parts, in order: `show`, the news of loading, links and frames, what scripts ask, parts of
//! a page, and running the app's scripts.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::string;
use crate::apple::screens::controls::{script_content, tell};
use crate::apple::screens::web_pages::{self, Answer, Given, Link, News, Part, Reply, Settings};
use crate::apple::shared::answer_blocks;
use crate::apple::shared::object::changing;
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

use super::loading::{self, History, Load, Source};
use super::scripts::{host, Outcome};
use super::{address_of, content_rules, cookies, history, scheme_tasks, scripts, url_of, values, Kept};

/// `WKNavigationTypeLinkActivated`.
const LINK_ACTIVATED: isize = 0;
/// The navigation a page began by itself, until it has come in.
const OWN_NAVIGATION: &str = "ownNavigation";

static NEWS: News = News {
    finished,
    failed,
    titled,
    progressed,
    link,
    went,
    message,
    dialog,
    window,
    closed,
    ended,
    cookies: cookies_came,
    part,
    gone,
};

/// The loads whose pages are on their way into the viewer.
static COMING: Mutex<Option<HashMap<Id, Load>>> = Mutex::new(None);

fn coming() -> MutexGuard<'static, Option<HashMap<Id, Load>>> {
    COMING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Whether the phone's viewer shows content of this kind.
pub(super) fn takes(kind: &str) -> bool {
    let drawn_here = kind == "application/pdf" || (kind.starts_with("image/") && kind != "image/svg+xml");
    web_pages::is_available() && !drawn_here
}

/// Whether a page is still on its way into the viewer for the view's current load.
pub(super) fn is_coming(view: Id) -> bool {
    coming().as_ref().is_some_and(|coming| coming.contains_key(&view))
}

/// Shows the page of a load the app agreed to; the load goes on until the page has come in.
/// Gives the load back when the viewer can't take it.
pub(super) fn show(load: Load, mut given: Given) -> Option<Load> {
    let view = load.view;
    given.is_own = !matches!(load.source, Source::Request);
    let configuration = runtime::send(view, "configuration", &[]);
    let says = |object: Id, name: &str| runtime::send(object, name, &[]) & 0xFF != 0;
    let store = runtime::send(configuration, "websiteDataStore", &[]);
    let needs_tap = "mediaTypesRequiringUserActionForPlayback";
    let private = !says(store, "isPersistent");
    let page = web_pages::Load {
        address: address_of(runtime::send(load.request, "URL", &[])),
        given,
        settings: Settings {
            clear: !says(view, "isOpaque"),
            scripts: scripts::scripts_allowed(view),
            inline_media: says(configuration, "allowsInlineMediaPlayback"),
            media_needs_tap: runtime::send(configuration, needs_tap, &[]) != 0,
            zooms: true,
            private,
            browser_name: string::get(runtime::send(view, "_userAgent", &[])),
            schemes: scheme_tasks::schemes_of(configuration),
        },
        scripts: script_content::scripts_of_view(view),
        handlers: script_content::handlers_of_view(view),
        cookies: web_pages::lines_for(&cookies::all(view), private),
    };
    property_set_object(view, OWN_NAVIGATION, 0);
    let before = coming().get_or_insert_with(HashMap::new).insert(view, load);
    drop(before);
    if web_pages::load(view, &NEWS, page) {
        return None;
    }
    take(view)
}

fn take(view: Id) -> Option<Load> {
    coming().as_mut().and_then(|coming| coming.remove(&view))
}

/// Stops what the viewer was loading.
pub(super) fn stop(view: Id) {
    if let Some(load) = take(view) {
        drop(load);
        web_pages::command(view, "stop", &[]);
    }
}

fn gone(view: Id) {
    drop(take(view));
}

fn delegate(view: Id) -> Id {
    runtime::send(view, "navigationDelegate", &[])
}

// ----- Loading -----

fn finished(view: Id) {
    if let Some(load) = take(view) {
        return loading::page_came(load);
    }
    let navigation = own_navigation(view);
    if navigation != 0 {
        let kept = Kept::new(&[navigation]);
        property_set_object(view, OWN_NAVIGATION, 0);
        tell(delegate(view), "webView:didFinishNavigation:", &[view, navigation]);
        drop(kept);
    }
}

fn own_navigation(view: Id) -> Id {
    property_get(view, OWN_NAVIGATION).unwrap_or(0) as Id
}

fn failed(view: Id, code: isize, text: &str) {
    let load = take(view);
    let navigation = load
        .as_ref()
        .map_or_else(|| own_navigation(view), |load| load.navigation);
    // The app hears of it after its owner here has let go of it.
    let kept = Kept::new(&[navigation]);
    if let Some(load) = load {
        loading::page_stopped(&load);
    }
    property_set_object(view, OWN_NAVIGATION, 0);
    let error = super::error("NSURLErrorDomain", code, text);
    tell(
        delegate(view),
        "webView:didFailNavigation:withError:",
        &[view, navigation, error],
    );
    drop(kept);
}

fn titled(view: Id, title: &str) {
    let title = super::text(title);
    changing(view, "title", || property_set_object(view, "title", title));
    history::name_current(view, title);
}

fn progressed(view: Id, share: f64) {
    if is_coming(view) {
        loading::page_progress(view, share);
    }
}

fn request_for(address: &str) -> Id {
    runtime::send(
        runtime::class_named("NSURLRequest"),
        "requestWithURL:",
        &[url_of(address)],
    )
}

/// The page went somewhere by itself: to a place within it, or through its own history.
fn went(view: Id, address: &str, within: bool) {
    let request = request_for(address);
    if request == 0 {
        return;
    }
    let change = history::change_for(view, address);
    changing(view, "URL", || property_set_held(view, "request", request));
    let entry = history::Entry {
        request,
        title: runtime::send(view, "title", &[]),
        initial_url: 0,
        content: None,
    };
    history::went(view, entry, change);
    if !within {
        let navigation = super::autoreleased("WKNavigation");
        property_set_object(view, OWN_NAVIGATION, navigation);
        for news in ["webView:didStartProvisionalNavigation:", "webView:didCommitNavigation:"] {
            tell(delegate(view), news, &[view, navigation]);
        }
    }
}

/// The viewer's process ended; the view stays, empty, until the app loads something again.
fn ended(view: Id) {
    if let Some(load) = take(view) {
        loading::page_stopped(&load);
    }
    tell(delegate(view), "webViewWebContentProcessDidTerminate:", &[view]);
}

// ----- Links -----

fn link(view: Id, link: &Link) {
    let request = request_for(&link.address);
    if request == 0 {
        return;
    }
    let kind = if link.by_tap { LINK_ACTIVATED } else { loading::OTHER };
    if link.main_frame {
        loading::start(view, request, Source::Request, History::Push, kind);
    } else {
        ask_for_frame(view, request, kind);
    }
}

/// Puts an address a frame wants to go to before the app. The viewer has no way to show it, as it is
/// of no kind a page can load, so the answer changes nothing.
fn ask_for_frame(view: Id, request: Id, kind: isize) {
    let delegate = delegate(view);
    let frame = values::main_frame(view, request);
    property_set(frame, "mainFrame", 0);
    let action = super::autoreleased("WKNavigationAction");
    property_set_object(action, "request", request);
    property_set(action, "navigationType", kind as u64);
    property_set_object(
        action,
        "sourceFrame",
        values::main_frame(view, loading::request_of(view)),
    );
    property_set_object(action, "targetFrame", frame);
    let with_preferences = "webView:decidePolicyForNavigationAction:preferences:decisionHandler:";
    let plain = "webView:decidePolicyForNavigationAction:decisionHandler:";
    let block = answer_blocks::answer_block(Box::new(|_| {}));
    if delegate != 0 && runtime::responds(delegate, with_preferences) {
        let preferences = scripts::page_preferences(view);
        runtime::send(delegate, with_preferences, &[view, action, preferences, block]);
    } else {
        tell(delegate, plain, &[view, action, block]);
    }
    block_release(block as *mut BlockHeader);
}

// ----- What scripts ask -----

fn message(view: Id, world: Id, json: String, answer: Answer) {
    host::message(view, world, json, answer);
}

fn dialog(view: Id, kind: &str, texts: String, answer: Answer) {
    let panel = match kind {
        "confirm" => host::Panel::Confirm,
        "prompt" => host::Panel::Prompt,
        _ => host::Panel::Alert,
    };
    host::panel(view, panel, texts, answer);
}

fn window(view: Id, address: &str) {
    host::window_call(view, "open", &format!("[{}]", web_pages::quoted(address)));
}

fn closed(view: Id) {
    host::window_call(view, "close", "[]");
}

fn cookies_came(view: Id, address: &str, lines: &[&str]) {
    cookies::keep(view, &web_pages::cookies_from(address, lines));
}

// ----- Parts of a page -----

/// What a part gets by the app's rules and its own schemes; runs on one of the viewer's threads.
fn part(view: Id, part: &Part) -> Option<Reply> {
    let accepts = |wanted: &str| {
        part.headers
            .iter()
            .any(|(name, value)| name.eq_ignore_ascii_case("Accept") && value.starts_with(wanted))
    };
    let path = part.address.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    let kind = if part.is_page {
        "document"
    } else if accepts("image/") {
        "image"
    } else if accepts("text/css") {
        "style-sheet"
    } else if path.ends_with(".js") {
        "script"
    } else {
        "raw"
    };
    if content_rules::judge(view, &part.address, kind).blocked {
        return Some(Reply::Refused);
    }
    let scheme = part.address.split(':').next().unwrap_or("").to_ascii_lowercase();
    match scheme_tasks::handler_for(view, &scheme) {
        0 => None,
        _ => Some(scheme_tasks::part(view, part).map_or(Reply::Refused, Reply::Given)),
    }
}

// ----- The app's scripts -----

/// Runs a script as the page's own code and answers with its value. A page that forbids making code
/// from text gets it as it is; its value is then all there is to know.
pub(super) fn run(view: Id, world: Id, script: String, done: impl FnOnce(Outcome) + Send + 'static) {
    let wrapped = format!(
        "(function () {{ var v; try {{ v = (0, eval)({}); }} catch (e) {{ \
         if (e instanceof EvalError) return {{ c: 1 }}; return {{ e: String(e) }}; }} \
         if (v === undefined) return {{ u: 1 }}; \
         if (typeof v === 'function' || typeof v === 'symbol' || (window.Node && v instanceof Node)) return {{ x: 1 }}; \
         try {{ var t = JSON.stringify(v); return t === undefined ? {{ x: 1 }} : {{ v: t }}; }} \
         catch (e) {{ return {{ x: 1 }}; }} }})()",
        web_pages::quoted(&script)
    );
    let kept = Kept::new(&[view, world]);
    web_pages::run(view, world, &wrapped, move |told| {
        crate::apple::screens::controls::later(move || match outcome_of(&told) {
            Some(outcome) => {
                drop(kept);
                done(outcome);
            }
            None => run_plain(kept, script, done),
        });
    });
}

fn run_plain(kept: Kept, script: String, done: impl FnOnce(Outcome) + Send + 'static) {
    let (view, world) = (kept.0[0], kept.0[1]);
    web_pages::run(view, world, &script, move |json| {
        crate::apple::screens::controls::later(move || {
            drop(kept);
            done(Outcome::Value((json != "null").then_some(json)));
        });
    });
}

/// Calls the body of an async function with values by name; the outcome is what its promise comes to.
pub(super) fn call(
    view: Id,
    world: Id,
    names: &str,
    body: &str,
    values: &str,
    done: impl FnOnce(Outcome) + Send + 'static,
) {
    let kept = Kept::new(&[view, world]);
    let script = |number: u64| {
        format!(
            "(async function ({names}) {{\n{body}\n}}).apply(null, [{values}]).then(\
             (v) => {{ if (v === undefined) return {{ u: 1 }}; const text = JSON.stringify(v); \
             return text === undefined ? {{ x: 1 }} : {{ v: text }}; }}).catch((e) => ({{ e: String((e && e.message) || e) }}))\
             .then((told) => gamebridgeHost.postMessage(\"result\" + JSON.stringify([{number}, told])));"
        )
    };
    web_pages::run_until_told(view, world, script, move |told| {
        crate::apple::screens::controls::later(move || {
            drop(kept);
            done(outcome_of(&told).unwrap_or(Outcome::Unsupported));
        });
    });
}

/// Reads what the scripts above tell; `None` when the page forbids making code from text.
fn outcome_of(told: &str) -> Option<Outcome> {
    let told = scripts::value_of(told);
    let entry = |name: &str| match told {
        0 => 0,
        told => runtime::send(told, "objectForKey:", &[super::text(name)]),
    };
    if entry("c") != 0 {
        return None;
    }
    let (value, message) = (entry("v"), entry("e"));
    Some(if value != 0 {
        Outcome::Value(Some(string::get(value)))
    } else if message != 0 {
        Outcome::Failed(string::get(message))
    } else if entry("u") != 0 {
        Outcome::Value(None)
    } else {
        // Also when the script could not even be read.
        Outcome::Unsupported
    })
}
