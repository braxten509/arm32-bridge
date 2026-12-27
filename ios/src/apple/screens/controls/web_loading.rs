//! Loading a page into a `UIWebView` or `WKWebView`, and telling the game how that goes.
//!
//! A page is fetched on a thread of its own: a slow server must not hold the game still. The game
//! hears of everything on its main thread. No web engine runs here, so a page shows as plain text.
//!
//! Used by `super::web_views` and `super::web_kit_calls`. Uses `super::helpers`,
//! `crate::apple::media::web` (fetching), `crate::apple::shared` (`object`, `done_blocks`,
//! `counted`, `properties`), `services::extras` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, which load is the current one, fetching, `UIWebView`'s
//! loads, and `WKWebView`'s.

use super::helpers::{get_id, later, tell, text_of};
use super::web_views::show_page;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::object::{changing, define_class, methods, tells_itself};
use crate::apple::shared::properties::{property_get, property_set, property_set_held, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const NAVIGATION_TYPE_OTHER: usize = 5;
const URL_ERROR_CANCELLED: isize = -999;
const URL_ERROR_RESOURCE_UNAVAILABLE: isize = -1008;
const URL_ERROR_NOT_CONNECTED: isize = -1009;
/// The number of the load a view is busy with (0: none), and of its newest one.
const LOAD_KEY: &str = "pageLoad";
const NEWEST_KEY: &str = "newestPageLoad";
const NAVIGATION_KEY: &str = "pageNavigation";
const PROGRESS_KEY: &str = "loadProgress";
/// WebKit's bar starts here as soon as a load does.
const STARTED: f64 = 0.1;

/// Adds the loading methods to both classes.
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
    let new = runtime::class_named("WKWebView");
    define_class("WKNavigation", "NSObject", 8);
    tells_itself(new, &["URL", "loading", "estimatedProgress"]);
    methods(
        new,
        &[
            ("loadRequest:", load_navigation as usize),
            ("isLoading", is_loading as usize),
            ("stopLoading", stop_new as usize),
            ("URL", address as usize),
            ("estimatedProgress", progress as usize),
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
    Text(String),
    Offline,
    Missing,
}

/// The page `request` asks for. Waits for the server, so never call it on the main thread.
fn fetch(request: Id) -> Page {
    let url = runtime::send(request, "URL", &[]);
    let address = text_of(runtime::send(url, "absoluteString", &[]));
    if url != 0 && runtime::send(url, "isFileURL", &[]) & 0xFF != 0 {
        let path = text_of(runtime::send(url, "path", &[]));
        return match std::fs::read(path) {
            Ok(bytes) => Page::Text(String::from_utf8_lossy(&bytes).into_owned()),
            Err(_) => Page::Missing,
        };
    }
    if !address.starts_with("http:") && !address.starts_with("https:") {
        return Page::Missing;
    }
    let answer = gamebridge_offline::is_global_active()
        .then(|| crate::apple::media::web::fetch_request_object(request))
        .flatten();
    match answer {
        Some((_, response)) => Page::Text(String::from_utf8_lossy(&response.unpacked_body()).into_owned()),
        None => {
            crate::log!("web view: page \"{address}\" can't be fetched; telling the game it failed to load");
            Page::Offline
        }
    }
}

/// The game may let go of a view while its page is still on its way.
struct Kept([Id; 3]);

impl Kept {
    fn new(view: Id, request: Id, navigation: Id) -> Self {
        for object in [view, request, navigation] {
            runtime::send(object, "retain", &[]);
        }
        Self([view, request, navigation])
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
fn fetch_aside(view: Id, request: Id, navigation: Id, number: u64, done: impl FnOnce(Page) + Send + 'static) {
    let kept = Kept::new(view, request, navigation);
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

// ----- `UIWebView` -----

extern "C" fn load_request(this: Id, _: Sel, request: Id) {
    property_set_held(this, "request", request);
    if stop(this) {
        later_failed(this, URL_ERROR_CANCELLED);
    }
    let number = begin(this);
    later_in(Kept::new(this, request, 0), number, move || {
        let delegate = get_id(this, "delegate");
        let question = "webView:shouldStartLoadWithRequest:navigationType:";
        let answer = tell(delegate, question, &[this, request, NAVIGATION_TYPE_OTHER]);
        if answer.is_some_and(|answer| answer & 0xFF == 0) {
            if is_current(this, number) {
                stop(this);
            }
            return;
        }
        tell(delegate, "webViewDidStartLoad:", &[this]);
        fetch_aside(this, request, 0, number, move |page| {
            stop(this);
            let code = match page {
                Page::Text(text) => {
                    show_page(this, &text);
                    tell(get_id(this, "delegate"), "webViewDidFinishLoad:", &[this]);
                    return;
                }
                Page::Offline => URL_ERROR_NOT_CONNECTED,
                Page::Missing => URL_ERROR_RESOURCE_UNAVAILABLE,
            };
            failed(this, code);
        });
    });
}

/// Shows text the game itself has, as it does for `loadHTMLString:baseURL:`.
pub(super) fn load_text(view: Id, text: &str) {
    if stop(view) {
        later_failed(view, URL_ERROR_CANCELLED);
    }
    let number = begin(view);
    show_page(view, text);
    later_in(Kept::new(view, 0, 0), number, move || {
        tell(get_id(view, "delegate"), "webViewDidStartLoad:", &[view]);
        if is_current(view, number) {
            stop(view);
            tell(get_id(view, "delegate"), "webViewDidFinishLoad:", &[view]);
        }
    });
}

fn failed(view: Id, code: isize) {
    let delegate = get_id(view, "delegate");
    tell(delegate, "webView:didFailLoadWithError:", &[view, load_error(code)]);
}

fn later_failed(view: Id, code: isize) {
    let kept = Kept::new(view, 0, 0);
    later(move || failed(kept.0[0], code));
}

extern "C" fn stop_old(this: Id, _: Sel) {
    if stop(this) {
        later_failed(this, URL_ERROR_CANCELLED);
    }
}

// ----- `WKWebView` -----

fn set_progress(view: Id, share: f64) {
    changing(view, "estimatedProgress", || {
        property_set(view, PROGRESS_KEY, share.to_bits())
    });
}

extern "C" fn progress(this: Id, _: Sel) -> f64 {
    property_get(this, PROGRESS_KEY).map_or(0.0, f64::from_bits)
}

extern "C" fn address(this: Id, _: Sel) -> Id {
    match get_id(this, "request") {
        0 => 0,
        request => runtime::send(request, "URL", &[]),
    }
}

fn make_navigation() -> Id {
    let class = runtime::class_named("WKNavigation");
    runtime::send(runtime::send(class, "alloc", &[]), "init", &[])
}

extern "C" fn load_navigation(this: Id, _: Sel, request: Id) -> Id {
    let (number, navigation) = start_navigation(this, request);
    later_in(Kept::new(this, request, navigation), number, move || {
        tell_navigation(this, "webView:didStartProvisionalNavigation:", navigation);
        fetch_aside(this, request, navigation, number, move |page| {
            let code = match page {
                Page::Text(text) => return finish_navigation(this, &text, navigation),
                Page::Offline => URL_ERROR_NOT_CONNECTED,
                Page::Missing => URL_ERROR_RESOURCE_UNAVAILABLE,
            };
            set_progress(this, 1.0);
            changing(this, "loading", || stop(this));
            property_set_object(this, NAVIGATION_KEY, 0);
            navigation_failed(this, navigation, code);
        });
    });
    counted::autorelease(navigation)
}

/// Shows a page the game has itself; `base` is the address it is said to come from.
pub(super) fn load_own(view: Id, text: String, base: Id) -> Id {
    let base = match base {
        0 => runtime::send(
            runtime::class_named("NSURL"),
            "URLWithString:",
            &[string::make("about:blank")],
        ),
        base => base,
    };
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[base]);
    let (number, navigation) = start_navigation(view, request);
    later_in(Kept::new(view, 0, navigation), number, move || {
        tell_navigation(view, "webView:didStartProvisionalNavigation:", navigation);
        if is_current(view, number) {
            finish_navigation(view, &text, navigation);
        }
    });
    counted::autorelease(navigation)
}

fn start_navigation(view: Id, request: Id) -> (u64, Id) {
    stop_new(view, 0);
    let navigation = make_navigation();
    set_progress(view, STARTED);
    changing(view, "URL", || property_set_held(view, "request", request));
    property_set_object(view, NAVIGATION_KEY, navigation);
    let number = changing(view, "loading", || begin(view));
    (number, navigation)
}

fn finish_navigation(view: Id, text: &str, navigation: Id) {
    tell_navigation(view, "webView:didCommitNavigation:", navigation);
    show_page(view, text);
    set_progress(view, 1.0);
    changing(view, "loading", || stop(view));
    property_set_object(view, NAVIGATION_KEY, 0);
    changing(view, "title", || {
        property_set_object(view, "title", string::make(title_of(text)))
    });
    tell_navigation(view, "webView:didFinishNavigation:", navigation);
}

/// What stands between a page's title marks, or nothing.
fn title_of(page: &str) -> &str {
    let lower = page.to_ascii_lowercase();
    let start = lower
        .find("<title")
        .and_then(|mark| Some(mark + lower[mark..].find('>')? + 1));
    let end = lower.find("</title>");
    match (start, end) {
        (Some(start), Some(end)) if start <= end => page[start..end].trim(),
        _ => "",
    }
}

fn tell_navigation(view: Id, message: &str, navigation: Id) {
    tell(get_id(view, "delegate"), message, &[view, navigation]);
}

fn navigation_failed(view: Id, navigation: Id, code: isize) {
    let message = "webView:didFailProvisionalNavigation:withError:";
    tell(get_id(view, "delegate"), message, &[view, navigation, load_error(code)]);
}

extern "C" fn stop_new(this: Id, _: Sel) {
    if is_loading(this, 0) {
        let navigation = get_id(this, NAVIGATION_KEY);
        let kept = Kept::new(this, 0, navigation);
        changing(this, "loading", || stop(this));
        property_set_object(this, NAVIGATION_KEY, 0);
        later(move || navigation_failed(kept.0[0], kept.0[2], URL_ERROR_CANCELLED));
    }
}
