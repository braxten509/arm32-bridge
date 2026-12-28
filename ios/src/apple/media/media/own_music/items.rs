//! The songs and playlists on the phone as `MPMediaItem`s and `MPMediaPlaylist`s, and their pictures.
//!
//! Used by `super::{query, picker, player}`. Uses `super` for the service, `services::phone_services` for what
//! the phone holds and `core_data` for the values each item keeps.
//!
//! The library is read once and kept until the phone says it changed. An item is one object for as long,
//! and its persistent id is the phone's own number for it, the same at every start.
//!
//! Main parts, in order: a song's row, `register`, reading the library, making items, playlists and artwork.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::services::phone_services;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_new, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MPMediaType`: music, podcast and audio book.
const MUSIC: u64 = 1;
const PODCAST: u64 = 2;
const AUDIO_BOOK: u64 = 4;
/// The side of a song's picture where the game names none.
const PICTURE_SIDE: f64 = 600.0;
const ARTWORK: &str = "GameBridgeSongArtwork";

/// One song as the phone tells it.
#[derive(Default)]
pub(super) struct Song {
    pub id: u64,
    pub title: String,
    pub album: String,
    pub album_id: u64,
    pub artist: String,
    pub artist_id: u64,
    pub album_artist: String,
    pub composer: String,
    pub genre: String,
    pub genre_id: u64,
    pub seconds: f64,
    pub track: u64,
    pub tracks: u64,
    pub disc: u64,
    pub year: u64,
    /// Seconds since 1970.
    pub added: f64,
    pub kind: u64,
    /// The file's ending, such as "mp3".
    pub ending: String,
    pub compilation: bool,
}

/// A playlist: its number, its name and its songs' numbers.
pub(super) struct List {
    pub id: u64,
    pub name: String,
    pub songs: Vec<u64>,
}

/// The library as read, with the object made for each song.
#[derive(Default)]
pub(super) struct Library {
    pub songs: Vec<Song>,
    /// The item of each song, in the same order.
    pub items: Vec<Id>,
}

static LIBRARY: Mutex<Option<Arc<Library>>> = Mutex::new(None);

fn kept() -> MutexGuard<'static, Option<Arc<Library>>> {
    LIBRARY.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    let artwork = define_class(ARTWORK, "MPMediaItemArtwork", 8);
    methods(
        artwork,
        &[
            ("imageWithSize:", artwork_image as usize),
            ("bounds", artwork_bounds as usize),
            ("imageCropRect", artwork_bounds as usize),
        ],
    );
}

/// A number that stands for a name, the same at every start.
fn number_of(name: &str) -> u64 {
    const START: u64 = 0xcbf2_9ce4_8422_2325;
    const STEP: u64 = 0x0100_0000_01b3;
    if name.is_empty() {
        return 0;
    }
    name.bytes()
        .fold(START, |sum, byte| (sum ^ u64::from(byte)).wrapping_mul(STEP))
}

/// Lines of fields between tabs, in the order `IosOwnMusic.kt` writes them.
fn song(line: &str) -> Option<Song> {
    let mut fields = line.split('\t');
    let mut text = || fields.next().unwrap_or_default().to_string();
    let number = |value: String| value.parse::<u64>().unwrap_or(0);
    let song = Song {
        id: number(text()),
        title: text(),
        album: text(),
        album_id: number(text()),
        artist: text(),
        artist_id: number(text()),
        album_artist: text(),
        composer: text(),
        genre: text(),
        genre_id: number(text()),
        seconds: number(text()) as f64 / 1000.0,
        track: number(text()),
        tracks: number(text()),
        disc: number(text()),
        year: number(text()),
        added: number(text()) as f64,
        kind: match text().as_str() {
            "podcast" => PODCAST,
            "book" => AUDIO_BOOK,
            _ => MUSIC,
        },
        ending: text(),
        compilation: text() == "1",
    };
    (song.id != 0).then_some(song)
}

fn set(table: Id, key: &str, value: Id) {
    if value != 0 {
        let key = string::make(key);
        runtime::send(table, "setObject:forKey:", &[value, key]);
        counted::release(key);
    }
}

/// An autoreleased number.
fn whole(value: u64) -> Id {
    counted::autorelease(collections::number_unsigned(value))
}

/// An object with its properties in the table `MPMediaEntity` reads.
fn entity(class: &str, fill: impl FnOnce(Id)) -> Id {
    let pool = counted::pool_mark();
    let made = runtime::alloc_instance(runtime::class_named(class));
    let table = runtime::send(runtime::class_named("NSMutableDictionary"), "dictionary", &[]);
    fill(table);
    property_set_object(made, "entityProperties", table);
    counted::pool_drain(pool);
    made
}

fn item_of(song: &Song) -> Id {
    entity("MPMediaItem", |table| {
        let text = |key: &str, value: &str| {
            if !value.is_empty() {
                set(table, key, string::hand_out(value));
            }
        };
        let number = |key: &str, value: u64| set(table, key, whole(value));
        let flag = |key: &str, value: bool| set(table, key, counted::autorelease(collections::number_bool(value)));
        number("persistentID", song.id);
        number("mediaType", song.kind);
        text("title", &song.title);
        text("albumTitle", &song.album);
        number("albumPID", song.album_id);
        text("artist", &song.artist);
        number("artistPID", song.artist_id);
        text("albumArtist", &song.album_artist);
        number("albumArtistPID", number_of(&song.album_artist));
        text("composer", &song.composer);
        number("composerPID", number_of(&song.composer));
        text("genre", &song.genre);
        number("genrePID", song.genre_id);
        if song.kind == PODCAST {
            text("podcastTitle", &song.album);
            number("podcastPID", song.album_id);
        }
        let seconds = counted::autorelease(collections::number_float(song.seconds));
        set(table, "playbackDuration", seconds);
        number("albumTrackNumber", song.track);
        number("albumTrackCount", song.tracks);
        number("discNumber", song.disc);
        number("discCount", u64::from(song.disc > 0));
        flag("isCompilation", song.compilation);
        flag("isCloudItem", false);
        flag("hasProtectedAsset", false);
        number("playCount", 0);
        number("skipCount", 0);
        number("rating", 0);
        set(table, "dateAdded", date(song.added));
        if song.year > 0 {
            const SECONDS_PER_YEAR: f64 = 31_556_952.0;
            set(
                table,
                "releaseDate",
                date((song.year as f64 - 1970.0) * SECONDS_PER_YEAR),
            );
        }
        // The address is only read back with a plain ending.
        let plain = !song.ending.is_empty() && song.ending.bytes().all(|byte| byte.is_ascii_alphanumeric());
        let ending = if plain { song.ending.as_str() } else { "mp3" };
        let address = format!("ipod-library://item/item.{ending}?id={}", song.id);
        let url = runtime::class_named("NSURL");
        set(
            table,
            "assetURL",
            runtime::send(url, "URLWithString:", &[string::hand_out(&address)]),
        );
        let artwork = runtime::alloc_instance(runtime::class_named(ARTWORK));
        property_set(artwork, "songNumber", song.id);
        set(table, "artwork", counted::autorelease(artwork));
    })
}

fn date(seconds: f64) -> Id {
    let class = runtime::class_named("NSDate");
    let selector = runtime::sel("dateWithTimeIntervalSince1970:");
    let Some(implementation) = runtime::imp_for(class, selector) else {
        return 0;
    };
    let make: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(implementation) };
    make(class, selector, seconds)
}

/// The library, read from the phone when it is not at hand. Call only where the game may read it.
pub(super) fn library() -> Arc<Library> {
    if let Some(library) = kept().clone() {
        return library;
    }
    let told = phone_services::ask_now(super::SERVICE, "songs", &[]).unwrap_or_default();
    let songs: Vec<Song> = told.lines().filter_map(song).collect();
    let items = songs.iter().map(item_of).collect();
    let library = Arc::new(Library { songs, items });
    let mut kept = kept();
    Arc::clone(kept.get_or_insert(library))
}

/// Lets go of the library: what the game still holds stays as it was.
pub(super) fn forget_all() {
    let library = kept().take();
    for &item in library.iter().flat_map(|library| &library.items) {
        counted::release(item);
    }
}

/// When the newest song came, in seconds since 1970.
pub(super) fn newest() -> f64 {
    library().songs.iter().map(|song| song.added).fold(0.0, f64::max)
}

/// The phone's playlists.
pub(super) fn playlists() -> Vec<List> {
    let told = phone_services::ask_now(super::SERVICE, "playlists", &[]).unwrap_or_default();
    told.lines()
        .filter_map(|line| {
            let mut fields = line.split('\t');
            Some(List {
                id: fields.next()?.parse().ok()?,
                name: fields.next()?.to_string(),
                songs: fields
                    .next()?
                    .split(',')
                    .filter_map(|number| number.parse().ok())
                    .collect(),
            })
        })
        .collect()
}

/// An autoreleased `MPMediaPlaylist` of `items`.
pub(super) fn playlist(list: &List, items: &[Id]) -> Id {
    let made = entity("MPMediaPlaylist", |table| {
        set(table, "name", string::hand_out(&list.name));
        set(table, "persistentID", whole(list.id));
        set(table, "playlistPersistentID", whole(list.id));
    });
    property_set_new(made, "items", collections::array_from(items));
    property_set(made, "playlistPersistentID", list.id);
    counted::autorelease(made)
}

extern "C" fn artwork_bounds(_: Id, _: Sel) -> Rect {
    Rect::new(0.0, 0.0, PICTURE_SIDE, PICTURE_SIDE)
}

/// The song's picture at about the size asked for; nil when it has none.
extern "C" fn artwork_image(this: Id, _: Sel, size: Size) -> Id {
    let number = property_get(this, "songNumber").unwrap_or(0).to_string();
    let wanted = size.width.max(size.height);
    let side = if wanted >= 1.0 { wanted } else { PICTURE_SIDE };
    let side = (side.ceil() as u64).to_string();
    let file = phone_services::ask_now(super::SERVICE, "art", &[&number, &side]).unwrap_or_default();
    if file.is_empty() {
        return 0;
    }
    let image = runtime::class_named("UIImage");
    runtime::send(image, "imageWithContentsOfFile:", &[string::hand_out(&file)])
}
