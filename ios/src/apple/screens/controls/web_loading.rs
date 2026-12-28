//! Loading a page into a `UIWebView`, and telling the game how that goes.
//!
//! A page is fetched on a thread of its own: a slow server must not hold the game still. The game
//! hears of everything on its main thread. In the phone app a page shows in Android's web viewer
//! (`super::web_view_pages`); without one, as on the PC, it shows as plain text.
//!
//! Used by `super::web_views`; `WKWebView` loads in `services::web_kit`. Uses `super::{helpers, web_view_pages}`,
//! `crate::apple::media::web` (fetching), `crate::apple::shared` (`object`, `done_blocks`,
//! `counted`, `properties`), `services::extras` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, which load is the current one, fetching and the loads.

use super::helpers::{get_id, later, tell, text_of};
use super::web_view_pages::{self, Change};
use super::web_views::show_page;
use crate::apple::screens::web_pages::{self, Given};
use crate::apple::services::extras;
use crate::apple::services::file_kinds;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_held};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const URL_ERROR_CANCELLED: isize = -999;
const URL_ERROR_RESOURCE_UNAVAILABLE: isize = -1008;
const URL_ERROR_NOT_CONNECTED: isize = -1009;
/// The number of the load a view is busy with (0: none), and of its newest one.
const LOAD_KEY: &str = "pageLoad";
const NEWEST_KEY: &str = "newestPageLoad";

/// Adds the loading methods.
pub(super) fn register() {
    let old = runtime::class_named("UIWebView");
    methods(
        old,
        &[
            ("loadRequest:", load_request as usize),
            ("isLoading", is_loading as usize),
            ("stopLoading", stop_old as usize),
        ],
    );
}

// ----- Which load is the current one -----

/// Makes a new load the current one and answers with its number.
fn begin(view: Id) -> u64 {
    let number = property_get(view, NEWEST_KEY).unwrap_or(0) + 1;
    property_set(view, NEWEST_KEY, number);
    property_set(view, LOAD_KEY, number);
    number
}

fn is_current(view: Id, number: u64) -> bool {
    property_get(view, LOAD_KEY) == Some(number)
}

/// Ends the current load, if there is one.
fn stop(view: Id) -> bool {
    let busy = is_loading(view, 0);
    property_set(view, LOAD_KEY, 0);
    busy
}

extern "C" fn is_loading(this: Id, _: Sel) -> bool {
    property_get(this, LOAD_KEY).unwrap_or(0) != 0
}

// ----- Fetching -----

enum Page {
    There(Given),
    Offline,
    Missing,
}

/// The page `request` asks for. Waits for the server, so never call it on the main thread.
fn fetch(request: Id) -> Page {
    let url = runtime::send(request, "URL", &[]);
    let address = text_of(runtime::send(url, "absoluteString", &[]));
    if url != 0 && runtime::send(url, "isFileURL", &[]) & 0xFF != 0 {
        return match web_pages::file_bytes(url) {
            Some(bytes) => {
                let ending = address.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                let kind = file_kinds::mime_name_of_ending(&ending).unwrap_or("text/html");
                Page::There(Given {
                    is_own: false,
                    ..Given::own(kind, "", bytes)
                })
            }
            None => Page::Missing,
        };
    }
    if !address.starts_with("http:") && !address.starts_with("https:") {
        return Page::Missing;
    }
    let answer = gamebridge_offline::is_global_active()
        .then(|| crate::apple::media::web::fetch_request_object(request))
        .flatten();
    match answer {
        Some((url, answer)) => {
            let (response, bytes) = crate::apple::media::web::build_ns_http_response(url, &answer);
            Page::There(web_pages::given_from(counted::autorelease(response), bytes))
        }
        None => {
            crate::log!("web view: page \"{address}\" can't be fetched; telling the game it failed to load");
            Page::Offline
        }
    }
}

/// The game may let go of a view while its page is still on its way.
struct Kept([Id; 2]);

impl Kept {
    fn new(view: Id, request: Id) -> Self {
        for object in [view, request] {
            runtime::send(object, "retain", &[]);
        }
        Self([view, request])
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        for object in self.0 {
            runtime::send(object, "release", &[]);
        }
    }
}

/// Runs `work` later on the main thread, if load `number` still counts then.
fn later_in(kept: Kept, number: u64, work: impl FnOnce() + Send + 'static) {
    later(move || {
        if is_current(kept.0[0], number) {
            work();
        }
        drop(kept);
    });
}

/// Fetches on another thread, then runs `done` on the main one, if that load still counts.
fn fetch_aside(view: Id, request: Id, number: u64, done: impl FnOnce(Page) + Send + 'static) {
    let kept = Kept::new(view, request);
    done_blocks::run(0, move || {
        let page = fetch(request);
        later_in(kept, number, move || done(page));
    });
}

fn load_error(code: isize) -> Id {
    let text = match code {
        URL_ERROR_CANCELLED => "cancelled",
        URL_ERROR_NOT_CONNECTED => "The Internet connection appears to be offline.",
        _ => "The requested resource is unavailable.",
    };
    counted::autorelease(extras::error("NSURLErrorDomain", code, text))
}

// ----- Loads -----

extern "C" fn load_request(this: Id, _: Sel, request: Id) {
    load(this, request, None, web_view_pages::OTHER, Change::New);
}

/// Asks the game whether the view may go on to `request`.
pub(super) fn asks_to_go_on(view: Id, request: Id, kind: usize) -> bool {
    let question = "webView:shouldStartLoadWithRequest:navigationType:";
    let answer = tell(get_id(view, "delegate"), question, &[view, request, kind]);
    answer.is_none_or(|answer| answer & 0xFF != 0)
}

/// Loads `request`, or shows what the game gave itself for it.
pub(super) fn load(view: Id, request: Id, own: Option<Given>, kind: usize, change: Change) {
    if stop(view) {
        later_failed(view, URL_ERROR_CANCELLED);
    }
    if kind == web_view_pages::OTHER {
        property_set_held(view, "request", request);
    }
    let number = begin(view);
    later_in(Kept::new(view, request), number, move || {
        if !asks_to_go_on(view, request, kind) {
            if is_current(view, number) {
                stop(view);
            }
            return;
        }
        property_set_held(view, "request", request);
        tell(get_id(view, "delegate"), "webViewDidStartLoad:", &[view]);
        match own {
            Some(given) => came(view, request, Page::There(given), change),
            None => fetch_aside(view, request, number, move |page| came(view, request, page, change)),
        }
    });
}

/// A page is here, or the reason why not.
fn came(view: Id, request: Id, page: Page, change: Change) {
    let code = match page {
        Page::There(given) => {
            let text = String::from_utf8_lossy(&given.bytes).into_owned();
            if web_pages::is_available() {
                show_page(view, "");
                if web_view_pages::show(view, request, given, change) {
                    // It has loaded once its viewer says so.
                    return;
                }
            }
            show_page(view, &text);
            return page_came(view);
        }
        Page::Offline => URL_ERROR_NOT_CONNECTED,
        Page::Missing => URL_ERROR_RESOURCE_UNAVAILABLE,
    };
    page_failed(view, code);
}

/// Everything of the page has come in.
pub(super) fn page_came(view: Id) {
    if stop(view) {
        tell(get_id(view, "delegate"), "webViewDidFinishLoad:", &[view]);
    }
}

pub(super) fn page_failed(view: Id, code: isize) {
    if stop(view) {
        failed(view, code);
    }
}

/// The page went to another one by itself.
pub(super) fn page_began(view: Id) {
    begin(view);
    tell(get_id(view, "delegate"), "webViewDidStartLoad:", &[view]);
}

/// Shows content the game itself has, as it does for `loadHTMLString:baseURL:`.
pub(super) fn load_own(view: Id, given: Given, base: Id) {
    if web_pages::is_available() {
        let request = match base {
            0 => 0,
            base => runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[base]),
        };
        return load(view, request, Some(given), web_view_pages::OTHER, Change::New);
    }
    if stop(view) {
        later_failed(view, URL_ERROR_CANCELLED);
    }
    let number = begin(view);
    show_page(view, &String::from_utf8_lossy(&given.bytes));
    later_in(Kept::new(view, 0), number, move || {
        tell(get_id(view, "delegate"), "webViewDidStartLoad:", &[view]);
        if is_current(view, number) {
            page_came(view);
        }
    });
}

fn failed(view: Id, code: isize) {
    let delegate = get_id(view, "delegate");
    tell(delegate, "webView:didFailLoadWithError:", &[view, load_error(code)]);
}

fn later_failed(view: Id, code: isize) {
    let kept = Kept::new(view, 0);
    later(move || failed(kept.0[0], code));
}

extern "C" fn stop_old(this: Id, _: Sel) {
    if stop(this) {
        web_pages::command(this, "stop", &[]);
        later_failed(this, URL_ERROR_CANCELLED);
    }
}
