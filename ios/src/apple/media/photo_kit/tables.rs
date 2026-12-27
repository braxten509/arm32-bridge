//! Photos framework class and extension descriptor tables (`PHAssetResource*`, changes, cloud).
//!
//! Used by `super::resources`. Uses `super::{ACCESS_USER_DENIED, PHOTOS_ERROR_DOMAIN}` and
//! `shared::described::{Answer, Described, Kind, Told, BARE}`.
//!
//! Main parts, in order: `NO_PHOTOS` failure helper, `NEW_CLASSES`, and `EXTEND_CLASSES`.

use super::{ACCESS_USER_DENIED, PHOTOS_ERROR_DOMAIN};
use crate::apple::shared::described::Told::Failure;
use crate::apple::shared::described::{Answer, Described, Kind, Told, BARE};

const NO_PHOTOS: Told = Failure(PHOTOS_ERROR_DOMAIN, ACCESS_USER_DENIED, "Access to photos was denied.");

pub(super) const NEW_CLASSES: &[Described] = &[
    Described {
        name: "PHCollectionList",
        parent: "PHCollection",
        properties: &[
            ("collectionListType", Kind::Whole(2)),
            ("collectionListSubtype", Kind::Whole(200)),
            ("startDate", Kind::Strong),
            ("endDate", Kind::Strong),
            ("localizedLocationNames", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PHCollectionListChangeRequest",
        parent: "PHChangeRequest",
        properties: &[
            ("title", Kind::Copied),
            ("placeholderForCreatedCollectionList", Kind::Strong),
        ],
        of_class: &[("deleteCollectionLists:", Answer::Nothing)],
        of_object: &[
            ("addChildCollections:", Answer::Nothing),
            ("insertChildCollections:atIndexes:", Answer::Nothing),
            ("removeChildCollections:", Answer::Nothing),
            ("removeChildCollectionsAtIndexes:", Answer::Nothing),
            (
                "replaceChildCollectionsAtIndexes:withChildCollections:",
                Answer::Nothing,
            ),
            ("moveChildCollectionsAtIndexes:toIndex:", Answer::Nothing),
        ],
    },
    Described {
        name: "PHAssetExtendedMetadata",
        properties: &[
            ("caption", Kind::Copied),
            ("keywords", Kind::Copied),
            ("originalFilename", Kind::Copied),
            ("timeZone", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PHAssetResource",
        properties: &[
            ("type", Kind::Whole(1)),
            ("assetLocalIdentifier", Kind::Copied),
            ("uniformTypeIdentifier", Kind::Copied),
            ("originalFilename", Kind::Copied),
            ("filename", Kind::Copied),
            ("contentType", Kind::Strong),
            ("pixelWidth", Kind::Whole(0)),
            ("pixelHeight", Kind::Whole(0)),
            ("dataSize", Kind::Whole(0)),
        ],
        of_class: &[
            ("assetResourcesForAsset:", Answer::EmptyList),
            ("assetResourcesForLivePhoto:", Answer::EmptyList),
            ("assetResourceForUploadJob:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHAssetResourceCreationOptions",
        properties: &[
            ("originalFilename", Kind::Copied),
            ("uniformTypeIdentifier", Kind::Copied),
            ("contentType", Kind::Strong),
            ("shouldMoveFile", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "PHAssetResourceRequestOptions",
        properties: &[
            ("networkAccessAllowed", Kind::Flag(false)),
            ("progressHandler", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "PHAssetResourceManager",
        of_class: &[("defaultManager", Answer::Shared)],
        of_object: &[("cancelDataRequest:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "PHAssetResourceUploadJobOptions",
        properties: &[("preventsExpensiveNetworkAccess", Kind::Flag(false))],
        ..BARE
    },
    Described {
        name: "PHAssetResourceUploadJob",
        parent: "PHObject",
        properties: &[
            ("resource", Kind::Strong),
            ("destination", Kind::Strong),
            ("state", Kind::Whole(0)),
            ("type", Kind::Whole(0)),
            ("error", Kind::Strong),
            ("responseHeaderFields", Kind::Copied),
        ],
        of_class: &[("jobLimit", Answer::Whole(0))],
        ..BARE
    },
    Described {
        name: "PHAssetResourceUploadJobChangeRequest",
        parent: "PHChangeRequest",
        properties: &[("placeholderForCreatedAssetResourceUploadJob", Kind::Strong)],
        of_object: &[
            ("acknowledge", Answer::Nothing),
            ("cancel", Answer::Nothing),
            ("retryWithDestination:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHAdjustmentData",
        properties: &[
            ("formatIdentifier", Kind::Copied),
            ("formatVersion", Kind::Copied),
            ("data", Kind::Copied),
        ],
        of_object: &[(
            "initWithFormatIdentifier:formatVersion:data:",
            Answer::Fill(&["formatIdentifier", "formatVersion", "data"]),
        )],
        ..BARE
    },
    Described {
        name: "PHContentEditingInputRequestOptions",
        properties: &[
            ("networkAccessAllowed", Kind::Flag(false)),
            ("skipsDisplaySizeImage", Kind::Flag(false)),
            ("originalResourceChoice", Kind::Whole(0)),
            ("canHandleAdjustmentData", Kind::Whole(0)),
            ("progressHandler", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "PHContentEditingInput",
        properties: &[
            ("mediaType", Kind::Whole(1)),
            ("mediaSubtypes", Kind::Whole(0)),
            ("creationDate", Kind::Copied),
            ("location", Kind::Copied),
            ("uniformTypeIdentifier", Kind::Copied),
            ("contentType", Kind::Strong),
            ("playbackStyle", Kind::Whole(1)),
            ("adjustmentData", Kind::Strong),
            ("displaySizeImage", Kind::Strong),
            ("fullSizeImageURL", Kind::Copied),
            ("fullSizeImageOrientation", Kind::Whole(1)),
            ("audiovisualAsset", Kind::Strong),
            ("avAsset", Kind::Strong),
            ("livePhoto", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "PHContentEditingOutput",
        properties: &[
            ("adjustmentData", Kind::Strong),
            ("renderedContentURL", Kind::Copied),
            ("defaultRenderedContentType", Kind::Strong),
            ("supportedRenderedContentTypes", Kind::Copied),
        ],
        of_object: &[
            ("initWithContentEditingInput:", Answer::Itself),
            ("initWithPlaceholderForCreatedAsset:", Answer::Itself),
        ],
        ..BARE
    },
    Described {
        name: "PHLivePhoto",
        of_class: &[("cancelLivePhotoRequestWithRequestID:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "PHLivePhotoRequestOptions",
        properties: &[
            ("version", Kind::Whole(0)),
            ("deliveryMode", Kind::Whole(0)),
            ("networkAccessAllowed", Kind::Flag(false)),
            ("preferHDR", Kind::Flag(false)),
            ("progressHandler", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "PHLivePhotoEditingContext",
        properties: &[
            ("fullSizeImage", Kind::Strong),
            ("orientation", Kind::Whole(1)),
            ("audioVolume", Kind::Single(1.0)),
            ("frameProcessor", Kind::Whole(0)),
        ],
        of_object: &[
            ("initWithLivePhotoEditingInput:", Answer::Itself),
            ("cancel", Answer::Nothing),
            (
                "saveLivePhotoToOutput:options:completionHandler:",
                Answer::Tell(2, &[Told::Whole(0), NO_PHOTOS]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "PHCachingImageManager",
        parent: "PHImageManager",
        properties: &[("allowsCachingHighQualityImages", Kind::Flag(true))],
        of_object: &[
            (
                "startCachingImagesForAssets:targetSize:contentMode:options:",
                Answer::Nothing,
            ),
            (
                "stopCachingImagesForAssets:targetSize:contentMode:options:",
                Answer::Nothing,
            ),
            ("stopCachingImagesForAllAssets", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHProject",
        parent: "PHAssetCollection",
        properties: &[
            ("projectExtensionData", Kind::Copied),
            ("hasProjectPreview", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "PHProjectChangeRequest",
        parent: "PHChangeRequest",
        properties: &[("title", Kind::Copied), ("projectExtensionData", Kind::Copied)],
        of_object: &[
            ("initWithProject:", Answer::Itself),
            ("setProjectPreviewImage:", Answer::Nothing),
            ("removeAssets:", Answer::Nothing),
        ],
        ..BARE
    },
];

pub(super) const EXTEND_CLASSES: &[Described] = &[
    Described {
        name: "PHAsset",
        properties: &[
            ("playbackStyle", Kind::Whole(1)),
            ("mediaType", Kind::Whole(1)),
            ("mediaSubtypes", Kind::Whole(0)),
            ("pixelWidth", Kind::Whole(0)),
            ("pixelHeight", Kind::Whole(0)),
            ("creationDate", Kind::Strong),
            ("modificationDate", Kind::Strong),
            ("addedDate", Kind::Strong),
            ("location", Kind::Strong),
            ("duration", Kind::Real(0.0)),
            ("favorite", Kind::Flag(false)),
            ("hidden", Kind::Flag(false)),
            ("burstIdentifier", Kind::Copied),
            ("burstSelectionTypes", Kind::Whole(0)),
            ("representsBurst", Kind::Flag(false)),
            ("sourceType", Kind::Whole(0)),
            ("hasAdjustments", Kind::Flag(false)),
            ("adjustmentFormatIdentifier", Kind::Copied),
            ("adjustmentTimestamp", Kind::Strong),
            ("adjustmentsState", Kind::Whole(0)),
            ("contentType", Kind::Strong),
            ("extendedMetadata", Kind::Strong),
            ("originalResourceChoice", Kind::Whole(0)),
            ("playbackVariation", Kind::Whole(0)),
            ("rating", Kind::Whole(0)),
        ],
        of_object: &[
            ("canPerformEditOperation:", Answer::Whole(0)),
            ("cancelContentEditingInputRequest:", Answer::Nothing),
            (
                "requestContentEditingInputWithOptions:completionHandler:",
                Answer::Tell(1, &[Told::Whole(0), Told::Whole(0)]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "PHCollection",
        properties: &[
            ("canContainAssets", Kind::Flag(false)),
            ("canContainCollections", Kind::Flag(false)),
            ("localizedTitle", Kind::Copied),
            ("modificationDate", Kind::Strong),
        ],
        of_object: &[("canPerformEditOperation:", Answer::Whole(0))],
        ..BARE
    },
    Described {
        name: "PHAssetCollection",
        properties: &[
            ("assetCollectionType", Kind::Whole(1)),
            ("assetCollectionSubtype", Kind::Whole(2)),
            ("estimatedAssetCount", Kind::Whole(0)),
            ("startDate", Kind::Strong),
            ("endDate", Kind::Strong),
            ("approximateLocation", Kind::Strong),
            ("localizedLocationNames", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PHFetchOptions",
        properties: &[("prefetchAssetExtendedMetadata", Kind::Flag(false))],
        ..BARE
    },
    Described {
        name: "PHImageRequestOptions",
        properties: &[("targetHDRHeadroom", Kind::Real(0.0))],
        ..BARE
    },
    Described {
        name: "PHAssetChangeRequest",
        properties: &[
            ("placeholderForCreatedAsset", Kind::Strong),
            ("creationDate", Kind::Strong),
            ("location", Kind::Strong),
            ("favorite", Kind::Flag(false)),
            ("hidden", Kind::Flag(false)),
            ("contentEditingOutput", Kind::Strong),
            ("caption", Kind::Copied),
            ("timeZone", Kind::Copied),
            ("rating", Kind::Whole(0)),
        ],
        of_class: &[("deleteAssets:", Answer::Nothing)],
        of_object: &[
            ("revertAssetContentToOriginal", Answer::Nothing),
            ("revertAssetContentToOriginalResourceChoice:", Answer::Nothing),
            ("addKeyword:", Answer::Nothing),
            ("removeKeyword:", Answer::Nothing),
            ("setLivePhotoVideoPlaybackEnabled:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHAssetCreationRequest",
        properties: &[("originalResourceChoice", Kind::Whole(0))],
        of_class: &[("supportsAssetResourceTypes:", Answer::Whole(1))],
        of_object: &[
            ("addResourceWithType:fileURL:options:", Answer::Nothing),
            ("addResourceWithType:data:options:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHAssetCollectionChangeRequest",
        properties: &[
            ("title", Kind::Copied),
            ("placeholderForCreatedAssetCollection", Kind::Strong),
        ],
        of_class: &[("deleteAssetCollections:", Answer::Nothing)],
        of_object: &[
            ("addAssets:", Answer::Nothing),
            ("insertAssets:atIndexes:", Answer::Nothing),
            ("removeAssets:", Answer::Nothing),
            ("removeAssetsAtIndexes:", Answer::Nothing),
            ("replaceAssetsAtIndexes:withAssets:", Answer::Nothing),
            ("moveAssetsAtIndexes:toIndex:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PHPhotoLibrary",
        properties: &[
            ("uploadJobExtensionEnabled", Kind::Flag(false)),
            ("uploadJobExtensionOptions", Kind::Strong),
        ],
        of_object: &[
            ("unavailabilityReason", Answer::Nothing),
            ("registerPersistentChangesObserver:", Answer::Nothing),
            ("unregisterPersistentChangesObserver:", Answer::Nothing),
            (
                "enableUploadJobExtensionWithOptions:error:",
                Answer::Fails(
                    1,
                    PHOTOS_ERROR_DOMAIN,
                    ACCESS_USER_DENIED,
                    "Access to photos was denied.",
                ),
            ),
            (
                "disableUploadJobExtensionWithError:",
                Answer::Fails(
                    0,
                    PHOTOS_ERROR_DOMAIN,
                    ACCESS_USER_DENIED,
                    "Access to photos was denied.",
                ),
            ),
            (
                "setUploadJobExtensionEnabled:error:",
                Answer::Fails(
                    1,
                    PHOTOS_ERROR_DOMAIN,
                    ACCESS_USER_DENIED,
                    "Access to photos was denied.",
                ),
            ),
            (
                "setUploadJobExtensionOptions:error:",
                Answer::Fails(
                    1,
                    PHOTOS_ERROR_DOMAIN,
                    ACCESS_USER_DENIED,
                    "Access to photos was denied.",
                ),
            ),
        ],
        ..BARE
    },
];
