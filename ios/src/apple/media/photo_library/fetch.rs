//! `PHAsset`, `PHAssetCollection` and the fetches that find them, with `PHFetchOptions`.
//!
//! Used by `super` and its other modules. Uses `super::{store, access}`, `photo_kit` for `PHFetchResult`,
//! and `NSPredicate` and the sort descriptors the game gives.
//!
//! Each asset has one object for as long as the game runs, whose values are brought up to date by every fetch.
//! Albums are the ones the game made, the phone's folders, and Apple's smart albums.
//!
//! Main parts, in order: asset objects, albums, `Wishes` (the fetch options), fetches with what is needed to
//! run them again, asset resources, and `register`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::access;
use super::store::{self, Item};
use super::{date, text};
use crate::apple::core_data::{collections, string};
use crate::apple::media::photo_kit::make_fetch_result;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The property by which an object is known to be one of ours.
const KEY: &str = "photoKey";
const COLLECTION_END: &str = "/L0/040";
/// `PHAssetMediaType`.
pub(super) const PICTURE: isize = 1;
pub(super) const FILM: isize = 2;
/// `PHAssetMediaSubtypePhotoScreenshot`.
const SCREENSHOT: u64 = 4;
/// `PHAssetCollectionType` and `PHAssetCollectionSubtype`.
const ALBUM: isize = 1;
const SMART: isize = 2;
const REGULAR: isize = 2;
const VIDEOS: isize = 202;
const FAVORITES: isize = 203;
const RECENTS: isize = 209;
const SCREENSHOTS: isize = 211;
const ANY: isize = isize::MAX;
const SMART_ALBUMS: [(isize, &str); 4] = [
    (RECENTS, "Recents"),
    (FAVORITES, "Favorites"),
    (VIDEOS, "Videos"),
    (SCREENSHOTS, "Screenshots"),
];
/// Results remembered so that a change can be told against them.
const MOST_REMEMBERED: usize = 64;

// ----- Assets -----

static ASSETS: Mutex<Option<HashMap<String, (Id, Item)>>> = Mutex::new(None);

fn assets() -> MutexGuard<'static, Option<HashMap<String, (Id, Item)>>> {
    ASSETS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn set_text(object: Id, key: &'static str, value: &str) {
    property_set_object(object, key, string::hand_out(value));
}

fn fill(asset: Id, item: &Item) {
    set_text(asset, KEY, &item.key);
    set_text(asset, "localIdentifier", &store::identifier_of(&item.key));
    let kind = if item.film { FILM } else { PICTURE };
    property_set(asset, "mediaType", kind as u64);
    property_set(asset, "playbackStyle", if item.film { 4 } else { 1 });
    let screenshot = item.folder.contains("Screenshots");
    property_set(asset, "mediaSubtypes", if screenshot { SCREENSHOT } else { 0 });
    property_set(asset, "pixelWidth", item.width as u64);
    property_set(asset, "pixelHeight", item.height as u64);
    property_set_object(asset, "creationDate", date(item.taken));
    property_set_object(asset, "modificationDate", date(item.modified));
    property_set_object(asset, "addedDate", date(item.added));
    property_set(asset, "duration", item.duration.to_bits());
    property_set(asset, "favorite", u64::from(item.favorite));
    // `PHAssetSourceTypeUserLibrary`.
    property_set(asset, "sourceType", 1);
}

/// The one object of an asset, and whether what it says changed just now.
pub(super) fn asset(item: &Item) -> (Id, bool) {
    let known = assets()
        .as_ref()
        .and_then(|all| all.get(&item.key).map(|(object, held)| (*object, held == item)));
    let (object, same) = match known {
        Some(known) => known,
        None => {
            let made = runtime::alloc_instance(runtime::class_named("PHAsset"));
            (made, false)
        }
    };
    if !same {
        fill(object, item);
        assets()
            .get_or_insert_with(HashMap::new)
            .insert(item.key.clone(), (object, item.clone()));
    }
    (object, known.is_some() && !same)
}

/// The asset behind an object a game holds.
pub(super) fn item_of(asset: Id) -> Option<Item> {
    let key = text(property_get(asset, KEY).unwrap_or(0) as Id);
    assets().as_ref()?.get(&key).map(|(_, item)| item.clone())
}

pub(super) fn key_of_object(asset: Id) -> Option<String> {
    item_of(asset).map(|item| item.key)
}

fn objects(items: &[Item]) -> Vec<Id> {
    items.iter().map(|item| asset(item).0).collect()
}

/// Where the asset was taken, read when first asked and only if Android lets the game know.
extern "C" fn location(this: Id, _: Sel) -> Id {
    if property_get(this, "placeAsked").is_none() {
        property_set(this, "placeAsked", 1);
        if let Some((latitude, longitude)) = item_of(this).and_then(|item| store::place(&item.key)) {
            let place = runtime::alloc_instance(runtime::class_named("CLLocation"));
            let selector = runtime::sel("initWithLatitude:longitude:");
            if let Some(implementation) = runtime::imp_for(place, selector) {
                // SAFETY: that method takes two doubles and answers the object.
                let start: extern "C" fn(Id, Sel, f64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
                let place = start(place, selector, latitude, longitude);
                property_set_object(this, "location", place);
                counted::release(place);
            }
        }
    }
    property_get(this, "location").unwrap_or(0) as Id
}

/// The file's name, which games read by key.
extern "C" fn filename(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| string::hand_out(&item.name))
}

/// Deleting (1) and changing what is said of it (3).
extern "C" fn takes_edit(_: Id, _: Sel, operation: isize) -> bool {
    matches!(operation, 1 | 3)
}

// ----- Albums -----

static COLLECTIONS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// One album: what names it, its `PHAssetCollectionType`, subtype and title, and what is in it.
struct Album {
    name: String,
    kind: isize,
    subtype: isize,
    title: String,
    items: Vec<Item>,
}

/// What of `items` is in the album this name stands for. The game's own albums are named by the identifier
/// their change request gave, the others by what they are.
fn contents(name: &str, items: &[Item]) -> Vec<Item> {
    let own = store::with_memory(|memory| {
        let album = memory.albums.iter().find(|album| album.id == name);
        album.map(|album| album.keys.clone())
    });
    if let Some(keys) = own {
        return keys
            .iter()
            .filter_map(|key| items.iter().find(|item| item.key == *key).cloned())
            .collect();
    }
    let (sort, id) = name
        .strip_suffix(COLLECTION_END)
        .unwrap_or(name)
        .split_once(':')
        .unwrap_or_default();
    let filtered =
        |keep: &dyn Fn(&Item) -> bool| -> Vec<Item> { items.iter().filter(|item| keep(item)).cloned().collect() };
    match sort {
        "bucket" => filtered(&|item| item.bucket == id),
        "smart" => match id.parse() {
            Ok(RECENTS) => items.to_vec(),
            Ok(FAVORITES) => filtered(&|item| item.favorite),
            Ok(VIDEOS) => filtered(&|item| item.film),
            Ok(SCREENSHOTS) => filtered(&|item| item.folder.contains("Screenshots")),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// Every album of one `PHAssetCollectionType`.
fn albums(kind: isize, items: &[Item]) -> Vec<Album> {
    let made = |name: String, subtype: isize, title: String| Album {
        items: contents(&name, items),
        name,
        kind,
        subtype,
        title,
    };
    if kind == SMART {
        let smart = SMART_ALBUMS.iter();
        return smart
            .map(|&(subtype, title)| made(format!("smart:{subtype}{COLLECTION_END}"), subtype, title.into()))
            .collect();
    }
    if kind != ALBUM {
        return Vec::new();
    }
    let own = store::with_memory(|memory| memory.albums.clone());
    let mut all: Vec<Album> = own
        .iter()
        .map(|album| made(album.id.clone(), REGULAR, album.title.clone()))
        .collect();
    let mut folders: Vec<(&str, &str)> = items
        .iter()
        .map(|item| (item.bucket.as_str(), item.bucket_name.as_str()))
        .collect();
    folders.sort_unstable();
    folders.dedup();
    for (bucket, title) in folders {
        // A folder the game's own album fills is that album.
        if !title.is_empty() && !own.iter().any(|album| album.title == title) {
            all.push(made(format!("bucket:{bucket}{COLLECTION_END}"), REGULAR, title.into()));
        }
    }
    all
}

fn collection(album: &Album) -> Id {
    let known = COLLECTIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&album.name).copied());
    let object = known.unwrap_or_else(|| {
        let made = runtime::alloc_instance(runtime::class_named("PHAssetCollection"));
        let mut all = COLLECTIONS.lock().unwrap_or_else(PoisonError::into_inner);
        *all.get_or_insert_with(HashMap::new)
            .entry(album.name.clone())
            .or_insert(made)
    });
    set_text(object, "localIdentifier", &album.name);
    set_text(object, "localizedTitle", &album.title);
    property_set(object, "assetCollectionType", album.kind as u64);
    property_set(object, "assetCollectionSubtype", album.subtype as u64);
    property_set(object, "estimatedAssetCount", album.items.len() as u64);
    property_set(object, "canContainAssets", 1);
    let start = album.items.iter().map(|item| item.taken).reduce(f64::min);
    let end = album.items.iter().map(|item| item.taken).reduce(f64::max);
    property_set_object(object, "startDate", date(start.unwrap_or(0.0)));
    property_set_object(object, "endDate", date(end.unwrap_or(0.0)));
    object
}

/// The identifier of an album object of ours.
pub(super) fn album_name(collection: Id) -> String {
    text(property_get(collection, "localIdentifier").unwrap_or(0) as Id)
}

// ----- Options -----

/// An object held for as long as a fetch may be run again.
struct Held(Id);

impl Held {
    fn new(object: Id) -> Held {
        if object != 0 {
            counted::retain(object);
        }
        Held(object)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if self.0 != 0 {
            counted::release(self.0);
        }
    }
}

/// What `PHFetchOptions` ask.
pub(super) struct Wishes {
    predicate: Held,
    order: Held,
    limit: usize,
}

impl Wishes {
    fn of(options: Id) -> Wishes {
        let asked = |name: &str| match options {
            0 => 0,
            options => runtime::send(options, name, &[]),
        };
        Wishes {
            predicate: Held::new(asked("predicate")),
            order: Held::new(asked("sortDescriptors")),
            limit: asked("fetchLimit"),
        }
    }

    fn narrowed(&self, mut found: Vec<Id>) -> Vec<Id> {
        if self.predicate.0 != 0 {
            found.retain(|&object| runtime::send(self.predicate.0, "evaluateWithObject:", &[object]) & 0xFF != 0);
        }
        if self.order.0 != 0 && !collections::array_items(self.order.0).is_empty() {
            let list = collections::array_autoreleased(&found);
            let sorted = runtime::send(list, "sortedArrayUsingDescriptors:", &[self.order.0]);
            found = collections::array_items(sorted);
        }
        if self.limit > 0 {
            found.truncate(self.limit);
        }
        found
    }
}

// ----- Fetches -----

/// What a fetch looks for.
pub(super) enum Scope {
    Assets,
    Media(isize),
    Named(Vec<String>),
    Within(String),
    Albums { kind: isize, subtype: isize },
    AlbumsNamed(Vec<String>),
    Holding { kind: isize, key: String },
}

/// The objects a fetch finds now, the oldest asset first unless the game asks otherwise.
pub(super) fn find(scope: &Scope, wishes: &Wishes) -> Vec<Id> {
    if !access::readable() {
        // An iPhone asks the player by itself the first time; this fetch finds nothing.
        access::request(access::READ_WRITE, |_| {});
        return Vec::new();
    }
    let items = store::list();
    let chosen = |keep: &dyn Fn(&Item) -> bool| {
        let kept: Vec<Item> = items.iter().filter(|item| keep(item)).cloned().collect();
        objects(&kept)
    };
    let collected = |all: Vec<Album>| -> Vec<Id> { all.iter().map(collection).collect() };
    let every = || {
        [ALBUM, SMART]
            .iter()
            .flat_map(|&kind| albums(kind, &items))
            .collect::<Vec<_>>()
    };
    let found = match scope {
        Scope::Assets => objects(&items),
        Scope::Media(kind) => chosen(&|item| *kind == if item.film { FILM } else { PICTURE }),
        Scope::Named(keys) => chosen(&|item| keys.contains(&item.key)),
        Scope::Within(name) => objects(&contents(name, &items)),
        Scope::Albums { kind, subtype } => {
            let mut all = albums(*kind, &items);
            all.retain(|album| *subtype == ANY || album.subtype == *subtype);
            collected(all)
        }
        Scope::AlbumsNamed(names) => {
            let mut all = every();
            all.retain(|album| names.contains(&album.name));
            collected(all)
        }
        Scope::Holding { kind, key } => {
            let mut all = albums(*kind, &items);
            all.retain(|album| album.items.iter().any(|item| item.key == *key));
            collected(all)
        }
    };
    wishes.narrowed(found)
}

/// The same without options.
pub(super) fn plain(scope: &Scope) -> Vec<Id> {
    find(scope, &Wishes::of(0))
}

/// Every album the game may see, of its own and the phone's.
pub(super) fn user_album_objects() -> Vec<Id> {
    plain(&Scope::Albums {
        kind: ALBUM,
        subtype: ANY,
    })
}

/// A fetch that can be run again.
pub(super) type Query = Arc<(Scope, Wishes)>;

static RESULTS: Mutex<Vec<(Id, Query)>> = Mutex::new(Vec::new());

fn results() -> MutexGuard<'static, Vec<(Id, Query)>> {
    RESULTS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How a result was found.
pub(super) fn query_of(result: Id) -> Option<Query> {
    results()
        .iter()
        .find(|(held, _)| *held == result)
        .map(|(_, query)| query.clone())
}

/// Remembers how `result` was found, forgetting the oldest beyond a limit.
pub(super) fn remember(result: Id, query: Query) {
    let forgotten: Vec<(Id, Query)> = {
        let mut all = results();
        all.retain(|(held, _)| *held != result);
        all.push((result, query));
        let extra = all.len().saturating_sub(MOST_REMEMBERED);
        all.drain(..extra).collect()
    };
    // Let go of outside the lock: that sends messages.
    drop(forgotten);
}

/// A fetch result is gone.
pub(super) fn forget(result: Id) {
    let forgotten: Vec<(Id, Query)> = {
        let mut all = results();
        let (gone, kept) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|(held, _)| *held == result);
        *all = kept;
        gone
    };
    // Let go of outside the lock: that sends messages.
    drop(forgotten);
}

fn fetch(scope: Scope, options: Id) -> Id {
    let query = Arc::new((scope, Wishes::of(options)));
    let result = make_fetch_result(find(&query.0, &query.1));
    remember(result, query);
    result
}

fn texts(list: Id) -> Vec<String> {
    match list {
        0 => Vec::new(),
        list => collections::array_items(list).into_iter().map(text).collect(),
    }
}

extern "C" fn all_assets(_: Class, _: Sel, options: Id) -> Id {
    fetch(Scope::Assets, options)
}

extern "C" fn assets_of_type(_: Class, _: Sel, kind: isize, options: Id) -> Id {
    fetch(Scope::Media(kind), options)
}

extern "C" fn assets_named(_: Class, _: Sel, identifiers: Id, options: Id) -> Id {
    let keys = texts(identifiers).iter().map(|name| store::key_of(name)).collect();
    fetch(Scope::Named(keys), options)
}

/// The old addresses of `ALAssetsLibrary` name the key.
extern "C" fn assets_at(_: Class, _: Sel, urls: Id, options: Id) -> Id {
    let keys = match urls {
        0 => Vec::new(),
        list => collections::array_items(list)
            .into_iter()
            .filter_map(super::assets_library::key_of_url)
            .collect(),
    };
    fetch(Scope::Named(keys), options)
}

extern "C" fn assets_in(_: Class, _: Sel, collection: Id, options: Id) -> Id {
    fetch(Scope::Within(album_name(collection)), options)
}

extern "C" fn albums_of(_: Class, _: Sel, kind: isize, subtype: isize, options: Id) -> Id {
    fetch(Scope::Albums { kind, subtype }, options)
}

extern "C" fn albums_named(_: Class, _: Sel, identifiers: Id, options: Id) -> Id {
    fetch(Scope::AlbumsNamed(texts(identifiers)), options)
}

extern "C" fn albums_holding(_: Class, _: Sel, asset: Id, kind: isize, options: Id) -> Id {
    let key = key_of_object(asset).unwrap_or_default();
    fetch(Scope::Holding { kind, key }, options)
}

extern "C" fn user_albums(_: Class, _: Sel, options: Id) -> Id {
    let (kind, subtype) = (ALBUM, ANY);
    fetch(Scope::Albums { kind, subtype }, options)
}

// ----- Resources -----

/// An asset has one resource, its file.
extern "C" fn resources_of(_: Class, _: Sel, asset: Id) -> Id {
    let Some(item) = item_of(asset) else {
        return collections::array_autoreleased(&[]);
    };
    let resource = counted::autorelease(runtime::alloc_instance(runtime::class_named("PHAssetResource")));
    set_text(resource, KEY, &item.key);
    set_text(resource, "originalFilename", &item.name);
    set_text(resource, "filename", &item.name);
    set_text(resource, "assetLocalIdentifier", &store::identifier_of(&item.key));
    set_text(resource, "uniformTypeIdentifier", super::images::type_of(&item.name));
    // `PHAssetResourceTypePhoto` and `PHAssetResourceTypeVideo`.
    property_set(resource, "type", if item.film { 2 } else { 1 });
    property_set(resource, "pixelWidth", item.width as u64);
    property_set(resource, "pixelHeight", item.height as u64);
    property_set(resource, "dataSize", item.size);
    collections::array_autoreleased(&[resource])
}

pub(super) fn key_of_resource(resource: Id) -> String {
    text(property_get(resource, KEY).unwrap_or(0) as Id)
}

pub(super) fn register() {
    let asset_class = runtime::class_named("PHAsset");
    class_methods(
        asset_class,
        &[
            ("fetchAssetsWithOptions:", all_assets as usize),
            ("fetchAssetsWithMediaType:options:", assets_of_type as usize),
            ("fetchAssetsWithLocalIdentifiers:options:", assets_named as usize),
            ("fetchAssetsInAssetCollection:options:", assets_in as usize),
            ("fetchKeyAssetsInAssetCollection:options:", assets_in as usize),
            ("fetchAssetsWithALAssetURLs:options:", assets_at as usize),
        ],
    );
    methods(
        asset_class,
        &[
            ("location", location as usize),
            ("filename", filename as usize),
            ("canPerformEditOperation:", takes_edit as usize),
        ],
    );
    class_methods(
        runtime::class_named("PHCollection"),
        &[("fetchTopLevelUserCollectionsWithOptions:", user_albums as usize)],
    );
    class_methods(
        runtime::class_named("PHAssetCollection"),
        &[
            ("fetchAssetCollectionsWithType:subtype:options:", albums_of as usize),
            (
                "fetchAssetCollectionsWithLocalIdentifiers:options:",
                albums_named as usize,
            ),
            (
                "fetchAssetCollectionsContainingAsset:withType:options:",
                albums_holding as usize,
            ),
        ],
    );
    class_methods(
        runtime::class_named("PHAssetResource"),
        &[("assetResourcesForAsset:", resources_of as usize)],
    );
}
