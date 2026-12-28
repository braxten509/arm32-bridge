//! The notifications a game scheduled, kept on the phone, and telling the Android app when to show them.
//!
//! Used by `super::notifications`, `super::notification_delivery` and `super::notification_local`. Uses the
//! phone services door, `core_data::plist` for the game's own list file and `core_data::foundation::bundle`.
//!
//! The game's list is the truth for what a notification holds; the app (`IosNotifications.kt`) only keeps what
//! it needs to show one while the game is closed, and is told again each time the game starts.
//!
//! One change to the list, its saving and what the app is told about it are one step under one lock, so the app
//! hears the changes in the order they were made. The file is written aside and renamed over the old one, so a
//! crash leaves the last whole list.
//!
//! Main parts, in order: what is kept (`Kept`, `Store`), reading and changing it, taking fired notifications out
//! of the pending ones, and the words the app is told.

use std::io::Write;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::services::app;
use crate::apple::services::phone_services::{self, permission};

pub(super) const SERVICE: &str = "notifications";
const LIST_FILE: &str = "Library/Preferences/gamebridge-notification-list.plist";
/// Seconds from 1970 to 2001, where Apple's dates start.
pub(super) const APPLE_EPOCH: f64 = 978_307_200.0;
/// How long after its time a notification is left for the app to hand over, while the game is in front.
const HANDOVER_SECONDS: f64 = 3.0;
/// The last time the app is given, in seconds since 1970: the end of the year 9999.
const LATEST: f64 = 253_402_300_799.0;
/// The most delivered notifications kept.
const MOST_DELIVERED: usize = 64;
/// `UIApplicationStateActive`.
const ACTIVE: usize = 0;

/// One notification.
#[derive(Clone)]
pub(super) struct Kept {
    pub identifier: String,
    /// Made by `UILocalNotification` rather than UserNotifications.
    pub local: bool,
    /// The request's content and trigger, or the local notification's settings.
    pub saved: Value,
    /// When it is due next, or was delivered (seconds since 1970); infinite for one that never comes.
    pub fire: f64,
    /// Seconds between repeats, 0 without.
    pub every: f64,
    /// Calendar parts a repeat matches, as `year,month,day,hour,minute,second,weekday`; empty without.
    pub calendar: String,
    pub zone: String,
    /// What the app shows: title, subtitle, body, sound, badge, picture, category and thread.
    pub shown: [String; 8],
}

#[derive(Default)]
pub(super) struct Store {
    pub pending: Vec<Kept>,
    pub delivered: Vec<Kept>,
    pub badge: i64,
    /// The `UNAuthorizationOptions` the game asked for last.
    pub options: u64,
    pub provisional: bool,
    /// Commands for the app, sent when this change is saved.
    outbox: Vec<(&'static str, Vec<String>)>,
}

impl Store {
    /// Has the app wait for this notification's time.
    pub(super) fn schedule(&mut self, kept: &Kept) {
        self.outbox.push(("schedule", words(kept)));
    }

    /// Takes the times of these notifications from the app.
    pub(super) fn cancel(&mut self, identifiers: &[String]) {
        if !identifiers.is_empty() {
            self.outbox.push(("cancel", identifiers.to_vec()));
        }
    }

    /// Takes these notifications out of the app's list of shown ones.
    pub(super) fn remove_shown(&mut self, identifiers: &[String]) {
        self.outbox.push(("remove_shown", identifiers.to_vec()));
    }

    /// Takes a fired notification's badge and, when `listed`, puts it into the delivered ones.
    fn deliver(&mut self, mut kept: Kept, listed: bool) {
        kept.fire = kept.fire.min(now());
        self.badge = kept.shown[4].parse::<i64>().unwrap_or(self.badge);
        if listed {
            self.delivered.retain(|other| other.identifier != kept.identifier);
            self.delivered.push(kept);
            let extra = self.delivered.len().saturating_sub(MOST_DELIVERED);
            self.delivered.drain(..extra);
        }
    }
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

/// Whether the phone app shows notifications; without it, as on the PC, there are none.
pub(super) fn on_phone() -> bool {
    phone_services::offers(SERVICE)
}

pub(super) fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |time| time.as_secs_f64())
}

fn list_file() -> String {
    format!("{}/{LIST_FILE}", bundle::home())
}

/// Does `work` with the game's list, writes it back if `work` says it changed, and then tells the app what
/// `work` asked for. `work` sends no messages to the game's objects.
pub(super) fn with<Answer>(work: impl FnOnce(&mut Store) -> (Answer, bool)) -> Answer {
    let mut guard: MutexGuard<'_, Option<Store>> = STORE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let store = guard.get_or_insert_with(read);
    let (answer, changed) = work(store);
    if changed {
        write(store);
    }
    // Still locked: a later change must not reach the app first. The app only queues what it is told.
    for (command, words) in std::mem::take(&mut store.outbox) {
        send(command, &words);
    }
    answer
}

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    }
}

fn number(value: &Value, key: &str) -> f64 {
    match value.get(key) {
        Some(Value::Real(number)) => *number,
        Some(Value::Integer(number)) => *number as f64,
        Some(Value::Unsigned(number)) => *number as f64,
        Some(Value::Bool(yes)) => f64::from(u8::from(*yes)),
        _ => 0.0,
    }
}

fn read_kept(value: &Value) -> Option<Kept> {
    let shown = match value.get("shown") {
        Some(Value::Array(items)) => std::array::from_fn(|place| match items.get(place) {
            Some(Value::String(text)) => text.clone(),
            _ => String::new(),
        }),
        _ => return None,
    };
    Some(Kept {
        identifier: text(value, "identifier"),
        local: number(value, "local") != 0.0,
        saved: value.get("saved")?.clone(),
        fire: number(value, "fire"),
        every: number(value, "every"),
        calendar: text(value, "calendar"),
        zone: text(value, "zone"),
        shown,
    })
}

fn write_kept(kept: &Kept) -> Value {
    let entry = |key: &str, value: Value| (key.to_string(), value);
    let shown = kept.shown.iter().cloned().map(Value::String).collect();
    Value::Dict(vec![
        entry("identifier", Value::String(kept.identifier.clone())),
        entry("local", Value::Bool(kept.local)),
        entry("saved", kept.saved.clone()),
        entry("fire", Value::Real(kept.fire)),
        entry("every", Value::Real(kept.every)),
        entry("calendar", Value::String(kept.calendar.clone())),
        entry("zone", Value::String(kept.zone.clone())),
        entry("shown", Value::Array(shown)),
    ])
}

fn read() -> Store {
    let Some(value) = std::fs::read(list_file()).ok().and_then(|bytes| plist::parse(&bytes)) else {
        return Store::default();
    };
    let list = |key: &str| match value.get(key) {
        Some(Value::Array(items)) => items.iter().filter_map(read_kept).collect(),
        _ => Vec::new(),
    };
    Store {
        pending: list("pending"),
        delivered: list("delivered"),
        badge: number(&value, "badge") as i64,
        options: number(&value, "options") as u64,
        provisional: number(&value, "provisional") != 0.0,
        outbox: Vec::new(),
    }
}

fn write(store: &Store) {
    let entry = |key: &str, value: Value| (key.to_string(), value);
    let list = |kept: &[Kept]| Value::Array(kept.iter().map(write_kept).collect());
    let value = Value::Dict(vec![
        entry("pending", list(&store.pending)),
        entry("delivered", list(&store.delivered)),
        entry("badge", Value::Integer(store.badge)),
        entry("options", Value::Unsigned(store.options)),
        entry("provisional", Value::Bool(store.provisional)),
    ]);
    let file = list_file();
    if let Err(problem) = replace_file(&file, &plist::to_binary(&value)) {
        crate::log!("the game's notifications can't be kept in {file}: {problem}");
    }
}

/// Puts `bytes` in `file` all at once: the old contents stay until the new ones are wholly on the phone.
fn replace_file(file: &str, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(folder) = std::path::Path::new(file).parent() {
        std::fs::create_dir_all(folder)?;
    }
    let aside = format!("{file}.new");
    let mut written = std::fs::File::create(&aside)?;
    written.write_all(bytes)?;
    written.sync_all()?;
    std::fs::rename(&aside, file)
}

/// The next turn of a repeating notification, after the one now due.
pub(super) fn repeat_of(kept: &Kept) -> Option<Kept> {
    if kept.every <= 0.0 && kept.calendar.is_empty() {
        return None;
    }
    let fired = kept.fire.min(now());
    let mut again = kept.clone();
    // A repeating calendar notification asks Foundation for its next time, which is done unlocked.
    again.fire = match kept.every > 0.0 {
        true => fired + kept.every * (((now() - fired) / kept.every).floor() + 1.0).max(1.0),
        false => super::notification_delivery::next_match(kept).unwrap_or(f64::INFINITY),
    };
    Some(again)
}

/// Takes the pending notifications that `fired` picks, in one step putting the next turn of each repeating one
/// in its place and, when `list_them`, the fired ones among the delivered.
pub(super) fn take_fired(fired: impl Fn(&Kept) -> bool, list_them: bool) -> Vec<Kept> {
    let found: Vec<Kept> = with(|store| {
        let found = store.pending.iter().filter(|kept| fired(kept)).cloned().collect();
        (found, false)
    });
    if found.is_empty() {
        return found;
    }
    let turns: Vec<(Kept, Option<Kept>)> = found.into_iter().map(|kept| (kept.clone(), repeat_of(&kept))).collect();
    with(|store| {
        let mut taken = Vec::new();
        for (kept, again) in turns {
            // Removed or replaced meanwhile: it is no longer the one that fired.
            let same = |other: &Kept| other.identifier == kept.identifier && other.fire == kept.fire;
            let Some(place) = store.pending.iter().position(same) else {
                continue;
            };
            store.pending.remove(place);
            store.pending.extend(again);
            if list_them {
                store.deliver(kept.clone(), true);
            }
            taken.push(kept);
        }
        let changed = !taken.is_empty();
        (taken, changed)
    })
}

/// Takes a fired notification, no longer among the pending ones, into the game's badge and, when `listed`, into
/// the delivered ones.
pub(super) fn settle(kept: Kept, listed: bool) {
    with(|store| {
        store.deliver(kept, listed);
        ((), true)
    });
}

/// Moves what Android has shown meanwhile out of the pending ones.
pub(super) fn catch_up() {
    let in_front = app::STATE.load(std::sync::atomic::Ordering::Acquire) == ACTIVE;
    let limit = now() - if in_front { HANDOVER_SECONDS } else { 0.0 };
    take_fired(|kept| kept.fire <= limit, true);
}

// ----- Commands to the app -----

/// The words the app keeps about a notification.
pub(super) fn words(kept: &Kept) -> Vec<String> {
    let mut words = vec![kept.identifier.clone()];
    words.extend(kept.shown.iter().cloned());
    // Milliseconds since 1970 for Android; 0 for one that never comes by itself.
    let fire = if kept.fire.is_finite() {
        kept.fire.min(LATEST)
    } else {
        0.0
    };
    words.push(format!("{}", (fire * 1000.0) as i64));
    words.push(format!("{}", kept.every));
    words.push(kept.calendar.clone());
    words.push(kept.zone.clone());
    words
}

fn send(command: &str, words: &[String]) {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    phone_services::ask(SERVICE, command, &words);
}

/// Tells the app how far this game may show notifications: not at all, quietly, or fully.
pub(super) fn tell_allowed() {
    let provisional = with(|store| (store.provisional, false));
    let level = match permission::state(SERVICE) {
        permission::State::Allowed => "2",
        permission::State::NotAsked if provisional => "1",
        _ => "0",
    };
    phone_services::ask(SERVICE, "game_allowed", &[level]);
}

/// Gives the app the game's pending notifications anew, as at each start.
pub(super) fn tell_all() {
    catch_up();
    tell_allowed();
    with(|store| {
        store.outbox.push(("cancel_all", Vec::new()));
        let waiting: Vec<Kept> = store
            .pending
            .iter()
            .filter(|kept| kept.fire.is_finite())
            .cloned()
            .collect();
        waiting.iter().for_each(|kept| store.schedule(kept));
        ((), false)
    });
}
