//! Real pages in a `WKWebView`: showing them in the phone's viewer, and what their news mean to the app.
//!
//! Used by `super::loading` (which hands a page over once the app agreed to it), `super::scripts`,
//! and `super::settings` (media playback controls). Uses `screens::web_pages` (the viewer) and
//! `super::{content_rules, cookies, downloads, history, loading, scheme_tasks, scripts, values}`.
//!
//! Main parts, in order: `show`, loading and renderer termination, links and subframes, script
//! messages and permissions, parts of a page, running scripts in frames, and media playback controls.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::string;
use crate::apple::screens::controls::{later, script_content, tell};
use crate::apple::screens::web_pages::{
    self, Answer, FrameMessage, Given, Link, News, Part, PermissionRequest, Reply, Settings,
};
use crate::apple::shared::answer_blocks;
use crate::apple::shared::object::{changing, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

use super::loading::{self, History, Load, Source};
use super::scripts::{host, Outcome};
use super::{address_of, content_rules, cookies, downloads, history, scheme_tasks, scripts, url_of, values, Kept};

/// `WKNavigationTypeLinkActivated`.
const LINK_ACTIVATED: isize = 0;
/// `WKNavigationActionPolicy` values.
const POLICY_CANCEL: usize = 0;
const POLICY_DOWNLOAD: usize = 2;
/// `WKErrorWebContentProcessTerminated`.
const PROCESS_TERMINATED: isize = 2;
/// `WKPermissionDecisionPrompt` (0), `Grant` (1), `Deny` (2).
const PERMISSION_PROMPT: usize = 0;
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
    permission,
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

/// Registers real media-playback control methods on `WKWebView`.
pub(super) fn register_media() {
    methods(
        runtime::class_named("WKWebView"),
        &[
            ("pauseAllMediaPlaybackWithCompletionHandler:", pause_all_media as usize),
            ("pauseAllMediaPlayback:", pause_all_media as usize),
            (
                "setAllMediaPlaybackSuspended:completionHandler:",
                set_all_media_suspended as usize,
            ),
            ("suspendAllMediaPlayback:", suspend_all_media as usize),
            ("resumeAllMediaPlayback:", resume_all_media as usize),
            (
                "closeAllMediaPresentationsWithCompletionHandler:",
                close_all_media as usize,
            ),
            ("closeAllMediaPresentations", close_all_media_no_handler as usize),
            (
                "requestMediaPlaybackStateWithCompletionHandler:",
                request_media_state as usize,
            ),
            ("requestMediaPlaybackState:", request_media_state as usize),
        ],
    );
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
    let preferences = runtime::send(configuration, "preferences", &[]);
    let says = |object: Id, name: &str| object != 0 && runtime::send(object, name, &[]) & 0xFF != 0;
    let store = runtime::send(configuration, "websiteDataStore", &[]);
    let profile = script_content::profile_of_store(store);
    let cookie_storage = script_content::cookie_storage_of_store(store);
    let private = !says(store, "isPersistent");
    let raw_media_mask = runtime::send(configuration, "mediaTypesRequiringUserActionForPlayback", &[]);
    let media_needs_tap_mask = (raw_media_mask & 3) as u64;
    let allow_file = says(preferences, "allowFileAccessFromFileURLs");
    let allow_universal = says(configuration, "allowUniversalAccessFromFileURLs");
    let file_access_root = load.file_access_root.clone();
    let page = web_pages::Load {
        address: address_of(runtime::send(load.request, "URL", &[])),
        given,
        settings: Settings {
            clear: !says(view, "isOpaque"),
            scripts: scripts::scripts_allowed(view),
            inline_media: says(configuration, "allowsInlineMediaPlayback"),
            media_needs_tap_mask,
            zooms: true,
            profile: profile.clone(),
            cookie_storage,
            browser_name: string::get(runtime::send(view, "_userAgent", &[])),
            schemes: scheme_tasks::schemes_of(configuration),
            allow_file_access_from_file_urls: allow_file,
            allow_universal_access_from_file_urls: allow_universal,
        },
        scripts: script_content::scripts_of_view(view),
        handlers: script_content::handlers_of_view(view),
        extra_worlds: script_content::all_worlds(),
        cookies: web_pages::lines_for(&cookies::all(view), &profile, private),
        file_access_root,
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
    let file_access_root = address
        .starts_with("file:")
        .then(|| history::current_file_access_root(view))
        .flatten();
    let entry = history::Entry {
        request,
        title: runtime::send(view, "title", &[]),
        initial_url: 0,
        content: None,
        file_access_root,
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

/// The viewer's process ended: stop active tasks, fail any in-progress load (clearing `isLoading`),
/// then send `webViewWebContentProcessDidTerminate:` so the app can reload cleanly.
fn ended(view: Id) {
    scheme_tasks::stop_all(view);
    let load = take(view);
    let own = own_navigation(view);
    property_set_object(view, OWN_NAVIGATION, 0);
    if let Some(load) = load {
        let navigation = load.navigation;
        let kept = Kept::new(&[navigation]);
        loading::page_stopped(&load);
        let error = super::refusal_of(PROCESS_TERMINATED, "Web content process terminated");
        tell(
            delegate(view),
            "webView:didFailNavigation:withError:",
            &[view, navigation, error],
        );
        drop(kept);
    } else if own != 0 {
        let kept = Kept::new(&[own]);
        let error = super::refusal_of(PROCESS_TERMINATED, "Web content process terminated");
        tell(
            delegate(view),
            "webView:didFailNavigation:withError:",
            &[view, own, error],
        );
        drop(kept);
    }
    tell(delegate(view), "webViewWebContentProcessDidTerminate:", &[view]);
}

// ----- Links and subframes -----

fn link(view: Id, link: Link) {
    let request = request_for(&link.address);
    if request == 0 {
        return;
    }
    let kind = if link.by_tap { LINK_ACTIVATED } else { loading::OTHER };
    if link.main_frame {
        let scope = link
            .address
            .starts_with("file:")
            .then(|| history::current_file_access_root(view))
            .flatten();
        loading::start_with_scope(view, request, Source::Request, History::Push, kind, scope);
    } else {
        ask_for_frame(view, request, kind, &link.frame_key, link.answer);
    }
}

/// Asks the navigation delegate for a subframe navigation and sends the policy back to Android.
fn ask_for_frame(view: Id, request: Id, kind: isize, frame_key: &str, answer: Option<Answer>) {
    let delegate = delegate(view);
    let with_preferences = "webView:decidePolicyForNavigationAction:preferences:decisionHandler:";
    let plain = "webView:decidePolicyForNavigationAction:decisionHandler:";
    let message = [with_preferences, plain]
        .into_iter()
        .find(|message| delegate != 0 && runtime::responds(delegate, message));
    let Some(message) = message else {
        if let Some(answer) = answer {
            answer.give("1".to_string());
        }
        return;
    };
    let frame = values::frame_info(view, request, false, frame_key, "");
    let action = super::autoreleased("WKNavigationAction");
    property_set_object(action, "request", request);
    property_set(action, "navigationType", kind as u64);
    property_set_object(
        action,
        "sourceFrame",
        values::main_frame(view, loading::request_of(view)),
    );
    property_set_object(action, "targetFrame", frame);
    let kept = Kept::new(&[view, action, request]);
    let block = answer_blocks::answer_block(Box::new(move |[policy, ..]| {
        later(move || {
            let view = kept.0[0];
            let action = kept.0[1];
            let request = kept.0[2];
            match policy {
                POLICY_CANCEL => {
                    if let Some(answer) = answer {
                        answer.give("0".to_string());
                    }
                }
                POLICY_DOWNLOAD => {
                    if let Some(answer) = answer {
                        answer.give("0".to_string());
                    }
                    let download = downloads::from_request(view, request);
                    tell(
                        super::pages::delegate(view),
                        "webView:navigationAction:didBecomeDownload:",
                        &[view, action, download],
                    );
                    downloads::begin(download);
                }
                _ => {
                    if let Some(answer) = answer {
                        answer.give("1".to_string());
                    }
                }
            }
            drop(kept);
        });
    }));
    if message == with_preferences {
        let preferences = scripts::page_preferences(view);
        runtime::send(delegate, with_preferences, &[view, action, preferences, block]);
    } else {
        tell(delegate, plain, &[view, action, block]);
    }
    block_release(block as *mut BlockHeader);
}

// ----- What scripts ask -----

fn message(view: Id, frame_message: FrameMessage, answer: Answer) {
    host::message_from_frame(view, frame_message, answer);
}

fn dialog(view: Id, kind: &str, texts: String, answer: Answer) {
    let panel = match kind {
        "confirm" => host::Panel::Confirm,
        "prompt" => host::Panel::Prompt,
        _ => host::Panel::Alert,
    };
    host::panel(view, panel, texts, answer);
}

/// Forwards a camera/microphone request from Android's `onPermissionRequest` to `WKUIDelegate`.
///
/// Reports `isMainFrame` accurately only when Android positively identified the requesting frame.
fn permission(view: Id, info: PermissionRequest, answer: Answer) {
    let ui_delegate = runtime::send(view, "UIDelegate", &[]);
    let selector = "webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:";
    if ui_delegate == 0 || !runtime::responds(ui_delegate, selector) {
        answer.give(PERMISSION_PROMPT.to_string());
        return;
    }
    let origin = values::origin_of(&info.origin);
    let url_source = if !info.frame_url.is_empty() {
        info.frame_url.as_str()
    } else {
        info.origin.as_str()
    };
    let request = request_for(url_source);
    let is_main = info.is_main_frame == Some(true);
    let frame_request = if request != 0 {
        request
    } else if is_main {
        loading::request_of(view)
    } else {
        0
    };
    let frame = values::frame_info(view, frame_request, is_main, &info.frame_key, &info.origin);
    let block = answer_blocks::answer_block(Box::new(move |[decision, ..]| {
        answer.give(decision.to_string());
    }));
    runtime::send(
        ui_delegate,
        selector,
        &[view, origin, frame, info.capture_type as usize, block],
    );
    block_release(block as *mut BlockHeader);
}

fn window(view: Id, address: &str) {
    host::window_call(view, "open", &format!("[{}]", web_pages::quoted(address)));
}

fn closed(view: Id) {
    host::window_call(view, "close", "[]");
}

fn cookies_came(view: Id, address: &str, lines: &[&str]) {
    let profile = web_pages::profile_of(view);
    cookies::keep(view, &web_pages::cookies_from(&profile, address, lines));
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
        _ => Some(scheme_tasks::part(view, part)),
    }
}

// ----- The app's scripts -----

/// Runs a script in a frame and content world and answers with its value.
pub(super) fn run(view: Id, world: Id, frame_key: String, script: String, done: impl FnOnce(Outcome) + Send + 'static) {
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
    let frame_copy = frame_key.clone();
    web_pages::run_in_frame(view, world, &frame_key, &wrapped, move |told| {
        later(move || match outcome_of(&told) {
            Some(outcome) => {
                drop(kept);
                done(outcome);
            }
            None => run_plain(kept, frame_copy, script, done),
        });
    });
}

fn run_plain(kept: Kept, frame_key: String, script: String, done: impl FnOnce(Outcome) + Send + 'static) {
    let (view, world) = (kept.0[0], kept.0[1]);
    web_pages::run_in_frame(view, world, &frame_key, &script, move |json| {
        later(move || {
            drop(kept);
            done(Outcome::Value((json != "null").then_some(json)));
        });
    });
}

/// Calls the body of an async function in a frame and world; the outcome is what its promise comes to.
pub(super) fn call(
    view: Id,
    world: Id,
    frame_key: String,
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
             .then((told) => gamebridgeHost.postMessage(\"result\" + JSON.stringify([{number}, told, \"__GB_CALL_SECRET__\"])));"
        )
    };
    web_pages::run_until_told_in_frame(view, world, &frame_key, script, move |told| {
        later(move || {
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
        Outcome::Unsupported
    })
}

// ----- Media playback controls -----

fn run_media_void(view: Id, action: &str, completion: usize) {
    if !web_pages::is_open(view) {
        super::answer_later(completion, [0, 0, 0], &[]);
        return;
    }
    let block = if completion == 0 {
        0
    } else {
        block_copy(completion as *mut BlockHeader) as usize
    };
    web_pages::media_control(view, action, move |_| {
        if block != 0 {
            later(move || {
                super::answer_later(block, [0, 0, 0], &[]);
                block_release(block as *mut BlockHeader);
            });
        }
    });
}

extern "C" fn pause_all_media(this: Id, _: Sel, completion: usize) {
    run_media_void(this, "pause", completion);
}

extern "C" fn set_all_media_suspended(this: Id, _: Sel, suspended: u8, completion: usize) {
    run_media_void(this, if suspended != 0 { "suspend" } else { "resume" }, completion);
}

extern "C" fn suspend_all_media(this: Id, _: Sel, completion: usize) {
    run_media_void(this, "suspend", completion);
}

extern "C" fn resume_all_media(this: Id, _: Sel, completion: usize) {
    run_media_void(this, "resume", completion);
}

extern "C" fn close_all_media(this: Id, _: Sel, completion: usize) {
    run_media_void(this, "close", completion);
}

extern "C" fn close_all_media_no_handler(this: Id, _: Sel) {
    run_media_void(this, "close", 0);
}

extern "C" fn request_media_state(this: Id, _: Sel, completion: usize) {
    if !web_pages::is_open(this) {
        super::answer_later(completion, [0, 0, 0], &[]);
        return;
    }
    let block = if completion == 0 {
        0
    } else {
        block_copy(completion as *mut BlockHeader) as usize
    };
    web_pages::media_control(this, "state", move |told| {
        let state = told.trim().parse::<usize>().unwrap_or(0);
        if block != 0 {
            later(move || {
                super::answer_later(block, [state, 0, 0], &[]);
                block_release(block as *mut BlockHeader);
            });
        }
    });
}
