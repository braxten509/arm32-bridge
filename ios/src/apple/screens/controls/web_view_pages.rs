//! Real pages in a `UIWebView`: the phone's viewer, the list to go back in, and the pages' news.
//!
//! Used by `super::web_loading` (which hands a page over) and `super::web_views` (going back and on,
//! and scripts). Uses `screens::web_pages`, `super::web_alerts` for the boxes scripts put up and
//! `loader::waiting`. Without a viewer nothing here runs, and pages stay text.
//!
//! Main parts, in order: `show`, the list of pages, the news, and running a script at once.

use std::collections::HashMap;
use std::sync::mpsc::channel;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use super::helpers::{get_flag, get_id, text_of};
use super::{web_alerts, web_loading};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::web_pages::{self, Answer, Given, Link, News, Settings};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_held;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::waiting::waiting;

/// `UIWebViewNavigationType`.
const LINK_CLICKED: usize = 0;
pub(super) const BACK_FORWARD: usize = 2;
pub(super) const RELOAD: usize = 3;
pub(super) const OTHER: usize = 5;
/// How long a script may take before the game goes on without its value, as UIKit has it.
const LONGEST_SCRIPT: Duration = Duration::from_secs(10);

static NEWS: News = News {
    finished,
    failed,
    titled: |_, _| {},
    progressed: |_, _| {},
    link,
    went,
    message: |_, _, _| {},
    dialog,
    permission: |_, _, _| {},
    window,
    closed: |_| {},
    ended,
    cookies: cookies_came,
    part: |_, _| None,
    gone,
};

/// A page a view has shown: what was asked for, and the game's own content if it gave some.
#[derive(Clone)]
pub(super) struct Shown {
    pub request: Id,
    pub own: Option<Given>,
}

#[derive(Default)]
struct List {
    pages: Vec<Shown>,
    at: usize,
}

static LISTS: Mutex<Option<HashMap<Id, List>>> = Mutex::new(None);

fn lists() -> MutexGuard<'static, Option<HashMap<Id, List>>> {
    LISTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// What a load does to the list of pages.
#[derive(Clone, Copy)]
pub(super) enum Change {
    New,
    To(usize),
}

fn address_of(request: Id) -> String {
    match request {
        0 => "about:blank".to_string(),
        request => text_of(runtime::send(runtime::send(request, "URL", &[]), "absoluteString", &[])),
    }
}

/// Shows a page in the phone's viewer; `false` when there is none.
pub(super) fn show(view: Id, request: Id, given: Given, change: Change) -> bool {
    let own = given.is_own.then(|| given.clone());
    let storage = runtime::send(
        runtime::class_named("NSHTTPCookieStorage"),
        "sharedHTTPCookieStorage",
        &[],
    );
    let cookies = collections::array_items(runtime::send(storage, "cookies", &[]));
    let media_needs_tap = get_flag(view, "mediaPlaybackRequiresUserAction", true);
    let page = web_pages::Load {
        address: address_of(request),
        given,
        settings: Settings {
            clear: runtime::send(view, "isOpaque", &[]) & 0xFF == 0,
            scripts: true,
            inline_media: get_flag(view, "allowsInlineMediaPlayback", false),
            media_needs_tap_mask: if media_needs_tap { 3 } else { 0 },
            zooms: get_flag(view, "scalesPageToFit", false),
            profile: String::new(),
            cookie_storage: storage,
            schemes: Vec::new(),
            browser_name: super::browser_names::name_of(view),
            allow_file_access_from_file_urls: true,
            allow_universal_access_from_file_urls: true,
        },
        scripts: Vec::new(),
        handlers: Vec::new(),
        extra_worlds: Vec::new(),
        cookies: web_pages::lines_for(&cookies, "", false),
        file_access_root: None,
    };
    let shown = web_pages::load(view, &NEWS, page);
    if shown {
        keep(view, Shown { request, own }, change);
    }
    shown
}

// ----- The list of pages -----

fn keep(view: Id, page: Shown, change: Change) {
    if page.request != 0 {
        counted::retain(page.request);
    }
    let mut gone = Vec::new();
    {
        let mut lists = lists();
        let list = lists.get_or_insert_with(HashMap::new).entry(view).or_default();
        match change {
            _ if list.pages.is_empty() => list.pages.push(page),
            Change::New => {
                gone = list.pages.split_off(list.at + 1);
                list.pages.push(page);
                list.at += 1;
            }
            Change::To(place) => {
                list.at = place.min(list.pages.len() - 1);
                gone.push(std::mem::replace(&mut list.pages[list.at], page));
            }
        }
    }
    let_go(gone);
}

fn let_go(pages: Vec<Shown>) {
    for page in pages.iter().filter(|page| page.request != 0) {
        counted::release(page.request);
    }
}

/// The page `steps` from the one shown, and its place in the list.
pub(super) fn neighbor(view: Id, steps: isize) -> Option<(Shown, usize)> {
    let lists = lists();
    let list = lists.as_ref()?.get(&view)?;
    let place = list.at.checked_add_signed(steps)?;
    list.pages.get(place).map(|page| (page.clone(), place))
}

fn gone(view: Id) {
    let list = lists().as_mut().and_then(|lists| lists.remove(&view));
    let_go(list.unwrap_or_default().pages);
}

// ----- News -----

fn finished(view: Id) {
    web_loading::page_came(view);
}

fn failed(view: Id, code: isize, _text: &str) {
    web_loading::page_failed(view, code);
}

fn request_for(address: &str) -> Id {
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::hand_out(address)],
    );
    match url {
        0 => 0,
        url => runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[url]),
    }
}

fn link(view: Id, link: Link) {
    let request = request_for(&link.address);
    if request == 0 {
        return;
    }
    let kind = if link.by_tap { LINK_CLICKED } else { OTHER };
    if link.main_frame {
        web_loading::load(view, request, None, kind, Change::New);
    } else {
        let allowed = web_loading::asks_to_go_on(view, request, kind);
        if let Some(answer) = link.answer {
            answer.give(if allowed { "1" } else { "0" }.to_string());
        }
    }
}

/// `UIWebView` has no second window: what asks for one opens in the view itself.
fn window(view: Id, address: &str) {
    let request = request_for(address);
    if request != 0 {
        web_loading::load(view, request, None, LINK_CLICKED, Change::New);
    }
}

/// The page went somewhere by itself: to a place within it, or through its own history.
fn went(view: Id, address: &str, within: bool) {
    let request = request_for(address);
    if request == 0 {
        return;
    }
    property_set_held(view, "request", request);
    let is_at = |steps: isize| neighbor(view, steps).filter(|(page, _)| address_of(page.request) == address);
    if is_at(0).is_none() {
        let known = is_at(-1).or_else(|| is_at(1));
        let (page, change) = match known {
            Some((page, place)) => (page, Change::To(place)),
            None => (Shown { request, own: None }, Change::New),
        };
        keep(view, page, change);
    }
    if !within {
        web_loading::page_began(view);
    }
}

fn dialog(view: Id, kind: &str, texts: String, answer: Answer) {
    let title = text_of(runtime::send(
        runtime::send(get_id(view, "request"), "URL", &[]),
        "host",
        &[],
    ));
    web_alerts::ask(kind, &title, &texts, answer);
}

fn ended(view: Id) {
    /// `NSURLErrorNetworkConnectionLost`.
    const LOST: isize = -1005;
    web_loading::page_failed(view, LOST);
}

fn cookies_came(_view: Id, address: &str, lines: &[&str]) {
    let storage = runtime::send(
        runtime::class_named("NSHTTPCookieStorage"),
        "sharedHTTPCookieStorage",
        &[],
    );
    for cookie in web_pages::cookies_from("", address, lines) {
        runtime::send(storage, "setCookie:", &[cookie]);
    }
}

// ----- Scripts -----

/// Runs a script in the page and waits for the text of its value, as the game's call does.
pub(super) fn script_text(view: Id, script: &str) -> String {
    let (sender, answer) = channel();
    let wrapped = format!(
        "(function () {{ try {{ var v = (0, eval)({}); return v === undefined || v === null ? '' : String(v); }} \
         catch (e) {{ return ''; }} }})()",
        web_pages::quoted(script)
    );
    let page_world = super::web_kit_scripts::world_of_pages();
    web_pages::run(view, page_world, &wrapped, move |json| {
        let _ = sender.send(json);
    });
    let told = waiting(|| answer.recv_timeout(LONGEST_SCRIPT)).unwrap_or_default();
    // The viewer writes the text as JSON.
    let held = crate::apple::core_data::data::make(told.as_bytes());
    const ANY_VALUE: usize = 4;
    let value = runtime::send(
        runtime::class_named("NSJSONSerialization"),
        "JSONObjectWithData:options:error:",
        &[held, ANY_VALUE, 0],
    );
    counted::release(held);
    if value != 0 && string::is_string(value) {
        string::get(value)
    } else {
        String::new()
    }
}
