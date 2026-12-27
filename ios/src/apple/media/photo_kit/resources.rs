//! PhotoKit collections, change requests, asset resources, content editing, Live Photos, caching image manager, projects, and extensions on existing `PH*` classes.
//!
//! Used by `super::register`. Uses `super::changes`, `core_data`, `graphics::geometry`,
//! `services::extras`, `shared::{counted, described, object, properties}`, `apple_objects`,
//! and `apple_system::mach`.
//!
//! Main parts, in order: new class tables (`NEW_CLASSES`), extension tables (`EXTEND_CLASSES`),
//! `register`, placeholder and transient-collection factories, `PHPhotoLibrary` cloud/token
//! methods, and `PHAssetResourceManager` / `PHLivePhoto` / `PHContentEditingOutput` methods.

use std::sync::atomic::{AtomicI32, Ordering};

use super::changes::{make_denied_cloud_mapping, make_denied_local_mapping, make_fetch_result, make_placeholder};
use super::{ACCESS_USER_DENIED, PHOTOS_ERROR_DOMAIN};
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::services::extras;
use crate::apple::shared::described::{describe, extend};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

static NEXT_RESOURCE_REQUEST: AtomicI32 = AtomicI32::new(1);

use super::tables::{EXTEND_CLASSES, NEW_CLASSES};

/// Registers all remaining PhotoKit classes and methods.
pub(super) fn register() {
    describe(NEW_CLASSES);
    extend(EXTEND_CLASSES);

    let asset = runtime::class_named("PHAsset");
    class_methods(
        asset,
        &[
            ("fetchAssetsWithOptions:", empty_fetch_result as usize),
            ("fetchAssetsWithMediaType:options:", empty_fetch_result as usize),
            ("fetchAssetsWithLocalIdentifiers:options:", empty_fetch_result as usize),
            ("fetchAssetsInAssetCollection:options:", empty_fetch_result as usize),
            ("fetchKeyAssetsInAssetCollection:options:", empty_fetch_result as usize),
            ("fetchAssetsWithBurstIdentifier:options:", empty_fetch_result as usize),
            ("fetchAssetsWithALAssetURLs:options:", empty_fetch_result as usize),
        ],
    );

    let collection = runtime::class_named("PHCollection");
    class_methods(
        collection,
        &[
            ("fetchCollectionsInCollectionList:options:", empty_fetch_result as usize),
            ("fetchTopLevelUserCollectionsWithOptions:", empty_fetch_result as usize),
        ],
    );

    let asset_collection = runtime::class_named("PHAssetCollection");
    class_methods(
        asset_collection,
        &[
            (
                "fetchAssetCollectionsWithLocalIdentifiers:options:",
                empty_fetch_result as usize,
            ),
            (
                "fetchAssetCollectionsWithType:subtype:options:",
                empty_fetch_result as usize,
            ),
            (
                "fetchAssetCollectionsContainingAsset:withType:options:",
                empty_fetch_result as usize,
            ),
            (
                "fetchAssetCollectionsWithALAssetGroupURLs:options:",
                empty_fetch_result as usize,
            ),
            ("fetchMomentsInMomentList:options:", empty_fetch_result as usize),
            ("fetchMomentsWithOptions:", empty_fetch_result as usize),
            (
                "transientAssetCollectionWithAssets:title:",
                transient_asset_collection as usize,
            ),
            (
                "transientAssetCollectionWithAssetFetchResult:title:",
                transient_asset_collection as usize,
            ),
        ],
    );

    let collection_list = runtime::class_named("PHCollectionList");
    class_methods(
        collection_list,
        &[
            (
                "fetchCollectionListsContainingCollection:options:",
                empty_fetch_result as usize,
            ),
            (
                "fetchCollectionListsWithLocalIdentifiers:options:",
                empty_fetch_result as usize,
            ),
            (
                "fetchCollectionListsWithType:subtype:options:",
                empty_fetch_result as usize,
            ),
            (
                "fetchMomentListsWithSubtype:containingMoment:options:",
                empty_fetch_result as usize,
            ),
            ("fetchMomentListsWithSubtype:options:", empty_fetch_result as usize),
            (
                "transientCollectionListWithCollections:title:",
                transient_collection_list as usize,
            ),
            (
                "transientCollectionListWithCollectionsFetchResult:title:",
                transient_collection_list as usize,
            ),
        ],
    );

    let upload_job = runtime::class_named("PHAssetResourceUploadJob");
    class_methods(
        upload_job,
        &[("fetchJobsWithAction:options:", empty_fetch_result as usize)],
    );

    let asset_change = runtime::class_named("PHAssetChangeRequest");
    class_methods(
        asset_change,
        &[
            ("creationRequestForAssetFromImage:", new_asset_change_request as usize),
            (
                "creationRequestForAssetFromImageAtFileURL:",
                new_asset_change_request as usize,
            ),
            (
                "creationRequestForAssetFromVideoAtFileURL:",
                new_asset_change_request as usize,
            ),
            ("changeRequestForAsset:", new_asset_change_request as usize),
        ],
    );

    let asset_create = runtime::class_named("PHAssetCreationRequest");
    class_methods(
        asset_create,
        &[("creationRequestForAsset", new_asset_change_request as usize)],
    );

    let collection_change = runtime::class_named("PHAssetCollectionChangeRequest");
    class_methods(
        collection_change,
        &[
            (
                "creationRequestForAssetCollectionWithTitle:",
                new_collection_change_request as usize,
            ),
            (
                "changeRequestForAssetCollection:",
                new_collection_change_request as usize,
            ),
            (
                "changeRequestForAssetCollection:assets:",
                new_collection_change_request as usize,
            ),
        ],
    );

    let list_change = runtime::class_named("PHCollectionListChangeRequest");
    class_methods(
        list_change,
        &[
            (
                "creationRequestForCollectionListWithTitle:",
                new_list_change_request as usize,
            ),
            ("changeRequestForCollectionList:", new_list_change_request as usize),
            (
                "changeRequestForCollectionList:childCollections:",
                new_list_change_request as usize,
            ),
            (
                "changeRequestForTopLevelCollectionListUserCollections:",
                new_list_change_request as usize,
            ),
        ],
    );

    let job_change = runtime::class_named("PHAssetResourceUploadJobChangeRequest");
    class_methods(
        job_change,
        &[
            (
                "createJobWithDestination:resource:",
                new_upload_job_change_request as usize,
            ),
            (
                "creationRequestForJobWithDestination:resource:",
                new_upload_job_change_request as usize,
            ),
            (
                "creationRequestForDownloadJobWithResource:",
                new_upload_job_change_request as usize,
            ),
            ("changeRequestForUploadJob:", new_upload_job_change_request as usize),
        ],
    );

    let resource_manager = runtime::class_named("PHAssetResourceManager");
    methods(
        resource_manager,
        &[
            (
                "requestDataForAssetResource:options:dataReceivedHandler:completionHandler:",
                resource_request_data as usize,
            ),
            (
                "writeDataForAssetResource:toFile:options:completionHandler:",
                resource_write_data as usize,
            ),
        ],
    );

    let live_photo = runtime::class_named("PHLivePhoto");
    class_methods(
        live_photo,
        &[(
            "requestLivePhotoWithResourceFileURLs:placeholderImage:targetSize:contentMode:resultHandler:",
            live_photo_request as usize,
        )],
    );
    methods(live_photo, &[("size", live_photo_size as usize)]);

    let edit_output = runtime::class_named("PHContentEditingOutput");
    methods(
        edit_output,
        &[("renderedContentURLForType:error:", edit_output_url_for_type as usize)],
    );

    let live_context = runtime::class_named("PHLivePhotoEditingContext");
    methods(
        live_context,
        &[
            ("duration", zero_media_time as usize),
            ("photoTime", zero_media_time as usize),
            (
                "prepareLivePhotoForPlaybackWithTargetSize:options:completionHandler:",
                live_context_prepare_playback as usize,
            ),
        ],
    );

    let library = runtime::class_named("PHPhotoLibrary");
    methods(
        library,
        &[
            ("currentChangeToken", library_change_token as usize),
            (
                "fetchPersistentChangesSinceToken:error:",
                library_persistent_changes as usize,
            ),
            (
                "localIdentifierMappingsForCloudIdentifiers:",
                library_local_mappings as usize,
            ),
            (
                "localIdentifierMappingsForSyncedCloudIdentifiers:",
                library_local_mappings as usize,
            ),
            (
                "cloudIdentifierMappingsForLocalIdentifiers:",
                library_cloud_mappings as usize,
            ),
        ],
    );
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MediaTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

extern "C" fn zero_media_time(_: Id, _: Sel) -> MediaTime {
    MediaTime::default()
}

extern "C" fn live_context_prepare_playback(_: Id, _: Sel, _target_size: Size, _options: Id, completion: usize) {
    if completion == 0 {
        return;
    }
    let error = extras::error(PHOTOS_ERROR_DOMAIN, ACCESS_USER_DENIED, "Access to photos was denied.");
    done_blocks::tell_words(completion, [0, error, 0], vec![error]);
}

extern "C" fn empty_fetch_result(_: Class, _: Sel) -> Id {
    make_fetch_result(Vec::new())
}

extern "C" fn transient_asset_collection(class: Class, _: Sel, _assets: Id, title: Id) -> Id {
    let collection = counted::autorelease(runtime::alloc_instance(class));
    property_set(collection, "canContainAssets", 1);
    if title != 0 {
        property_set_object(collection, "localizedTitle", title);
    }
    collection
}

extern "C" fn transient_collection_list(class: Class, _: Sel, _collections: Id, title: Id) -> Id {
    let list = counted::autorelease(runtime::alloc_instance(class));
    property_set(list, "canContainCollections", 1);
    if title != 0 {
        property_set_object(list, "localizedTitle", title);
    }
    list
}

extern "C" fn new_asset_change_request(class: Class, _: Sel) -> Id {
    let request = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(request, "placeholderForCreatedAsset", make_placeholder());
    request
}

extern "C" fn new_collection_change_request(class: Class, _: Sel, title_or_collection: Id) -> Id {
    let request = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(request, "placeholderForCreatedAssetCollection", make_placeholder());
    if title_or_collection != 0 && runtime::is_kind_of(title_or_collection, runtime::class_named("NSString")) {
        property_set_object(request, "title", title_or_collection);
    }
    request
}

extern "C" fn new_list_change_request(class: Class, _: Sel, title_or_list: Id) -> Id {
    let request = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(request, "placeholderForCreatedCollectionList", make_placeholder());
    if title_or_list != 0 && runtime::is_kind_of(title_or_list, runtime::class_named("NSString")) {
        property_set_object(request, "title", title_or_list);
    }
    request
}

extern "C" fn new_upload_job_change_request(class: Class, _: Sel) -> Id {
    let request = counted::autorelease(runtime::alloc_instance(class));
    property_set_object(
        request,
        "placeholderForCreatedAssetResourceUploadJob",
        make_placeholder(),
    );
    request
}

fn deliver_denied_async(completion: usize) -> i32 {
    let request_id = NEXT_RESOURCE_REQUEST.fetch_add(1, Ordering::Relaxed);
    if completion != 0 {
        let copied = block_copy(completion as *mut BlockHeader) as usize;
        if copied != 0 {
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
                let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
                let error = counted::autorelease(extras::error(
                    PHOTOS_ERROR_DOMAIN,
                    ACCESS_USER_DENIED,
                    "Access to photos was denied.",
                ));
                call(copied, error);
                block_release(copied as *mut BlockHeader);
            })));
        }
    }
    request_id
}

extern "C" fn resource_request_data(
    _: Id,
    _: Sel,
    _resource: Id,
    _options: Id,
    _data_handler: usize,
    completion: usize,
) -> i32 {
    deliver_denied_async(completion)
}

extern "C" fn resource_write_data(_: Id, _: Sel, _resource: Id, _file_url: Id, _options: Id, completion: usize) -> i32 {
    deliver_denied_async(completion)
}

extern "C" fn live_photo_request(
    _: Class,
    _: Sel,
    _urls: Id,
    _placeholder: Id,
    _target_size: Size,
    _content_mode: isize,
    handler: usize,
) -> i32 {
    let request_id = NEXT_RESOURCE_REQUEST.fetch_add(1, Ordering::Relaxed);
    if handler != 0 {
        let copied = block_copy(handler as *mut BlockHeader) as usize;
        if copied != 0 {
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
                let call: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute(invoke) };
                let error = counted::autorelease(extras::error(
                    PHOTOS_ERROR_DOMAIN,
                    ACCESS_USER_DENIED,
                    "Access to photos was denied.",
                ));
                let info = counted::autorelease(collections::dictionary_from(&[(
                    string::make("PHLivePhotoInfoErrorKey"),
                    error,
                )]));
                call(copied, 0, info);
                block_release(copied as *mut BlockHeader);
            })));
        }
    }
    request_id
}

extern "C" fn live_photo_size(_: Id, _: Sel) -> Size {
    Size::default()
}

extern "C" fn edit_output_url_for_type(this: Id, _: Sel, _content_type: Id, _error: *mut Id) -> Id {
    property_get(this, "renderedContentURL").unwrap_or(0) as Id
}

extern "C" fn library_change_token(_: Id, _: Sel) -> Id {
    counted::autorelease(runtime::alloc_instance(runtime::class_named("PHPersistentChangeToken")))
}

extern "C" fn library_persistent_changes(_: Id, _: Sel, _token: Id, error_out: *mut Id) -> Id {
    if !error_out.is_null() {
        unsafe {
            *error_out = counted::autorelease(extras::error(
                PHOTOS_ERROR_DOMAIN,
                ACCESS_USER_DENIED,
                "Access to photos was denied.",
            ));
        }
    }
    0
}

extern "C" fn library_local_mappings(_: Id, _: Sel, cloud_ids: Id) -> Id {
    let entries: Vec<(Id, Id)> = collections::array_items(cloud_ids)
        .into_iter()
        .map(|identifier| (identifier, make_denied_local_mapping()))
        .collect();
    counted::autorelease(collections::dictionary_from(&entries))
}

extern "C" fn library_cloud_mappings(_: Id, _: Sel, local_ids: Id) -> Id {
    let entries: Vec<(Id, Id)> = collections::array_items(local_ids)
        .into_iter()
        .map(|identifier| (identifier, make_denied_cloud_mapping()))
        .collect();
    counted::autorelease(collections::dictionary_from(&entries))
}
