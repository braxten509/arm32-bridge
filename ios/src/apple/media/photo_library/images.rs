//! `PHImageManager`: pictures of the sizes asked for, their bytes, films, and the bytes of resources.
//!
//! Used by `super`. Uses `super::{store, fetch, access}`; Android turns, crops and scales the pictures.
//!
//! As an iPhone does, an answer comes on the main thread, unless the request is synchronous; the usual
//! ("opportunistic") delivery sends a small picture first and the good one after it.
//!
//! Main parts, in order: request numbers and cancelling, the reply block, pictures, bytes, films, resources,
//! and `register`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, PoisonError};

use super::store::{self, Item};
use super::{access, error, fetch, Kept, DENIED_ERROR, INVALID_RESOURCE_ERROR};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `PHImageRequestOptionsDeliveryMode`.
const OPPORTUNISTIC: isize = 0;
const FAST: isize = 2;
/// `PHImageRequestOptionsResizeModeExact`, the one that cuts out `normalizedCropRect`.
const EXACT: isize = 2;
/// `PHImageContentModeAspectFill`.
const FILL: isize = 1;
/// The longest side of the quick picture that goes first.
const QUICK_SIDE: usize = 256;
const WHOLE: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

static NEXT: AtomicI32 = AtomicI32::new(1);
/// Requests under way, and those of them the game took back.
static WAITING: Mutex<Option<HashSet<i32>>> = Mutex::new(None);
static CANCELLED: Mutex<Option<HashSet<i32>>> = Mutex::new(None);

fn marked(set: &Mutex<Option<HashSet<i32>>>, work: impl FnOnce(&mut HashSet<i32>) -> bool) -> bool {
    let mut held = set.lock().unwrap_or_else(PoisonError::into_inner);
    work(held.get_or_insert_with(HashSet::new))
}

fn new_request() -> i32 {
    let number = NEXT.fetch_add(1, Ordering::Relaxed);
    marked(&WAITING, |waiting| waiting.insert(number));
    number
}

extern "C" fn cancel(_: Id, _: Sel, number: i32) {
    if marked(&WAITING, |waiting| waiting.contains(&number)) {
        marked(&CANCELLED, |cancelled| cancelled.insert(number));
    }
}

fn is_cancelled(number: i32) -> bool {
    marked(&CANCELLED, |cancelled| cancelled.contains(&number))
}

fn done_with(number: i32) {
    marked(&WAITING, |waiting| waiting.remove(&number));
    marked(&CANCELLED, |cancelled| cancelled.remove(&number));
}

/// The dictionary that comes with an answer.
fn info(number: i32, degraded: bool, failed: isize) -> Id {
    let mut entries = vec![
        (
            string::hand_out("PHImageResultRequestIDKey"),
            collections::number_int(i64::from(number)),
        ),
        (
            string::hand_out("PHImageResultIsDegradedKey"),
            collections::number_bool(degraded),
        ),
    ];
    if is_cancelled(number) {
        entries.push((string::hand_out("PHImageCancelledKey"), collections::number_bool(true)));
    } else if failed != 0 {
        entries.push((string::hand_out("PHImageErrorKey"), error(failed)));
    }
    collections::dictionary_from(&entries)
}

/// The asset's details, or the error to answer with.
fn known(asset: Id) -> Result<Item, isize> {
    if !access::readable() {
        return Err(DENIED_ERROR);
    }
    fetch::item_of(asset).ok_or(INVALID_RESOURCE_ERROR)
}

/// Runs `answer`, which calls the game's `block`: here for a synchronous request, else it is handed to
/// another thread, which posts it to the main one with what `prepare` made there.
fn reply<Made: Send + 'static>(
    synchronous: bool,
    block: usize,
    prepare: impl FnOnce() -> Made + Send + 'static,
    answer: impl FnOnce(usize, Made) + Send + 'static,
) {
    if synchronous {
        let made = prepare();
        return answer(block, made);
    }
    let Some(kept) = Kept::new(block) else {
        return;
    };
    done_blocks::run(0, move || {
        let made = prepare();
        run_loop::post(run_loop::Work::Native(Box::new(move || answer(kept.address(), made))));
    });
}

fn invoke_of(block: usize) -> usize {
    // SAFETY: a block's layout begins with what it calls.
    unsafe { (*(block as *const BlockHeader)).invoke as usize }
}

fn call_two(block: usize, first: Id, second: Id) {
    // SAFETY: the game's block takes these two.
    let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke_of(block)) };
    call(block, first, second);
}

// ----- Pictures -----

/// What of an asset a request wants to see.
#[derive(Clone)]
struct Wanted {
    key: String,
    wide: usize,
    high: usize,
    covers: bool,
    cut: [f64; 4],
}

/// A `UIImage` of it, held for whoever asked; 0 when it can't be read.
fn picture(wanted: &Wanted) -> Id {
    let pool = counted::pool_mark();
    let picture = store::picture(&wanted.key, wanted.wide, wanted.high, wanted.covers, wanted.cut)
        .and_then(|path| std::fs::read(path).ok())
        .map_or(0, |bytes| {
            let bytes = counted::autorelease(data::make(&bytes));
            runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes])
        });
    if picture != 0 {
        counted::retain(picture);
    }
    counted::pool_drain(pool);
    picture
}

fn flag(options: Id, name: &str) -> bool {
    options != 0 && runtime::send(options, name, &[]) & 0xFF != 0
}

fn mode(options: Id, name: &str, usual: isize) -> isize {
    match options {
        0 => usual,
        options => runtime::send(options, name, &[]) as isize,
    }
}

/// The part of the picture `normalizedCropRect` names, where the options cut one out.
fn cut_of(options: Id) -> [f64; 4] {
    if mode(options, "resizeMode", 1) != EXACT {
        return WHOLE;
    }
    let selector = runtime::sel("normalizedCropRect");
    let Some(implementation) = runtime::imp_for(options, selector) else {
        return WHOLE;
    };
    // SAFETY: that getter answers a rectangle.
    let get: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
    let part = get(options, selector);
    match part.size.width > 0.0 && part.size.height > 0.0 {
        true => [part.origin.x, part.origin.y, part.size.width, part.size.height],
        false => WHOLE,
    }
}

/// Sends a picture, or why there is none, to the block, and lets the picture go.
fn hand(block: usize, number: i32, picture: Id, degraded: bool, failed: isize) {
    let shown = if is_cancelled(number) { 0 } else { picture };
    let failed = match picture {
        0 if failed == 0 => INVALID_RESOURCE_ERROR,
        _ => failed,
    };
    call_two(block, shown, info(number, degraded, failed));
    if picture != 0 {
        counted::release(picture);
    }
}

extern "C" fn request_image(_: Id, _: Sel, asset: Id, size: Size, content: isize, options: Id, block: usize) -> i32 {
    let number = new_request();
    let synchronous = flag(options, "isSynchronous");
    let delivery = mode(options, "deliveryMode", OPPORTUNISTIC);
    let item = known(asset);
    // A negative size is `PHImageManagerMaximumSize`: as large as it is.
    let side = |value: f64| if value > 0.0 { value.round() as usize } else { 0 };
    let item = match item {
        Ok(item) => item,
        Err(failed) => {
            reply(
                synchronous,
                block,
                || (),
                move |block, ()| {
                    hand(block, number, 0, false, failed);
                    done_with(number);
                },
            );
            return number;
        }
    };
    let mut wanted = Wanted {
        key: item.key,
        wide: side(size.width),
        high: side(size.height),
        covers: content == FILL,
        cut: cut_of(options),
    };
    let large = wanted.wide == 0 || wanted.wide.max(wanted.high) > QUICK_SIDE;
    let quick = Wanted {
        wide: QUICK_SIDE,
        high: QUICK_SIDE,
        ..wanted.clone()
    };
    if delivery == FAST && large {
        wanted = quick.clone();
    }
    if delivery == OPPORTUNISTIC && large && !synchronous {
        reply(
            false,
            block,
            move || picture(&quick),
            move |block, first| {
                hand(block, number, first, true, 0);
            },
        );
    }
    reply(
        synchronous,
        block,
        move || picture(&wanted),
        move |block, made| {
            hand(block, number, made, false, 0);
            done_with(number);
        },
    );
    number
}

// ----- Bytes -----

/// The uniform type of a file, by its name.
pub(super) fn type_of(name: &str) -> &'static str {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    match ending.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "public.jpeg",
        "png" => "public.png",
        "heic" => "public.heic",
        "gif" => "com.compuserve.gif",
        "webp" => "org.webmproject.webp",
        "mp4" | "m4v" => "public.mpeg-4",
        "mov" => "com.apple.quicktime-movie",
        "3gp" => "public.3gpp",
        _ => "public.data",
    }
}

/// `UIImageOrientation` or, with `exif`, `CGImagePropertyOrientation` of a turn in degrees.
fn orientation(turned: i64, exif: bool) -> isize {
    let (ui, property) = match turned.rem_euclid(360) {
        90 => (3, 6),
        180 => (1, 3),
        270 => (2, 8),
        _ => (0, 1),
    };
    if exif {
        property
    } else {
        ui
    }
}

fn request_bytes(asset: Id, options: Id, block: usize, exif: bool) -> i32 {
    let number = new_request();
    let synchronous = flag(options, "isSynchronous");
    let item = known(asset);
    let read = item.as_ref().ok().map(|item| item.key.clone());
    reply(
        synchronous,
        block,
        move || read.and_then(|key| std::fs::read(store::file(&key)?).ok()),
        move |block, bytes| {
            let data = bytes.map_or(0, |bytes| counted::autorelease(data::make(&bytes)));
            let (kind, turned, failed) = match &item {
                Ok(item) => (string::hand_out(type_of(&item.name)), item.turned, 0),
                Err(failed) => (0, 0, *failed),
            };
            let data = if is_cancelled(number) { 0 } else { data };
            // SAFETY: the game's block takes the bytes, their type, the orientation and the details.
            let call: extern "C" fn(usize, Id, Id, isize, Id) = unsafe { std::mem::transmute(invoke_of(block)) };
            call(
                block,
                data,
                kind,
                orientation(turned, exif),
                info(number, false, failed),
            );
            done_with(number);
        },
    );
    number
}

extern "C" fn request_data(_: Id, _: Sel, asset: Id, options: Id, block: usize) -> i32 {
    request_bytes(asset, options, block, false)
}

extern "C" fn request_data_and_orientation(_: Id, _: Sel, asset: Id, options: Id, block: usize) -> i32 {
    request_bytes(asset, options, block, true)
}

// ----- Films -----

/// What a film request is answered with.
#[derive(Clone, Copy)]
enum Film {
    Asset,
    PlayerItem,
    Export(Id),
}

fn film_object(path: &str, film: Film) -> Id {
    let url = super::file_url(path);
    match film {
        Film::PlayerItem => runtime::send(runtime::class_named("AVPlayerItem"), "playerItemWithURL:", &[url]),
        Film::Asset => runtime::send(
            runtime::class_named("AVURLAsset"),
            "URLAssetWithURL:options:",
            &[url, 0],
        ),
        Film::Export(preset) => {
            let asset = film_object(path, Film::Asset);
            let session = runtime::alloc_instance(runtime::class_named("AVAssetExportSession"));
            counted::autorelease(runtime::send(session, "initWithAsset:presetName:", &[asset, preset]))
        }
    }
}

fn request_film(asset: Id, block: usize, film: Film) -> i32 {
    let number = new_request();
    let item = known(asset);
    let key = item.as_ref().ok().filter(|item| item.film).map(|item| item.key.clone());
    if let Film::Export(preset) = film {
        counted::retain(preset);
    }
    reply(
        false,
        block,
        move || key.and_then(|key| store::file(&key)),
        move |block, path| {
            let object = path
                .filter(|_| !is_cancelled(number))
                .map_or(0, |path| film_object(&path, film));
            let failed = match &item {
                Err(failed) => *failed,
                Ok(_) if object == 0 => INVALID_RESOURCE_ERROR,
                Ok(_) => 0,
            };
            let info = info(number, false, failed);
            match film {
                Film::Asset => {
                    // SAFETY: the game's block takes the asset, a sound mix and the details.
                    let call: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute(invoke_of(block)) };
                    call(block, object, 0, info);
                }
                _ => call_two(block, object, info),
            }
            if let Film::Export(preset) = film {
                counted::release(preset);
            }
            done_with(number);
        },
    );
    number
}

extern "C" fn request_asset(_: Id, _: Sel, asset: Id, _options: Id, block: usize) -> i32 {
    request_film(asset, block, Film::Asset)
}

extern "C" fn request_player_item(_: Id, _: Sel, asset: Id, _options: Id, block: usize) -> i32 {
    request_film(asset, block, Film::PlayerItem)
}

extern "C" fn request_export(_: Id, _: Sel, asset: Id, _options: Id, preset: Id, block: usize) -> i32 {
    request_film(asset, block, Film::Export(preset))
}

// ----- Resources -----

fn resource_bytes(resource: Id) -> Option<Vec<u8>> {
    let key = fetch::key_of_resource(resource);
    std::fs::read(store::file(&key)?).ok()
}

extern "C" fn resource_data(_: Id, _: Sel, resource: Id, _options: Id, got: usize, done: usize) -> i32 {
    let number = new_request();
    let got = DoneBlock::new(got, &[]);
    let done = DoneBlock::new(done, &[]);
    let key = fetch::key_of_resource(resource);
    done_blocks::run(0, move || {
        let bytes = store::file(&key).and_then(|path| std::fs::read(path).ok());
        let failed = bytes.is_none();
        if let (Some(got), Some(bytes)) = (got, bytes) {
            let data = counted::autorelease(data::make(&bytes));
            got.give(&[data]);
        }
        if let Some(done) = done {
            done.give(&[if failed { error(INVALID_RESOURCE_ERROR) } else { 0 }]);
        }
        done_with(number);
    });
    number
}

extern "C" fn resource_write(_: Id, _: Sel, resource: Id, url: Id, _options: Id, done: usize) {
    let Some(done) = DoneBlock::new(done, &[]) else {
        return;
    };
    let path = super::path_of(url);
    counted::retain(resource);
    done_blocks::run(0, move || {
        let written = resource_bytes(resource).is_some_and(|bytes| std::fs::write(&path, bytes).is_ok());
        done.give(&[if written { 0 } else { error(INVALID_RESOURCE_ERROR) }]);
        counted::release(resource);
    });
}

pub(super) fn register() {
    methods(
        runtime::class_named("PHImageManager"),
        &[
            (
                "requestImageForAsset:targetSize:contentMode:options:resultHandler:",
                request_image as usize,
            ),
            ("requestImageDataForAsset:options:resultHandler:", request_data as usize),
            (
                "requestImageDataAndOrientationForAsset:options:resultHandler:",
                request_data_and_orientation as usize,
            ),
            ("requestAVAssetForVideo:options:resultHandler:", request_asset as usize),
            (
                "requestPlayerItemForVideo:options:resultHandler:",
                request_player_item as usize,
            ),
            (
                "requestExportSessionForVideo:options:exportPreset:resultHandler:",
                request_export as usize,
            ),
            ("cancelImageRequest:", cancel as usize),
        ],
    );
    methods(
        runtime::class_named("PHAssetResourceManager"),
        &[
            (
                "requestDataForAssetResource:options:dataReceivedHandler:completionHandler:",
                resource_data as usize,
            ),
            (
                "writeDataForAssetResource:toFile:options:completionHandler:",
                resource_write as usize,
            ),
        ],
    );
}
