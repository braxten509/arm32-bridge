//! Offline MediaPlayer music library and volume view stand-ins.
//!
//! Provides `MPMusicPlayerController`, `MPMediaQuery`, `MPMediaLibrary`, `MPMediaItemCollection`,
//! `MPMediaItem`, `MPMediaPropertyPredicate`, and `MPVolumeView`. Registered by `super::register`
//! so games checking iPod background music, querying the empty library, or embedding a volume
//! slider run cleanly. Notification string constants live in `super::movie_player`.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::graphics::geometry::Size`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object, properties, stubs}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: playback and grouping constants, singleton storage, `register`,
//! `MPMusicPlayerController` methods, `MPMediaQuery`/`MPMediaLibrary` methods,
//! `MPMediaItemCollection`/`MPMediaItem`/`MPMediaPropertyPredicate` methods, and `MPVolumeView`.

use std::sync::OnceLock;

use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PLAYBACK_STOPPED: isize = 0;
const PLAYBACK_PLAYING: isize = 1;
const PLAYBACK_PAUSED: isize = 2;
const NOT_FOUND: usize = isize::MAX as usize;
const MEDIA_TYPE_MUSIC: usize = 1;
const QUERY_TYPE_SONGS: i64 = 2049;
const QUERY_TYPE_PODCASTS: i64 = 1026;
const QUERY_TYPE_AUDIOBOOKS: i64 = 4;
const COMPARISON_EQUAL: isize = 0;
const COMPARISON_COMPILATION: isize = 109;
const GROUPING_TITLE: isize = 0;
const GROUPING_ALBUM: isize = 1;
const GROUPING_ARTIST: isize = 2;
const GROUPING_COMPOSER: isize = 4;
const GROUPING_GENRE: isize = 5;
const GROUPING_PLAYLIST: isize = 6;
const GROUPING_PODCAST: isize = 7;
const DEFAULT_VOLUME_VIEW_WIDTH: f64 = 160.0;
const DEFAULT_VOLUME_VIEW_HEIGHT: f64 = 28.0;

static APP_MUSIC_PLAYER: OnceLock<Id> = OnceLock::new();
static IPOD_MUSIC_PLAYER: OnceLock<Id> = OnceLock::new();
static DEFAULT_MEDIA_LIBRARY: OnceLock<Id> = OnceLock::new();

/// Registers the `MPMusicPlayerController`, `MPMedia*`, and `MPVolumeView` classes.
pub(super) fn register() {
    register_music_player();
    register_media_query_and_library();
    register_media_items_and_volume();
}

fn register_music_player() {
    let player = define_class("MPMusicPlayerController", "NSObject", 8);
    class_methods(
        player,
        &[
            ("applicationMusicPlayer", app_music_player as usize),
            ("iPodMusicPlayer", ipod_music_player as usize),
            ("systemMusicPlayer", ipod_music_player as usize),
        ],
    );
    methods(
        player,
        &[
            ("playbackState", music_playback_state as usize),
            ("repeatMode", music_repeat_mode as usize),
            ("setRepeatMode:", music_set_repeat_mode as usize),
            ("shuffleMode", music_shuffle_mode as usize),
            ("setShuffleMode:", music_set_shuffle_mode as usize),
            ("volume", music_volume as usize),
            ("setVolume:", music_set_volume as usize),
            ("nowPlayingItem", music_now_playing_item as usize),
            ("setNowPlayingItem:", music_set_now_playing_item as usize),
            ("indexOfNowPlayingItem", music_index_of_now_playing as usize),
            ("currentPlaybackTime", music_current_time as usize),
            ("setCurrentPlaybackTime:", music_set_current_time as usize),
            ("currentPlaybackRate", music_current_rate as usize),
            ("setCurrentPlaybackRate:", music_set_current_rate as usize),
            ("setQueueWithQuery:", music_set_queue_query as usize),
            ("setQueueWithItemCollection:", music_set_queue_collection as usize),
            ("play", music_play as usize),
            ("pause", music_pause as usize),
            ("stop", music_stop as usize),
            ("prepareToPlay", music_prepare_to_play as usize),
            ("isPreparedToPlay", music_is_prepared as usize),
            ("skipToNextItem", music_skip_next as usize),
            ("skipToBeginning", music_skip_beginning as usize),
            ("skipToPreviousItem", music_skip_previous as usize),
            (
                "beginGeneratingPlaybackNotifications",
                music_begin_notifications as usize,
            ),
            ("endGeneratingPlaybackNotifications", music_end_notifications as usize),
        ],
    );
}

fn register_media_query_and_library() {
    let query = define_class("MPMediaQuery", "NSObject", 8);
    class_methods(
        query,
        &[
            ("songsQuery", query_songs as usize),
            ("albumsQuery", query_albums as usize),
            ("artistsQuery", query_artists as usize),
            ("playlistsQuery", query_playlists as usize),
            ("podcastsQuery", query_podcasts as usize),
            ("audiobooksQuery", query_audiobooks as usize),
            ("compilationsQuery", query_compilations as usize),
            ("composersQuery", query_composers as usize),
            ("genresQuery", query_genres as usize),
        ],
    );
    methods(
        query,
        &[
            ("initWithFilterPredicates:", query_init_with_predicates as usize),
            ("items", stubs::return_nil as usize),
            ("collections", stubs::return_nil as usize),
            ("itemSections", stubs::return_nil as usize),
            ("collectionSections", stubs::return_nil as usize),
            ("filterPredicates", query_predicates as usize),
            ("setFilterPredicates:", query_set_predicates as usize),
            ("addFilterPredicate:", query_add_predicate as usize),
            ("removeFilterPredicate:", query_remove_predicate as usize),
            ("groupingType", query_grouping as usize),
            ("setGroupingType:", query_set_grouping as usize),
        ],
    );

    let library = define_class("MPMediaLibrary", "NSObject", 8);
    class_methods(library, &[("defaultMediaLibrary", default_library as usize)]);
    methods(
        library,
        &[
            ("lastModifiedDate", library_last_modified as usize),
            (
                "beginGeneratingLibraryChangeNotifications",
                music_begin_notifications as usize,
            ),
            (
                "endGeneratingLibraryChangeNotifications",
                music_end_notifications as usize,
            ),
        ],
    );
}

fn register_media_items_and_volume() {
    let entity = define_class("MPMediaEntity", "NSObject", 8);
    class_methods(entity, &[("canFilterByProperty:", class_return_true as usize)]);
    methods(
        entity,
        &[
            ("valueForProperty:", entity_value_for_property as usize),
            ("persistentID", entity_persistent_id as usize),
            ("enumerateValuesForProperties:usingBlock:", ignore_two_objects as usize),
        ],
    );

    let item = define_class("MPMediaItem", "MPMediaEntity", 8);
    methods(item, &[("existsInLibrary", stubs::return_false as usize)]);

    let collection = define_class("MPMediaItemCollection", "MPMediaEntity", 8);
    class_methods(collection, &[("collectionWithItems:", collection_with_items as usize)]);
    methods(
        collection,
        &[
            ("initWithItems:", collection_init_with_items as usize),
            ("items", collection_items as usize),
            ("representativeItem", collection_representative as usize),
            ("count", collection_count as usize),
            ("mediaTypes", collection_media_types as usize),
        ],
    );

    let _predicate = define_class("MPMediaPredicate", "NSObject", 8);
    let property_predicate = define_class("MPMediaPropertyPredicate", "MPMediaPredicate", 8);
    class_methods(
        property_predicate,
        &[
            ("predicateWithValue:forProperty:", predicate_with_value as usize),
            (
                "predicateWithValue:forProperty:comparisonType:",
                predicate_with_value_type as usize,
            ),
        ],
    );
    methods(
        property_predicate,
        &[
            ("property", predicate_property as usize),
            ("value", predicate_value as usize),
            ("comparisonType", predicate_comparison as usize),
        ],
    );

    let volume_view = define_class("MPVolumeView", "UIView", 16);
    methods(
        volume_view,
        &[
            ("showsVolumeSlider", volume_shows_slider as usize),
            ("setShowsVolumeSlider:", volume_set_shows_slider as usize),
            ("showsRouteButton", volume_shows_route as usize),
            ("setShowsRouteButton:", volume_set_shows_route as usize),
            ("areWirelessRoutesAvailable", stubs::return_false as usize),
            ("isWirelessRouteActive", stubs::return_false as usize),
            ("sizeThatFits:", volume_size_that_fits as usize),
        ],
    );
}

define_property!(music_repeat_mode, music_set_repeat_mode, "repeatMode", isize, 1);
define_property!(music_shuffle_mode, music_set_shuffle_mode, "shuffleMode", isize, 1);
define_property!(
    music_current_time,
    music_set_current_time,
    "currentPlaybackTime",
    f64,
    0.0
);
define_property!(
    query_grouping,
    query_set_grouping,
    "groupingType",
    isize,
    GROUPING_TITLE
);
define_property!(
    volume_shows_slider,
    volume_set_shows_slider,
    "showsVolumeSlider",
    bool,
    true
);
define_property!(
    volume_shows_route,
    volume_set_shows_route,
    "showsRouteButton",
    bool,
    true
);

fn make_singleton_player() -> Id {
    let instance = runtime::alloc_instance(runtime::class_named("MPMusicPlayerController"));
    property_set(instance, "playbackState", PLAYBACK_STOPPED as u64);
    property_set(instance, "volume", 1.0f32.to_bits() as u64);
    property_set(instance, "nowPlayingIndex", 0);
    instance
}

extern "C" fn app_music_player(_: Class, _: Sel) -> Id {
    *APP_MUSIC_PLAYER.get_or_init(make_singleton_player)
}

extern "C" fn ipod_music_player(_: Class, _: Sel) -> Id {
    *IPOD_MUSIC_PLAYER.get_or_init(make_singleton_player)
}

extern "C" fn default_library(_: Class, _: Sel) -> Id {
    *DEFAULT_MEDIA_LIBRARY.get_or_init(|| runtime::alloc_instance(runtime::class_named("MPMediaLibrary")))
}

fn queue_items(player: Id) -> Vec<Id> {
    collections::array_items(property_get(player, "queueItems").unwrap_or(0) as Id)
}

fn select_queue_index(player: Id, items: &[Id], index: usize) {
    if let Some(&item) = items.get(index) {
        property_set(player, "nowPlayingIndex", index as u64);
        property_set_object(player, "nowPlayingItem", item);
    } else {
        property_set(player, "nowPlayingIndex", NOT_FOUND as u64);
        property_set_object(player, "nowPlayingItem", 0);
    }
}

extern "C" fn music_playback_state(this: Id, _: Sel) -> isize {
    property_get(this, "playbackState").unwrap_or(PLAYBACK_STOPPED as u64) as isize
}

extern "C" fn music_volume(this: Id, _: Sel) -> f32 {
    property_get(this, "volume")
        .map(|bits| f32::from_bits(bits as u32))
        .unwrap_or(1.0)
}

extern "C" fn music_set_volume(this: Id, _: Sel, value: f32) {
    property_set(this, "volume", value.clamp(0.0, 1.0).to_bits() as u64);
}

extern "C" fn music_now_playing_item(this: Id, _: Sel) -> Id {
    property_get(this, "nowPlayingItem").unwrap_or(0) as Id
}

extern "C" fn music_set_now_playing_item(this: Id, _: Sel, item: Id) {
    let items = queue_items(this);
    let found = items
        .iter()
        .position(|&candidate| candidate == item)
        .unwrap_or(NOT_FOUND);
    property_set(this, "nowPlayingIndex", found as u64);
    property_set_object(this, "nowPlayingItem", item);
}

extern "C" fn music_index_of_now_playing(this: Id, _: Sel) -> usize {
    property_get(this, "nowPlayingIndex").unwrap_or(0) as usize
}

extern "C" fn music_prepare_to_play(this: Id, _: Sel) {
    property_set(this, "isPreparedToPlay", 1);
}

extern "C" fn music_is_prepared(this: Id, _: Sel) -> bool {
    property_get(this, "isPreparedToPlay").unwrap_or(0) != 0
}

extern "C" fn music_current_rate(this: Id, _: Sel) -> f32 {
    if let Some(bits) = property_get(this, "currentPlaybackRate") {
        return f32::from_bits(bits as u32);
    }
    if music_playback_state(this, 0) == PLAYBACK_PLAYING {
        1.0
    } else {
        0.0
    }
}

extern "C" fn music_set_current_rate(this: Id, _: Sel, rate: f32) {
    property_set(this, "currentPlaybackRate", rate.to_bits() as u64);
}

fn replace_queue(this: Id, items: &[Id]) {
    let stored = collections::array_from(items);
    property_set_object(this, "queueItems", stored);
    counted::release(stored);
    property_set(this, "currentPlaybackTime", 0.0f64.to_bits());
    select_queue_index(this, items, 0);
}

extern "C" fn music_set_queue_query(this: Id, _: Sel, query: Id) {
    let items = if query == 0 {
        Vec::new()
    } else {
        collections::array_items(runtime::send(query, "items", &[]))
    };
    replace_queue(this, &items);
}

extern "C" fn music_set_queue_collection(this: Id, _: Sel, collection: Id) {
    let items = if collection == 0 {
        Vec::new()
    } else {
        collections::array_items(runtime::send(collection, "items", &[]))
    };
    replace_queue(this, &items);
}

extern "C" fn music_play(this: Id, _: Sel) {
    if queue_items(this).is_empty() && music_now_playing_item(this, 0) == 0 {
        property_set(this, "playbackState", PLAYBACK_STOPPED as u64);
    } else {
        property_set(this, "playbackState", PLAYBACK_PLAYING as u64);
    }
}

extern "C" fn music_pause(this: Id, _: Sel) {
    if music_playback_state(this, 0) == PLAYBACK_PLAYING {
        property_set(this, "playbackState", PLAYBACK_PAUSED as u64);
    }
}

extern "C" fn music_stop(this: Id, _: Sel) {
    property_set(this, "playbackState", PLAYBACK_STOPPED as u64);
    property_set(this, "currentPlaybackTime", 0.0f64.to_bits());
}

extern "C" fn music_skip_next(this: Id, _: Sel) {
    let items = queue_items(this);
    let current = music_index_of_now_playing(this, 0);
    if current != NOT_FOUND && current + 1 < items.len() {
        select_queue_index(this, &items, current + 1);
    } else {
        select_queue_index(this, &items, NOT_FOUND);
        property_set(this, "playbackState", PLAYBACK_STOPPED as u64);
    }
    property_set(this, "currentPlaybackTime", 0.0f64.to_bits());
}

extern "C" fn music_skip_beginning(this: Id, _: Sel) {
    property_set(this, "currentPlaybackTime", 0.0f64.to_bits());
}

extern "C" fn music_skip_previous(this: Id, _: Sel) {
    let items = queue_items(this);
    let current = music_index_of_now_playing(this, 0);
    if current != NOT_FOUND && current > 0 {
        select_queue_index(this, &items, current - 1);
    }
    property_set(this, "currentPlaybackTime", 0.0f64.to_bits());
}

extern "C" fn music_begin_notifications(this: Id, _: Sel) {
    let count = property_get(this, "notificationDepth").unwrap_or(0);
    property_set(this, "notificationDepth", count.saturating_add(1));
}

extern "C" fn music_end_notifications(this: Id, _: Sel) {
    let count = property_get(this, "notificationDepth").unwrap_or(0);
    property_set(this, "notificationDepth", count.saturating_sub(1));
}

fn make_query(grouping: isize, predicates: &[(&str, i64, isize)]) -> Id {
    let query = runtime::alloc_instance(runtime::class_named("MPMediaQuery"));
    property_set(query, "groupingType", grouping as u64);
    let predicate_class = runtime::class_named("MPMediaPropertyPredicate");
    for &(property, value, comparison) in predicates {
        let entry = runtime::send(
            predicate_class,
            "predicateWithValue:forProperty:comparisonType:",
            &[
                collections::number_int(value),
                string::make(property),
                comparison as usize,
            ],
        );
        query_add_predicate(query, 0, entry);
    }
    counted::autorelease(query)
}

extern "C" fn query_songs(_: Class, _: Sel) -> Id {
    make_query(GROUPING_TITLE, &[("mediaType", QUERY_TYPE_SONGS, COMPARISON_EQUAL)])
}

extern "C" fn query_albums(_: Class, _: Sel) -> Id {
    make_query(GROUPING_ALBUM, &[("mediaType", QUERY_TYPE_SONGS, COMPARISON_EQUAL)])
}

extern "C" fn query_artists(_: Class, _: Sel) -> Id {
    make_query(
        GROUPING_ARTIST,
        &[
            ("mediaType", QUERY_TYPE_SONGS, COMPARISON_EQUAL),
            ("isCompilation", 0, COMPARISON_COMPILATION),
        ],
    )
}

extern "C" fn query_playlists(_: Class, _: Sel) -> Id {
    make_query(GROUPING_PLAYLIST, &[])
}

extern "C" fn query_podcasts(_: Class, _: Sel) -> Id {
    make_query(
        GROUPING_PODCAST,
        &[("mediaType", QUERY_TYPE_PODCASTS, COMPARISON_EQUAL)],
    )
}

extern "C" fn query_audiobooks(_: Class, _: Sel) -> Id {
    make_query(
        GROUPING_ALBUM,
        &[("mediaType", QUERY_TYPE_AUDIOBOOKS, COMPARISON_EQUAL)],
    )
}

extern "C" fn query_compilations(_: Class, _: Sel) -> Id {
    make_query(
        GROUPING_ALBUM,
        &[
            ("mediaType", QUERY_TYPE_SONGS, COMPARISON_EQUAL),
            ("isCompilation", 1, COMPARISON_COMPILATION),
        ],
    )
}

extern "C" fn query_composers(_: Class, _: Sel) -> Id {
    make_query(GROUPING_COMPOSER, &[("mediaType", QUERY_TYPE_SONGS, COMPARISON_EQUAL)])
}

extern "C" fn query_genres(_: Class, _: Sel) -> Id {
    make_query(GROUPING_GENRE, &[("mediaType", QUERY_TYPE_SONGS, COMPARISON_EQUAL)])
}

extern "C" fn query_init_with_predicates(this: Id, _: Sel, predicates: Id) -> Id {
    query_set_predicates(this, 0, predicates);
    this
}

extern "C" fn query_predicates(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "filterPredicates").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        runtime::send(runtime::class_named("NSSet"), "set", &[])
    }
}

extern "C" fn query_set_predicates(this: Id, _: Sel, predicates: Id) {
    if predicates == 0 {
        property_set_object(this, "filterPredicates", 0);
        return;
    }
    let copied = runtime::send(
        runtime::send(runtime::class_named("NSMutableSet"), "alloc", &[]),
        "initWithSet:",
        &[predicates],
    );
    property_set_object(this, "filterPredicates", copied);
    counted::release(copied);
}

fn ensure_predicate_set(this: Id) -> Id {
    let stored = property_get(this, "filterPredicates").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let created = runtime::send(
        runtime::send(runtime::class_named("NSMutableSet"), "alloc", &[]),
        "init",
        &[],
    );
    property_set_object(this, "filterPredicates", created);
    counted::release(created);
    created
}

extern "C" fn query_add_predicate(this: Id, _: Sel, predicate: Id) {
    if predicate != 0 {
        runtime::send(ensure_predicate_set(this), "addObject:", &[predicate]);
    }
}

extern "C" fn query_remove_predicate(this: Id, _: Sel, predicate: Id) {
    let stored = property_get(this, "filterPredicates").unwrap_or(0) as Id;
    if stored != 0 && predicate != 0 {
        runtime::send(stored, "removeObject:", &[predicate]);
    }
}

extern "C" fn library_last_modified(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "lastModifiedDate").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let created = extras::date(0.0);
    property_set_object(this, "lastModifiedDate", created);
    counted::release(created);
    created
}

extern "C" fn entity_value_for_property(_: Id, _: Sel, _property: Id) -> Id {
    0
}

extern "C" fn entity_persistent_id(_: Id, _: Sel) -> u64 {
    0
}

extern "C" fn class_return_true(_: Class, _: Sel, _: Id) -> bool {
    true
}

extern "C" fn ignore_two_objects(_: Id, _: Sel, _: Id, _: Id) {}

extern "C" fn collection_with_items(class: Class, _: Sel, items: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let initialized = runtime::send(allocated, "initWithItems:", &[items]);
    if initialized == 0 {
        0
    } else {
        counted::autorelease(initialized)
    }
}

extern "C" fn collection_init_with_items(this: Id, _: Sel, items: Id) -> Id {
    let list = collections::array_items(items);
    let stored = collections::array_from(&list);
    property_set_object(this, "items", stored);
    counted::release(stored);
    this
}

extern "C" fn collection_items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&collections::array_items(property_get(this, "items").unwrap_or(0) as Id))
}

extern "C" fn collection_representative(this: Id, _: Sel) -> Id {
    collections::array_items(property_get(this, "items").unwrap_or(0) as Id)
        .first()
        .copied()
        .unwrap_or(0)
}

extern "C" fn collection_count(this: Id, _: Sel) -> usize {
    collections::array_items(property_get(this, "items").unwrap_or(0) as Id).len()
}

extern "C" fn collection_media_types(this: Id, _: Sel) -> usize {
    if collection_count(this, 0) == 0 {
        0
    } else {
        MEDIA_TYPE_MUSIC
    }
}

extern "C" fn predicate_with_value(class: Class, selector: Sel, value: Id, property: Id) -> Id {
    predicate_with_value_type(class, selector, value, property, 0)
}

extern "C" fn predicate_with_value_type(class: Class, _: Sel, value: Id, property: Id, comparison: isize) -> Id {
    let predicate = runtime::alloc_instance(class);
    property_set_object(predicate, "value", value);
    property_set_object(predicate, "property", property);
    property_set(predicate, "comparisonType", comparison as u64);
    counted::autorelease(predicate)
}

extern "C" fn predicate_property(this: Id, _: Sel) -> Id {
    property_get(this, "property").unwrap_or(0) as Id
}

extern "C" fn predicate_value(this: Id, _: Sel) -> Id {
    property_get(this, "value").unwrap_or(0) as Id
}

extern "C" fn predicate_comparison(this: Id, _: Sel) -> isize {
    property_get(this, "comparisonType").unwrap_or(0) as isize
}

extern "C" fn volume_size_that_fits(_: Id, _: Sel, size: Size) -> Size {
    Size {
        width: if size.width > 0.0 {
            size.width
        } else {
            DEFAULT_VOLUME_VIEW_WIDTH
        },
        height: DEFAULT_VOLUME_VIEW_HEIGHT,
    }
}
