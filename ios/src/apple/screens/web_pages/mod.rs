//! Real web pages: the phone's own web viewer behind a `WKWebView` or `UIWebView`.
//!
//! Used by `screens::controls::web_loading` and `services::web_kit` (what a page is and what its news
//! mean), `screens::pickers` (where the page is drawn) and `loader::android_web` (the phone app).
//! On the PC there is no viewer: `is_available` says no and pages stay text.
//!
//! Main parts, in order: `PageScreen` and `News`, the open pages, `load`, settings and scripts, running
//! scripts, answers, touches, and what the app tells (`told`).

mod cookies;
mod requests;
mod touches;

use std::collections::HashMap;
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

pub use cookies::{cookies_from, lines_for};
pub use requests::{answer, bytes_of, file_bytes, given_from, Given, Part, Reply};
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

/// A link, form or script that wants the view to go somewhere.
pub struct Link {
    pub address: String,
    pub by_tap: bool,
    /// Whether the whole page is to go, not just a frame in it.
    pub main_frame: bool,
}

/// What a kind of web view does with the news of its pages, always on the main thread.
pub struct News {
    /// The page and everything in it has loaded.
    pub finished: fn(Id),
    /// It could not be shown: an `NSURLError` code and a text.
    pub failed: fn(Id, isize, &str),
    pub titled: fn(Id, &str),
    pub progressed: fn(Id, f64),
    pub link: fn(Id, &Link),
    /// The page went to an address by itself; whether that is a place within the same page.
    pub went: fn(Id, &str, bool),
    /// A script posted a message from a world: a list of the handler's name and the body, as JSON.
    pub message: fn(Id, Id, String, Answer),
    /// A script asks a question ("alert", "confirm" or "prompt") with its texts as a JSON list.
    pub dialog: fn(Id, &str, String, Answer),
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

struct Page {
    view: Id,
    /// The same view as a weak reference, for news that comes while it may be ending.
    weak: Box<Id>,
    news: &'static News,
    /// The page's own bytes, until the viewer has taken them. Content of the app's own is kept, with
    /// the address it was asked for under.
    main: Option<(Given, Option<String>)>,
    /// The number of the newest load; news of an older one no longer counts.
    loads: u64,
    /// The content worlds in use; the first is the page's own.
    worlds: Vec<Id>,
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
/// What a script comes to when its page is gone first.
const GONE: &str = r#"{"e":"The page is gone"}"#;
/// A place in the list of pictures that is a page: this and its number.
const PAGE_PATH: &str = "web:";

/// How many pages are open, so that drawing other views costs nothing.
static OPEN: AtomicUsize = AtomicUsize::new(0);
static PAGES: Mutex<Option<HashMap<u64, Page>>> = Mutex::new(None);

fn pages() -> MutexGuard<'static, Option<HashMap<u64, Page>>> {
    PAGES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_page<Told>(token: u64, look: impl FnOnce(&mut Page) -> Told) -> Option<Told> {
    pages().as_mut().and_then(|pages| pages.get_mut(&token)).map(look)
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

/// The views that show a page now.
pub fn open_views() -> Vec<Id> {
    pages()
        .as_ref()
        .map_or(Vec::new(), |pages| pages.values().map(|page| page.view).collect())
}

/// Has the viewer take a picture of the page as it is, which drawing the view's layer then uses;
/// `done` runs on the main thread.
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
    let size: Size = match token_of(view) {
        0 => return None,
        _ => super::views::state::view_frame(view, 0).size,
    };
    let place = Rect::new(0.0, 0.0, size.width, size.height);
    Some(Piece::File(format!("{PAGE_PATH}{}", token_of(view)), place))
}

/// Ends the page of a view that is gone.
fn end(holder: Id) {
    let token = property_get(holder, TOKEN).unwrap_or(0);
    let page = pages().as_mut().and_then(|pages| pages.remove(&token));
    ask(token, "close", &[]);
    if let Some(mut page) = page {
        counted::store_weak(&mut *page.weak, 0);
        OPEN.fetch_sub(1, Ordering::Relaxed);
        pieces::keep_picture(&format!("{PAGE_PATH}{token}"), 0);
        for (_, done) in page.outcomes {
            done(GONE.to_string());
        }
        (page.news.gone)(page.view);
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

/// How a page is shown.
pub struct Settings {
    pub clear: bool,
    pub scripts: bool,
    pub inline_media: bool,
    pub media_needs_tap: bool,
    pub zooms: bool,
    /// Keeps nothing after the view is gone.
    pub private: bool,
    pub browser_name: String,
    /// The schemes the app answers for itself.
    pub schemes: Vec<String>,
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
    /// The cookies of the view's store, as `lines_for` writes them.
    pub cookies: Vec<(String, String)>,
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
    set_up(token, &load);
    touches::page_changed(view);
    let number = with_page(token, |page| {
        page.loads += 1;
        page.loads
    });
    let number = number.unwrap_or(0).to_string();
    let text = load.given.is_own && !load.address.contains("://");
    let shown = if text {
        let page = load.given.text();
        ask(token, "show", &[&number, &load.address, &load.given.kind, &page])
    } else {
        with_page(token, |page| page.main = Some((load.given, None)));
        ask(token, "load", &[&number, &load.address])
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
        outcomes: HashMap::new(),
        next: 0,
    };
    pages().get_or_insert_with(HashMap::new).insert(token, page);
    OPEN.fetch_add(1, Ordering::Relaxed);
    property_set(view, TOKEN, token);
    property_set_object(view, HOLDER, holder);
    counted::release(holder);
    runtime::send(view, "setNeedsDisplay", &[]);
    token
}

// ----- Settings and scripts -----

fn flag(on: bool) -> &'static str {
    if on {
        "1"
    } else {
        "0"
    }
}

/// A character by its number, as a script writes one.
fn escaped(character: char) -> String {
    let start = "\\u";
    format!("{start}{:04x}", character as u32)
}

/// A text as a script writes it.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '<' => out.push_str(&escaped(character)),
            // Control characters, and the two line ends a script's text may not hold.
            other if matches!(other as u32, 0..0x20 | 0x2028 | 0x2029) => out.push_str(&escaped(other)),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn name_list(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| quoted(name)).collect();
    format!("[{}]", names.join(","))
}

/// The place of a world in the page's list, which is its name in the viewer.
fn world_name(token: u64, world: Id) -> String {
    with_page(token, |page| {
        let known = page.worlds.iter().position(|&known| known == world);
        known.unwrap_or_else(|| {
            page.worlds.push(world);
            page.worlds.len() - 1
        })
    })
    .unwrap_or(0)
    .to_string()
}

/// Takes from a world's scripts what would only fail while the game's internet is switched off. The
/// viewer itself keeps them from it (IosWebPages.kt `cutOff`).
fn cut_off(token: u64, world: &str) {
    let names = "[\"WebSocket\", \"WebTransport\", \"RTCPeerConnection\", \"webkitRTCPeerConnection\"]";
    if !requests::phone_may_load() {
        let script = format!("for (const name of {names}) delete window[name];");
        ask(token, "start", &[world, "0", &script]);
    }
}

fn set_up(token: u64, load: &Load) {
    let settings = &load.settings;
    let words = [
        flag(settings.clear),
        flag(settings.scripts),
        flag(settings.inline_media),
        flag(settings.media_needs_tap),
        flag(settings.zooms),
        flag(settings.private),
        flag(requests::phone_may_load()),
        &settings.browser_name,
        &settings.schemes.join(","),
    ];
    ask(token, "open", &words);
    if load.handlers.is_empty() {
        cut_off(token, "0");
    }
    for (world, names) in &load.handlers {
        cut_off(token, &world_name(token, *world));
        let start = include_str!("start.js").replace("NAMES", &name_list(names));
        ask(token, "start", &[&world_name(token, *world), "0", &start]);
    }
    for script in &load.scripts {
        let source = if script.main_only {
            format!("if (window.top === window) {{\n{}\n}}", script.source)
        } else {
            script.source.clone()
        };
        let world = world_name(token, script.world);
        ask(token, "start", &[&world, flag(script.at_end), &source]);
    }
    for (address, line) in &load.cookies {
        ask(token, "cookie", &[address, line]);
    }
}

/// Tells an open page which names its scripts can post to now.
pub fn names_changed(view: Id, world: Id, names: &[String]) {
    let token = token_of(view);
    if token != 0 {
        let script = format!("window.gamebridgeNames&&gamebridgeNames({})", name_list(names));
        ask(token, "run", &["0", &world_name(token, world), &script, "0"]);
    }
}

// ----- Running scripts -----

/// Runs a script in the page; `done` gets its value as the viewer writes it (JSON), on any thread.
pub fn run(view: Id, world: Id, script: &str, done: impl FnOnce(String) + Send + 'static) {
    start_script(view, world, |_| (script.to_string(), true), done);
}

/// Runs a script that answers later itself: it posts "result", its number and the JSON to the host.
/// The app ends the wait when the script can't run or its page goes away first.
pub fn run_until_told(
    view: Id,
    world: Id,
    script: impl FnOnce(u64) -> String,
    done: impl FnOnce(String) + Send + 'static,
) {
    let marked = |number| format!("{}\n;window.gamebridgePage || \"none\"", script(number));
    start_script(view, world, |number| (marked(number), false), done);
}

/// Makes the script for its number, and says whether its own value is the answer.
fn start_script(
    view: Id,
    world: Id,
    script: impl FnOnce(u64) -> (String, bool),
    done: impl FnOnce(String) + Send + 'static,
) {
    let token = token_of(view);
    let Some(number) = owe(token, Box::new(done)) else {
        return;
    };
    let (script, answers) = script(number);
    let later = flag(!answers).to_string();
    let words = [&number.to_string(), &world_name(token, world), &script, &later];
    if !ask(token, "run", &words.map(String::as_str)) {
        settle(token, number, GONE.to_string());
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

/// A simple command for the view's page, such as "stop", "back" or "forward".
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
            let link = Link {
                address: word(0).to_string(),
                by_tap: word(1) == "1",
                main_frame: word(2) == "1",
            };
            (news.link)(view, &link);
        }
        "went" => (news.went)(view, word(0), word(1) == "1"),
        "window" => (news.window)(view, word(0)),
        "closed" => (news.closed)(view),
        "ended" => {
            close(view);
            (news.ended)(view);
        }
        "cookies" => {
            let lines: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
            (news.cookies)(view, word(0), &lines);
        }
        "scrolled" => touches::scrolled(view, [number(0), number(1), number(2), number(3)]),
        "message" => {
            let world = with_page(token, |page| page.worlds.get(number(1) as usize).copied()).flatten();
            (news.message)(view, world.unwrap_or(0), word(2).to_string(), owed(token, word(0)));
        }
        "dialog" => (news.dialog)(view, word(1), word(2).to_string(), owed(token, word(0))),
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
