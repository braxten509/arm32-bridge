//! The phone's pictures and films as the iPhone's photo library.
//!
//! PhotoKit, AssetsLibrary and the functions that save to the camera roll.
//!
//! Used by `apple::register`, after the stand-ins that answer for a phone without a library
//! (`photo_manager`, `photo_kit`, `photos`, `graphics::drawing::ui_image`), whose answers it replaces.
//! The phone's side is `IosPhotos.kt` through `services::phone_services`. Where there is no phone nothing
//! here is registered.
//!
//! Main parts, in order: `store` (the phone's side and what is remembered), `access` (permission), `fetch`
//! (assets and albums), `images` (`PHImageManager`), `editing` (change requests), `saving` (the save
//! functions), `assets_library` (the older library), `observer` (changes), and `register`.

mod access;
mod assets_library;
mod editing;
mod fetch;
mod images;
mod observer;
mod saving;
mod store;

use crate::apple::core_data::string;
use crate::apple::media::photo_kit;
use crate::apple::services::extras;
use crate::apple::services::phone_services;
use crate::apple::shared::{counted, sweeper};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::Registry;

const ERROR_DOMAIN: &str = "PHPhotosErrorDomain";
/// `PHPhotosErrorAccessUserDenied`, `PHPhotosErrorUserCancelled` and `PHPhotosErrorInvalidResource`.
const DENIED_ERROR: isize = 3311;
const CANCELLED_ERROR: isize = 3072;
const INVALID_RESOURCE_ERROR: isize = 3302;

fn error(code: isize) -> Id {
    let text = match code {
        DENIED_ERROR => "Access to photos was denied.",
        CANCELLED_ERROR => "The user cancelled the change.",
        _ => "The operation couldn’t be completed.",
    };
    extras::error_autoreleased(ERROR_DOMAIN, code, text)
}

/// An autoreleased `NSDate` of seconds since 1970, or nil for none.
fn date(seconds: f64) -> Id {
    match seconds > 0.0 {
        true => counted::autorelease(extras::date_from_unix_seconds(seconds)),
        false => 0,
    }
}

fn text(object: Id) -> String {
    match object {
        0 => String::new(),
        object => string::get(object),
    }
}

/// An autoreleased `NSURL` of a file.
fn file_url(path: &str) -> Id {
    runtime::send(
        runtime::class_named("NSURL"),
        "fileURLWithPath:",
        &[string::hand_out(path)],
    )
}

/// The path an `NSURL` names, or the text itself where an `NSString` came in its place.
fn path_of(url: Id) -> String {
    if url == 0 {
        String::new()
    } else if runtime::responds(url, "path") {
        text(runtime::send(url, "path", &[]))
    } else {
        string::get(url)
    }
}

/// A copy of a game's block, let go of when dropped.
struct Kept(usize);

impl Kept {
    fn new(block: usize) -> Option<Kept> {
        let copy = block_copy(block as *mut BlockHeader) as usize;
        (copy != 0).then_some(Kept(copy))
    }

    fn address(&self) -> usize {
        self.0
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        block_release(self.0 as *mut BlockHeader);
    }
}

/// Classes whose objects a game makes again and again, and which nothing else frees.
const PASSING: [&str; 9] = [
    "PHAssetResource",
    "PHObjectPlaceholder",
    "PHAssetChangeRequest",
    "PHAssetCreationRequest",
    "PHAssetCollectionChangeRequest",
    "PHChange",
    "PHObjectChangeDetails",
    "ALAssetsGroup",
    "ALAssetRepresentation",
];

fn nothing_more(_: Id) {}

fn result_gone(result: Id) {
    photo_kit::forget_result(result);
    fetch::forget(result);
}

fn sweep() {
    for name in PASSING {
        sweeper::sweep_releasing_class(runtime::class_named(name), nothing_more);
    }
    sweeper::sweep_releasing_class(runtime::class_named("PHFetchResult"), result_gone);
    let details = runtime::class_named("PHFetchResultChangeDetails");
    sweeper::sweep_releasing_class(details, photo_kit::forget_details);
}

pub fn register(registry: &mut Registry) {
    if !phone_services::offers("photos") {
        return;
    }
    store::load();
    access::register();
    fetch::register();
    images::register();
    editing::register();
    saving::register(registry);
    assets_library::register();
    observer::register();
    sweep();
}
