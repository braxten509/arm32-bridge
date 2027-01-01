//! Real web pages: the phone's own web viewer behind a `WKWebView` or `UIWebView`.
//!
//! Used by `screens::controls::web_loading` and `services::web_kit` (what a page is and what its news
//! mean), `screens::pickers` (where the page is drawn) and `loader::android_web` (the phone app).
//! On the PC there is no viewer: `is_available` says no and pages stay text.
//!
//! Main parts, in order: `PageScreen` and `News`, open pages and lifecycle, `load`, profile deletion,
//! running scripts and media control, and incoming events (`told`).

pub mod bodies;
mod cookies;
mod files;
mod requests;
pub mod rewriting;
pub mod schemes;
mod setup;
pub mod streams;
mod touches;
#[cfg(feature = "own_tests")]
mod web_pages_tests;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::render::pieces::{self, Piece};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::later;
use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id};

pub use cookies::{cookies_from, forget_profile, lines_for};
pub use files::{file_bytes, file_bytes_within, path_is_allowed_within};
pub use requests::{bytes_of, given_from, head_from, open_request, Given, Part, Reply};
pub use setup::{names_changed, quoted};
pub(in crate::apple::screens) use touches::{register_touches, scroll_view};

/// What the phone app does for page `token`: a command and its words. Says whether it was taken.
pub struct PageScreen {
    pub ask: fn(token: u64, command: &str, words: &[&str]) -> bool,
}

static SCREEN: OnceLock<PageScreen> = OnceLock::new();

/// Gives web views a real viewer. Only the first one counts.
pub fn set_page_screen(screen: PageScreen) {
    let _ = SCREEN.set(screen);
}

/// Whether pages can be shown as they are.
pub fn is_available() -> bool {
    SCREEN.get().is_some()
}

/// A link, form or script that wants the view or one of its frames to go somewhere.
pub struct Link {
    pub address: String,
    pub by_tap: bool,
    /// Whether the whole page is to go, not just a frame in it.
    pub main_frame: bool,
    /// Verified identifier of the frame inside Android's WebView, or empty if uncertain.
    pub frame_key: String,
    /// Present for subframe navigations: give `"0"` to cancel/empty when known, `"1"` to allow.
    pub answer: Option<Answer>,
}

/// A script message posted from a page frame in a specific content world.
pub struct FrameMessage {
    pub world: Id,
    pub is_main_frame: bool,
    pub frame_key: String,
    pub origin: String,
    /// Origin-verified document URL reported by Android.
    pub url: String,
    pub json: String,
}

/// A camera or microphone permission request from a web page, with real frame info when known.
pub struct PermissionRequest {
    pub origin: String,
    pub capture_type: u64,
    pub is_main_frame: Option<bool>,
    pub frame_key: String,
    pub frame_url: String,
}

/// Per-page request routing context read on loader threads.
#[derive(Default)]
pub(super) struct PageContext {
    pub schemes: Vec<String>,
    pub file_access_root: Option<String>,
    pub cookie_storage: Id,
    pub page_origin: String,
}

/// What a kind of web view does with the news of its pages, always on the main thread.
pub struct News {
    /// The page and everything in it has loaded.
    pub finished: fn(Id),
    /// It could not be shown: an `NSURLError` code and a text.
    pub failed: fn(Id, isize, &str),
    pub titled: fn(Id, &str),
    pub progressed: fn(Id, f64),
    pub link: fn(Id, Link),
    /// The page went to an address by itself; whether that is a place within the same page.
    pub went: fn(Id, &str, bool),
    /// A script posted a message from a frame and world.
    pub message: fn(Id, FrameMessage, Answer),
    /// A script asks a question ("alert", "confirm" or "prompt") with its texts as a JSON list.
    pub dialog: fn(Id, &str, String, Answer),
    /// A page requests camera/microphone capture, with frame metadata when known.
    pub permission: fn(Id, PermissionRequest, Answer),
    /// A script or link wants a new window.
    pub window: fn(Id, &str),
    pub closed: fn(Id),
    /// Android ended the page's process.
    pub ended: fn(Id),
    /// The cookies the page has now for an address, each as a `Set-Cookie` line.
    pub cookies: fn(Id, &str, &[&str]),
    /// Part of a page asked for on one of the viewer's threads; nothing lets the phone load it.
    pub part: fn(Id, &Part) -> Option<Reply>,
    /// The view itself is gone.
    pub gone: fn(Id),
}

/// An answer owed to a page's script; when it is dropped the script hears "nothing".
pub struct Answer(Option<Box<dyn FnOnce(Option<String>) + Send>>);

impl Answer {
    pub fn new(tell: impl FnOnce(Option<String>) + Send + 'static) -> Self {
        Self(Some(Box::new(tell)))
    }

    pub fn give(mut self, text: String) {
        if let Some(tell) = self.0.take() {
            tell(Some(text));
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        if let Some(tell) = self.0.take() {
            tell(None);
        }
    }
}

type Outcome = Box<dyn FnOnce(String) + Send>;
type ProfileDeleteCallback = Box<dyn FnOnce(Result<(), String>) + Send>;

struct Page {
    view: Id,
    /// The same view as a weak reference, for news that comes while it may be ending.
    weak: Box<Id>,
    news: &'static News,
    /// The page's own bytes, until the viewer has taken them.
    main: Option<(Given, Option<String>)>,
    /// The number of the newest load; news of an older one no longer counts.
    loads: u64,
    /// The content worlds in use; the first is the page's own.
    worlds: Vec<Id>,
    /// Worlds already registered on Android with `start.js` and `addWebMessageListener`.
    prepared_worlds: HashSet<Id>,
    /// Custom schemes registered on this view's configuration.
    schemes: Vec<String>,
    /// Optional `allowingReadAccessToURL:` path scope for `file://` loads.
    file_access_root: Option<String>,
    /// Profile name used on Android (`""` for default).
    profile: String,
    /// Retained `NSHTTPCookieStorage` belonging to this page's `WKWebsiteDataStore`.
    cookie_storage: Id,
    /// Current main-document origin (`scheme://host[:port]`) for fetch `same-origin` checks.
    page_origin: String,
    outcomes: HashMap<u64, Outcome>,
    next: u64,
}

impl Page {
    /// The page's own content for its address, if the viewer is to have it.
    fn take_main(&mut self, address: &str) -> Option<Given> {
        let (given, asked) = self.main.as_mut()?;
        if asked.as_ref().is_some_and(|asked| asked != address) {
            return None;
        }
        if given.is_own {
            *asked = Some(address.to_string());
            return Some(given.clone());
        }
        self.main.take().map(|(given, _)| given)
    }
}

const TOKEN: &str = "webPageToken";
const HOLDER: &str = "webPageHolder";
const DETACHED: &str = "webPageDetached";
/// What a script comes to when its page is gone first.
const GONE: &str = r#"{"e":"The page is gone"}"#;
/// A place in the list of pictures that is a page: this and its number.
const PAGE_PATH: &str = "web:";

/// How many pages are open, so that drawing other views costs nothing.
static OPEN: AtomicUsize = AtomicUsize::new(0);
static PAGES: Mutex<Option<HashMap<u64, Page>>> = Mutex::new(None);
static NEXT_PROFILE_DELETE: AtomicU64 = AtomicU64::new(1);
static PROFILE_DELETES: Mutex<Option<HashMap<u64, ProfileDeleteCallback>>> = Mutex::new(None);

fn pages() -> MutexGuard<'static, Option<HashMap<u64, Page>>> {
    PAGES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_page<Told>(token: u64, look: impl FnOnce(&mut Page) -> Told) -> Option<Told> {
    pages().as_mut().and_then(|pages| pages.get_mut(&token)).map(look)
}

/// The own schemes, file-access scope, cookie storage, and origin of page `token`.
pub(super) fn page_context(token: u64) -> PageContext {
    with_page(token, |page| PageContext {
        schemes: page.schemes.clone(),
        file_access_root: page.file_access_root.clone(),
        cookie_storage: page.cookie_storage,
        page_origin: page.page_origin.clone(),
    })
    .unwrap_or_default()
}

/// The view of a page, held until the caller releases it, and what it does with news.
fn held_view(token: u64) -> Option<(Id, &'static News)> {
    let (view, news) = with_page(token, |page| (counted::load_weak_retained(&*page.weak), page.news))?;
    (view != 0).then_some((view, news))
}

fn ask(token: u64, command: &str, words: &[&str]) -> bool {
    SCREEN.get().is_some_and(|screen| (screen.ask)(token, command, words))
}

/// The number of the page a view shows, or 0.
fn token_of(view: Id) -> u64 {
    property_get(view, TOKEN).unwrap_or(0)
}

/// Whether the view shows a real page now.
pub fn is_open(view: Id) -> bool {
    token_of(view) != 0
}

/// The Android profile name of an open view, or `""` for the default profile.
pub fn profile_of(view: Id) -> String {
    let token = token_of(view);
    with_page(token, |page| page.profile.clone()).unwrap_or_default()
}

/// The views that show a page now.
pub fn open_views() -> Vec<Id> {
    pages()
        .as_ref()
        .map_or(Vec::new(), |pages| pages.values().map(|page| page.view).collect())
}

/// Tells Android to delete a WebView profile once its `WKWebsiteDataStore` is gone.
pub fn delete_profile(profile: &str) {
    if profile.is_empty() {
        return;
    }
    cookies::forget_profile(profile);
    ask(0, "deleteProfile", &[profile, "0"]);
}

/// Asks Android to delete a WebView profile and delivers the true deletion result to `done`.
pub fn delete_profile_with_result(profile: &str, done: impl FnOnce(Result<(), String>) + Send + 'static) {
    if profile.is_empty() {
        return done(Ok(()));
    }
    cookies::forget_profile(profile);
    if !is_available() {
        return done(Ok(()));
    }
    let callback_id = NEXT_PROFILE_DELETE.fetch_add(1, Ordering::Relaxed);
    PROFILE_DELETES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(callback_id, Box::new(done));
    let id_text = callback_id.to_string();
    if !ask(0, "deleteProfile", &[profile, &id_text]) {
        if let Some(callback) = PROFILE_DELETES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&callback_id))
        {
            callback(Ok(()));
        }
    }
}

/// Has the viewer take a picture of the page as it is; `done` runs on the main thread.
pub fn take_picture(view: Id, done: impl FnOnce() + Send + 'static) {
    let token = token_of(view);
    counted::retain(view);
    let keep = move |file: String| {
        later(move || {
            let picture = runtime::send(
                runtime::class_named("UIImage"),
                "imageWithContentsOfFile:",
                &[string::hand_out(&file)],
            );
            pieces::keep_picture(&format!("{PAGE_PATH}{token}"), picture);
            let _ = std::fs::remove_file(&file);
            done();
            counted::release(view);
        });
    };
    let Some(number) = owe(token, Box::new(keep)) else {
        return;
    };
    let file = format!("{}/tmp/web-page-{token}-{number}.png", bundle::home());
    if !ask(token, "picture", &[&number.to_string(), &file]) {
        settle(token, number, file);
    }
}

/// The page as a piece of the picture on the screen.
pub(in crate::apple::screens) fn piece(view: Id) -> Option<Piece> {
    if OPEN.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let token = token_of(view);
    if token == 0 {
        return None;
    }
    let size: Size = super::views::state::view_frame(view, 0).size;
    let place = Rect::new(0.0, 0.0, size.width, size.height);
    Some(Piece::File(format!("{PAGE_PATH}{token}"), place))
}

/// Ends the page of a view that is gone or detached, closing every active stream and waking waiters.
fn end(holder: Id) {
    let token = property_get(holder, TOKEN).unwrap_or(0);
    let detached = property_get(holder, DETACHED).unwrap_or(0) != 0;
    let page = pages().as_mut().and_then(|pages| pages.remove(&token));
    streams::page_closed(token);
    bodies::clear_bodies(token);
    ask(token, "close", &[]);
    if let Some(mut page) = page {
        counted::store_weak(&mut *page.weak, 0);
        if page.cookie_storage != 0 {
            counted::release(page.cookie_storage);
        }
        OPEN.fetch_sub(1, Ordering::Relaxed);
        pieces::keep_picture(&format!("{PAGE_PATH}{token}"), 0);
        for (_, done) in page.outcomes {
            done(GONE.to_string());
        }
        if !detached {
            (page.news.gone)(page.view);
        }
    }
    runtime::object_finished(holder);
}

/// Takes the page away, so that the view draws by itself again.
pub fn close(view: Id) {
    if is_open(view) {
        property_set(view, TOKEN, 0);
        property_set_object(view, HOLDER, 0);
        touches::page_changed(view);
        runtime::send(view, "setNeedsDisplay", &[]);
    }
}

/// Detaches a dead Android viewer without firing `news.gone`, so `reload` still has its history.
fn detach(view: Id) {
    if let Some(holder) = property_get(view, HOLDER).filter(|&holder| holder != 0) {
        property_set(holder as Id, DETACHED, 1);
    }
    close(view);
}

/// How a page is shown.
pub struct Settings {
    pub clear: bool,
    pub scripts: bool,
    pub inline_media: bool,
    /// Bitmask of `WKAudiovisualMediaTypes`: 0 none, 1 audio, 2 video, 3 both.
    pub media_needs_tap_mask: u64,
    pub zooms: bool,
    /// Android WebView profile name (`""` for default).
    pub profile: String,
    /// Isolated `NSHTTPCookieStorage` belonging to this view's data store.
    pub cookie_storage: Id,
    pub browser_name: String,
    /// The schemes the app answers for itself.
    pub schemes: Vec<String>,
    pub allow_file_access_from_file_urls: bool,
    pub allow_universal_access_from_file_urls: bool,
}

/// A script of the app's own for each page.
pub struct OwnScript {
    pub world: Id,
    pub source: String,
    pub at_end: bool,
    pub main_only: bool,
}

/// What `load` shows.
pub struct Load {
    pub address: String,
    pub given: Given,
    pub settings: Settings,
    pub scripts: Vec<OwnScript>,
    /// Each world with names its scripts can post to; the page's own world is first.
    pub handlers: Vec<(Id, Vec<String>)>,
    /// Additional content worlds (such as `defaultClientWorld` and named worlds) to prepare.
    pub extra_worlds: Vec<Id>,
    /// The cookies of the view's store, as `lines_for` writes them.
    pub cookies: Vec<(String, String)>,
    /// Optional `allowingReadAccessToURL:` path scope for `file://` loads.
    pub file_access_root: Option<String>,
}

/// Shows a page in the phone's viewer; `false` when there is none.
pub fn load(view: Id, news: &'static News, load: Load) -> bool {
    if !is_available() {
        return false;
    }
    let token = open(view, news);
    if token == 0 {
        return false;
    }
    setup::set_up(token, &load);
    touches::page_changed(view);
    let number = with_page(token, |page| {
        page.loads += 1;
        page.loads
    });
    let number = number.unwrap_or(0).to_string();
    let virtual_address = schemes::to_virtual(&load.address, &load.settings.schemes);
    let is_virtual = schemes::is_virtual(&virtual_address);
    let text = load.given.is_own && !load.address.contains("://");
    let shown = if text {
        let mut page = load.given.text();
        if is_virtual && !load.settings.schemes.is_empty() {
            page = rewriting::rewrite_html(&page, &load.settings.schemes, true);
        }
        ask(token, "show", &[&number, &virtual_address, &load.given.kind, &page])
    } else {
        with_page(token, |page| page.main = Some((load.given, None)));
        ask(token, "load", &[&number, &virtual_address])
    };
    if !shown {
        close(view);
    }
    shown
}

/// The number of the view's page, a new one when it has none.
fn open(view: Id, news: &'static News) -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let known = token_of(view);
    if known != 0 {
        return known;
    }
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let class = define_class("GameBridgeWebPage", "NSObject", 8);
    let holder = runtime::send(runtime::send(class, "alloc", &[]), "init", &[]);
    counted::track(holder, end);
    property_set(holder, TOKEN, token);
    let mut weak: Box<Id> = Box::new(0);
    counted::store_weak(&mut *weak, view);
    let page = Page {
        view,
        weak,
        news,
        main: None,
        loads: 0,
        worlds: Vec::new(),
        prepared_worlds: HashSet::new(),
        schemes: Vec::new(),
        file_access_root: None,
        profile: String::new(),
        cookie_storage: 0,
        page_origin: String::new(),
        outcomes: HashMap::new(),
        next: 0,
    };
    pages().get_or_insert_with(HashMap::new).insert(token, page);
    streams::page_opened(token);
    bodies::page_opened(token);
    OPEN.fetch_add(1, Ordering::Relaxed);
    property_set(view, TOKEN, token);
    property_set_object(view, HOLDER, holder);
    counted::release(holder);
    runtime::send(view, "setNeedsDisplay", &[]);
    token
}

fn flag(on: bool) -> &'static str {
    if on {
        "1"
    } else {
        "0"
    }
}

// ----- Running scripts and media control -----

/// Runs a script in the page's main frame; `done` gets its JSON value on any thread.
pub fn run(view: Id, world: Id, script: &str, done: impl FnOnce(String) + Send + 'static) {
    run_in_frame(view, world, "main", script, done);
}

/// Runs a script in a specific frame (`"main"` or `"f:..."`) and content world.
pub fn run_in_frame(view: Id, world: Id, frame_key: &str, script: &str, done: impl FnOnce(String) + Send + 'static) {
    start_script(view, world, frame_key, |_| (script.to_string(), true), done);
}

/// Runs a script that answers later via `gamebridgeHost.postMessage("result" + ...)` in the main frame.
pub fn run_until_told(
    view: Id,
    world: Id,
    script: impl FnOnce(u64) -> String,
    done: impl FnOnce(String) + Send + 'static,
) {
    run_until_told_in_frame(view, world, "main", script, done);
}

/// Runs an async script in a specific frame and content world.
pub fn run_until_told_in_frame(
    view: Id,
    world: Id,
    frame_key: &str,
    script: impl FnOnce(u64) -> String,
    done: impl FnOnce(String) + Send + 'static,
) {
    let marked = |number| format!("{}\n;window.gamebridgePage || \"none\"", script(number));
    start_script(view, world, frame_key, |number| (marked(number), false), done);
}

fn start_script(
    view: Id,
    world: Id,
    frame_key: &str,
    script: impl FnOnce(u64) -> (String, bool),
    done: impl FnOnce(String) + Send + 'static,
) {
    let token = token_of(view);
    let Some(number) = owe(token, Box::new(done)) else {
        return;
    };
    let (script, answers) = script(number);
    let later = flag(!answers).to_string();
    let world_label = setup::ensure_world(token, world);
    let frame = if frame_key.is_empty() { "main" } else { frame_key };
    let number_text = number.to_string();
    let words = [
        number_text.as_str(),
        world_label.as_str(),
        frame,
        script.as_str(),
        later.as_str(),
    ];
    if !ask(token, "run", &words) {
        settle(token, number, GONE.to_string());
    }
}

/// Runs a media control action (`pause`, `suspend`, `resume`, `close`, `state`) in every frame.
pub fn media_control(view: Id, action: &str, done: impl FnOnce(String) + Send + 'static) {
    let token = token_of(view);
    let Some(number) = owe(token, Box::new(done)) else {
        return;
    };
    let number_text = number.to_string();
    if !ask(token, "media", &[action, &number_text]) {
        settle(token, number, "0".to_string());
    }
}

/// The number an answer from the viewer will come under; without a page `done` hears so at once.
fn owe(token: u64, done: Outcome) -> Option<u64> {
    let mut done = Some(done);
    let number = with_page(token, |page| {
        page.next += 1;
        page.outcomes.extend(done.take().map(|done| (page.next, done)));
        page.next
    });
    done.into_iter().for_each(|done| done(GONE.to_string()));
    number
}

/// Hands an answer to whoever waits for `number`.
fn settle(token: u64, number: u64, answer: String) {
    let done = with_page(token, |page| page.outcomes.remove(&number)).flatten();
    if let Some(done) = done {
        done(answer);
    }
}

/// A simple command for the view's page, such as "stop".
pub fn command(view: Id, name: &str, words: &[&str]) -> bool {
    let token = token_of(view);
    token != 0 && ask(token, name, words)
}

// ----- What the app tells -----

/// News of page `token` from the phone app, on any of its threads.
pub fn told(token: u64, kind: &str, words: Vec<String>) {
    if kind == "result" {
        let mut words = words.into_iter();
        let number = words.next().and_then(|number| number.parse().ok()).unwrap_or(0u64);
        return settle(token, number, words.next().unwrap_or_default());
    }
    if kind == "profileDeleted" {
        let callback_id = words.first().and_then(|text| text.parse::<u64>().ok()).unwrap_or(0);
        let ok = words.get(1).map(String::as_str) == Some("1");
        let reason = words.get(2).cloned().unwrap_or_default();
        if let Some(callback) = PROFILE_DELETES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&callback_id))
        {
            later(move || {
                callback(if ok { Ok(()) } else { Err(reason) });
            });
        }
        return;
    }
    let kind = kind.to_string();
    later(move || deliver(token, &kind, words));
}

fn deliver(token: u64, kind: &str, words: Vec<String>) {
    let Some((view, news)) = held_view(token) else {
        return;
    };
    let word = |at: usize| words.get(at).map_or("", String::as_str);
    let number = |at: usize| word(at).parse::<f64>().unwrap_or(0.0);
    // The newest load the app knew of when it told this.
    let is_old = |at: usize| with_page(token, |page| page.loads) != word(at).parse().ok();
    match kind {
        "finished" if is_old(0) => {}
        "failed" if is_old(2) => {}
        "went" if is_old(2) => {}
        "finished" => (news.finished)(view),
        "failed" => (news.failed)(view, requests::url_error(number(0) as i32), word(1)),
        "title" => (news.titled)(view, word(0)),
        "progress" => (news.progressed)(view, number(0)),
        "link" => {
            let main_frame = word(2) == "1";
            let question = word(3);
            let answer = if !main_frame && !question.is_empty() {
                Some(owed(token, question))
            } else {
                None
            };
            let link = Link {
                address: schemes::from_virtual(word(0)),
                by_tap: word(1) == "1",
                main_frame,
                frame_key: word(4).to_string(),
                answer,
            };
            (news.link)(view, link);
        }
        "went" => {
            let real_address = schemes::from_virtual(word(0));
            if let Some(origin) = schemes::origin_part(&real_address) {
                with_page(token, |page| page.page_origin = origin);
            }
            (news.went)(view, &real_address, word(1) == "1");
        }
        "window" => (news.window)(view, &schemes::from_virtual(word(0))),
        "closed" => (news.closed)(view),
        "ended" => {
            detach(view);
            (news.ended)(view);
        }
        "cookies" => {
            let lines: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
            (news.cookies)(view, word(0), &lines);
        }
        "scrolled" => touches::scrolled(view, [number(0), number(1), number(2), number(3)]),
        "message" => {
            let world = with_page(token, |page| page.worlds.get(number(1) as usize).copied()).flatten();
            let frame_message = FrameMessage {
                world: world.unwrap_or(0),
                is_main_frame: word(2) == "1",
                frame_key: word(3).to_string(),
                origin: schemes::from_virtual(word(4)),
                url: schemes::from_virtual(word(5)),
                json: word(6).to_string(),
            };
            (news.message)(view, frame_message, owed(token, word(0)));
        }
        "dialog" => (news.dialog)(view, word(1), word(2).to_string(), owed(token, word(0))),
        "permission" => {
            let is_main_frame = match word(3) {
                "1" => Some(true),
                "0" => Some(false),
                _ => None,
            };
            let request = PermissionRequest {
                origin: schemes::from_virtual(word(1)),
                capture_type: word(2).parse::<u64>().unwrap_or(0),
                is_main_frame,
                frame_key: word(4).to_string(),
                frame_url: schemes::from_virtual(word(5)),
            };
            (news.permission)(view, request, owed(token, word(0)));
        }
        _ => crate::log!("web page: news of an unknown kind, \"{kind}\""),
    }
    counted::release(view);
}

/// The answer to question `number` of a page.
fn owed(token: u64, number: &str) -> Answer {
    let number = number.to_string();
    Answer::new(move |text| {
        let given = flag(text.is_some());
        ask(token, "answer", &[&number, given, &text.unwrap_or_default()]);
    })
}
