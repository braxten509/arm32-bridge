//! The one door between an iPhone game and the phone's own services, which the Android app provides.
//!
//! Used by every kit that needs the phone (notifications, links, sharing, documents, and later ones) and by
//! `loader::android_services`, which joins this door to Kotlin (`IosPhoneServices.kt`). Where there is no phone,
//! as on the PC, no service is offered and every question is answered "no".
//!
//! Main parts, in order: what the link to the app is, the news it brings, `set_phone` and `offers`, asking
//! (`ask`, `ask_with_bytes`, `ask_now`, `ask_and_wait_for_news`), and hearing (`listen`, `news_came`). The
//! Android permissions a service needs are in `permission`, the files of the library's songs in `music_files`.
//!
//! # How to add a service
//!
//! A service has one name, such as "share", and two halves: a Kotlin class that does the work on the phone, and
//! Rust code in `apple` that gives the game Apple's classes. The halves talk only in words, through this module.
//!
//! In Kotlin:
//!
//! 1. In a file of its own write a class that is a `PhoneService`. It is made with a `PhoneScreen` (the game's
//!    activity and folders), and its `name` is the service's name.
//! 2. Add it to the list in `IosPhoneServices.start` (`IosPhoneServices.kt`).
//! 3. `command` gets what Rust sent with `ask`, `ask_with_bytes` or `ask_and_wait_for_news`, on the screen's
//!    thread. `now` gets what Rust sent with `ask_now`, on the game's thread: answer at once, nothing slow.
//! 4. A `request` other than 0 is owed exactly one `screen.news(name, request, event, words)`; the event
//!    "cancelled" means there is no answer. News that nobody asked for goes out with request 0.
//! 5. To open another activity for an answer, use `screen.startForResult` and take the answer in
//!    `activityResult`.
//! 6. List the Android permissions it needs in `permissions` and in `AndroidManifest.xml`. The host answers the
//!    commands "permission", "allowed", "answer" and "keep" itself. What needs the player's yes is let through
//!    only with it: name the commands that don't in `open`, and the guarded ones in `permission`'s `GUARDED`.
//!
//! In Rust:
//!
//! 1. In the kit's `register`, first put in the answers of a phone without the service, then, only when
//!    `offers(name)`, put your own methods over them. The app has told its services before `register` runs.
//! 2. When `ask_and_wait_for_news` returns `false`, its function never runs: answer the game yourself. When the
//!    function gets `None`, the request was cancelled.
//! 3. For news with request 0, call `listen(name, function)` once, with a plain `fn(&News)`. News that came
//!    before is kept for it.
//! 4. News comes on any thread. Don't message the game's objects there: move first, with
//!    `core_data::run_loop::later::later` (the main thread) or `shared::done_blocks::run` (another queue).
//! 5. Before using what needs a permission, call `permission::request`: it asks the player once for each game.
//!
//! A word can't hold U+001F, which stands between words: Rust turns it into a space, Kotlin code must not send
//! it.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};

pub mod music_files;
pub mod permission;

/// Stands between the words of a command or of news.
pub const BETWEEN: char = '\u{1f}';
/// What news about a request says when it can no longer be answered.
const CANCELLED: &str = "cancelled";
/// News kept for a service nobody listens to yet.
const MOST_KEPT_NEWS: usize = 64;

/// How a command reaches the app, filled in by the Android link.
pub struct Link {
    /// Sends a command, which the app carries out on its screen's thread.
    pub ask: fn(service: &str, command: &str, words: &str, bytes: Option<&[u8]>, request: u64) -> bool,
    /// Asks the app something it answers at once, on this thread.
    pub ask_now: fn(service: &str, command: &str, words: &str) -> Option<String>,
}

/// Something a service of the app tells.
pub struct News {
    pub service: String,
    pub event: String,
    pub words: Vec<String>,
    pub bytes: Vec<u8>,
}

/// Hears a service's news, on any thread.
pub type Listener = fn(&News);

type Waiting = Box<dyn FnOnce(Option<News>) + Send>;

struct Phone {
    services: Vec<String>,
    link: Link,
}

static PHONE: OnceLock<Phone> = OnceLock::new();
static LISTENERS: Mutex<Vec<(&'static str, Listener)>> = Mutex::new(Vec::new());
static KEPT: Mutex<Vec<News>> = Mutex::new(Vec::new());
static WAITING: OnceLock<Mutex<HashMap<u64, Waiting>>> = OnceLock::new();
static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

fn lock<Kept>(kept: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn waiting() -> &'static Mutex<HashMap<u64, Waiting>> {
    WAITING.get_or_init(Mutex::default)
}

/// Tells, once and before the game starts, which services the app offers (names with `BETWEEN`).
pub fn set_phone(services: &str, link: Link) {
    let services = services.split(BETWEEN).filter(|name| !name.is_empty());
    let _ = PHONE.set(Phone {
        services: services.map(str::to_string).collect(),
        link,
    });
}

/// Whether the phone app has this service.
pub fn offers(service: &str) -> bool {
    PHONE
        .get()
        .is_some_and(|phone| phone.services.iter().any(|name| name == service))
}

fn joined(words: &[&str]) -> String {
    let clean: Vec<String> = words.iter().map(|word| word.replace([BETWEEN, '\0'], " ")).collect();
    clean.join(&BETWEEN.to_string())
}

fn send(service: &str, command: &str, words: &[&str], bytes: Option<&[u8]>, request: u64) -> bool {
    match PHONE.get() {
        Some(phone) if offers(service) && permission::may_send(service, command, words) => {
            (phone.link.ask)(service, command, &joined(words), bytes, request)
        }
        _ => false,
    }
}

/// Gives a service a command; `false` when there is no phone or no such service.
pub fn ask(service: &str, command: &str, words: &[&str]) -> bool {
    send(service, command, words, None, 0)
}

/// As `ask`, with a blob of bytes.
pub fn ask_with_bytes(service: &str, command: &str, words: &[&str], bytes: &[u8]) -> bool {
    send(service, command, words, Some(bytes), 0)
}

/// Asks a service something it answers at once; `None` when it can't.
pub fn ask_now(service: &str, command: &str, words: &[&str]) -> Option<String> {
    match PHONE.get() {
        Some(phone) if offers(service) && permission::may_send(service, command, words) => {
            (phone.link.ask_now)(service, command, &joined(words))
        }
        _ => None,
    }
}

/// Gives a command whose answer closes exactly this request.
///
/// `then` runs once, on any thread, with the answer, or with `None` when it was cancelled (the game's screen
/// went away). It never runs when this returns `false`: there is no phone or no such service.
pub fn ask_and_wait_for_news(
    service: &str,
    command: &str,
    words: &[&str],
    bytes: Option<&[u8]>,
    then: impl FnOnce(Option<News>) + Send + 'static,
) -> bool {
    let request = NEXT_REQUEST.fetch_add(1, Ordering::Relaxed);
    lock(waiting()).insert(request, Box::new(then));
    let sent = send(service, command, words, bytes, request);
    if !sent {
        lock(waiting()).remove(&request);
    }
    sent
}

/// Has `listener` hear the service's news that answers no request, and what came before it listened.
pub fn listen(service: &'static str, listener: Listener) {
    lock(&LISTENERS).push((service, listener));
    let kept: Vec<News> = {
        let mut kept = lock(&KEPT);
        let (mine, others) = std::mem::take(&mut *kept)
            .into_iter()
            .partition(|news| news.service == service);
        *kept = others;
        mine
    };
    kept.iter().for_each(listener);
}

/// News from the app: of request `request`, or (0) by itself. `words` are joined with `BETWEEN`.
pub fn news_came(service: &str, request: u64, event: &str, words: &str, bytes: Vec<u8>) {
    let news = News {
        service: service.to_string(),
        event: event.to_string(),
        words: words.split(BETWEEN).map(str::to_string).collect(),
        bytes,
    };
    if request != 0 {
        let then = lock(waiting()).remove(&request);
        if let Some(then) = then {
            then((news.event != CANCELLED).then_some(news));
        }
        return;
    }
    let listener = lock(&LISTENERS)
        .iter()
        .find(|(name, _)| *name == service)
        .map(|&(_, listener)| listener);
    match listener {
        Some(listener) => listener(&news),
        None => {
            let mut kept = lock(&KEPT);
            if kept.len() < MOST_KEPT_NEWS {
                kept.push(news);
            }
        }
    }
}
