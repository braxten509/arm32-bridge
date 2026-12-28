//! Segment counts, stored dimensions, analytic bounds, and mesh rebuild helpers of built-in shapes.
//!
//! Used by `super::primitives` to rebuild procedural meshes when dimensions change, and by
//! `super::geometry` to copy shape properties.
//!
//! Uses `super::{geometry, math, primitive_meshes, round_meshes}` and
//! `crate::apple::shared::{object, properties}`.
//!
//! Main parts, in order: storage keys and defaults, public read/write helpers, public mesh rebuild
//! functions with analytic bounds, `register`, `copy_shape_properties`, and Objective-C segment
//! accessors.

use super::geometry::set_procedural_shape;
use super::math::{ScnBoundingBox, ScnVector3};
use super::primitive_meshes::{build_box_mesh, build_floor_meshes, build_plane_mesh, build_pyramid_mesh, BoxSegments};
use super::round_meshes::{
    build_capsule_mesh, build_frustum_mesh, build_sphere_mesh, build_torus_mesh, build_tube_mesh, DEFAULT_CAP_SEGMENTS,
    DEFAULT_PIPE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS, DEFAULT_RING_SEGMENTS, DEFAULT_SPHERE_SEGMENTS,
};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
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
pub(super) const WIDTH_SEGMENTS: &str = "scnWidthSegments";
pub(super) const HEIGHT_SEGMENTS: &str = "scnHeightSegments";
pub(super) const LENGTH_SEGMENTS: &str = "scnLengthSegments";
pub(super) const DEFAULT_FLAT_SEGMENTS: isize = 1;

const FLOOR_BOUND_EXTENT: f32 = 1.0e9;
const FLOOR_BOUND_THICKNESS: f32 = 1.0e-5;

/// Every key holding a shape's numeric dimensions or segment counts, for copying.
const SHAPE_VALUE_KEYS: [&str; 41] = [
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
    "scnFloorWidth",
    "scnFloorLength",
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
    WIDTH_SEGMENTS,
    HEIGHT_SEGMENTS,
    LENGTH_SEGMENTS,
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

/// Rebuilds an `SCNBox` mesh with all six side elements and updates its analytic bounds.
pub(super) fn rebuild_box(this: Id) {
    let width = read_f64(this, "scnBoxWidth", 1.0);
    let height = read_f64(this, "scnBoxHeight", 1.0);
    let length = read_f64(this, "scnBoxLength", 1.0);
    let chamfer = read_f64(this, "scnBoxChamfer", 0.0);
    let segments = BoxSegments {
        width: read_segments(this, WIDTH_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
        height: read_segments(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
        length: read_segments(this, LENGTH_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
        chamfer: read_segments(this, CHAMFER_SEGMENTS, DEFAULT_CHAMFER_SEGMENTS),
    };
    let (rendered, exposed) = build_box_mesh(width as f32, height as f32, length as f32, chamfer as f32, segments);
    let bounds = symmetric_bounds(width * 0.5, height * 0.5, length * 0.5);
    set_procedural_shape(this, rendered, exposed, bounds);
}

pub(super) fn rebuild_sphere(this: Id) {
    let radius = read_f64(this, "scnSphereRadius", 0.5);
    let mesh = build_sphere_mesh(
        radius as f32,
        read_segments(this, "scnSphereSegments", DEFAULT_SPHERE_SEGMENTS),
        property_get(this, "scnSphereGeodesic").is_some_and(|value| value != 0),
    );
    set_procedural_shape(this, mesh, None, symmetric_bounds(radius, radius, radius));
}

pub(super) fn rebuild_plane(this: Id) {
    let width = read_f64(this, "scnPlaneWidth", 1.0);
    let height = read_f64(this, "scnPlaneHeight", 1.0);
    let corner = read_f64(this, "scnPlaneCornerRadius", 0.0);
    let mesh = build_plane_mesh(
        width as f32,
        height as f32,
        corner as f32,
        read_segments(this, WIDTH_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
        read_segments(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
        read_segments(this, CORNER_SEGMENTS, DEFAULT_CORNER_SEGMENTS),
    );
    set_procedural_shape(this, mesh, None, symmetric_bounds(width * 0.5, height * 0.5, 0.0));
}

pub(super) fn rebuild_cylinder(this: Id) {
    let radius = read_f64(this, "scnCylinderRadius", 0.5);
    let height = read_f64(this, "scnCylinderHeight", 1.0);
    let mesh = build_frustum_mesh(
        radius as f32,
        radius as f32,
        height as f32,
        read_segments(this, "scnCylinderSegments", DEFAULT_RADIAL_SEGMENTS),
        read_segments(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
    );
    set_procedural_shape(this, mesh, None, symmetric_bounds(radius, height * 0.5, radius));
}

pub(super) fn rebuild_cone(this: Id) {
    let top = read_f64(this, "scnConeTopRadius", 0.0);
    let bottom = read_f64(this, "scnConeBottomRadius", 0.5);
    let height = read_f64(this, "scnConeHeight", 1.0);
    let mesh = build_frustum_mesh(
        top as f32,
        bottom as f32,
        height as f32,
        read_segments(this, CONE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS),
        read_segments(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
    );
    let bounds = if top.is_nan() || bottom.is_nan() || height.is_nan() {
        None
    } else {
        let radius = top.max(bottom);
        symmetric_bounds(radius, height * 0.5, radius)
    };
    set_procedural_shape(this, mesh, None, bounds);
}

pub(super) fn rebuild_capsule(this: Id) {
    let radius = read_f64(this, "scnCapsuleRadius", 0.5);
    let height = read_f64(this, "scnCapsuleHeight", 2.0);
    let mesh = build_capsule_mesh(
        radius as f32,
        height as f32,
        read_segments(this, CAPSULE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS),
        read_segments(this, CAPSULE_CAP_SEGMENTS, DEFAULT_CAP_SEGMENTS),
        read_segments(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
    );
    set_procedural_shape(this, mesh, None, symmetric_bounds(radius, height * 0.5, radius));
}

pub(super) fn rebuild_torus(this: Id) {
    let ring = read_f64(this, "scnTorusRingRadius", 0.5);
    let pipe = read_f64(this, "scnTorusPipeRadius", 0.25);
    let mesh = build_torus_mesh(
        ring as f32,
        pipe as f32,
        read_segments(this, TORUS_RING_SEGMENTS, DEFAULT_RING_SEGMENTS),
        read_segments(this, TORUS_PIPE_SEGMENTS, DEFAULT_PIPE_SEGMENTS),
    );
    let outer = ring + pipe;
    set_procedural_shape(this, mesh, None, symmetric_bounds(outer, pipe, outer));
}

pub(super) fn rebuild_pyramid(this: Id) {
    let width = read_f64(this, "scnPyramidWidth", 1.0);
    let height = read_f64(this, "scnPyramidHeight", 1.0);
    let length = read_f64(this, "scnPyramidLength", 1.0);
    let mesh = build_pyramid_mesh(
        width as f32,
        height as f32,
        length as f32,
        read_segments(this, WIDTH_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
        read_segments(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
        read_segments(this, LENGTH_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
    );
    let bounds = if width.is_nan() || height.is_nan() || length.is_nan() {
        None
    } else {
        let (half_x, half_z) = ((width * 0.5) as f32, (length * 0.5) as f32);
        Some(ScnBoundingBox {
            minimum: ScnVector3 {
                x: -half_x,
                y: 0.0,
                z: -half_z,
            },
            maximum: ScnVector3 {
                x: half_x,
                y: height as f32,
                z: half_z,
            },
        })
    };
    set_procedural_shape(this, mesh, None, bounds);
}

pub(super) fn rebuild_floor(this: Id) {
    let width = read_f64(this, "scnFloorWidth", 0.0);
    let length = read_f64(this, "scnFloorLength", 0.0);
    let (rendered, exposed) = build_floor_meshes(width as f32, length as f32);
    let bounds = if width.is_nan() || length.is_nan() {
        None
    } else {
        let half_x = if width > 0.0 { width as f32 } else { FLOOR_BOUND_EXTENT };
        let half_z = if length > 0.0 {
            length as f32
        } else {
            FLOOR_BOUND_EXTENT
        };
        Some(ScnBoundingBox {
            minimum: ScnVector3 {
                x: -half_x,
                y: 0.0,
                z: -half_z,
            },
            maximum: ScnVector3 {
                x: half_x,
                y: FLOOR_BOUND_THICKNESS,
                z: half_z,
            },
        })
    };
    set_procedural_shape(this, rendered, Some(exposed), bounds);
}

pub(super) fn rebuild_tube(this: Id) {
    let inner = read_f64(this, "scnTubeInnerRadius", 0.25);
    let outer = read_f64(this, "scnTubeOuterRadius", 0.5);
    let height = read_f64(this, "scnTubeHeight", 1.0);
    let mesh = build_tube_mesh(
        inner as f32,
        outer as f32,
        height as f32,
        read_segments(this, TUBE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS),
        read_segments(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS),
    );
    let bounds = if inner.is_nan() || outer.is_nan() || height.is_nan() {
        None
    } else {
        let radius = outer.max(inner);
        symmetric_bounds(radius, height * 0.5, radius)
    };
    set_procedural_shape(this, mesh, None, bounds);
}

/// Registers every segment-count getter and setter across the built-in shapes.
pub(super) fn register() {
    let lists: [(&str, &[(&str, usize)]); 8] = [
        (
            "SCNBox",
            &[
                ("chamferSegmentCount", chamfer_segments as usize),
                ("setChamferSegmentCount:", set_chamfer_segments as usize),
                ("widthSegmentCount", flat_width_segments as usize),
                ("setWidthSegmentCount:", set_box_width_segments as usize),
                ("heightSegmentCount", flat_height_segments as usize),
                ("setHeightSegmentCount:", set_box_height_segments as usize),
                ("lengthSegmentCount", flat_length_segments as usize),
                ("setLengthSegmentCount:", set_box_length_segments as usize),
            ],
        ),
        (
            "SCNPlane",
            &[
                ("cornerSegmentCount", corner_segments as usize),
                ("setCornerSegmentCount:", set_corner_segments as usize),
                ("widthSegmentCount", flat_width_segments as usize),
                ("setWidthSegmentCount:", set_plane_width_segments as usize),
                ("heightSegmentCount", flat_height_segments as usize),
                ("setHeightSegmentCount:", set_plane_height_segments as usize),
            ],
        ),
        (
            "SCNCylinder",
            &[
                ("heightSegmentCount", flat_height_segments as usize),
                ("setHeightSegmentCount:", set_cylinder_height_segments as usize),
            ],
        ),
        (
            "SCNCone",
            &[
                ("radialSegmentCount", cone_segments as usize),
                ("setRadialSegmentCount:", set_cone_segments as usize),
                ("heightSegmentCount", flat_height_segments as usize),
                ("setHeightSegmentCount:", set_cone_height_segments as usize),
            ],
        ),
        (
            "SCNTube",
            &[
                ("radialSegmentCount", tube_segments as usize),
                ("setRadialSegmentCount:", set_tube_segments as usize),
                ("heightSegmentCount", flat_height_segments as usize),
                ("setHeightSegmentCount:", set_tube_height_segments as usize),
            ],
        ),
        (
            "SCNCapsule",
            &[
                ("radialSegmentCount", capsule_segments as usize),
                ("setRadialSegmentCount:", set_capsule_segments as usize),
                ("capSegmentCount", capsule_cap_segments as usize),
                ("setCapSegmentCount:", set_capsule_cap_segments as usize),
                ("heightSegmentCount", flat_height_segments as usize),
                ("setHeightSegmentCount:", set_capsule_height_segments as usize),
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
        (
            "SCNPyramid",
            &[
                ("widthSegmentCount", flat_width_segments as usize),
                ("setWidthSegmentCount:", set_pyramid_width_segments as usize),
                ("heightSegmentCount", flat_height_segments as usize),
                ("setHeightSegmentCount:", set_pyramid_height_segments as usize),
                ("lengthSegmentCount", flat_length_segments as usize),
                ("setLengthSegmentCount:", set_pyramid_length_segments as usize),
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

// ----- Private helpers and Objective-C segment accessors -----

fn symmetric_bounds(half_x: f64, half_y: f64, half_z: f64) -> Option<ScnBoundingBox> {
    if half_x.is_nan() || half_y.is_nan() || half_z.is_nan() {
        return None;
    }
    let (x, y, z) = (half_x as f32, half_y as f32, half_z as f32);
    Some(ScnBoundingBox {
        minimum: ScnVector3 { x: -x, y: -y, z: -z },
        maximum: ScnVector3 { x, y, z },
    })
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

macro_rules! flat_segment_setter {
    ($set:ident, $key:expr, $rebuild:ident) => {
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            property_set(this, $key, value as u64);
            $rebuild(this);
        }
    };
}

extern "C" fn flat_width_segments(this: Id, _: Sel) -> isize {
    read_isize(this, WIDTH_SEGMENTS, DEFAULT_FLAT_SEGMENTS)
}
extern "C" fn flat_height_segments(this: Id, _: Sel) -> isize {
    read_isize(this, HEIGHT_SEGMENTS, DEFAULT_FLAT_SEGMENTS)
}
extern "C" fn flat_length_segments(this: Id, _: Sel) -> isize {
    read_isize(this, LENGTH_SEGMENTS, DEFAULT_FLAT_SEGMENTS)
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

flat_segment_setter!(set_box_width_segments, WIDTH_SEGMENTS, rebuild_box);
flat_segment_setter!(set_box_height_segments, HEIGHT_SEGMENTS, rebuild_box);
flat_segment_setter!(set_box_length_segments, LENGTH_SEGMENTS, rebuild_box);
flat_segment_setter!(set_plane_width_segments, WIDTH_SEGMENTS, rebuild_plane);
flat_segment_setter!(set_plane_height_segments, HEIGHT_SEGMENTS, rebuild_plane);
flat_segment_setter!(set_cylinder_height_segments, HEIGHT_SEGMENTS, rebuild_cylinder);
flat_segment_setter!(set_cone_height_segments, HEIGHT_SEGMENTS, rebuild_cone);
flat_segment_setter!(set_tube_height_segments, HEIGHT_SEGMENTS, rebuild_tube);
flat_segment_setter!(set_capsule_height_segments, HEIGHT_SEGMENTS, rebuild_capsule);
flat_segment_setter!(set_pyramid_width_segments, WIDTH_SEGMENTS, rebuild_pyramid);
flat_segment_setter!(set_pyramid_height_segments, HEIGHT_SEGMENTS, rebuild_pyramid);
flat_segment_setter!(set_pyramid_length_segments, LENGTH_SEGMENTS, rebuild_pyramid);
