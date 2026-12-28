//! ARKit's small classes: light estimates, point clouds, geometries, skeletons, world maps and the rest.
//!
//! Used by `super::register` and `frame` (light estimates). Uses `apple::shared::described` for the tables.
//!
//! Most of these are only ever filled by tracking that needs the phone's position, its front camera or a
//! depth sensor: they exist, are empty, and answer as an empty one does.
//!
//! Main parts, in order: the tables, `register`, geometries for SceneKit, skeletons, joint names, and the
//! object a game keeps a scanned thing in.

use std::sync::OnceLock;

use super::errors;
use super::reference_pictures::objects_in_group;
use super::{has_camera, new_object, vectors};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::described::Answer::{Itself, Nothing, Whole};
use crate::apple::shared::described::Kind::{self, Flag, Strong};
use crate::apple::shared::described::{add_coding, describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::Registry;

const INSTANCE_SIZE: usize = 8;
const NO: isize = 0;
/// `NSNotFound`.
const NOT_FOUND: usize = isize::MAX as usize;
/// The joints of a body as a camera sees it, which Vision names alike, in an iPhone's order.
const BODY_JOINTS: [&str; 19] = [
    "head_joint",
    "neck_1_joint",
    "right_shoulder_1_joint",
    "right_forearm_joint",
    "right_hand_joint",
    "left_shoulder_1_joint",
    "left_forearm_joint",
    "left_hand_joint",
    "right_upLeg_joint",
    "right_leg_joint",
    "right_foot_joint",
    "left_upLeg_joint",
    "left_leg_joint",
    "left_foot_joint",
    "right_eye_joint",
    "left_eye_joint",
    "root",
    "right_ear_joint",
    "left_ear_joint",
];
/// Under which joint each of them hangs; the root hangs under none.
const BODY_PARENTS: [isize; 19] = [1, 16, 1, 2, 3, 1, 5, 6, 16, 8, 9, 16, 11, 12, 0, 0, -1, 14, 15];
/// Set on the definition of the flat body, the one an iPhone without body tracking still knows.
const FLAT: &str = "skeletonFlat";

const fn value(name: &'static str, properties: &'static [(&'static str, Kind)]) -> Described {
    Described {
        name,
        properties,
        ..BARE
    }
}

const VALUES: &[Described] = &[
    value(
        "ARLightEstimate",
        &[
            ("ambientIntensity", Kind::Real(1000.0)),
            ("ambientColorTemperature", Kind::Real(6500.0)),
        ],
    ),
    Described {
        parent: "ARLightEstimate",
        ..value(
            "ARDirectionalLightEstimate",
            &[
                ("sphericalHarmonicsCoefficients", Strong),
                ("primaryLightIntensity", Kind::Real(0.0)),
            ],
        )
    },
    Described {
        of_object: &[("points", Whole(NO)), ("identifiers", Whole(NO)), ("count", Whole(NO))],
        ..value("ARPointCloud", &[])
    },
    value(
        "ARPlaneExtent",
        &[
            ("rotationOnYAxis", Kind::Single(0.0)),
            ("width", Kind::Single(0.0)),
            ("height", Kind::Single(0.0)),
        ],
    ),
    Described {
        of_object: &[
            ("vertices", Whole(NO)),
            ("vertexCount", Whole(NO)),
            ("textureCoordinates", Whole(NO)),
            ("textureCoordinateCount", Whole(NO)),
            ("triangleIndices", Whole(NO)),
            ("triangleCount", Whole(NO)),
            ("boundaryVertices", Whole(NO)),
            ("boundaryVertexCount", Whole(NO)),
        ],
        ..value("ARPlaneGeometry", &[])
    },
    Described {
        of_object: &[
            // Made, but without a face's points, as the simulator makes it.
            ("initWithBlendShapes:", Itself),
            ("vertices", Whole(NO)),
            ("vertexCount", Whole(NO)),
            ("textureCoordinates", Whole(NO)),
            ("textureCoordinateCount", Whole(NO)),
            ("triangleIndices", Whole(NO)),
            ("triangleCount", Whole(NO)),
        ],
        ..value("ARFaceGeometry", &[])
    },
    value(
        "ARMeshGeometry",
        &[
            ("vertices", Strong),
            ("normals", Strong),
            ("faces", Strong),
            ("classification", Strong),
        ],
    ),
    value(
        "ARGeometrySource",
        &[
            ("buffer", Strong),
            ("count", Kind::Whole(0)),
            ("format", Kind::Whole(0)),
            ("componentsPerVector", Kind::Whole(0)),
            ("offset", Kind::Whole(0)),
            ("stride", Kind::Whole(0)),
        ],
    ),
    value(
        "ARGeometryElement",
        &[
            ("buffer", Strong),
            ("count", Kind::Whole(0)),
            ("bytesPerIndex", Kind::Whole(0)),
            ("indexCountPerPrimitive", Kind::Whole(0)),
            ("primitiveType", Kind::Whole(0)),
        ],
    ),
    value(
        "ARHitTestResult",
        &[
            ("type", Kind::Whole(0)),
            ("distance", Kind::Real(0.0)),
            ("anchor", Strong),
        ],
    ),
    value(
        "ARRaycastResult",
        &[
            ("target", Kind::Whole(0)),
            ("targetAlignment", Kind::Whole(0)),
            ("anchor", Strong),
        ],
    ),
    Described {
        of_object: &[("stopTracking", Nothing), ("updateTrackedRaycast:", Itself)],
        ..value("ARTrackedRaycast", &[])
    },
    value("ARWorldMap", &[("anchors", Strong), ("rawFeaturePoints", Strong)]),
    value(
        "ARGeoTrackingStatus",
        &[
            ("state", Kind::Whole(0)),
            ("stateReason", Kind::Whole(0)),
            ("accuracy", Kind::Whole(0)),
        ],
    ),
    value("ARCollaborationData", &[("priority", Kind::Whole(0))]),
    value("ARDepthData", &[("depthMap", Strong), ("confidenceMap", Strong)]),
    value("ARSkeleton", &[("definition", Strong), ("jointCount", Kind::Whole(0))]),
    Described {
        parent: "ARSkeleton",
        of_object: &[
            ("jointModelTransforms", Whole(NO)),
            ("jointLocalTransforms", Whole(NO)),
            ("isJointTracked:", Whole(NO)),
        ],
        ..value("ARSkeleton3D", &[])
    },
    Described {
        parent: "ARSkeleton",
        of_object: &[("jointLandmarks", Whole(NO)), ("isJointTracked:", Whole(NO))],
        ..value("ARSkeleton2D", &[])
    },
    value("ARBody2D", &[("skeleton", Strong)]),
    Described {
        of_object: &[
            ("initWithDevice:matteResolution:", Itself),
            ("generateMatteFromFrame:commandBuffer:", Nothing),
            ("generateDilatedDepthFromFrame:commandBuffer:", Nothing),
        ],
        ..value("ARMatteGenerator", &[])
    },
    value(
        "ARReferenceObject",
        &[
            ("name", Kind::Copied),
            ("resourceGroupName", Kind::Copied),
            ("rawFeaturePoints", Strong),
            ("anchors", Strong),
            ("referenceTransformSet", Flag(false)),
        ],
    ),
    value(
        "ARQuickLookPreviewItem",
        &[
            ("previewItemURL", Strong),
            ("previewItemTitle", Kind::Copied),
            ("canonicalWebPageURL", Strong),
            ("allowsContentScaling", Flag(true)),
        ],
    ),
];

pub(super) fn register(registry: &mut Registry) {
    describe(VALUES);
    methods(
        runtime::class_named("ARDirectionalLightEstimate"),
        &[("primaryLightDirection", down as usize)],
    );
    methods(
        runtime::class_named("ARQuickLookPreviewItem"),
        &[("initWithFileAtURL:", preview_of as usize)],
    );
    methods(
        runtime::class_named("ARPointCloud"),
        &[("description", cloud_description as usize)],
    );
    for name in [
        "ARWorldMap",
        "ARGeoTrackingStatus",
        "ARCollaborationData",
        "ARReferenceObject",
    ] {
        add_coding(name);
    }
    register_reference_object();
    register_geometries();
    register_skeletons();
    registry.function("ARSkeletonJointNameForRecognizedPointKey", joint_name_for_key as usize);
}

extern "C" fn down(_: Id, _: Sel) -> std::arch::aarch64::float32x4_t {
    vectors::vector3([0.0, -1.0, 0.0])
}

extern "C" fn preview_of(this: Id, _: Sel, url: Id) -> Id {
    if this != 0 {
        property_set_object(this, "previewItemURL", url);
    }
    this
}

extern "C" fn cloud_description(_: Id, _: Sel) -> Id {
    string::hand_out("<ARPointCloud: count=0>")
}

// ----- Geometries for SceneKit -----

fn register_geometries() {
    let plane = define_class("ARSCNPlaneGeometry", "SCNGeometry", INSTANCE_SIZE);
    class_methods(plane, &[("planeGeometryWithDevice:", plane_geometry as usize)]);
    methods(plane, &[("updateFromPlaneGeometry:", ignore as usize)]);
    let face = define_class("ARSCNFaceGeometry", "SCNGeometry", INSTANCE_SIZE);
    // A face is followed by the front camera's depth sensor, which no Android phone here lends a game.
    class_methods(
        face,
        &[
            ("faceGeometryWithDevice:", no_face as usize),
            ("faceGeometryWithDevice:fillMesh:", no_face as usize),
        ],
    );
    methods(face, &[("updateFromFaceGeometry:", ignore as usize)]);
}

/// A flat shape without points yet: its corners and picture places, and one list of triangles.
extern "C" fn plane_geometry(class: Class, _: Sel, device: Id) -> Id {
    if device == 0 {
        return 0;
    }
    let source = runtime::class_named("SCNGeometrySource");
    let corners = runtime::send(source, "geometrySourceWithVertices:count:", &[0, 0]);
    let places = runtime::send(source, "geometrySourceWithTextureCoordinates:count:", &[0, 0]);
    let data = runtime::send(runtime::class_named("NSData"), "data", &[]);
    // Triangles (`SCNGeometryPrimitiveTypeTriangles` is 0), none of them, in 16 bits each.
    let triangles = runtime::send(
        runtime::class_named("SCNGeometryElement"),
        "geometryElementWithData:primitiveType:primitiveCount:bytesPerIndex:",
        &[data, 0, 0, 2],
    );
    let sources = collections::array_autoreleased(&[corners, places]);
    let elements = collections::array_autoreleased(&[triangles]);
    runtime::send(class, "geometryWithSources:elements:", &[sources, elements])
}

extern "C" fn no_face(_: Class, _: Sel, _: Id) -> Id {
    0
}

extern "C" fn ignore(_: Id, _: Sel, _: Id) {}

// ----- Skeletons -----

/// The two bodies' definitions. The solid body's joints are only known to body tracking, which doesn't
/// run here.
fn register_skeletons() {
    let definition = define_class("ARSkeletonDefinition", "NSObject", INSTANCE_SIZE);
    class_methods(
        definition,
        &[
            ("defaultBody2DSkeletonDefinition", flat_body as usize),
            ("defaultBody3DSkeletonDefinition", solid_body as usize),
        ],
    );
    methods(
        definition,
        &[
            ("jointCount", joint_count as usize),
            ("jointNames", joint_names as usize),
            ("parentIndices", parent_indices as usize),
            ("neutralBodySkeleton3D", neutral_body as usize),
            ("indexForJointName:", joint_index as usize),
        ],
    );
}

extern "C" fn flat_body(_: Class, _: Sel) -> Id {
    static MADE: OnceLock<Id> = OnceLock::new();
    *MADE.get_or_init(|| {
        let definition = new_object("ARSkeletonDefinition");
        property_set(definition, FLAT, 1);
        definition
    })
}

extern "C" fn solid_body(_: Class, _: Sel) -> Id {
    static MADE: OnceLock<Id> = OnceLock::new();
    *MADE.get_or_init(|| new_object("ARSkeletonDefinition"))
}

/// The joints a definition names.
fn joints(definition: Id) -> &'static [&'static str] {
    match property_get(definition, FLAT) {
        Some(1) => &BODY_JOINTS,
        _ => &[],
    }
}

extern "C" fn joint_count(this: Id, _: Sel) -> usize {
    joints(this).len()
}

extern "C" fn joint_names(this: Id, _: Sel) -> Id {
    let names: Vec<Id> = joints(this).iter().map(|name| string::hand_out(name)).collect();
    collections::array_autoreleased(&names)
}

extern "C" fn parent_indices(this: Id, _: Sel) -> Id {
    let parents = BODY_PARENTS.iter().take(joints(this).len());
    let numbers: Vec<Id> = parents.map(|&parent| collections::number_int(parent as i64)).collect();
    collections::array_autoreleased(&numbers)
}

extern "C" fn neutral_body(this: Id, _: Sel) -> Id {
    static MADE: OnceLock<Id> = OnceLock::new();
    match joints(this).len() {
        0 => *MADE.get_or_init(|| new_object("ARSkeleton3D")),
        _ => 0,
    }
}

extern "C" fn joint_index(this: Id, _: Sel, name: Id) -> usize {
    let wanted = match name {
        0 => String::new(),
        name => string::get(name),
    };
    let place = joints(this).iter().position(|&joint| joint == wanted);
    place.unwrap_or(NOT_FOUND)
}

// ----- Joint names -----

/// The joint a Vision body point stands for, or nil for a point that is none.
extern "C" fn joint_name_for_key(key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let named = string::get(key);
    if BODY_JOINTS.contains(&named.as_str()) {
        key
    } else {
        0
    }
}

// ----- Scanned things -----

fn register_reference_object() {
    let class = runtime::class_named("ARReferenceObject");
    class_methods(
        class,
        &[("referenceObjectsInGroupNamed:bundle:", objects_in_group as usize)],
    );
    methods(
        class,
        &[
            ("initWithArchiveURL:error:", object_from_file as usize),
            ("exportObjectToURL:previewImage:error:", export as usize),
            ("referenceObjectByApplyingTransform:", nothing_for as usize),
            ("referenceObjectByMergingObject:error:", merge as usize),
            ("center", origin as usize),
            ("extent", origin as usize),
            ("scale", origin as usize),
        ],
    );
}

fn give_error(place: *mut Id, code: isize) {
    if !place.is_null() {
        // SAFETY: the game passes room for one object.
        unsafe { *place = errors::error(code) };
    }
}

/// A scanned thing's file can't be read without object detection.
extern "C" fn object_from_file(this: Id, _: Sel, _url: Id, error: *mut Id) -> Id {
    // The simulator answers nothing and says no more.
    if has_camera() {
        give_error(error, errors::INVALID_REFERENCE_OBJECT);
    }
    runtime::send(this, "release", &[]);
    0
}

extern "C" fn export(_: Id, _: Sel, _url: Id, _image: Id, error: *mut Id) -> bool {
    give_error(error, errors::FILE_FAILED);
    false
}

extern "C" fn merge(_: Id, _: Sel, _other: Id, error: *mut Id) -> Id {
    give_error(error, errors::OBJECT_MERGE_FAILED);
    0
}

extern "C" fn nothing_for(_: Id, _: Sel) -> Id {
    0
}

extern "C" fn origin(_: Id, _: Sel) -> std::arch::aarch64::float32x4_t {
    vectors::vector([0.0; 4])
}
