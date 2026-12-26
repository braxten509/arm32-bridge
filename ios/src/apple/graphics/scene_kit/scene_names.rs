//! The names SceneKit gives its options and answers, and reading options a game passes by them.
//!
//! Used by `super::register`, and by whoever takes options. Uses `crate::apple::core_data` and
//! `crate::apple_objects::runtime`.
//!
//! Each name goes with the text it has on Apple's system, which is what scene files keep.
//!
//! Main parts, in order: the names, `register`, and reading.

use std::collections::HashMap;
use std::sync::OnceLock;

use super::math::{ScnMatrix4, ScnVector3};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

const NAMES: &[(&str, &str)] = &[
    // What a scene file is opened with, and what it says of itself.
    ("SCNSceneSourceAnimationImportPolicyDoNotPlay", "keepSeparate"),
    (
        "SCNSceneSourceAnimationImportPolicyKey",
        "kSceneSourceAnimationLoadingMode",
    ),
    ("SCNSceneSourceAnimationImportPolicyPlay", "playOnce"),
    ("SCNSceneSourceAnimationImportPolicyPlayRepeatedly", "playRepeatedly"),
    (
        "SCNSceneSourceAnimationImportPolicyPlayUsingSceneTimeBase",
        "playUsingSceneTime",
    ),
    ("SCNSceneSourceAssetAuthoringToolKey", "authoring_tool"),
    ("SCNSceneSourceAssetAuthorKey", "author"),
    ("SCNSceneSourceAssetContributorsKey", "contributors"),
    ("SCNSceneSourceAssetCreatedDateKey", "created"),
    ("SCNSceneSourceAssetDirectoryURLsKey", "kSceneSourceAssetDirectoryURLs"),
    ("SCNSceneSourceAssetModifiedDateKey", "modified"),
    ("SCNSceneSourceAssetUnitKey", "unit"),
    ("SCNSceneSourceAssetUnitMeterKey", "unitMeter"),
    ("SCNSceneSourceAssetUnitNameKey", "unitName"),
    ("SCNSceneSourceAssetUpAxisKey", "up_axis"),
    ("SCNSceneSourceCheckConsistencyKey", "kSceneSourceCheckConsistency"),
    ("SCNSceneSourceConvertToYUpKey", "kSceneSourceConvertToYUpIfNeeded"),
    ("SCNSceneSourceConvertUnitsToMetersKey", "kSceneSourceConvertToUnit"),
    (
        "SCNSceneSourceCreateNormalsIfAbsentKey",
        "kSceneSourceCreateNormalsIfAbsent",
    ),
    ("SCNSceneSourceFlattenSceneKey", "kSceneSourceFlattenScene"),
    (
        "SCNSceneSourceLoadingOptionPreserveOriginalTopology",
        "kSceneSourcePreserveOriginalTopology",
    ),
    ("SCNSceneSourceOverrideAssetURLsKey", "kSceneSourceOverrideAssetURLs"),
    ("SCNSceneSourceStrictConformanceKey", "kSceneSourceStrictConformanceKey"),
    ("SCNSceneSourceUseSafeModeKey", "kSceneSourceUseSafeMode"),
    ("SCNSceneEndTimeAttributeKey", "kSceneEndTimeAttributeKey"),
    ("SCNSceneExportDestinationURL", "SCNSceneExportDestinationURL"),
    ("SCNSceneFrameRateAttributeKey", "kSceneFrameRateAttributeKey"),
    ("SCNSceneStartTimeAttributeKey", "kSceneStartTimeAttributeKey"),
    ("SCNSceneUpAxisAttributeKey", "kSceneUpAxisAttributeKey"),
    ("SCNConsistencyElementIDErrorKey", "SCNConsistencyElementIDErrorKey"),
    ("SCNConsistencyElementTypeErrorKey", "SCNConsistencyElementTypeErrorKey"),
    ("SCNConsistencyLineNumberErrorKey", "SCNConsistencyLineNumberErrorKey"),
    ("SCNDetailedErrorsKey", "SCNDetailedErrorsKey"),
    ("SCNErrorDomain", "SCNErrorDomain"),
    // What a view is made with.
    ("SCNPreferLowPowerDeviceKey", "SCNPreferLowPowerDeviceKey"),
    ("SCNPreferredDeviceKey", "SCNPreferredDeviceKey"),
    ("SCNPreferredRenderingAPIKey", "SCNPreferredRenderingAPIKey"),
    // How to look for what is under a finger.
    ("SCNHitTestBackFaceCullingKey", "kHitTestBackFaceCulling"),
    ("SCNHitTestBoundingBoxOnlyKey", "kHitTestBoundingBoxOnly"),
    ("SCNHitTestClipToZRangeKey", "kHitTestClipToZRange"),
    ("SCNHitTestFirstFoundOnlyKey", "kHitTestFirstFoundOnly"),
    ("SCNHitTestIgnoreChildNodesKey", "kHitTestIgnoreChildNodes"),
    ("SCNHitTestIgnoreHiddenNodesKey", "kHitTestSkipHiddenNode"),
    ("SCNHitTestIgnoreLightAreaKey", "SCNHitTestIgnoreLightAreaKey"),
    ("SCNHitTestOptionCategoryBitMask", "kHitTestCategoryBitMask"),
    ("SCNHitTestOptionIgnoreLightArea", "kHitTestResultIgnoreLightArea"),
    ("SCNHitTestOptionIncludeAllNodes", "SCNHitTestOptionIncludeAllNodes"),
    ("SCNHitTestOptionSearchMode", "kHitTestSearchMode"),
    ("SCNHitTestRootNodeKey", "kHitTestRootNode"),
    ("SCNHitTestSortResultsKey", "kHitTestSortResults"),
    // Bodies.
    ("SCNPhysicsShapeKeepAsCompoundKey", "SCNPhysicsShapeKeepAsCompoundKey"),
    (
        "SCNPhysicsShapeOptionCollisionMargin",
        "SCNPhysicsShapeCollisionMarginKey",
    ),
    ("SCNPhysicsShapeScaleKey", "SCNPhysicsShapeScaleKey"),
    ("SCNPhysicsShapeTypeBoundingBox", "boundingBox"),
    ("SCNPhysicsShapeTypeConcavePolyhedron", "concaveMesh"),
    ("SCNPhysicsShapeTypeConvexHull", "convexHull"),
    ("SCNPhysicsShapeTypeKey", "SCNPhysicsShapeTypeKey"),
    ("SCNPhysicsTestBackfaceCullingKey", "backfaceCulling"),
    ("SCNPhysicsTestCollisionBitMaskKey", "collisionBitMask"),
    ("SCNPhysicsTestSearchModeAll", "all"),
    ("SCNPhysicsTestSearchModeAny", "any"),
    ("SCNPhysicsTestSearchModeClosest", "closest"),
    ("SCNPhysicsTestSearchModeKey", "results"),
    // Shaders.
    ("SCNModelTransform", "kModelTransform"),
    ("SCNModelViewProjectionTransform", "kModelViewProjectionTransform"),
    ("SCNModelViewTransform", "kModelViewTransform"),
    ("SCNNormalTransform", "kNormalTransform"),
    ("SCNProgramMappingChannelKey", "mappingChannel"),
    ("SCNProjectionTransform", "kProjectionTransform"),
    ("SCNViewTransform", "kViewTransform"),
];

/// The names as the texts a game gets for them.
static TEXTS: OnceLock<HashMap<&str, Id>> = OnceLock::new();

pub(super) fn register(registry: &mut Registry) {
    let made: Vec<(&str, Id)> = NAMES.iter().map(|&(name, text)| (name, string::make(text))).collect();
    for &(name, text) in &made {
        registry.data(name, leak(text));
    }
    let _ = TEXTS.set(made.into_iter().collect());
}

/// What a game passed under a name; 0 for nothing.
pub(super) fn option(options: Id, name: &str) -> Id {
    if options == 0 {
        return 0;
    }
    match TEXTS.get().and_then(|texts| texts.get(name)) {
        Some(&text) => collections::dictionary_get(options, text),
        None => 0,
    }
}

fn number_option(options: Id, name: &str) -> Option<f64> {
    Some(option(options, name))
        .filter(|&value| value != 0)
        .map(collections::number_as_f64)
}

pub(super) fn flag_option(options: Id, name: &str, usual: bool) -> bool {
    number_option(options, name).map_or(usual, |value| value != 0.0)
}

/// Bits a game passed; all of them when it passed none.
pub(super) fn bits_option(options: Id, name: &str) -> usize {
    match option(options, name) {
        0 => usize::MAX,
        value => runtime::send(value, "unsignedIntegerValue", &[]),
    }
}

/// The matrix in an `NSValue`.
pub(super) fn matrix_in(value: Id) -> Option<ScnMatrix4> {
    let selector = runtime::sel("SCNMatrix4Value");
    let function = Some(value)
        .filter(|&value| value != 0)
        .and_then(|value| runtime::imp_for(value, selector))?;
    let read: extern "C" fn(Id, usize) -> ScnMatrix4 = unsafe { std::mem::transmute(function) };
    Some(read(value, selector))
}

/// The vector in an `NSValue`.
pub(super) fn vector_in(value: Id) -> Option<ScnVector3> {
    let selector = runtime::sel("SCNVector3Value");
    let function = Some(value)
        .filter(|&value| value != 0)
        .and_then(|value| runtime::imp_for(value, selector))?;
    let read: extern "C" fn(Id, usize) -> ScnVector3 = unsafe { std::mem::transmute(function) };
    Some(read(value, selector))
}
