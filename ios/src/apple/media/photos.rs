//! Stand-in for Apple's AssetsLibrary photo library, reporting denied access.
//!
//! Used by `crate::apple::register` to expose `ALAssetsLibrary`, `ALAssetsFilter`, and related asset
//! classes. Uses `crate::apple::services::extras`, `crate::apple::shared::{object, stubs}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, `crate::fw::{runloop, string}`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: error and authorization constants, `register`, asynchronous failure block
//! delivery, `ALAssetsLibrary` methods, and `ALAssetsFilter` singletons.

use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs::return_false_for_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};
use std::sync::OnceLock;

const ERROR_DOMAIN: &str = "ALAssetsLibraryErrorDomain";
const ACCESS_USER_DENIED: isize = -3311;
/// `ALAuthorizationStatusDenied`.
const AUTHORIZATION_DENIED: isize = 2;
const FILTER_ALL_ASSETS: usize = 0;
const FILTER_ALL_PHOTOS: usize = 1;
const FILTER_ALL_VIDEOS: usize = 2;

/// Registers the `ALAssetsLibrary` classes and exported notification and property constants.
pub fn register(registry: &mut Registry) {
    let library = define_class("ALAssetsLibrary", "NSObject", 8);
    class_methods(
        library,
        &[
            ("authorizationStatus", authorization_status as usize),
            ("disableSharedPhotoStreamsSupport", class_return_nothing as usize),
        ],
    );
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
                write_image as usize,
            ),
            (
                "writeImageToSavedPhotosAlbum:metadata:completionBlock:",
                write_with_metadata as usize,
            ),
            (
                "writeImageDataToSavedPhotosAlbum:metadata:completionBlock:",
                write_with_metadata as usize,
            ),
            (
                "writeVideoAtPathToSavedPhotosAlbum:completionBlock:",
                write_video as usize,
            ),
            (
                "videoAtPathIsCompatibleWithSavedPhotosAlbum:",
                return_false_for_object as usize,
            ),
        ],
    );
    let filters = define_class("ALAssetsFilter", "NSObject", 8);
    class_methods(
        filters,
        &[
            ("allAssets", all_assets as usize),
            ("allPhotos", all_photos as usize),
            ("allVideos", all_videos as usize),
        ],
    );
    define_class("ALAsset", "NSObject", 8);
    define_class("ALAssetsGroup", "NSObject", 8);
    define_class("ALAssetRepresentation", "NSObject", 8);

    // Apple's own texts for these names.
    for name in [
        "ALAssetPropertyType",
        "ALAssetPropertyLocation",
        "ALAssetPropertyDuration",
        "ALAssetPropertyOrientation",
        "ALAssetPropertyDate",
        "ALAssetPropertyRepresentations",
        "ALAssetPropertyURLs",
        "ALAssetPropertyAssetURL",
        "ALAssetTypePhoto",
        "ALAssetTypeVideo",
        "ALAssetTypeUnknown",
        "ALAssetsGroupPropertyName",
        "ALAssetsGroupPropertyType",
        "ALAssetsGroupPropertyPersistentID",
        "ALAssetsGroupPropertyURL",
        "ALAssetsLibraryChangedNotification",
        "ALAssetLibraryUpdatedAssetsKey",
        "ALAssetsLibraryErrorDomain",
    ] {
        registry.data(name, leak(string::make(name)));
    }
}

fn denied_error() -> Id {
    extras::error_autoreleased(ERROR_DOMAIN, ACCESS_USER_DENIED, "User denied access")
}

/// Calls `block(error)` (or `block(nil, error)` when `with_url`) later on the main thread.
fn fail_later(block: usize, with_url: bool) {
    if block == 0 {
        return;
    }
    let copied = block_copy(block as *mut BlockHeader) as usize;
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
        let error = denied_error();
        if with_url {
            let invoke_block: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
            invoke_block(copied, 0, error);
        } else {
            let invoke_block: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
            invoke_block(copied, error);
        }
        // The copy goes once the block has run.
        block_release(copied as *mut BlockHeader);
    })));
}

extern "C" fn authorization_status(_class: Class, _selector: Sel) -> isize {
    AUTHORIZATION_DENIED
}

extern "C" fn class_return_nothing(_class: Class, _selector: Sel) {}

extern "C" fn enumerate_groups(_this: Id, _selector: Sel, _types: u32, _each: usize, failure: usize) {
    crate::log!("ALAssetsLibrary: the photo library was asked for; access denied (no photo library here)");
    fail_later(failure, false);
}

extern "C" fn asset_for_url(_this: Id, _selector: Sel, _url: Id, _result: usize, failure: usize) {
    fail_later(failure, false);
}

extern "C" fn group_for_url(_this: Id, _selector: Sel, _url: Id, _result: usize, failure: usize) {
    fail_later(failure, false);
}

extern "C" fn add_group(_this: Id, _selector: Sel, _name: Id, _result: usize, failure: usize) {
    fail_later(failure, false);
}

/// Handles photo-album image saves by passing no URL and the denied error to `completion`.
extern "C" fn write_image(_this: Id, _selector: Sel, _image: Id, _orientation: isize, completion: usize) {
    crate::log!("ALAssetsLibrary: a picture was to be saved to the photo library; access denied");
    fail_later(completion, true);
}

extern "C" fn write_with_metadata(_this: Id, _selector: Sel, _data: Id, _metadata: Id, completion: usize) {
    crate::log!("ALAssetsLibrary: a picture was to be saved to the photo library; access denied");
    fail_later(completion, true);
}

extern "C" fn write_video(_this: Id, _selector: Sel, _url: Id, completion: usize) {
    crate::log!("ALAssetsLibrary: a video was to be saved to the photo library; access denied");
    fail_later(completion, true);
}

/// Returns one of `ALAssetsFilter`'s three singleton filter objects, matching iOS.
fn filter(which: usize) -> Id {
    static FILTERS: OnceLock<[Id; 3]> = OnceLock::new();
    FILTERS.get_or_init(|| {
        let class = runtime::class_named("ALAssetsFilter");
        [
            runtime::alloc_instance(class),
            runtime::alloc_instance(class),
            runtime::alloc_instance(class),
        ]
    })[which]
}

extern "C" fn all_assets(_class: Class, _selector: Sel) -> Id {
    filter(FILTER_ALL_ASSETS)
}

extern "C" fn all_photos(_class: Class, _selector: Sel) -> Id {
    filter(FILTER_ALL_PHOTOS)
}

extern "C" fn all_videos(_class: Class, _selector: Sel) -> Id {
    filter(FILTER_ALL_VIDEOS)
}
