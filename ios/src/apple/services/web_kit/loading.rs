//! Loading in a `WKWebView`: asking the delegate, fetching, redirections and showing what came.
//!
//! Used by `super::{history, export, scripts, downloads, scheme_tasks}` and `super` for registration.
//! Uses `super::{content_rules, scheme_tasks, values, scripts, downloads}`, `super::show` for drawing
//! and `media::web` for the network.
//!
//! Main parts, in order: what a load is, `register`, starting, the delegate's two questions, showing
//! what came and failing. `fetch` gets the content in between.

mod fetch;
mod show;
use fetch::obtain;
pub(super) use show::{kind_of_name, shown_text};

use crate::apple::core_data::{data, string};
use crate::apple::screens::controls::{later, tell};
use crate::apple::screens::web_pages;
use crate::apple::shared::object::{changing, methods, tells_itself};
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple::shared::{answer_blocks, counted};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_release, BlockHeader};

use super::{address_of, downloads, history, pages, scheme_tasks, scripts, values, Kept};

/// `WKNavigationType`.
const BACK_FORWARD: isize = 2;
const RELOAD: isize = 3;
pub(super) const OTHER: isize = -1;
/// `WKNavigationActionPolicy` and `WKNavigationResponsePolicy`.
const CANCEL: usize = 0;
const DOWNLOAD: usize = 2;
const URL_CANCELLED: isize = -999;
const URL_UNSUPPORTED: isize = -1002;
const URL_NOT_FOUND: isize = -1100;
const URL_NO_PERMISSIONS: isize = -1102;
const URL_NOT_CONNECTED: isize = -1009;
/// `WebKitErrorDomain`'s "Frame load interrupted" and "blocked by a content blocker".
const INTERRUPTED: isize = 102;
const BLOCKED: isize = 104;
/// WebKit's bar starts here as soon as a load does.
const STARTED: f64 = 0.1;
const LOAD_KEY: &str = "pageLoad";
const NEWEST_KEY: &str = "newestPageLoad";
const PROGRESS_KEY: &str = "loadProgress";

/// Where a load's content comes from.
pub(super) enum Source {
    /// The network, a file or a scheme handler.
    Request,
    /// What the program gave itself, with its kind.
    Own { bytes: Vec<u8>, kind: String },
    /// A response the program plays the server for.
    Simulated { response: Id, bytes: Vec<u8> },
}

/// What a finished load does to the back and forward list.
#[derive(Clone, Copy)]
pub(super) enum History {
    Push,
    Replace,
    Move(usize),
}

/// One load on its way; it keeps the view and its objects alive.
pub(super) struct Load {
    pub view: Id,
    pub request: Id,
    pub navigation: Id,
    pub source: Source,
    pub change: History,
    pub kind: isize,
    /// Optional `allowingReadAccessToURL:` path scope for `file://` loads.
    pub file_access_root: Option<String>,
    number: u64,
    held: Vec<Kept>,
}

impl Load {
    fn is_current(&self) -> bool {
        property_get(self.view, LOAD_KEY) == Some(self.number)
    }

    fn delegate(&self) -> Id {
        delegate_of(self.view)
    }

    /// Changes the request to another one, keeping it as long as the load.
    fn take_request(&mut self, request: Id) {
        self.held.push(Kept::new(&[request]));
        self.request = request;
    }
}

/// What a fetch or a program gave: the response object and its bytes.
pub(super) struct Answer {
    pub response: Id,
    pub bytes: Vec<u8>,
}

pub(super) fn register() {
    let web = runtime::class_named("WKWebView");
    tells_itself(
        web,
        &[
            "URL",
            "loading",
            "estimatedProgress",
            "title",
            "canGoBack",
            "canGoForward",
        ],
    );
    methods(
        web,
        &[
            ("navigationDelegate", delegate as usize),
            ("setNavigationDelegate:", set_delegate as usize),
            ("loadRequest:", load_request as usize),
            ("loadFileRequest:allowingReadAccessToURL:", load_file_request as usize),
            ("loadFileURL:allowingReadAccessToURL:", load_file as usize),
            ("loadHTMLString:baseURL:", load_text as usize),
            ("loadData:MIMEType:characterEncodingName:baseURL:", load_data as usize),
            ("loadSimulatedRequest:response:responseData:", load_simulated as usize),
            ("loadSimulatedRequest:responseHTMLString:", load_simulated_text as usize),
            ("reload", reload as usize),
            ("reloadFromOrigin", reload as usize),
            ("stopLoading", stop_loading as usize),
            ("isLoading", is_loading as usize),
            ("URL", address as usize),
            ("estimatedProgress", progress as usize),
            ("hasOnlySecureContent", only_secure as usize),
        ],
    );
    show::register(web);
}

fn delegate_of(view: Id) -> Id {
    property_get(view, "navigationDelegate").unwrap_or(0) as Id
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    delegate_of(this)
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "navigationDelegate", value as u64);
}

extern "C" fn is_loading(this: Id, _: Sel) -> bool {
    property_get(this, LOAD_KEY).unwrap_or(0) != 0
}

extern "C" fn progress(this: Id, _: Sel) -> f64 {
    property_get(this, PROGRESS_KEY).map_or(0.0, f64::from_bits)
}

pub(super) fn request_of(view: Id) -> Id {
    property_get(view, "request").unwrap_or(0) as Id
}

pub(super) fn page_address(view: Id) -> String {
    match request_of(view) {
        0 => String::new(),
        request => address_of(runtime::send(request, "URL", &[])),
    }
}

extern "C" fn address(this: Id, _: Sel) -> Id {
    match request_of(this) {
        0 => 0,
        request => runtime::send(request, "URL", &[]),
    }
}

extern "C" fn only_secure(this: Id, _: Sel) -> bool {
    let address = page_address(this);
    address.starts_with("https:") || address.starts_with("data:")
}

fn set_progress(view: Id, share: f64) {
    changing(view, "estimatedProgress", || {
        property_set(view, PROGRESS_KEY, share.to_bits())
    });
}

/// Ends the current load, if there is one; answers whether there was one.
fn end_current(view: Id) -> bool {
    let busy = is_loading(view, 0);
    if busy {
        changing(view, "loading", || property_set(view, LOAD_KEY, 0));
    }
    busy
}

// ----- Starting -----

extern "C" fn load_request(this: Id, _: Sel, request: Id) -> Id {
    start(this, request, Source::Request, History::Push, OTHER)
}

fn file_scope_of(access: Id, fallback_url: Id) -> Option<String> {
    let target = if access != 0 { access } else { fallback_url };
    if target == 0 {
        return None;
    }
    let path = string::get(runtime::send(target, "path", &[]));
    (!path.is_empty()).then_some(path)
}

extern "C" fn load_file_request(this: Id, _: Sel, request: Id, access: Id) -> Id {
    let url = if request != 0 {
        runtime::send(request, "URL", &[])
    } else {
        0
    };
    start_with_scope(
        this,
        request,
        Source::Request,
        History::Push,
        OTHER,
        file_scope_of(access, url),
    )
}

fn request_for(url: Id) -> Id {
    runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url])
}

extern "C" fn load_file(this: Id, _: Sel, url: Id, folder: Id) -> Id {
    start_with_scope(
        this,
        request_for(url),
        Source::Request,
        History::Push,
        OTHER,
        file_scope_of(folder, url),
    )
}

/// The request a program's own content is said to come from.
fn base_request(base: Id) -> Id {
    let base = match base {
        0 => super::url_of("about:blank"),
        base => base,
    };
    request_for(base)
}

extern "C" fn load_text(this: Id, _: Sel, text: Id, base: Id) -> Id {
    let source = Source::Own {
        bytes: string::get(text).into_bytes(),
        kind: "text/html".to_string(),
    };
    start(this, base_request(base), source, History::Push, OTHER)
}

extern "C" fn load_data(this: Id, _: Sel, payload: Id, kind: Id, _encoding: Id, base: Id) -> Id {
    let source = Source::Own {
        bytes: if payload == 0 { Vec::new() } else { data::bytes(payload) },
        kind: string::get(kind),
    };
    start(this, base_request(base), source, History::Push, OTHER)
}

extern "C" fn load_simulated(this: Id, _: Sel, request: Id, response: Id, payload: Id) -> Id {
    let bytes = if payload == 0 { Vec::new() } else { data::bytes(payload) };
    start(
        this,
        request,
        Source::Simulated { response, bytes },
        History::Push,
        OTHER,
    )
}

extern "C" fn load_simulated_text(this: Id, _: Sel, request: Id, page: Id) -> Id {
    let source = Source::Own {
        bytes: string::get(page).into_bytes(),
        kind: "text/html".to_string(),
    };
    start(this, request, source, History::Push, OTHER)
}

extern "C" fn reload(this: Id, _: Sel) -> Id {
    match history::current_source(this) {
        Some((request, source, scope)) => start_with_scope(this, request, source, History::Replace, RELOAD, scope),
        None => match request_of(this) {
            0 => 0,
            request => {
                let scope = history::current_file_access_root(this);
                start_with_scope(this, request, Source::Request, History::Replace, RELOAD, scope)
            }
        },
    }
}

pub(super) fn start_from_history(
    view: Id,
    request: Id,
    source: Source,
    change: History,
    file_access_root: Option<String>,
) -> Id {
    start_with_scope(view, request, source, change, BACK_FORWARD, file_access_root)
}

/// Stops what the view was loading and begins with `request`; answers with the new `WKNavigation`.
pub(super) fn start(view: Id, request: Id, source: Source, change: History, kind: isize) -> Id {
    start_with_scope(view, request, source, change, kind, None)
}

/// Same as [`start`], with an optional `allowingReadAccessToURL:` path scope for `file://` loads.
pub(super) fn start_with_scope(
    view: Id,
    request: Id,
    source: Source,
    change: History,
    kind: isize,
    file_access_root: Option<String>,
) -> Id {
    if request == 0 {
        return 0;
    }
    if end_current(view) {
        later_failed(view, 0, URL_CANCELLED);
    }
    scheme_tasks::stop_all(view);
    pages::stop(view);
    let number = property_get(view, NEWEST_KEY).unwrap_or(0) + 1;
    property_set(view, NEWEST_KEY, number);
    changing(view, "loading", || property_set(view, LOAD_KEY, number));
    set_progress(view, STARTED);
    let request = runtime::send(request, "copy", &[]);
    let navigation = super::autoreleased("WKNavigation");
    let mut held = vec![Kept::new(&[view, request, navigation])];
    counted::release(request);
    if let Source::Simulated { response, .. } = source {
        held.push(Kept::new(&[response]));
    }
    let load = Load {
        view,
        request,
        navigation,
        source,
        change,
        kind,
        file_access_root,
        number,
        held,
    };
    later(move || {
        if load.is_current() {
            ask_action(load, |load| {
                tell(
                    load.delegate(),
                    "webView:didStartProvisionalNavigation:",
                    &[load.view, load.navigation],
                );
                if load.is_current() {
                    obtain(load);
                }
            });
        }
    });
    navigation
}

// ----- The delegate's questions -----

/// An answer block for a delegate: `decided` runs later on the main thread with the block's words.
fn question(decided: impl FnOnce([usize; 3]) + Send + 'static) -> usize {
    answer_blocks::answer_block(Box::new(move |words| later(move || decided(words))))
}

/// Sends a delegate a question ending in a block, then lets go of the block.
fn ask(delegate: Id, message: &str, arguments: &[usize], block: usize) {
    let mut all = arguments.to_vec();
    all.push(block);
    runtime::send(delegate, message, &all);
    block_release(block as *mut BlockHeader);
}

fn new_action(load: &Load) -> Id {
    let action = super::autoreleased("WKNavigationAction");
    property_set_object(action, "request", load.request);
    property_set(action, "navigationType", load.kind as u64);
    let shown = request_of(load.view);
    let source = values::main_frame(load.view, if shown == 0 { load.request } else { shown });
    property_set_object(action, "sourceFrame", source);
    property_set_object(action, "targetFrame", values::main_frame(load.view, load.request));
    action
}

/// Asks whether the load may go on, then runs `next` with it.
fn ask_action(load: Load, next: impl FnOnce(Load) + Send + 'static) {
    let delegate = load.delegate();
    let with_preferences = "webView:decidePolicyForNavigationAction:preferences:decisionHandler:";
    let plain = "webView:decidePolicyForNavigationAction:decisionHandler:";
    let message = [with_preferences, plain]
        .into_iter()
        .find(|message| delegate != 0 && runtime::responds(delegate, message));
    let Some(message) = message else {
        return next(load);
    };
    let action = new_action(&load);
    let view = load.view;
    let kept = Kept::new(&[action, delegate]);
    let block = question(move |[policy, ..]| {
        let action = kept.0[0];
        if !load.is_current() {
            return;
        }
        match policy {
            CANCEL => {
                end_current(load.view);
            }
            DOWNLOAD => {
                end_current(load.view);
                let download = downloads::from_request(load.view, load.request);
                tell(
                    load.delegate(),
                    "webView:navigationAction:didBecomeDownload:",
                    &[load.view, action, download],
                );
                downloads::begin(download);
            }
            _ => next(load),
        }
    });
    if message == with_preferences {
        let preferences = scripts::page_preferences(view);
        ask(delegate, message, &[view, action, preferences], block);
    } else {
        ask(delegate, message, &[view, action], block);
    }
}

/// Asks what to do with a response, then shows it, drops it or downloads it.
pub(super) fn respond(load: Load, answer: Answer) {
    let shows = show::can_show(&show::mime_of(answer.response));
    let delegate = load.delegate();
    let message = "webView:decidePolicyForNavigationResponse:decisionHandler:";
    if delegate == 0 || !runtime::responds(delegate, message) {
        return if shows {
            commit(load, answer)
        } else {
            fail(load, "WebKitErrorDomain", INTERRUPTED, "Frame load interrupted")
        };
    }
    let object = super::autoreleased("WKNavigationResponse");
    property_set_object(object, "response", answer.response);
    property_set(object, "canShowMIMEType", u64::from(shows));
    let view = load.view;
    let kept = Kept::new(&[object, delegate, answer.response]);
    let block = question(move |[policy, ..]| {
        let object = kept.0[0];
        if !load.is_current() {
            return;
        }
        match policy {
            CANCEL => fail(load, "WebKitErrorDomain", INTERRUPTED, "Frame load interrupted"),
            DOWNLOAD => {
                end_current(load.view);
                let download = downloads::from_answer(load.view, load.request, answer.response, answer.bytes);
                tell(
                    load.delegate(),
                    "webView:navigationResponse:didBecomeDownload:",
                    &[load.view, object, download],
                );
                downloads::begin(download);
            }
            _ => commit(load, answer),
        }
    });
    ask(delegate, message, &[view, object], block);
}

// ----- Showing and failing -----

/// Takes the page as the view's own: history, address, title, scripts and the delegate's news.
fn commit(load: Load, answer: Answer) {
    let view = load.view;
    let url = runtime::send(load.request, "URL", &[]);
    let kind = show::mime_of(answer.response);
    set_progress(view, 0.5);
    changing(view, "URL", || property_set_held(view, "request", load.request));
    property_set_object(view, "shownResponse", answer.response);
    let held = data::make(&answer.bytes);
    property_set_object(view, "shownData", held);
    counted::release(held);
    tell(
        load.delegate(),
        "webView:didCommitNavigation:",
        &[view, load.navigation],
    );
    if !load.is_current() {
        return;
    }
    let content = match &load.source {
        Source::Own { bytes, kind } => Some((bytes.clone(), kind.clone())),
        Source::Simulated { .. } => Some((answer.bytes.clone(), kind.clone())),
        Source::Request => None,
    };
    if pages::takes(&kind) {
        let entry = history::Entry {
            request: load.request,
            title: 0,
            initial_url: url,
            content: content.clone(),
            file_access_root: load.file_access_root.clone(),
        };
        show::clear(view, &String::from_utf8_lossy(&answer.bytes));
        changing(view, "title", || property_set_object(view, "title", super::text("")));
        history::record(view, entry, load.change);
        let given = web_pages::given_from(answer.response, answer.bytes);
        if let Some(load) = pages::show(load, given) {
            fail_shown(load);
        }
        return;
    }
    web_pages::close(view);
    let title = show::content(view, &kind, &answer.bytes);
    let title = string::make(&title);
    changing(view, "title", || property_set_object(view, "title", title));
    history::record(
        view,
        history::Entry {
            request: load.request,
            title,
            initial_url: url,
            content,
            file_access_root: load.file_access_root.clone(),
        },
        load.change,
    );
    counted::release(title);
    scripts::page_shown(view, &kind, &answer.bytes);
    page_came(load);
}

/// Everything of a page is there: the load is done.
pub(super) fn page_came(load: Load) {
    let view = load.view;
    if !load.is_current() {
        return;
    }
    set_progress(view, 1.0);
    end_current(view);
    tell(
        load.delegate(),
        "webView:didFinishNavigation:",
        &[view, load.navigation],
    );
}

/// How much of a page that is on its way has come.
pub(super) fn page_progress(view: Id, share: f64) {
    if share > property_get(view, PROGRESS_KEY).map_or(0.0, f64::from_bits) && share < 1.0 {
        set_progress(view, share);
    }
}

/// A page stopped after the app was told that it is shown.
pub(super) fn page_stopped(load: &Load) {
    if load.is_current() {
        set_progress(load.view, 1.0);
        end_current(load.view);
    }
}

/// The phone's viewer didn't take a page.
fn fail_shown(load: Load) {
    page_stopped(&load);
    let error = super::error("WebKitErrorDomain", INTERRUPTED, "Frame load interrupted");
    tell(
        load.delegate(),
        "webView:didFailNavigation:withError:",
        &[load.view, load.navigation, error],
    );
}

/// Ends a load that could not be shown.
pub(super) fn fail(load: Load, domain: &str, code: isize, text: &str) {
    if !load.is_current() {
        return;
    }
    set_progress(load.view, 1.0);
    end_current(load.view);
    let error = super::error(domain, code, text);
    tell(
        load.delegate(),
        "webView:didFailProvisionalNavigation:withError:",
        &[load.view, load.navigation, error],
    );
}

fn later_failed(view: Id, navigation: Id, code: isize) {
    super::soon(&[view, navigation], move || {
        let error = super::error("NSURLErrorDomain", code, "cancelled");
        tell(
            delegate_of(view),
            "webView:didFailProvisionalNavigation:withError:",
            &[view, navigation, error],
        );
    });
}

extern "C" fn stop_loading(this: Id, _: Sel) {
    scheme_tasks::stop_all(this);
    pages::stop(this);
    if end_current(this) {
        later_failed(this, 0, URL_CANCELLED);
    }
}
