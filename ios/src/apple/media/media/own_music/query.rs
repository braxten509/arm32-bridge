//! `MPMediaQuery` over the phone's music: predicates, items, collections and their sections.
//!
//! Used by `super`. Uses `super::items` for the library and `core_data` for the query's predicates.
//!
//! All predicates have to fit. Text is compared as it is for "equal to", and without regard to letter case
//! for "contains". Songs are sorted by title, collections by their names, an album's songs by number.
//!
//! Main parts, in order: `register`, what a predicate asks, grouping, sections, and the methods.

use super::items::{self, Song};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_new};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MPMediaPredicateComparisonContains`.
const CONTAINS: isize = 1;
/// `MPMediaGrouping`.
const BY_TITLE: isize = 0;
const BY_ALBUM: isize = 1;
const BY_ARTIST: isize = 2;
const BY_ALBUM_ARTIST: isize = 3;
const BY_COMPOSER: isize = 4;
const BY_GENRE: isize = 5;
const BY_PLAYLIST: isize = 6;
const BY_PODCAST: isize = 7;

pub(super) fn register() {
    methods(
        runtime::class_named("MPMediaQuery"),
        &[
            ("init", init as usize),
            ("items", query_items as usize),
            ("collections", query_collections as usize),
            ("itemSections", item_sections as usize),
            ("collectionSections", collection_sections as usize),
        ],
    );
}

/// An unfiltered query still names no predicates, grouped by title.
extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set(this, "groupingType", BY_TITLE as u64);
    this
}

/// One predicate, read once.
struct Wanted {
    property: String,
    text: Option<String>,
    number: u64,
    contains: bool,
}

fn predicates(query: Id) -> Vec<Wanted> {
    let set = runtime::send(query, "filterPredicates", &[]);
    if set == 0 {
        return Vec::new();
    }
    collections::array_items(runtime::send(set, "allObjects", &[]))
        .into_iter()
        .map(|predicate| {
            let value = runtime::send(predicate, "value", &[]);
            let is_text = value != 0 && string::is_string(value);
            Wanted {
                property: string::get(runtime::send(predicate, "property", &[])),
                text: is_text.then(|| string::get(value)),
                number: match value {
                    0 => 0,
                    value if is_text => string::get(value).parse().unwrap_or(0),
                    value => runtime::send(value, "unsignedLongLongValue", &[]) as u64,
                },
                contains: runtime::send(predicate, "comparisonType", &[]) as isize == CONTAINS,
            }
        })
        .collect()
}

fn fits(song: &Song, item: Id, wanted: &Wanted, listed: &[items::List]) -> bool {
    let text = |value: &str| {
        let Some(asked) = &wanted.text else { return false };
        if wanted.contains {
            value.to_lowercase().contains(&asked.to_lowercase())
        } else {
            value == asked
        }
    };
    let entity_number = |key: &str| {
        let value = runtime::send(item, "valueForProperty:", &[string::hand_out(key)]);
        match value {
            0 => 0,
            value => runtime::send(value, "unsignedLongLongValue", &[]) as u64,
        }
    };
    match wanted.property.as_str() {
        "mediaType" => song.kind & wanted.number != 0,
        "title" => text(&song.title),
        "albumTitle" => text(&song.album),
        "artist" => text(&song.artist),
        "albumArtist" => text(&song.album_artist),
        "composer" => text(&song.composer),
        "genre" => text(&song.genre),
        "podcastTitle" => text(&song.album),
        "isCompilation" => u64::from(song.compilation) == wanted.number,
        "isCloudItem" | "hasProtectedAsset" => wanted.number == 0,
        "persistentID" => song.id == wanted.number,
        "playlistPersistentID" | "name" => listed.iter().any(|list| {
            let is_named = if wanted.property == "name" {
                text(&list.name)
            } else {
                list.id == wanted.number
            };
            is_named && list.songs.contains(&song.id)
        }),
        key => entity_number(key) == wanted.number,
    }
}

/// Text as it is sorted: without regard to letter case, and what starts without a letter last.
fn sorted_as(text: &str) -> (bool, String) {
    let lower = text.to_lowercase();
    (!lower.chars().next().is_some_and(char::is_alphabetic), lower)
}

/// The query's songs, by their place in the library.
fn matching(query: Id) -> (std::sync::Arc<items::Library>, Vec<usize>) {
    let library = items::library();
    let wanted = predicates(query);
    let needs_lists = wanted
        .iter()
        .any(|one| one.property == "playlistPersistentID" || one.property == "name");
    let listed = if needs_lists { items::playlists() } else { Vec::new() };
    let pool = counted::pool_mark();
    let mut found: Vec<usize> = (0..library.songs.len())
        .filter(|&place| {
            wanted
                .iter()
                .all(|one| fits(&library.songs[place], library.items[place], one, &listed))
        })
        .collect();
    counted::pool_drain(pool);
    found.sort_by_cached_key(|&place| sorted_as(&library.songs[place].title));
    (library, found)
}

fn grouping(query: Id) -> isize {
    property_get(query, "groupingType").unwrap_or(0) as isize
}

/// What a collection of this grouping is named, and what tells its songs apart.
fn group_of(song: &Song, grouping: isize) -> (&str, u64, &str) {
    match grouping {
        BY_ALBUM | BY_PODCAST => (&song.album, song.album_id, ""),
        BY_ARTIST => (&song.artist, song.artist_id, ""),
        BY_ALBUM_ARTIST => (&song.album_artist, 0, &song.album_artist),
        BY_COMPOSER => (&song.composer, 0, &song.composer),
        BY_GENRE => (&song.genre, song.genre_id, ""),
        _ => (&song.title, song.id, ""),
    }
}

/// The query's collections with their names, sorted.
fn grouped(query: Id) -> Vec<(String, Id)> {
    let (library, found) = matching(query);
    let grouping = grouping(query);
    if grouping == BY_PLAYLIST {
        let mut lists = items::playlists();
        lists.sort_by_cached_key(|list| sorted_as(&list.name));
        return lists
            .iter()
            .filter_map(|list| {
                let songs: Vec<Id> = list
                    .songs
                    .iter()
                    .filter_map(|&id| found.iter().find(|&&place| library.songs[place].id == id))
                    .map(|&place| library.items[place])
                    .collect();
                (!songs.is_empty()).then(|| (list.name.clone(), items::playlist(list, &songs)))
            })
            .collect();
    }
    let mut ordered = found;
    ordered.sort_by_cached_key(|&place| {
        let song = &library.songs[place];
        let (name, number, other) = group_of(song, grouping);
        let within = if grouping == BY_TITLE {
            (0, 0)
        } else {
            (song.disc, song.track)
        };
        (
            sorted_as(name),
            number,
            other.to_string(),
            within,
            sorted_as(&song.title),
        )
    });
    let class = runtime::class_named("MPMediaItemCollection");
    let mut groups: Vec<(String, Id)> = Vec::new();
    let mut members = Vec::new();
    for (index, &place) in ordered.iter().enumerate() {
        let group = group_of(&library.songs[place], grouping);
        members.push(library.items[place]);
        let goes_on = ordered.get(index + 1).is_some_and(|&next| {
            let next = group_of(&library.songs[next], grouping);
            (next.1, next.2) == (group.1, group.2)
        });
        if !goes_on {
            let list = collections::array_autoreleased(&members);
            groups.push((
                group.0.to_string(),
                runtime::send(class, "collectionWithItems:", &[list]),
            ));
            members.clear();
        }
    }
    groups
}

extern "C" fn query_items(this: Id, _: Sel) -> Id {
    // As on an iPhone, nil rather than an empty list for a library that may not be read.
    if !super::may_read() {
        return 0;
    }
    let (library, found) = matching(this);
    let list: Vec<Id> = found.iter().map(|&place| library.items[place]).collect();
    collections::array_autoreleased(&list)
}

extern "C" fn query_collections(this: Id, _: Sel) -> Id {
    // As on an iPhone, nil rather than an empty list for a library that may not be read.
    if !super::may_read() {
        return 0;
    }
    let list: Vec<Id> = grouped(this).into_iter().map(|(_, collection)| collection).collect();
    collections::array_autoreleased(&list)
}

/// A section for each first letter of names already in order; "#" for those without one.
fn sections<'name>(names: impl Iterator<Item = &'name str>) -> Id {
    let mut found: Vec<(String, usize, usize)> = Vec::new();
    for (place, name) in names.enumerate() {
        let letter = match name.chars().next() {
            Some(first) if first.is_alphabetic() => first.to_uppercase().to_string(),
            _ => "#".to_string(),
        };
        match found.last_mut() {
            Some(last) if last.0 == letter => last.2 += 1,
            _ => found.push((letter, place, 1)),
        }
    }
    let class = runtime::class_named("MPMediaQuerySection");
    let list: Vec<Id> = found
        .into_iter()
        .map(|(letter, start, count)| {
            let section = counted::autorelease(runtime::alloc_instance(class));
            property_set_new(section, "title", string::make(&letter));
            property_set(section, "rangeLocation", start as u64);
            property_set(section, "rangeLength", count as u64);
            section
        })
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn item_sections(this: Id, _: Sel) -> Id {
    if !super::may_read() {
        return 0;
    }
    let (library, found) = matching(this);
    sections(found.iter().map(|&place| library.songs[place].title.as_str()))
}

extern "C" fn collection_sections(this: Id, _: Sel) -> Id {
    if !super::may_read() {
        return 0;
    }
    let names: Vec<String> = grouped(this).into_iter().map(|(name, _)| name).collect();
    sections(names.iter().map(String::as_str))
}
