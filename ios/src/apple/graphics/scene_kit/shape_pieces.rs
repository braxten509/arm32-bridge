//! In how many pieces the round sides of the built-in 3D shapes are cut, and reading a shape's sizes.
//!
//! Used by `super::primitives`, which makes the shapes and builds their triangles again when a
//! setting changes, and by `super::geometry` for copies.
//!
//! Uses `super::{primitive_meshes, primitives}` and `crate::apple::shared::{object, properties, stored_settings}`.
//!
//! Main parts, in order: the names settings are kept under, reading and writing them, the settings
//! of round sides, `register`, and copying a shape's sizes.

use super::primitive_meshes::{
    DEFAULT_CAP_SEGMENTS, DEFAULT_PIPE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS, DEFAULT_RING_SEGMENTS,
};
use super::primitives::{rebuild_box, rebuild_capsule, rebuild_cone, rebuild_plane, rebuild_torus, rebuild_tube};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::Setting;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CHAMFER_SEGMENTS: &str = "scnBoxChamferSegments";
pub(super) const CORNER_SEGMENTS: &str = "scnPlaneCornerSegments";
pub(super) const DEFAULT_CHAMFER_SEGMENTS: isize = 5;
pub(super) const DEFAULT_CORNER_SEGMENTS: isize = 10;
pub(super) const CONE_SEGMENTS: &str = "scnConeSegments";
pub(super) const TUBE_SEGMENTS: &str = "scnTubeSegments";
pub(super) const CAPSULE_SEGMENTS: &str = "scnCapsuleSegments";
pub(super) const CAPSULE_CAP_SEGMENTS: &str = "scnCapsuleCapSegments";
pub(super) const TORUS_RING_SEGMENTS: &str = "scnTorusRingSegments";
pub(super) const TORUS_PIPE_SEGMENTS: &str = "scnTorusPipeSegments";
/// In how many pieces a flat side is cut, which nobody can see.
pub(super) const HEIGHT_PIECES: (&str, Setting) = ("heightSegmentCount", Setting::Integer(1));
pub(super) const WIDTH_PIECES: (&str, Setting) = ("widthSegmentCount", Setting::Integer(1));
pub(super) const LENGTH_PIECES: (&str, Setting) = ("lengthSegmentCount", Setting::Integer(1));

/// Every name a shape's sizes are kept under, for copying.
const SHAPE_VALUE_KEYS: [&str; 36] = [
    "scnBoxWidth",
    "scnBoxHeight",
    "scnBoxLength",
    "scnBoxChamfer",
    "scnSphereRadius",
    "scnSphereSegments",
    "scnSphereGeodesic",
    "scnPlaneWidth",
    "scnPlaneHeight",
    "scnPlaneCornerRadius",
    "scnCylinderRadius",
    "scnCylinderHeight",
    "scnCylinderSegments",
    "scnConeTopRadius",
    "scnConeBottomRadius",
    "scnConeHeight",
    "scnCapsuleRadius",
    "scnCapsuleHeight",
    "scnTorusRingRadius",
    "scnTorusPipeRadius",
    "scnPyramidWidth",
    "scnPyramidHeight",
    "scnPyramidLength",
    "scnFloorReflectivity",
    "scnTubeInnerRadius",
    "scnTubeOuterRadius",
    "scnTubeHeight",
    "scnTextExtrusionDepth",
    CHAMFER_SEGMENTS,
    CORNER_SEGMENTS,
    CONE_SEGMENTS,
    TUBE_SEGMENTS,
    CAPSULE_SEGMENTS,
    CAPSULE_CAP_SEGMENTS,
    TORUS_RING_SEGMENTS,
    TORUS_PIPE_SEGMENTS,
];

pub(super) fn read_f64(this: Id, key: &'static str, default: f64) -> f64 {
    property_get(this, key).map(f64::from_bits).unwrap_or(default)
}

pub(super) fn write_f64(this: Id, key: &'static str, value: f64) {
    property_set(this, key, value.to_bits());
}

pub(super) fn read_isize(this: Id, key: &'static str, default: isize) -> isize {
    property_get(this, key).map(|value| value as isize).unwrap_or(default)
}

pub(super) fn read_segments(this: Id, key: &'static str, default: isize) -> usize {
    read_isize(this, key, default).max(0) as usize
}

/// A setting for in how many pieces a round side is cut.
macro_rules! segment_accessor {
    ($get:ident, $set:ident, $key:expr, $default:expr, $rebuild:ident) => {
        extern "C" fn $get(this: Id, _: Sel) -> isize {
            read_isize(this, $key, $default)
        }
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            property_set(this, $key, value as u64);
            $rebuild(this);
        }
    };
}

segment_accessor!(
    chamfer_segments,
    set_chamfer_segments,
    CHAMFER_SEGMENTS,
    DEFAULT_CHAMFER_SEGMENTS,
    rebuild_box
);
segment_accessor!(
    corner_segments,
    set_corner_segments,
    CORNER_SEGMENTS,
    DEFAULT_CORNER_SEGMENTS,
    rebuild_plane
);
segment_accessor!(
    cone_segments,
    set_cone_segments,
    CONE_SEGMENTS,
    DEFAULT_RADIAL_SEGMENTS,
    rebuild_cone
);
segment_accessor!(
    tube_segments,
    set_tube_segments,
    TUBE_SEGMENTS,
    DEFAULT_RADIAL_SEGMENTS,
    rebuild_tube
);
segment_accessor!(
    capsule_segments,
    set_capsule_segments,
    CAPSULE_SEGMENTS,
    DEFAULT_RADIAL_SEGMENTS,
    rebuild_capsule
);
segment_accessor!(
    capsule_cap_segments,
    set_capsule_cap_segments,
    CAPSULE_CAP_SEGMENTS,
    DEFAULT_CAP_SEGMENTS,
    rebuild_capsule
);
segment_accessor!(
    torus_ring_segments,
    set_torus_ring_segments,
    TORUS_RING_SEGMENTS,
    DEFAULT_RING_SEGMENTS,
    rebuild_torus
);
segment_accessor!(
    torus_pipe_segments,
    set_torus_pipe_segments,
    TORUS_PIPE_SEGMENTS,
    DEFAULT_PIPE_SEGMENTS,
    rebuild_torus
);

/// Gives the round shapes the settings.
pub(super) fn register() {
    let lists: [(&str, &[(&str, usize)]); 6] = [
        (
            "SCNBox",
            &[
                ("chamferSegmentCount", chamfer_segments as usize),
                ("setChamferSegmentCount:", set_chamfer_segments as usize),
            ],
        ),
        (
            "SCNPlane",
            &[
                ("cornerSegmentCount", corner_segments as usize),
                ("setCornerSegmentCount:", set_corner_segments as usize),
            ],
        ),
        (
            "SCNCone",
            &[
                ("radialSegmentCount", cone_segments as usize),
                ("setRadialSegmentCount:", set_cone_segments as usize),
            ],
        ),
        (
            "SCNTube",
            &[
                ("radialSegmentCount", tube_segments as usize),
                ("setRadialSegmentCount:", set_tube_segments as usize),
            ],
        ),
        (
            "SCNCapsule",
            &[
                ("radialSegmentCount", capsule_segments as usize),
                ("setRadialSegmentCount:", set_capsule_segments as usize),
                ("capSegmentCount", capsule_cap_segments as usize),
                ("setCapSegmentCount:", set_capsule_cap_segments as usize),
            ],
        ),
        (
            "SCNTorus",
            &[
                ("ringSegmentCount", torus_ring_segments as usize),
                ("setRingSegmentCount:", set_torus_ring_segments as usize),
                ("pipeSegmentCount", torus_pipe_segments as usize),
                ("setPipeSegmentCount:", set_torus_pipe_segments as usize),
            ],
        ),
    ];
    for (class, list) in lists {
        methods(runtime::class_named(class), list);
    }
}

/// Gives a copied geometry the sizes, so that resizing the copy keeps the other ones.
pub(super) fn copy_shape_properties(from: Id, to: Id) {
    for key in SHAPE_VALUE_KEYS {
        if let Some(value) = property_get(from, key) {
            property_set(to, key, value);
        }
    }
    for key in ["scnTextString", "scnTextFont"] {
        let value = property_get(from, key).unwrap_or(0) as Id;
        if value != 0 {
            property_set_object(to, key, value);
        }
    }
}
