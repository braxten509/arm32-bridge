//! MediaPlayer library items, playlists, query sections, and `MPMediaLibrary` extensions.
//!
//! Used by `super::register` to implement `MPMediaPlaylist`, `MPMediaPlaylistCreationMetadata`,
//! `MPMediaQuerySection`, and missing property/library methods on `MPMediaEntity`, `MPMediaItem`,
//! and `MPMediaLibrary`.
//!
//! Uses `crate::apple::core_data::{collections, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared::{counted, done_blocks, object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants and playlist storage, `register`, entity/item property accessors,
//! and playlist/library methods.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::{collections, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
const MEDIA_LIBRARY_AUTHORIZED: isize = 3;
const MEDIA_LIBRARY_DENIED: isize = 1;
const ERROR_DOMAIN: &str = "MPErrorDomain";
const ERROR_NOT_SUPPORTED: isize = 5;

#[repr(C)]
#[derive(Clone, Copy)]
struct Range {
    location: usize,
    length: usize,
}

static PLAYLISTS_BY_UUID: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// Registers `MPMediaPlaylist`, `MPMediaPlaylistCreationMetadata`, `MPMediaQuerySection`, and item methods.
pub(super) fn register() {
    register_entity_and_item_methods();
    register_playlists_and_library();
}

fn register_entity_and_item_methods() {
    let entity = runtime::class_named("MPMediaEntity");
    if entity != 0 {
        class_methods(
            entity,
            &[("canFilterByProperty:", entity_can_filter_by_property as usize)],
        );
        methods(
            entity,
            &[
                ("valueForProperty:", entity_value_for_property as usize),
                ("objectForKeyedSubscript:", entity_value_for_property as usize),
                ("persistentID", entity_persistent_id as usize),
            ],
        );
    }

    let item = runtime::class_named("MPMediaItem");
    if item != 0 {
        class_methods(
            item,
            &[
                ("canFilterByProperty:", item_can_filter_by_property as usize),
                (
                    "persistentIDPropertyForGroupingType:",
                    item_persistent_id_property_for_grouping as usize,
                ),
                (
                    "titlePropertyForGroupingType:",
                    item_title_property_for_grouping as usize,
                ),
            ],
        );
        methods(
            item,
            &[
                ("persistentID", item_persistent_id as usize),
                ("mediaType", item_media_type as usize),
                ("title", item_title as usize),
                ("albumTitle", item_album_title as usize),
                ("albumPersistentID", item_album_persistent_id as usize),
                ("artist", item_artist as usize),
                ("artistPersistentID", item_artist_persistent_id as usize),
                ("albumArtist", item_album_artist as usize),
                ("albumArtistPersistentID", item_album_artist_persistent_id as usize),
                ("genre", item_genre as usize),
                ("genrePersistentID", item_genre_persistent_id as usize),
                ("composer", item_composer as usize),
                ("composerPersistentID", item_composer_persistent_id as usize),
                ("playbackDuration", item_playback_duration as usize),
                ("albumTrackNumber", item_album_track_number as usize),
                ("albumTrackCount", item_album_track_count as usize),
                ("discNumber", item_disc_number as usize),
                ("discCount", item_disc_count as usize),
                ("artwork", item_artwork as usize),
                ("isExplicitItem", item_is_explicit as usize),
                ("lyrics", item_lyrics as usize),
                ("isCompilation", item_is_compilation as usize),
                ("releaseDate", item_release_date as usize),
                ("beatsPerMinute", item_beats_per_minute as usize),
                ("comments", item_comments as usize),
                ("assetURL", item_asset_url as usize),
                ("isCloudItem", item_is_cloud as usize),
                ("hasProtectedAsset", item_has_protected_asset as usize),
                ("podcastTitle", item_podcast_title as usize),
                ("podcastPersistentID", item_podcast_persistent_id as usize),
                ("playCount", item_play_count as usize),
                ("skipCount", item_skip_count as usize),
                ("rating", item_rating as usize),
                ("lastPlayedDate", item_last_played_date as usize),
                ("userGrouping", item_user_grouping as usize),
                ("bookmarkTime", item_bookmark_time as usize),
                ("dateAdded", item_date_added as usize),
                ("playbackStoreID", item_playback_store_id as usize),
                ("isPreorder", item_is_preorder as usize),
            ],
        );
    }

    let section = define_class("MPMediaQuerySection", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        section,
        &[("title", section_title as usize), ("range", section_range as usize)],
    );
}

fn register_playlists_and_library() {
    let playlist = define_class("MPMediaPlaylist", "MPMediaItemCollection", OBJECT_INSTANCE_SIZE);
    class_methods(
        playlist,
        &[("canFilterByProperty:", playlist_can_filter_by_property as usize)],
    );
    methods(
        playlist,
        &[
            ("persistentID", playlist_persistent_id as usize),
            ("cloudGlobalID", playlist_cloud_global_id as usize),
            ("name", playlist_name as usize),
            ("playlistAttributes", playlist_attributes as usize),
            ("seedItems", playlist_seed_items as usize),
            ("descriptionText", playlist_description_text as usize),
            ("authorDisplayName", playlist_author_display_name as usize),
            (
                "addItemWithProductID:completionHandler:",
                playlist_add_product_id as usize,
            ),
            ("addMediaItems:completionHandler:", playlist_add_media_items as usize),
        ],
    );

    let creation_metadata = define_class("MPMediaPlaylistCreationMetadata", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        creation_metadata,
        &[
            ("initWithName:", metadata_init_with_name as usize),
            ("name", metadata_name as usize),
            ("authorDisplayName", metadata_author as usize),
            ("setAuthorDisplayName:", metadata_set_author as usize),
            ("descriptionText", metadata_description as usize),
            ("setDescriptionText:", metadata_set_description as usize),
        ],
    );

    let library = runtime::class_named("MPMediaLibrary");
    if library != 0 {
        class_methods(
            library,
            &[
                ("authorizationStatus", library_authorization_status as usize),
                ("requestAuthorization:", library_request_authorization as usize),
            ],
        );
        methods(
            library,
            &[
                (
                    "addItemWithProductID:completionHandler:",
                    library_add_product_id as usize,
                ),
                (
                    "getPlaylistWithUUID:creationMetadata:completionHandler:",
                    library_get_playlist_with_uuid as usize,
                ),
            ],
        );
    }
}

define_property!(metadata_author, metadata_set_author, "authorDisplayName", copy, 0);
define_property!(
    metadata_description,
    metadata_set_description,
    "descriptionText",
    copy,
    0
);

fn entity_property(this: Id, key: &str) -> Id {
    let key_string = string::make(key);
    runtime::send(this, "valueForProperty:", &[key_string])
}

fn entity_unsigned_long_long(this: Id, key: &str) -> u64 {
    let value = entity_property(this, key);
    if value != 0 && runtime::responds(value, "unsignedLongLongValue") {
        runtime::send(value, "unsignedLongLongValue", &[]) as u64
    } else {
        0
    }
}

fn entity_unsigned_integer(this: Id, key: &str) -> usize {
    let value = entity_property(this, key);
    if value != 0 && runtime::responds(value, "unsignedIntegerValue") {
        runtime::send(value, "unsignedIntegerValue", &[])
    } else {
        0
    }
}

fn entity_double(this: Id, key: &str) -> f64 {
    let value = entity_property(this, key);
    if value != 0 && runtime::responds(value, "doubleValue") {
        let selector = runtime::sel("doubleValue");
        if let Some(implementation) = runtime::imp_for(value, selector) {
            let getter: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            return getter(value, selector);
        }
    }
    0.0
}

fn entity_bool(this: Id, key: &str) -> bool {
    let value = entity_property(this, key);
    value != 0 && runtime::responds(value, "boolValue") && runtime::send(value, "boolValue", &[]) != 0
}

extern "C" fn entity_value_for_property(this: Id, _: Sel, property: Id) -> Id {
    if property == 0 {
        return 0;
    }
    let table = property_get(this, "entityProperties").unwrap_or(0) as Id;
    if table != 0 {
        return runtime::send(table, "objectForKey:", &[property]);
    }
    // An item the game made itself holds nothing: an iPhone wants it to answer for itself.
    if runtime::is_kind_of(this, runtime::class_named("MPMediaItem")) {
        let name = string::get(runtime::send(runtime::send(this, "class", &[]), "description", &[]));
        let reason = format!("Subclass {name} must implement -valueForProperty: defined in [MPMediaItem class].");
        collections::raise_named("NSInternalInconsistencyException", reason);
    }
    0
}

extern "C" fn entity_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "persistentID")
}

extern "C" fn entity_can_filter_by_property(_: Class, _: Sel, property: Id) -> bool {
    string::get(property) == "persistentID"
}

extern "C" fn item_can_filter_by_property(_: Class, _: Sel, property: Id) -> bool {
    matches!(
        string::get(property).as_str(),
        "persistentID"
            | "mediaType"
            | "title"
            | "albumTitle"
            | "albumPID"
            | "artist"
            | "artistPID"
            | "albumArtist"
            | "albumArtistPID"
            | "genre"
            | "genrePID"
            | "composer"
            | "composerPID"
            | "isCompilation"
            | "podcastTitle"
            | "podcastPID"
            | "playCount"
            | "isCloudItem"
            | "hasProtectedAsset"
            | "playbackStoreID"
    )
}

extern "C" fn playlist_can_filter_by_property(_: Class, _: Sel, property: Id) -> bool {
    matches!(
        string::get(property).as_str(),
        "persistentID"
            | "playlistPersistentID"
            | "name"
            | "playlistAttributes"
            | "seedItems"
            | "cloudGlobalID"
            | "mediaType"
            | "playCount"
    )
}

extern "C" fn item_persistent_id_property_for_grouping(_: Class, _: Sel, grouping: isize) -> Id {
    let key = match grouping {
        0 => "persistentID",
        1 => "albumPID",
        2 => "artistPID",
        3 => "albumArtistPID",
        4 => "composerPID",
        5 => "genrePID",
        6 => "playlistPersistentID",
        7 => "podcastPID",
        8 => "artistPID",
        _ => "persistentID",
    };
    string::make(key)
}

extern "C" fn item_title_property_for_grouping(_: Class, _: Sel, grouping: isize) -> Id {
    let key = match grouping {
        0 => "title",
        1 => "albumTitle",
        2 => "artist",
        3 => "albumArtist",
        4 => "composer",
        5 => "genre",
        // Apple names the playlist grouping's title property "title".
        7 => "podcastTitle",
        8 => "seriesName",
        _ => "title",
    };
    string::make(key)
}

extern "C" fn item_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "persistentID")
}

extern "C" fn item_media_type(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "mediaType")
}

extern "C" fn item_title(this: Id, _: Sel) -> Id {
    entity_property(this, "title")
}

extern "C" fn item_album_title(this: Id, _: Sel) -> Id {
    entity_property(this, "albumTitle")
}

extern "C" fn item_album_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "albumPID")
}

extern "C" fn item_artist(this: Id, _: Sel) -> Id {
    entity_property(this, "artist")
}

extern "C" fn item_artist_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "artistPID")
}

extern "C" fn item_album_artist(this: Id, _: Sel) -> Id {
    entity_property(this, "albumArtist")
}

extern "C" fn item_album_artist_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "albumArtistPID")
}

extern "C" fn item_genre(this: Id, _: Sel) -> Id {
    entity_property(this, "genre")
}

extern "C" fn item_genre_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "genrePID")
}

extern "C" fn item_composer(this: Id, _: Sel) -> Id {
    entity_property(this, "composer")
}

extern "C" fn item_composer_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "composerPID")
}

extern "C" fn item_playback_duration(this: Id, _: Sel) -> f64 {
    entity_double(this, "playbackDuration")
}

extern "C" fn item_album_track_number(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "albumTrackNumber")
}

extern "C" fn item_album_track_count(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "albumTrackCount")
}

extern "C" fn item_disc_number(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "discNumber")
}

extern "C" fn item_disc_count(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "discCount")
}

extern "C" fn item_artwork(this: Id, _: Sel) -> Id {
    entity_property(this, "artwork")
}

extern "C" fn item_is_explicit(this: Id, _: Sel) -> bool {
    entity_bool(this, "isExplicit")
}

extern "C" fn item_lyrics(this: Id, _: Sel) -> Id {
    entity_property(this, "lyrics")
}

extern "C" fn item_is_compilation(this: Id, _: Sel) -> bool {
    entity_bool(this, "isCompilation")
}

extern "C" fn item_release_date(this: Id, _: Sel) -> Id {
    entity_property(this, "releaseDate")
}

extern "C" fn item_beats_per_minute(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "beatsPerMinute")
}

extern "C" fn item_comments(this: Id, _: Sel) -> Id {
    entity_property(this, "comments")
}

extern "C" fn item_asset_url(this: Id, _: Sel) -> Id {
    entity_property(this, "assetURL")
}

extern "C" fn item_is_cloud(this: Id, _: Sel) -> bool {
    entity_bool(this, "isCloudItem")
}

extern "C" fn item_has_protected_asset(this: Id, _: Sel) -> bool {
    entity_bool(this, "hasProtectedAsset")
}

extern "C" fn item_podcast_title(this: Id, _: Sel) -> Id {
    entity_property(this, "podcastTitle")
}

extern "C" fn item_podcast_persistent_id(this: Id, _: Sel) -> u64 {
    entity_unsigned_long_long(this, "podcastPID")
}

extern "C" fn item_play_count(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "playCount")
}

extern "C" fn item_skip_count(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "skipCount")
}

extern "C" fn item_rating(this: Id, _: Sel) -> usize {
    entity_unsigned_integer(this, "rating")
}

extern "C" fn item_last_played_date(this: Id, _: Sel) -> Id {
    entity_property(this, "lastPlayedDate")
}

extern "C" fn item_user_grouping(this: Id, _: Sel) -> Id {
    entity_property(this, "userGrouping")
}

extern "C" fn item_bookmark_time(this: Id, _: Sel) -> f64 {
    entity_double(this, "bookmarkTime")
}

extern "C" fn item_date_added(this: Id, _: Sel) -> Id {
    entity_property(this, "dateAdded")
}

extern "C" fn item_playback_store_id(this: Id, _: Sel) -> Id {
    let found = entity_property(this, "playbackStoreID");
    if found != 0 {
        found
    } else {
        string::make("0")
    }
}

extern "C" fn item_is_preorder(this: Id, _: Sel) -> bool {
    entity_bool(this, "isPreorder")
}

extern "C" fn section_title(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "title").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn section_range(this: Id, _: Sel) -> Range {
    Range {
        location: property_get(this, "rangeLocation").unwrap_or(0) as usize,
        length: property_get(this, "rangeLength").unwrap_or(0) as usize,
    }
}

extern "C" fn playlist_persistent_id(this: Id, _: Sel) -> u64 {
    property_get(this, "playlistPersistentID")
        .unwrap_or_else(|| entity_unsigned_long_long(this, "playlistPersistentID"))
}

extern "C" fn playlist_cloud_global_id(this: Id, _: Sel) -> Id {
    property_get(this, "cloudGlobalID").unwrap_or(0) as Id
}

extern "C" fn playlist_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "name").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        entity_property(this, "name")
    }
}

extern "C" fn playlist_attributes(this: Id, _: Sel) -> usize {
    property_get(this, "playlistAttributes").unwrap_or(0) as usize
}

extern "C" fn playlist_seed_items(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "seedItems").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn playlist_description_text(this: Id, _: Sel) -> Id {
    property_get(this, "descriptionText").unwrap_or(0) as Id
}

extern "C" fn playlist_author_display_name(this: Id, _: Sel) -> Id {
    property_get(this, "authorDisplayName").unwrap_or(0) as Id
}

extern "C" fn playlist_add_product_id(_: Id, _: Sel, _product_id: Id, completion: usize) {
    let failure = extras::error(ERROR_DOMAIN, ERROR_NOT_SUPPORTED, "Cloud music catalog is unavailable.");
    done_blocks::tell_words(completion, [failure, 0, 0], vec![failure]);
}

extern "C" fn playlist_add_media_items(this: Id, _: Sel, media_items: Id, completion: usize) {
    let mut existing = collections::array_items(property_get(this, "items").unwrap_or(0) as Id);
    existing.extend(collections::array_items(media_items));
    let stored = collections::array_from(&existing);
    property_set_object(this, "items", stored);
    counted::release(stored);
    done_blocks::tell(completion, &[0]);
}

extern "C" fn metadata_init_with_name(this: Id, _: Sel, name: Id) -> Id {
    property_set_object(this, "name", name);
    this
}

extern "C" fn metadata_name(this: Id, _: Sel) -> Id {
    property_get(this, "name").unwrap_or(0) as Id
}

extern "C" fn library_authorization_status(_: Class, _: Sel) -> isize {
    authorization()
}

/// Allowed for an app that says why it uses the library; denied for one that says nothing.
fn authorization() -> isize {
    let bundle = runtime::send(runtime::class_named("NSBundle"), "mainBundle", &[]) as Id;
    let key = string::make("NSAppleMusicUsageDescription");
    let reason = runtime::send(bundle, "objectForInfoDictionaryKey:", &[key]);
    counted::release(key);
    if reason == 0 {
        MEDIA_LIBRARY_DENIED
    } else {
        MEDIA_LIBRARY_AUTHORIZED
    }
}

extern "C" fn library_request_authorization(_: Class, _: Sel, handler: usize) {
    done_blocks::tell_words(handler, [authorization() as usize, 0, 0], Vec::new());
}

extern "C" fn library_add_product_id(_: Id, _: Sel, _product_id: Id, completion: usize) {
    let empty = collections::array_from(&[]);
    let failure = extras::error(ERROR_DOMAIN, ERROR_NOT_SUPPORTED, "Cloud music catalog is unavailable.");
    done_blocks::tell_words(completion, [empty, failure, 0], vec![empty, failure]);
}

extern "C" fn library_get_playlist_with_uuid(_: Id, _: Sel, uuid: Id, creation_metadata: Id, completion: usize) {
    let key = if uuid != 0 && runtime::responds(uuid, "UUIDString") {
        string::get(runtime::send(uuid, "UUIDString", &[]))
    } else {
        String::new()
    };
    let playlist = {
        let mut guard = PLAYLISTS_BY_UUID
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let table = guard.get_or_insert_with(HashMap::new);
        if let Some(&existing) = table.get(&key) {
            counted::retain(existing)
        } else {
            let created = runtime::alloc_instance(runtime::class_named("MPMediaPlaylist"));
            let empty = collections::array_from(&[]);
            property_set_object(created, "items", empty);
            counted::release(empty);
            if creation_metadata != 0 {
                let name = runtime::send(creation_metadata, "name", &[]);
                let author = runtime::send(creation_metadata, "authorDisplayName", &[]);
                let description = runtime::send(creation_metadata, "descriptionText", &[]);
                property_set_object(created, "name", name);
                property_set_object(created, "authorDisplayName", author);
                property_set_object(created, "descriptionText", description);
            }
            if !key.is_empty() {
                counted::keep(created);
                table.insert(key, created);
            }
            created
        }
    };
    done_blocks::tell_words(completion, [playlist, 0, 0], vec![playlist]);
}
