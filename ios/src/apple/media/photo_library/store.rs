//! The phone's side of the photo library, and what Game Bridge remembers that Android doesn't.
//!
//! Used by the rest of `photo_library`. Uses `services::phone_services` for the door to `IosPhotos.kt` and
//! `core_data::foundation::bundle` for where the game keeps its files.
//!
//! An asset is known to the phone by a key ("i12" a picture, "v7" a film) and to the game by an identifier.
//! Remembered are the albums the game made, and the identifiers it was given for what it saved, so that the
//! one it holds from a change request goes on naming the asset.
//!
//! Main parts, in order: `Item`, reading the library, copies, changing it, identifiers, and albums.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::apple::core_data::foundation::bundle;
use crate::apple::services::phone_services::{self, News, BETWEEN};

pub(super) const SERVICE: &str = "photos";
const IDENTIFIER_END: &str = "/L0/001";
const MEMORY_FILE: &str = "Library/Preferences/gamebridge-photo-albums.txt";

/// One picture or film as Android tells of it.
#[derive(Clone, PartialEq, Default)]
pub(super) struct Item {
    pub key: String,
    pub film: bool,
    /// As it is shown, upright.
    pub width: usize,
    pub height: usize,
    /// Seconds since 1970.
    pub taken: f64,
    pub modified: f64,
    pub added: f64,
    /// Seconds.
    pub duration: f64,
    pub favorite: bool,
    /// Degrees the stored picture is turned by, clockwise.
    pub turned: i64,
    pub size: u64,
    pub folder: String,
    pub bucket: String,
    pub bucket_name: String,
    pub name: String,
}

fn now(command: &str, words: &[&str]) -> String {
    phone_services::ask_now(SERVICE, command, words).unwrap_or_default()
}

// ----- Reading -----

/// Android's line about one asset (`IosPhotos.kt`).
fn item(line: &str) -> Option<Item> {
    let parts: Vec<&str> = line.split('\t').collect();
    let [key, width, height, taken, modified, added, duration, favorite, turned, size, folder, bucket, bucket_name, name] =
        parts[..]
    else {
        return None;
    };
    let number = |text: &str| text.parse::<f64>().unwrap_or(0.0);
    let turned = number(turned) as i64;
    let (mut width, mut height) = (number(width) as usize, number(height) as usize);
    if turned % 180 != 0 {
        std::mem::swap(&mut width, &mut height);
    }
    let modified = number(modified);
    let added = number(added);
    // In thousandths of a second; some files don't say when they were taken.
    let taken = match number(taken) {
        0.0 => added,
        taken => taken / 1000.0,
    };
    Some(Item {
        key: key.to_string(),
        film: key.starts_with('v'),
        width,
        height,
        taken,
        modified,
        added,
        duration: number(duration) / 1000.0,
        favorite: favorite == "1",
        turned,
        size: number(size) as u64,
        folder: folder.to_string(),
        bucket: bucket.to_string(),
        bucket_name: bucket_name.to_string(),
        name: name.to_string(),
    })
}

/// Everything the game may see, the oldest first.
pub(super) fn list() -> Vec<Item> {
    let mut items: Vec<Item> = now("list", &["0"]).lines().filter_map(item).collect();
    items.sort_by(|one, two| one.taken.total_cmp(&two.taken));
    items
}

pub(super) fn access_is_limited() -> bool {
    now("access", &[]) == "limited"
}

// ----- Copies -----

fn path(found: String) -> Option<String> {
    (!found.is_empty()).then_some(found)
}

/// A copy of the asset's file in the cache.
pub(super) fn file(key: &str) -> Option<String> {
    path(now("file", &[key]))
}

/// A copy of an upright picture of the asset: at most `wide` x `high` (0: whole), covering that size rather
/// than fitting in it if `covers`, and only the part `cut` names as fractions.
pub(super) fn picture(key: &str, wide: usize, high: usize, covers: bool, cut: [f64; 4]) -> Option<String> {
    let [x, y, across, down] = cut.map(|part| part.to_string());
    let words = [
        key,
        &wide.to_string(),
        &high.to_string(),
        if covers { "1" } else { "0" },
        &x,
        &y,
        &across,
        &down,
    ];
    path(now("picture", &words))
}

/// Latitude and longitude, where known and allowed.
pub(super) fn place(key: &str) -> Option<(f64, f64)> {
    let found = now("place", &[key]);
    let (latitude, longitude) = found.split_once(' ')?;
    Some((latitude.parse().ok()?, longitude.parse().ok()?))
}

// ----- Changing -----

/// Copies a file into the library; gives the new asset's key.
pub(super) fn save(film: bool, file: &str, album: &str, name: &str, taken: f64, favorite: bool) -> Option<String> {
    let album = album.replace(BETWEEN, " ");
    let millis = ((taken * 1000.0) as i64).to_string();
    let words = [
        if film { "2" } else { "1" },
        file,
        &album,
        name,
        &millis,
        if favorite { "1" } else { "0" },
    ];
    path(now("save", &words))
}

type Then = Box<dyn FnOnce(Option<News>) + Send>;

/// Gives a command that is owed news; `then` hears it once, on any thread, `None` when none is to come.
fn ask_then(command: &str, words: &[&str], then: impl FnOnce(Option<News>) + Send + 'static) {
    let kept: Arc<Mutex<Option<Then>>> = Arc::new(Mutex::new(Some(Box::new(then))));
    let take = |kept: &Mutex<Option<Then>>| kept.lock().unwrap_or_else(PoisonError::into_inner).take();
    let waiting = kept.clone();
    let sent = phone_services::ask_and_wait_for_news(SERVICE, command, words, None, move |news| {
        if let Some(then) = take(&waiting) {
            then(news);
        }
    });
    if !sent {
        if let Some(then) = take(&kept) {
            then(None);
        }
    }
}

/// Android's own question about changing assets; `then` hears, on any thread, whether it was done.
fn ask(command: &str, words: Vec<&str>, then: impl FnOnce(bool) + Send + 'static) {
    ask_then(command, &words, move |news| {
        then(news.is_some_and(|news| news.words.first().is_some_and(|word| word == "1")));
    });
}

pub(super) fn delete(keys: &[String], then: impl FnOnce(bool) + Send + 'static) {
    ask("delete", keys.iter().map(String::as_str).collect(), then);
}

pub(super) fn set_favorite(keys: &[String], favorite: bool, then: impl FnOnce(bool) + Send + 'static) {
    let words = std::iter::once(if favorite { "1" } else { "0" }).chain(keys.iter().map(String::as_str));
    ask("favorite", words.collect(), then);
}

/// Has Android offer the player to choose other pictures for a game that sees only some.
pub(super) fn choose_more() {
    phone_services::ask(SERVICE, "more", &[]);
}

/// The same, and `then` hears once, after the choice and on any thread, the keys newly let in.
pub(super) fn choose_more_then(then: impl FnOnce(Vec<String>) + Send + 'static) {
    let before: HashSet<String> = list().into_iter().map(|item| item.key).collect();
    ask_then("more", &[], move |_| {
        let keys = list().into_iter().map(|item| item.key);
        then(keys.filter(|key| !before.contains(key)).collect());
    });
}

/// Has the app tell of every change from now on.
pub(super) fn watch() {
    phone_services::ask(SERVICE, "watch", &[]);
}

// ----- Identifiers and albums -----

/// An album the game made: its identifier, its title and the keys of what is in it.
#[derive(Clone)]
pub(super) struct Album {
    pub id: String,
    pub title: String,
    pub keys: Vec<String>,
}

#[derive(Default)]
pub(super) struct Memory {
    /// The identifier the game holds for a key, where it isn't the usual one.
    pub names: HashMap<String, String>,
    pub albums: Vec<Album>,
}

static MEMORY: Mutex<Option<Memory>> = Mutex::new(None);

fn memory() -> MutexGuard<'static, Option<Memory>> {
    MEMORY.lock().unwrap_or_else(PoisonError::into_inner)
}

fn memory_file() -> String {
    format!("{}/{MEMORY_FILE}", bundle::home())
}

/// The kept lines: `name <key> <identifier>` and `album <identifier> <title> <key,key>`, between tabs.
fn read(text: &str) -> Memory {
    let mut memory = Memory::default();
    for line in text.lines() {
        match line.split('\t').collect::<Vec<_>>()[..] {
            ["name", key, identifier] => {
                memory.names.insert(key.to_string(), identifier.to_string());
            }
            ["album", id, title, keys] => memory.albums.push(Album {
                id: id.to_string(),
                title: title.to_string(),
                keys: keys
                    .split(',')
                    .filter(|key| !key.is_empty())
                    .map(str::to_string)
                    .collect(),
            }),
            _ => {}
        }
    }
    memory
}

fn write(memory: &Memory) -> String {
    let names = memory
        .names
        .iter()
        .map(|(key, identifier)| format!("name\t{key}\t{identifier}\n"));
    let albums = memory.albums.iter().map(|album| {
        let title = album.title.replace(['\t', '\n'], " ");
        format!("album\t{}\t{title}\t{}\n", album.id, album.keys.join(","))
    });
    names.chain(albums).collect()
}

pub(super) fn load() {
    let kept = std::fs::read_to_string(memory_file()).unwrap_or_default();
    *memory() = Some(read(&kept));
}

/// Looks at or changes what is remembered; a change is written down.
pub(super) fn with_memory<Found>(work: impl FnOnce(&mut Memory) -> Found) -> Found {
    let mut held = memory();
    let memory = held.get_or_insert_with(Memory::default);
    let before = write(memory);
    let found = work(memory);
    let after = write(memory);
    if after != before {
        if let Err(problem) = std::fs::write(memory_file(), after) {
            crate::log!("photo library: the game's albums can't be kept: {problem}");
        }
    }
    found
}

pub(super) fn identifier_of(key: &str) -> String {
    with_memory(|memory| {
        let kept = memory.names.get(key).cloned();
        kept.unwrap_or_else(|| format!("{key}{IDENTIFIER_END}"))
    })
}

pub(super) fn key_of(identifier: &str) -> String {
    with_memory(|memory| {
        let named = memory.names.iter().find(|(_, name)| *name == identifier);
        match named {
            Some((key, _)) => key.clone(),
            None => identifier
                .strip_suffix(IDENTIFIER_END)
                .unwrap_or(identifier)
                .to_string(),
        }
    })
}
