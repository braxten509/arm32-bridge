//! Rarer and newer settings of SceneKit's classes, and small classes that mostly keep values.
//!
//! Used by `super::register` and `super::physics_world` (`factors`). Uses `super::{joints, math, node_hierarchy, scene}`,
//! `crate::apple::shared::{described, object, properties}` and `crate::apple_objects::runtime`.
//!
//! Scene files can't be read, so what would load one gives nothing.
//!
//! Main parts, in order: the tables, `register`, a body's factors, and views.

use super::joints::{read, vector_property, write, Keys};
use super::math::{ScnVector3, VECTOR3_ONE, VECTOR3_ZERO};
use super::node_hierarchy::collect_subtree_nodes;
use super::scene::ensure_scene_children;
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Nothing, Part, Tell, Whole as Number};
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Weak, Whole};
use crate::apple::shared::described::Told::Whole as Says;
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Id, Sel};

const NEW: &[Described] = &[
    Described {
        name: "SCNCameraController",
        properties: &[
            ("delegate", Weak),
            ("pointOfView", Strong),
            ("interactionMode", Whole(0)),
            ("automaticTarget", Flag(false)),
            ("inertiaEnabled", Flag(false)),
            ("inertiaFriction", Real(0.05)),
            ("minimumVerticalAngle", Real(0.0)),
            ("maximumVerticalAngle", Real(0.0)),
            ("minimumHorizontalAngle", Real(0.0)),
            ("maximumHorizontalAngle", Real(0.0)),
        ],
        of_object: &[
            ("stopInertia", Nothing),
            ("isInertiaRunning", Number(0)),
            ("clearRoll", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "SCNCameraControlConfiguration",
        properties: &[
            ("autoSwitchToFreeCamera", Flag(true)),
            ("allowsTranslation", Flag(true)),
            ("flyModeVelocity", Real(1.0)),
            ("panSensitivity", Real(1.0)),
            ("truckSensitivity", Real(1.0)),
            ("rotationSensitivity", Real(1.0)),
        ],
        ..BARE
    },
    Described {
        name: "SCNReferenceNode",
        parent: "SCNNode",
        properties: &[("referenceURL", Copied), ("loadingPolicy", Whole(0))],
        of_class: &[("referenceNodeWithURL:", Number(0))],
        of_object: &[("load", Nothing), ("unload", Nothing), ("isLoaded", Number(0))],
    },
    Described {
        name: "SCNSceneSource",
        of_class: &[
            ("sceneSourceWithURL:options:", Number(0)),
            ("sceneSourceWithData:options:", Number(0)),
        ],
        of_object: &[
            ("initWithURL:options:", Number(0)),
            ("initWithData:options:", Number(0)),
        ],
        ..BARE
    },
    Described {
        name: "SCNGeometryTessellator",
        properties: &[
            ("tessellationFactorScale", Real(1.0)),
            ("tessellationPartitionMode", Whole(0)),
            ("adaptive", Flag(false)),
            ("screenSpace", Flag(false)),
            ("edgeTessellationFactor", Real(1.0)),
            ("insideTessellationFactor", Real(1.0)),
            ("maximumEdgeLength", Real(1.0)),
            ("smoothingMode", Whole(0)),
        ],
        ..BARE
    },
];

const ADDED: &[Described] = &[
    Described {
        name: "SCNView",
        properties: &[
            ("eaglContext", Strong),
            ("jitteringEnabled", Flag(false)),
            ("temporalAntialiasingEnabled", Flag(false)),
            ("debugOptions", Whole(0)),
            ("technique", Copied),
            ("usesReverseZ", Flag(true)),
        ],
        of_object: &[
            ("defaultCameraController", Part("SCNCameraController")),
            ("cameraControlConfiguration", Part("SCNCameraControlConfiguration")),
            // Drawn with Metal.
            ("renderingAPI", Number(0)),
            ("currentRenderCommandEncoder", Number(0)),
            ("colorPixelFormat", Number(80)),
            ("prepareObject:shouldAbortBlock:", Number(1)),
            ("prepareObjects:withCompletionHandler:", Tell(1, &[Says(1)])),
        ],
        ..BARE
    },
    Described {
        name: "SCNScene",
        properties: &[
            ("wantsScreenSpaceReflection", Flag(false)),
            ("screenSpaceReflectionSampleCount", Whole(64)),
            ("screenSpaceReflectionMaximumDistance", Real(1000.0)),
            ("screenSpaceReflectionStride", Real(8.0)),
        ],
        of_object: &[("writeToURL:options:delegate:progressHandler:", Number(0))],
        ..BARE
    },
    Described {
        name: "SCNNode",
        properties: &[("rendererDelegate", Weak)],
        ..BARE
    },
    Described {
        name: "SCNMaterial",
        properties: &[("fresnelExponent", Real(0.0))],
        of_object: &[
            ("clearCoat", Part("SCNMaterialProperty")),
            ("clearCoatRoughness", Part("SCNMaterialProperty")),
            ("clearCoatNormal", Part("SCNMaterialProperty")),
            ("handleBindingOfSymbol:usingBlock:", Nothing),
            ("handleUnbindingOfSymbol:usingBlock:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "SCNPhysicsBody",
        properties: &[
            ("charge", Real(0.0)),
            ("allowsResting", Flag(true)),
            ("usesDefaultMomentOfInertia", Flag(true)),
            ("continuousCollisionDetectionThreshold", Real(0.0)),
            ("linearRestingThreshold", Real(0.1)),
            ("angularRestingThreshold", Real(0.1)),
        ],
        ..BARE
    },
    Described {
        name: "SCNLight",
        properties: &[("IESProfileURL", Copied)],
        ..BARE
    },
    Described {
        name: "SCNCamera",
        properties: &[
            ("screenSpaceAmbientOcclusionIntensity", Real(0.0)),
            ("screenSpaceAmbientOcclusionRadius", Real(5.0)),
            ("screenSpaceAmbientOcclusionBias", Real(0.03)),
            ("screenSpaceAmbientOcclusionDepthThreshold", Real(0.2)),
            ("screenSpaceAmbientOcclusionNormalThreshold", Real(0.3)),
        ],
        of_object: &[("colorGrading", Part("SCNMaterialProperty"))],
        ..BARE
    },
    Described {
        name: "SCNPhysicsWorld",
        of_object: &[(
            "convexSweepTestWithShape:fromTransform:toTransform:options:",
            crate::apple::shared::described::Answer::EmptyList,
        )],
        ..BARE
    },
];

pub(super) fn register() {
    describe(NEW);
    extend(ADDED);
    methods(
        runtime::class_named("SCNPhysicsBody"),
        &[
            ("velocityFactor", velocity_factor as usize),
            ("setVelocityFactor:", set_velocity_factor as usize),
            ("angularVelocityFactor", angular_factor as usize),
            ("setAngularVelocityFactor:", set_angular_factor as usize),
            ("momentOfInertia", inertia as usize),
            ("setMomentOfInertia:", set_inertia as usize),
            ("centerOfMassOffset", mass_offset as usize),
            ("setCenterOfMassOffset:", set_mass_offset as usize),
        ],
    );
    methods(
        runtime::class_named("SCNView"),
        &[("nodesInsideFrustumWithPointOfView:", nodes_in_sight as usize)],
    );
    methods(
        runtime::class_named("SCNLight"),
        &[
            ("shadowMapSize", shadow_size as usize),
            ("setShadowMapSize:", set_shadow_size as usize),
        ],
    );
}

// ----- A body's factors -----

const VELOCITY: Keys = ["speedPartX", "speedPartY", "speedPartZ"];
const ANGULAR: Keys = ["spinPartX", "spinPartY", "spinPartZ"];
const INERTIA: Keys = ["inertiaX", "inertiaY", "inertiaZ"];
const OFFSET: Keys = ["massOffsetX", "massOffsetY", "massOffsetZ"];

/// How much of a body's movement and spin along each axis is let through.
pub(super) fn factors(body: Id) -> [ScnVector3; 2] {
    [read(body, VELOCITY, VECTOR3_ONE), read(body, ANGULAR, VECTOR3_ONE)]
}

/// A vector with each part multiplied by the other's.
pub(super) fn by_parts(vector: ScnVector3, parts: ScnVector3) -> ScnVector3 {
    ScnVector3 {
        x: vector.x * parts.x,
        y: vector.y * parts.y,
        z: vector.z * parts.z,
    }
}

vector_property!(velocity_factor, set_velocity_factor, VELOCITY, VECTOR3_ONE);
vector_property!(angular_factor, set_angular_factor, ANGULAR, VECTOR3_ONE);
vector_property!(inertia, set_inertia, INERTIA, VECTOR3_ZERO);
vector_property!(mass_offset, set_mass_offset, OFFSET, VECTOR3_ZERO);

// ----- Views and lights -----

extern "C" fn nodes_in_sight(this: Id, _: Sel, point_of_view: Id) -> Id {
    let scene = runtime::send(this, "scene", &[]);
    let root = if scene == 0 { 0 } else { ensure_scene_children(scene).0 };
    let nodes: Vec<Id> = collect_subtree_nodes(root)
        .into_iter()
        .filter(|node| runtime::send(*node, "geometry", &[]) != 0)
        .filter(|node| runtime::send(this, "isNodeInsideFrustum:withPointOfView:", &[*node, point_of_view]) & 0xFF != 0)
        .collect();
    counted::autorelease(collections::array_from(&nodes))
}

type Size = crate::apple::graphics::geometry::Size;

extern "C" fn shadow_size(this: Id, _: Sel) -> Size {
    let part = |key| property_get(this, key).map_or(0.0, f64::from_bits);
    Size {
        width: part("shadowMapWidth"),
        height: part("shadowMapHeight"),
    }
}

extern "C" fn set_shadow_size(this: Id, _: Sel, size: Size) {
    property_set(this, "shadowMapWidth", size.width.to_bits());
    property_set(this, "shadowMapHeight", size.height.to_bits());
}
