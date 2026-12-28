//! `performChanges:` and its change requests: adding pictures and films, albums, favourites and deleting.
//!
//! Used by `super` and `super::saving`. Uses `super::{store, fetch, access, observer}` and `photo_kit` for
//! placeholders.
//!
//! The game's block is run first, its requests are noted, and they are carried out afterwards. Adding needs
//! the right to add; all else the right to read and write. Deleting, and marking what another app made as a
//! favourite, put up Android's own question.
//!
//! Main parts, in order: what is noted, running the block, carrying out, the requests' methods, and
//! `register`.

use std::cell::RefCell;
use std::sync::mpsc;

use super::access::{self, ADD_ONLY, READ_WRITE};
use super::fetch::Scope;
use super::store::{self, Album};
use super::{error, fetch, observer, path_of, text, Kept, CANCELLED_ERROR, DENIED_ERROR, INVALID_RESOURCE_ERROR};
use crate::apple::core_data::{data, string};
use crate::apple::graphics::drawing::ui_image::ui_image_jpeg_representation;
use crate::apple::media::photo_kit::make_placeholder;
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const JPEG_QUALITY: f64 = 0.95;

/// What a new asset is made from.
pub(super) enum Source {
    Picture(Vec<u8>, &'static str),
    File(String, bool),
}

/// What one change request asks.
enum Change {
    /// A new asset; the request holds its placeholder, date and favourite.
    Create {
        request: Id,
        source: Option<Source>,
    },
    /// A favourite mark set on an asset that is there.
    Edit {
        request: Id,
        key: String,
    },
    /// An album, new or there; `add` and `remove` name keys or placeholders.
    Album {
        request: Id,
        id: String,
        new: bool,
        add: Vec<String>,
        remove: Vec<String>,
        /// Names to stand together from a place on.
        places: Vec<(Vec<String>, usize)>,
    },
    DeleteAssets(Vec<String>),
    DeleteAlbums(Vec<String>),
}

thread_local! {
    /// The changes of the block this thread runs now.
    static NOTED: RefCell<Option<Vec<Change>>> = const { RefCell::new(None) };
}

fn note(change: Change) {
    NOTED.with(|noted| {
        if let Some(list) = noted.borrow_mut().as_mut() {
            list.push(change);
        }
    });
}

/// Changes the request's note, if it was made in the block that runs now.
fn amend(request: Id, work: impl FnOnce(&mut Change)) {
    NOTED.with(|noted| {
        let mut noted = noted.borrow_mut();
        let found = noted.as_mut().and_then(|list| {
            list.iter_mut().find(|change| {
                matches!(change, Change::Create { request: of, .. } | Change::Album { request: of, .. } if *of == request)
            })
        });
        if let Some(change) = found {
            work(change);
        }
    });
}

// ----- Running the block -----

/// Runs the game's change block and gives what it asked for.
fn run(block: usize) -> Vec<Change> {
    if block == 0 {
        return Vec::new();
    }
    let outer = NOTED.with(|noted| noted.borrow_mut().replace(Vec::new()));
    let pool = counted::pool_mark();
    // SAFETY: a change block takes nothing but itself.
    let call: extern "C" fn(usize) = unsafe { std::mem::transmute((*(block as *const BlockHeader)).invoke) };
    call(block);
    let noted = NOTED.with(|noted| std::mem::replace(&mut *noted.borrow_mut(), outer));
    let noted = noted.unwrap_or_default();
    // The requests are read after the pool goes.
    for change in &noted {
        if let Change::Create { request, .. } | Change::Edit { request, .. } | Change::Album { request, .. } = change {
            counted::retain(*request);
        }
    }
    counted::pool_drain(pool);
    noted
}

fn release_requests(changes: &[Change]) {
    for change in changes {
        if let Change::Create { request, .. } | Change::Edit { request, .. } | Change::Album { request, .. } = change {
            counted::release(*request);
        }
    }
}

/// Adding alone is all some changes need.
fn level_of(changes: &[Change]) -> isize {
    let adds = changes.iter().all(|change| matches!(change, Change::Create { .. }));
    if adds {
        ADD_ONLY
    } else {
        READ_WRITE
    }
}

/// Whether the changes wait for a question of Android's.
fn asks_android(changes: &[Change]) -> bool {
    changes
        .iter()
        .any(|change| matches!(change, Change::DeleteAssets(_) | Change::Edit { .. }))
}

// ----- Carrying out -----

fn placeholder_of(request: Id, name: &'static str) -> String {
    let placeholder = property_get(request, name).unwrap_or(0) as Id;
    text(property_get(placeholder, "localIdentifier").unwrap_or(0) as Id)
}

fn date_of(request: Id) -> Option<f64> {
    let date = property_get(request, "creationDate").unwrap_or(0) as Id;
    (date != 0).then(|| {
        // `-timeIntervalSince1970` answers a number with a fraction.
        let selector = runtime::sel("timeIntervalSince1970");
        runtime::imp_for(date, selector).map_or(0.0, |implementation| {
            // SAFETY: that method takes nothing and answers a double.
            let get: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            get(date, selector)
        })
    })
}

fn unix_now() -> f64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0.0, |since| since.as_secs_f64())
}

/// Writes a new asset into the library; its key, or nothing where it can't be read or written.
pub(super) fn add(source: &Source, album: &str, taken: Option<f64>, favorite: bool) -> Option<String> {
    let taken = taken.unwrap_or_else(unix_now);
    let millis = (taken * 1000.0) as i64;
    match source {
        Source::Picture(bytes, ending) => {
            let name = format!("IMG_{millis}.{ending}");
            let folder = crate::apple::core_data::foundation::bundle::home();
            let file = format!("{folder}/tmp/{name}");
            std::fs::write(&file, bytes).ok()?;
            let key = store::save(false, &file, album, &name, taken, favorite);
            let _ = std::fs::remove_file(&file);
            key
        }
        Source::File(path, film) => {
            let ending = path.rsplit_once('.').map_or("", |(_, ending)| ending);
            let ending = match ending {
                "" if *film => "mov",
                "" => "jpg",
                ending => ending,
            };
            let kind = if *film { "VID" } else { "IMG" };
            store::save(
                *film,
                path,
                album,
                &format!("{kind}_{millis}.{ending}"),
                taken,
                favorite,
            )
        }
    }
}

/// The key a note's name stands for: a key already, or a placeholder of this change block.
fn resolve(name: &str, made: &[(String, String)]) -> String {
    let new = made.iter().find(|(placeholder, _)| placeholder == name);
    new.map_or_else(|| name.to_string(), |(_, key)| key.clone())
}

fn wait(start: impl FnOnce(mpsc::Sender<bool>)) -> bool {
    let (tell, hear) = mpsc::channel();
    start(tell);
    hear.recv().unwrap_or(false)
}

/// Carries the changes out. With `wait_for_android` the thread waits for its questions' answers.
fn apply(changes: &[Change], wait_for_android: bool) -> Result<(), isize> {
    // Placeholders of the new assets, with the keys they got.
    let mut made: Vec<(String, String)> = Vec::new();
    for change in changes {
        let Change::Create { request, source } = change else {
            continue;
        };
        let placeholder = placeholder_of(*request, "placeholderForCreatedAsset");
        // Into the folder of an album it is put in by the same block.
        let album = changes.iter().find_map(|other| match other {
            Change::Album { request, add, .. } if add.contains(&placeholder) => {
                Some(text(property_get(*request, "title").unwrap_or(0) as Id))
            }
            _ => None,
        });
        let favorite = property_get(*request, "favorite").unwrap_or(0) != 0;
        let key = source
            .as_ref()
            .and_then(|source| add(source, &album.unwrap_or_default(), date_of(*request), favorite))
            .ok_or(INVALID_RESOURCE_ERROR)?;
        store::with_memory(|memory| memory.names.insert(key.clone(), placeholder.clone()));
        made.push((placeholder, key));
    }
    for change in changes {
        match change {
            Change::Album {
                request,
                id,
                new,
                add,
                remove,
                places,
            } => {
                let title = property_get(*request, "title").map(|title| text(title as Id));
                let add: Vec<String> = add.iter().map(|name| resolve(name, &made)).collect();
                let remove: Vec<String> = remove.iter().map(|name| resolve(name, &made)).collect();
                store::with_memory(|memory| {
                    if *new {
                        memory.albums.push(Album {
                            id: id.clone(),
                            title: title.clone().unwrap_or_default(),
                            keys: Vec::new(),
                        });
                    }
                    if let Some(album) = memory.albums.iter_mut().find(|album| album.id == *id) {
                        if let Some(title) = title {
                            album.title = title;
                        }
                        album.keys.retain(|key| !remove.contains(key));
                        for key in add {
                            if !album.keys.contains(&key) {
                                album.keys.push(key);
                            }
                        }
                        for (names, place) in places {
                            let moved: Vec<String> = names.iter().map(|name| resolve(name, &made)).collect();
                            let (mut taken, mut rest): (Vec<String>, Vec<String>) =
                                album.keys.drain(..).partition(|key| moved.contains(key));
                            let at = (*place).min(rest.len());
                            rest.splice(at..at, taken.drain(..));
                            album.keys = rest;
                        }
                    }
                });
            }
            Change::DeleteAlbums(ids) => {
                store::with_memory(|memory| memory.albums.retain(|album| !ids.contains(&album.id)));
            }
            Change::Edit { request, key } => {
                // Only a mark that was set and differs is asked about.
                let Some(favorite) = property_get(*request, "favorite") else {
                    continue;
                };
                let done = |tell: mpsc::Sender<bool>| {
                    store::set_favorite(std::slice::from_ref(key), favorite != 0, move |done| {
                        let _ = tell.send(done);
                    });
                };
                if !wait_for_android {
                    store::set_favorite(std::slice::from_ref(key), favorite != 0, |_| {});
                } else if !wait(done) {
                    return Err(CANCELLED_ERROR);
                }
            }
            Change::DeleteAssets(keys) => {
                if !wait_for_android {
                    store::delete(keys, |_| {});
                } else if !wait(|tell| {
                    store::delete(keys, move |done| {
                        let _ = tell.send(done);
                    });
                }) {
                    return Err(CANCELLED_ERROR);
                }
            }
            Change::Create { .. } => {}
        }
    }
    Ok(())
}

fn tell_observers(changes: &[Change], outcome: Result<(), isize>) {
    if outcome.is_ok() {
        let albums = changes
            .iter()
            .any(|change| matches!(change, Change::Album { .. } | Change::DeleteAlbums(_)));
        observer::changed(albums);
    }
}

extern "C" fn perform(_: Id, _: Sel, block: usize, done: usize) {
    // Both blocks outlive this call as copies.
    let changes = Kept::new(block);
    let done = DoneBlock::new(done, &[]);
    done_blocks::run(0, move || {
        let asked = changes.map_or_else(Vec::new, |block| run(block.address()));
        let level = level_of(&asked);
        let (tell, hear) = mpsc::channel();
        access::request(level, move |status| {
            let _ = tell.send(status);
        });
        let status = hear.recv().unwrap_or(access::DENIED);
        let outcome = match status {
            access::AUTHORIZED | access::LIMITED => apply(&asked, true),
            _ => Err(DENIED_ERROR),
        };
        release_requests(&asked);
        tell_observers(&asked, outcome);
        if let Some(done) = done {
            let problem = outcome.err().map_or(0, error);
            done.give(&[usize::from(outcome.is_ok()), problem]);
        }
    });
}

extern "C" fn perform_and_wait(_: Id, _: Sel, block: usize, problem: *mut Id) -> bool {
    let asked = run(block);
    let level = level_of(&asked);
    let outcome = if matches!(access::status(level), access::AUTHORIZED | access::LIMITED) {
        // Android's questions can't be waited for here: the game's thread must stay free.
        apply(&asked, !asks_android(&asked))
    } else {
        Err(DENIED_ERROR)
    };
    release_requests(&asked);
    tell_observers(&asked, outcome);
    if !problem.is_null() {
        // SAFETY: the game passes room for one object.
        unsafe { *problem = outcome.err().map_or(0, error) };
    }
    outcome.is_ok()
}

// ----- The requests -----

fn creation(class: Class, source: Option<Source>) -> Id {
    let request = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(request, "placeholderForCreatedAsset", make_placeholder());
    note(Change::Create { request, source });
    request
}

/// A picture as JPEG, as the phone saves what a game hands it.
pub(super) fn picture_source(image: Id) -> Option<Source> {
    let bytes = ui_image_jpeg_representation(image, JPEG_QUALITY);
    (bytes != 0).then(|| Source::Picture(data::bytes(bytes), "JPG"))
}

extern "C" fn from_image(class: Class, _: Sel, image: Id) -> Id {
    creation(class, picture_source(image))
}

fn from_file(class: Class, url: Id, film: bool) -> Id {
    let path = path_of(url);
    if !std::path::Path::new(&path).is_file() {
        return 0;
    }
    creation(class, Some(Source::File(path, film)))
}

extern "C" fn from_picture_file(class: Class, _: Sel, url: Id) -> Id {
    from_file(class, url, false)
}

extern "C" fn from_film_file(class: Class, _: Sel, url: Id) -> Id {
    from_file(class, url, true)
}

extern "C" fn empty_creation(class: Class, _: Sel) -> Id {
    creation(class, None)
}

/// `PHAssetResourceType`: 1 a photo, 2 a video.
fn set_source(request: Id, source: Source) {
    amend(request, |change| {
        if let Change::Create { source: held, .. } = change {
            *held = Some(source);
        }
    });
}

extern "C" fn resource_from_file(this: Id, _: Sel, kind: isize, url: Id, _options: Id) {
    if matches!(kind, 1 | 2) {
        set_source(this, Source::File(path_of(url), kind == 2));
    }
}

extern "C" fn resource_from_data(this: Id, _: Sel, kind: isize, bytes: Id, _options: Id) {
    if kind != 1 || bytes == 0 {
        return;
    }
    let bytes = data::bytes(bytes);
    let ending = if bytes.starts_with(b"\x89PNG") { "PNG" } else { "JPG" };
    set_source(this, Source::Picture(bytes, ending));
}

extern "C" fn change_of_asset(class: Class, _: Sel, asset: Id) -> Id {
    let request = counted::autorelease(runtime::alloc_instance(class));
    if let Some(key) = fetch::key_of_object(asset) {
        note(Change::Edit { request, key });
    }
    request
}

/// The keys or placeholders a list or fetch result of assets names.
fn names_in(assets: Id) -> Vec<String> {
    if assets == 0 {
        return Vec::new();
    }
    let count = runtime::send(assets, "count", &[]);
    (0..count)
        .map(|place| runtime::send(assets, "objectAtIndex:", &[place]))
        .filter_map(|asset| {
            fetch::key_of_object(asset).or_else(|| {
                let named = property_get(asset, "localIdentifier").unwrap_or(0) as Id;
                (named != 0).then(|| string::get(named))
            })
        })
        .collect()
}

extern "C" fn delete_assets(_: Class, _: Sel, assets: Id) {
    note(Change::DeleteAssets(names_in(assets)));
}

fn album_request(class: Class, id: String, new: bool) -> Id {
    let request = counted::autorelease(runtime::alloc_instance(class));
    note(Change::Album {
        request,
        id,
        new,
        add: Vec::new(),
        remove: Vec::new(),
        places: Vec::new(),
    });
    request
}

extern "C" fn new_album(class: Class, _: Sel, title: Id) -> Id {
    let placeholder = make_placeholder();
    let id = text(property_get(placeholder, "localIdentifier").unwrap_or(0) as Id);
    let request = album_request(class, id, true);
    property_set_object(request, "placeholderForCreatedAssetCollection", placeholder);
    property_set_object(request, "title", title);
    request
}

extern "C" fn change_of_album(class: Class, _: Sel, album: Id) -> Id {
    album_request(class, fetch::album_name(album), false)
}

extern "C" fn change_of_album_with(class: Class, selector: Sel, album: Id, _assets: Id) -> Id {
    change_of_album(class, selector, album)
}

extern "C" fn delete_albums(_: Class, _: Sel, albums: Id) {
    if albums == 0 {
        return;
    }
    let count = runtime::send(albums, "count", &[]);
    let ids = (0..count)
        .map(|place| fetch::album_name(runtime::send(albums, "objectAtIndex:", &[place])))
        .collect();
    note(Change::DeleteAlbums(ids));
}

fn put_in(request: Id, names: Vec<String>, take_out: bool) {
    amend(request, |change| {
        if let Change::Album { add, remove, .. } = change {
            if take_out {
                remove.extend(names);
            } else {
                add.extend(names);
            }
        }
    });
}

extern "C" fn add_assets(this: Id, _: Sel, assets: Id) {
    put_in(this, names_in(assets), false);
}

fn put_at(request: Id, names: Vec<String>, place: usize) {
    amend(request, |change| {
        if let Change::Album { places, .. } = change {
            places.push((names, place));
        }
    });
}

extern "C" fn insert_assets(this: Id, _: Sel, assets: Id, indexes: Id) {
    let names = names_in(assets);
    put_in(this, names.clone(), false);
    if indexes != 0 {
        put_at(this, names, runtime::send(indexes, "firstIndex", &[]));
    }
}

/// The names of what stands at `indexes` in the request's album as it is now.
fn names_at(request: Id, indexes: Id) -> Vec<String> {
    let mut id = None;
    amend(request, |change| {
        if let Change::Album { id: of, .. } = change {
            id = Some(of.clone());
        }
    });
    let Some(id) = id.filter(|_| indexes != 0) else {
        return Vec::new();
    };
    fetch::plain(&Scope::Within(id))
        .into_iter()
        .enumerate()
        .filter(|&(place, _)| runtime::send(indexes, "containsIndex:", &[place]) & 0xFF != 0)
        .filter_map(|(_, asset)| fetch::key_of_object(asset))
        .collect()
}

extern "C" fn remove_at(this: Id, _: Sel, indexes: Id) {
    let names = names_at(this, indexes);
    put_in(this, names, true);
}

extern "C" fn replace_at(this: Id, selector: Sel, indexes: Id, assets: Id) {
    remove_at(this, selector, indexes);
    insert_assets(this, selector, assets, indexes);
}

extern "C" fn move_to(this: Id, _: Sel, indexes: Id, place: usize) {
    let names = names_at(this, indexes);
    put_at(this, names, place);
}

extern "C" fn remove_assets(this: Id, _: Sel, assets: Id) {
    put_in(this, names_in(assets), true);
}

/// A favourite mark counts only when the game sets it.
extern "C" fn set_favorite(this: Id, _: Sel, favorite: u8) {
    property_set(this, "favorite", u64::from(favorite != 0));
}

pub(super) fn register() {
    methods(
        runtime::class_named("PHPhotoLibrary"),
        &[
            ("performChanges:completionHandler:", perform as usize),
            ("performChangesAndWait:error:", perform_and_wait as usize),
        ],
    );
    let change = runtime::class_named("PHAssetChangeRequest");
    class_methods(
        change,
        &[
            ("creationRequestForAssetFromImage:", from_image as usize),
            ("creationRequestForAssetFromImageAtFileURL:", from_picture_file as usize),
            ("creationRequestForAssetFromVideoAtFileURL:", from_film_file as usize),
            ("changeRequestForAsset:", change_of_asset as usize),
            ("deleteAssets:", delete_assets as usize),
        ],
    );
    methods(change, &[("setFavorite:", set_favorite as usize)]);
    let created = runtime::class_named("PHAssetCreationRequest");
    class_methods(created, &[("creationRequestForAsset", empty_creation as usize)]);
    methods(
        created,
        &[
            ("addResourceWithType:fileURL:options:", resource_from_file as usize),
            ("addResourceWithType:data:options:", resource_from_data as usize),
        ],
    );
    let album = runtime::class_named("PHAssetCollectionChangeRequest");
    class_methods(
        album,
        &[
            ("creationRequestForAssetCollectionWithTitle:", new_album as usize),
            ("changeRequestForAssetCollection:", change_of_album as usize),
            ("changeRequestForAssetCollection:assets:", change_of_album_with as usize),
            ("deleteAssetCollections:", delete_albums as usize),
        ],
    );
    methods(
        album,
        &[
            ("addAssets:", add_assets as usize),
            ("insertAssets:atIndexes:", insert_assets as usize),
            ("removeAssets:", remove_assets as usize),
            ("removeAssetsAtIndexes:", remove_at as usize),
            ("replaceAssetsAtIndexes:withAssets:", replace_at as usize),
            ("moveAssetsAtIndexes:toIndex:", move_to as usize),
        ],
    );
}
