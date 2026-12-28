//! `ALAssetsLibrary`, the photo library from before iOS 9: groups, assets, their representations and saving.
//!
//! Used by `super`, whose classes replace the ones of `media::photos` that only say no. Uses
//! `super::{store, access, fetch, editing}`: a group is one of `PhotoKit`'s albums or the camera roll.
//!
//! Every answer comes later on the main thread, as on an iPhone.
//!
//! Main parts, in order: objects and addresses, the library's calls, saving, groups, assets,
//! representations, and `register`.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use super::access::{self, ADD_ONLY, READ_WRITE};
use super::editing::{self, Source};
use super::fetch::{self, Scope};
use super::store::{self, Album, Item};
use super::{date, images, path_of, saving, text, Kept};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::graphics::drawing::ui_image::uikit_image_from_cg;
use crate::apple::graphics::geometry::Size;
use crate::apple::media::photo_kit::make_placeholder;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const ERROR_DOMAIN: &str = "ALAssetsLibraryErrorDomain";
const DENIED_ERROR: isize = -3311;
const WRITE_ERROR: isize = -3302;
/// `ALAssetsGroupAlbum`, `ALAssetsGroupSavedPhotos` and `ALAssetsGroupAll`.
const ALBUM_GROUP: u32 = 2;
const CAMERA_ROLL: u32 = 16;
/// `NSEnumerationReverse`.
const REVERSE: usize = 2;
const PHOTOS_ONLY: isize = 1;
const FILMS_ONLY: isize = 2;
const THUMBNAIL_SIDE: usize = 150;
const SCREEN_SIDE: usize = 2048;
/// The name the camera roll's group goes by here.
const ROLL: &str = "roll";
const KEY: &str = "assetKey";
const GROUP: &str = "assetGroup";

static ASSETS: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

// ----- Objects and addresses -----

fn made(class: &str) -> Id {
    runtime::alloc_instance(runtime::class_named(class))
}

fn set_text(object: Id, key: &'static str, value: &str) {
    property_set_object(object, key, string::hand_out(value));
}

fn read_text(object: Id, key: &'static str) -> String {
    text(property_get(object, key).unwrap_or(0) as Id)
}

/// The one object of an asset.
fn asset(item: &Item) -> Id {
    let known = ASSETS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|all| all.get(&item.key).copied());
    if let Some(known) = known {
        return known;
    }
    let object = made("ALAsset");
    set_text(object, KEY, &item.key);
    let mut all = ASSETS.lock().unwrap_or_else(PoisonError::into_inner);
    *all.get_or_insert_with(HashMap::new)
        .entry(item.key.clone())
        .or_insert(object)
}

fn item_of(object: Id) -> Option<Item> {
    let key = read_text(object, KEY);
    store::list().into_iter().find(|item| item.key == key)
}

fn ending(item: &Item) -> String {
    let ending = item.name.rsplit_once('.').map_or("", |(_, ending)| ending);
    ending.to_ascii_uppercase()
}

fn address(item: &Item) -> Id {
    let ending = ending(item);
    let text = format!("assets-library://asset/asset.{ending}?id={}&ext={ending}", item.key);
    runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::hand_out(&text)],
    )
}

/// The key an asset's address names.
pub(super) fn key_of_url(url: Id) -> Option<String> {
    if url == 0 || !runtime::responds(url, "absoluteString") {
        return None;
    }
    let address = string::get(runtime::send(url, "absoluteString", &[]));
    let (_, query) = address.split_once("?id=")?;
    query.split('&').next().map(str::to_string)
}

// ----- The library's calls -----

fn failure(code: isize) -> Id {
    let text = if code == DENIED_ERROR {
        "User denied access"
    } else {
        "Write failed"
    };
    extras::error_autoreleased(ERROR_DOMAIN, code, text)
}

fn invoke_of(block: usize) -> usize {
    // SAFETY: a block's layout begins with what it calls.
    unsafe { (*(block as *const BlockHeader)).invoke as usize }
}

fn call_one(block: usize, value: Id) {
    if block != 0 {
        // SAFETY: the game's block takes one object.
        let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke_of(block)) };
        call(block, value);
    }
}

/// Runs `work` on the main thread once the player has answered, or hands `failed` the refusal.
fn with_access(level: isize, failed: Option<Kept>, work: impl FnOnce() + Send + 'static) {
    access::request(level, move |status| {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            if matches!(status, access::AUTHORIZED | access::LIMITED) {
                work();
            } else if let Some(failed) = failed {
                call_one(failed.address(), failure(DENIED_ERROR));
            }
        })));
    });
}

fn group(name: &str, title: &str, kind: u32) -> Id {
    let object = counted::autorelease(made("ALAssetsGroup"));
    set_text(object, GROUP, name);
    set_text(object, "groupName", title);
    property_set(object, "groupKind", u64::from(kind));
    object
}

fn groups(types: u32) -> Vec<Id> {
    let mut all = Vec::new();
    if types & CAMERA_ROLL != 0 {
        all.push(group(ROLL, "Camera Roll", CAMERA_ROLL));
    }
    if types & ALBUM_GROUP != 0 {
        for album in fetch::user_album_objects() {
            let title = read_text(album, "localizedTitle");
            all.push(group(&fetch::album_name(album), &title, ALBUM_GROUP));
        }
    }
    all
}

extern "C" fn authorization_status(_: Class, _: Sel) -> isize {
    access::old_status()
}

extern "C" fn enumerate_groups(_: Id, _: Sel, types: u32, each: usize, failed: usize) {
    let Some(each) = Kept::new(each) else {
        return;
    };
    with_access(READ_WRITE, Kept::new(failed), move || {
        // SAFETY: the game's block takes a group and the place to say it has enough.
        let call: extern "C" fn(usize, Id, *mut u8) = unsafe { std::mem::transmute(invoke_of(each.address())) };
        let mut enough = 0u8;
        for group in groups(types) {
            call(each.address(), group, &mut enough);
            if enough != 0 {
                return;
            }
        }
        // The end of the list is told by no group.
        call(each.address(), 0, &mut enough);
    });
}

extern "C" fn asset_for_url(_: Id, _: Sel, url: Id, found: usize, failed: usize) {
    let Some(found) = Kept::new(found) else {
        return;
    };
    let key = key_of_url(url);
    with_access(READ_WRITE, Kept::new(failed), move || {
        let item = key.and_then(|key| store::list().into_iter().find(|item| item.key == key));
        call_one(found.address(), item.map_or(0, |item| asset(&item)));
    });
}

extern "C" fn group_for_url(_: Id, _: Sel, url: Id, found: usize, failed: usize) {
    let Some(found) = Kept::new(found) else {
        return;
    };
    let address = match url {
        0 => String::new(),
        url => text(runtime::send(url, "absoluteString", &[])),
    };
    with_access(READ_WRITE, Kept::new(failed), move || {
        let named = address.split_once("?id=").map(|(_, id)| id.to_string());
        let group = groups(u32::MAX)
            .into_iter()
            .find(|&group| named.as_ref().is_some_and(|name| read_text(group, GROUP) == *name));
        call_one(found.address(), group.unwrap_or(0));
    });
}

extern "C" fn add_group(_: Id, _: Sel, title: Id, found: usize, failed: usize) {
    let found = Kept::new(found);
    let title = text(title);
    with_access(READ_WRITE, Kept::new(failed), move || {
        let taken = store::with_memory(|memory| memory.albums.iter().any(|album| album.title == title));
        let made = (!taken).then(|| {
            let placeholder = make_placeholder();
            let id = read_text(placeholder, "localIdentifier");
            store::with_memory(|memory| {
                memory.albums.push(Album {
                    id: id.clone(),
                    title: title.clone(),
                    keys: Vec::new(),
                });
            });
            group(&id, &title, ALBUM_GROUP)
        });
        if let Some(found) = found {
            call_one(found.address(), made.unwrap_or(0));
        }
    });
}

// ----- Saving -----

/// Saves and tells the block the new asset's address, or the problem.
fn write(source: Option<Source>, done: usize) {
    let done = Kept::new(done);
    access::request(ADD_ONLY, move |status| {
        run_loop::post(run_loop::Work::Native(Box::new(move || {
            let allowed = matches!(status, access::AUTHORIZED | access::LIMITED);
            let key = source
                .filter(|_| allowed)
                .and_then(|source| editing::add(&source, "", None, false));
            let url = key.map_or(0, |key| {
                let found = store::list().into_iter().find(|item| item.key == key);
                // With only the right to add, the new asset can't be read back.
                address(&found.unwrap_or_else(|| Item { key, ..Item::default() }))
            });
            let problem = match url {
                0 if allowed => failure(WRITE_ERROR),
                0 => failure(DENIED_ERROR),
                _ => 0,
            };
            if let Some(done) = done {
                // SAFETY: the game's block takes an address and a problem.
                let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke_of(done.address())) };
                call(done.address(), url, problem);
            }
        })));
    });
}

fn source_of_picture(picture: Id, orientation: isize) -> Option<Source> {
    (picture != 0)
        .then(|| uikit_image_from_cg(picture, 1.0, orientation as i64))
        .filter(|&image| image != 0)
        .and_then(editing::picture_source)
}

extern "C" fn write_oriented(_: Id, _: Sel, picture: Id, orientation: isize, done: usize) {
    write(source_of_picture(picture, orientation), done);
}

extern "C" fn write_described(_: Id, _: Sel, picture: Id, _metadata: Id, done: usize) {
    write(source_of_picture(picture, 0), done);
}

extern "C" fn write_data(_: Id, _: Sel, bytes: Id, _metadata: Id, done: usize) {
    let bytes = if bytes == 0 { Vec::new() } else { data::bytes(bytes) };
    let ending = if bytes.starts_with(b"\x89PNG") { "PNG" } else { "JPG" };
    write((!bytes.is_empty()).then_some(Source::Picture(bytes, ending)), done);
}

extern "C" fn write_film(_: Id, _: Sel, url: Id, done: usize) {
    let path = path_of(url);
    write(saving::fits(&path).then_some(Source::File(path, true)), done);
}

extern "C" fn film_fits(_: Id, _: Sel, url: Id) -> bool {
    saving::fits(&path_of(url))
}

// ----- Groups -----

fn members(group: Id) -> Vec<Item> {
    let name = read_text(group, GROUP);
    let scope = if name == ROLL {
        Scope::Assets
    } else {
        Scope::Within(name)
    };
    let filter = property_get(group, "groupFilter").unwrap_or(0) as isize;
    fetch::plain(&scope)
        .into_iter()
        .filter_map(fetch::item_of)
        .filter(|item| match filter {
            PHOTOS_ONLY => !item.film,
            FILMS_ONLY => item.film,
            _ => true,
        })
        .collect()
}

extern "C" fn number_of_assets(this: Id, _: Sel) -> isize {
    members(this).len() as isize
}

extern "C" fn set_filter(this: Id, _: Sel, filter: Id) {
    let kind = if filter == 0 { 0 } else { filter_kind(filter) };
    property_set(this, "groupFilter", kind as u64);
}

/// Which of `ALAssetsFilter`'s three a filter object is.
fn filter_kind(filter: Id) -> isize {
    let class = runtime::class_named("ALAssetsFilter");
    if filter == runtime::send(class, "allPhotos", &[]) {
        PHOTOS_ONLY
    } else if filter == runtime::send(class, "allVideos", &[]) {
        FILMS_ONLY
    } else {
        0
    }
}

extern "C" fn group_value(this: Id, _: Sel, property: Id) -> Id {
    match text(property).as_str() {
        "ALAssetsGroupPropertyName" => property_get(this, "groupName").unwrap_or(0) as Id,
        "ALAssetsGroupPropertyType" => counted::autorelease(collections::number_int(
            property_get(this, "groupKind").unwrap_or(0) as i64,
        )),
        "ALAssetsGroupPropertyPersistentID" => property_get(this, GROUP).unwrap_or(0) as Id,
        "ALAssetsGroupPropertyURL" => {
            let text = format!("assets-library://group/?id={}", read_text(this, GROUP));
            runtime::send(
                runtime::class_named("NSURL"),
                "URLWithString:",
                &[string::hand_out(&text)],
            )
        }
        _ => 0,
    }
}

/// Calls the block with each asset, its place, and after the last with nothing.
fn walk(group: Id, options: usize, block: usize) {
    let Some(block) = Kept::new(block) else {
        return;
    };
    // SAFETY: the game's block takes an asset, its place and the place to say it has enough.
    let call: extern "C" fn(usize, Id, usize, *mut u8) = unsafe { std::mem::transmute(invoke_of(block.address())) };
    let mut items: Vec<(usize, Item)> = members(group).into_iter().enumerate().collect();
    if options & REVERSE != 0 {
        items.reverse();
    }
    let mut enough = 0u8;
    for (place, item) in items {
        call(block.address(), asset(&item), place, &mut enough);
        if enough != 0 {
            return;
        }
    }
    // `NSNotFound` marks the end.
    call(block.address(), 0, isize::MAX as usize, &mut enough);
}

extern "C" fn each_asset(this: Id, _: Sel, block: usize) {
    walk(this, 0, block);
}

extern "C" fn each_asset_with(this: Id, _: Sel, options: usize, block: usize) {
    walk(this, options, block);
}

/// The newest asset's small picture stands for the group.
extern "C" fn poster(this: Id, _: Sel) -> Id {
    members(this)
        .last()
        .map_or(0, |item| cg_picture(this, item, THUMBNAIL_SIDE, true))
}

/// The game's own albums take what it adds.
extern "C" fn group_editable(this: Id, _: Sel) -> bool {
    let name = read_text(this, GROUP);
    store::with_memory(|memory| memory.albums.iter().any(|album| album.id == name))
}

// ----- Assets -----

/// A `CGImage` of the asset, held by `holder` as long as that lives.
fn cg_picture(holder: Id, item: &Item, side: usize, covers: bool) -> Id {
    let image = store::picture(&item.key, side, side, covers, [0.0, 0.0, 1.0, 1.0])
        .and_then(|path| std::fs::read(path).ok())
        .map_or(0, |bytes| {
            let bytes = counted::autorelease(data::make(&bytes));
            runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes])
        });
    if image == 0 {
        return 0;
    }
    let key = if side == THUMBNAIL_SIDE { "small" } else { "large" };
    property_set_object(holder, key, image);
    runtime::send(image, "CGImage", &[])
}

fn number(value: f64) -> Id {
    counted::autorelease(collections::number_float(value))
}

extern "C" fn asset_value(this: Id, _: Sel, property: Id) -> Id {
    let Some(item) = item_of(this) else {
        return 0;
    };
    match text(property).as_str() {
        "ALAssetPropertyType" => string::hand_out(if item.film {
            "ALAssetTypeVideo"
        } else {
            "ALAssetTypePhoto"
        }),
        "ALAssetPropertyDate" => date(item.taken),
        "ALAssetPropertyDuration" if item.film => number(item.duration),
        "ALAssetPropertyDuration" => string::hand_out("ALErrorInvalidProperty"),
        // The pictures handed out stand upright.
        "ALAssetPropertyOrientation" => number(0.0),
        "ALAssetPropertyAssetURL" => address(&item),
        "ALAssetPropertyURLs" => {
            let kind = string::hand_out(images::type_of(&item.name));
            counted::autorelease(collections::dictionary_from(&[(kind, address(&item))]))
        }
        "ALAssetPropertyRepresentations" => {
            collections::array_autoreleased(&[string::hand_out(images::type_of(&item.name))])
        }
        "ALAssetPropertyLocation" => store::place(&item.key).map_or(0, |(latitude, longitude)| {
            let place = made("CLLocation");
            let selector = runtime::sel("initWithLatitude:longitude:");
            runtime::imp_for(place, selector).map_or(0, |implementation| {
                // SAFETY: that method takes two doubles and answers the object.
                let start: extern "C" fn(Id, Sel, f64, f64) -> Id = unsafe { std::mem::transmute(implementation) };
                counted::autorelease(start(place, selector, latitude, longitude))
            })
        }),
        _ => 0,
    }
}

extern "C" fn thumbnail(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| cg_picture(this, &item, THUMBNAIL_SIDE, true))
}

extern "C" fn aspect_thumbnail(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| cg_picture(this, &item, THUMBNAIL_SIDE, false))
}

extern "C" fn representation(this: Id, _: Sel) -> Id {
    let object = counted::autorelease(made("ALAssetRepresentation"));
    property_set_object(object, KEY, property_get(this, KEY).unwrap_or(0) as Id);
    object
}

extern "C" fn representation_for(this: Id, selector: Sel, kind: Id) -> Id {
    match item_of(this) {
        Some(item) if images::type_of(&item.name) == text(kind) => representation(this, selector),
        _ => 0,
    }
}

// ----- Representations -----

extern "C" fn full_picture(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| cg_picture(this, &item, 0, false))
}

extern "C" fn screen_picture(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| cg_picture(this, &item, SCREEN_SIDE, false))
}

extern "C" fn representation_url(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| address(&item))
}

extern "C" fn representation_name(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| string::hand_out(&item.name))
}

extern "C" fn representation_type(this: Id, _: Sel) -> Id {
    item_of(this).map_or(0, |item| string::hand_out(images::type_of(&item.name)))
}

extern "C" fn representation_size(this: Id, _: Sel) -> i64 {
    item_of(this).map_or(0, |item| item.size as i64)
}

extern "C" fn dimensions(this: Id, _: Sel) -> Size {
    item_of(this).map_or(Size::default(), |item| Size {
        width: item.width as f64,
        height: item.height as f64,
    })
}

extern "C" fn upright(_: Id, _: Sel) -> isize {
    0
}

extern "C" fn scale(_: Id, _: Sel) -> f32 {
    1.0
}

extern "C" fn bytes_from(this: Id, _: Sel, buffer: *mut u8, offset: i64, length: usize, problem: *mut Id) -> usize {
    use std::io::{Read, Seek, SeekFrom};
    let read = item_of(this).and_then(|item| store::file(&item.key)).and_then(|path| {
        let mut file = std::fs::File::open(path).ok()?;
        file.seek(SeekFrom::Start(offset.max(0) as u64)).ok()?;
        // SAFETY: the game passes room for `length` bytes.
        let room = unsafe { std::slice::from_raw_parts_mut(buffer, length) };
        file.read(room).ok()
    });
    if !problem.is_null() {
        // SAFETY: the game passes room for one object.
        unsafe { *problem = if read.is_some() { 0 } else { failure(WRITE_ERROR) } };
    }
    read.unwrap_or(0)
}

pub(super) fn register() {
    let library = runtime::class_named("ALAssetsLibrary");
    class_methods(library, &[("authorizationStatus", authorization_status as usize)]);
    methods(
        library,
        &[
            (
                "enumerateGroupsWithTypes:usingBlock:failureBlock:",
                enumerate_groups as usize,
            ),
            ("assetForURL:resultBlock:failureBlock:", asset_for_url as usize),
            ("groupForURL:resultBlock:failureBlock:", group_for_url as usize),
            (
                "addAssetsGroupAlbumWithName:resultBlock:failureBlock:",
                add_group as usize,
            ),
            (
                "writeImageToSavedPhotosAlbum:orientation:completionBlock:",
                write_oriented as usize,
            ),
            (
                "writeImageToSavedPhotosAlbum:metadata:completionBlock:",
                write_described as usize,
            ),
            (
                "writeImageDataToSavedPhotosAlbum:metadata:completionBlock:",
                write_data as usize,
            ),
            (
                "writeVideoAtPathToSavedPhotosAlbum:completionBlock:",
                write_film as usize,
            ),
            ("videoAtPathIsCompatibleWithSavedPhotosAlbum:", film_fits as usize),
        ],
    );
    methods(
        runtime::class_named("ALAssetsGroup"),
        &[
            ("numberOfAssets", number_of_assets as usize),
            ("setAssetsFilter:", set_filter as usize),
            ("valueForProperty:", group_value as usize),
            ("enumerateAssetsUsingBlock:", each_asset as usize),
            ("enumerateAssetsWithOptions:usingBlock:", each_asset_with as usize),
            ("posterImage", poster as usize),
            ("isEditable", group_editable as usize),
        ],
    );
    methods(
        runtime::class_named("ALAsset"),
        &[
            ("valueForProperty:", asset_value as usize),
            ("thumbnail", thumbnail as usize),
            ("aspectRatioThumbnail", aspect_thumbnail as usize),
            ("defaultRepresentation", representation as usize),
            ("representationForUTI:", representation_for as usize),
        ],
    );
    methods(
        runtime::class_named("ALAssetRepresentation"),
        &[
            ("fullResolutionImage", full_picture as usize),
            ("fullScreenImage", screen_picture as usize),
            ("url", representation_url as usize),
            ("filename", representation_name as usize),
            ("UTI", representation_type as usize),
            ("size", representation_size as usize),
            ("dimensions", dimensions as usize),
            ("orientation", upright as usize),
            ("scale", scale as usize),
            ("getBytes:fromOffset:length:error:", bytes_from as usize),
        ],
    );
}
