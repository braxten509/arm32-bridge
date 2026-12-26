//! Built-in procedural `SCNGeometry` subclasses (`SCNBox`, `SCNSphere`, `SCNPlane`, etc.).
//!
//! Used by `super::register` to define `SCNBox`, `SCNSphere`, `SCNPlane`, `SCNCylinder`,
//! `SCNCone`, `SCNCapsule`, `SCNTorus`, `SCNPyramid`, `SCNFloor`, `SCNTube`, and `SCNText`.
//! Rebuilds each primitive's real triangle mesh via `super::primitive_meshes` on creation and resize.
//!
//! Uses `super::{geometry, primitive_meshes, shape_pieces}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: instance-size constant, `register`, property/rebuild helpers, and
//! Objective-C constructors and dimension accessors for all 11 primitive classes.

use super::extrusions::{rebuild_text, LETTER_SIZE};
use super::geometry::set_procedural_mesh;
use super::primitive_meshes::{
    build_box_mesh, build_capsule_mesh, build_floor_mesh, build_frustum_mesh, build_plane_mesh, build_pyramid_mesh,
    build_sphere_mesh, build_torus_mesh, build_tube_mesh, DEFAULT_CAP_SEGMENTS, DEFAULT_PIPE_SEGMENTS,
    DEFAULT_RADIAL_SEGMENTS, DEFAULT_RING_SEGMENTS, DEFAULT_SPHERE_SEGMENTS,
};
use super::shape_pieces::{
    self, read_f64, read_isize, read_segments, write_f64, CAPSULE_CAP_SEGMENTS, CAPSULE_SEGMENTS, CHAMFER_SEGMENTS,
    CONE_SEGMENTS, CORNER_SEGMENTS, DEFAULT_CHAMFER_SEGMENTS, DEFAULT_CORNER_SEGMENTS, HEIGHT_PIECES, LENGTH_PIECES,
    TORUS_PIPE_SEGMENTS, TORUS_RING_SEGMENTS, TUBE_SEGMENTS, WIDTH_PIECES,
};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple::shared::stored_settings::stored_settings;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PRIMITIVE_INSTANCE_SIZE: usize = 8;

/// Defines every built-in procedural `SCNGeometry` subclass in the Objective-C runtime.
pub(super) fn register() {
    let box_class = define_class("SCNBox", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(
        box_class,
        &[("boxWithWidth:height:length:chamferRadius:", box_create as usize)],
    );
    methods(
        box_class,
        &[
            ("init", box_init as usize),
            ("width", box_width as usize),
            ("setWidth:", box_set_width as usize),
            ("height", box_height as usize),
            ("setHeight:", box_set_height as usize),
            ("length", box_length as usize),
            ("setLength:", box_set_length as usize),
            ("chamferRadius", box_chamfer_radius as usize),
            ("setChamferRadius:", box_set_chamfer_radius as usize),
        ],
    );
    stored_settings(box_class, &[WIDTH_PIECES, HEIGHT_PIECES, LENGTH_PIECES]);

    let sphere_class = define_class("SCNSphere", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(sphere_class, &[("sphereWithRadius:", sphere_create as usize)]);
    methods(
        sphere_class,
        &[
            ("init", sphere_init as usize),
            ("radius", sphere_radius as usize),
            ("setRadius:", sphere_set_radius as usize),
            ("segmentCount", sphere_segment_count as usize),
            ("setSegmentCount:", sphere_set_segment_count as usize),
            ("isGeodesic", sphere_geodesic as usize),
            ("setGeodesic:", sphere_set_geodesic as usize),
        ],
    );

    let plane_class = define_class("SCNPlane", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(plane_class, &[("planeWithWidth:height:", plane_create as usize)]);
    methods(
        plane_class,
        &[
            ("init", plane_init as usize),
            ("width", plane_width as usize),
            ("setWidth:", plane_set_width as usize),
            ("height", plane_height as usize),
            ("setHeight:", plane_set_height as usize),
            ("cornerRadius", plane_corner_radius as usize),
            ("setCornerRadius:", plane_set_corner_radius as usize),
        ],
    );
    stored_settings(plane_class, &[WIDTH_PIECES, HEIGHT_PIECES]);

    let cylinder_class = define_class("SCNCylinder", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(
        cylinder_class,
        &[("cylinderWithRadius:height:", cylinder_create as usize)],
    );
    methods(
        cylinder_class,
        &[
            ("init", cylinder_init as usize),
            ("radius", cylinder_radius as usize),
            ("setRadius:", cylinder_set_radius as usize),
            ("height", cylinder_height as usize),
            ("setHeight:", cylinder_set_height as usize),
            ("radialSegmentCount", cylinder_radial_segments as usize),
            ("setRadialSegmentCount:", cylinder_set_radial_segments as usize),
        ],
    );
    stored_settings(cylinder_class, &[HEIGHT_PIECES]);

    let cone_class = define_class("SCNCone", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(
        cone_class,
        &[("coneWithTopRadius:bottomRadius:height:", cone_create as usize)],
    );
    methods(
        cone_class,
        &[
            ("init", cone_init as usize),
            ("topRadius", cone_top_radius as usize),
            ("setTopRadius:", cone_set_top_radius as usize),
            ("bottomRadius", cone_bottom_radius as usize),
            ("setBottomRadius:", cone_set_bottom_radius as usize),
            ("height", cone_height as usize),
            ("setHeight:", cone_set_height as usize),
        ],
    );
    stored_settings(cone_class, &[HEIGHT_PIECES]);

    let capsule_class = define_class("SCNCapsule", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(
        capsule_class,
        &[("capsuleWithCapRadius:height:", capsule_create as usize)],
    );
    methods(
        capsule_class,
        &[
            ("init", capsule_init as usize),
            ("capRadius", capsule_radius as usize),
            ("setCapRadius:", capsule_set_radius as usize),
            ("height", capsule_height as usize),
            ("setHeight:", capsule_set_height as usize),
        ],
    );
    stored_settings(capsule_class, &[HEIGHT_PIECES]);

    let torus_class = define_class("SCNTorus", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(
        torus_class,
        &[("torusWithRingRadius:pipeRadius:", torus_create as usize)],
    );
    methods(
        torus_class,
        &[
            ("init", torus_init as usize),
            ("ringRadius", torus_ring_radius as usize),
            ("setRingRadius:", torus_set_ring_radius as usize),
            ("pipeRadius", torus_pipe_radius as usize),
            ("setPipeRadius:", torus_set_pipe_radius as usize),
        ],
    );

    let pyramid_class = define_class("SCNPyramid", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(
        pyramid_class,
        &[("pyramidWithWidth:height:length:", pyramid_create as usize)],
    );
    methods(
        pyramid_class,
        &[
            ("init", pyramid_init as usize),
            ("width", pyramid_width as usize),
            ("setWidth:", pyramid_set_width as usize),
            ("height", pyramid_height as usize),
            ("setHeight:", pyramid_set_height as usize),
            ("length", pyramid_length as usize),
            ("setLength:", pyramid_set_length as usize),
        ],
    );
    stored_settings(pyramid_class, &[WIDTH_PIECES, HEIGHT_PIECES, LENGTH_PIECES]);

    let floor = define_class("SCNFloor", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(floor, &[("floor", floor_create as usize)]);
    methods(
        floor,
        &[
            ("init", floor_init as usize),
            ("reflectivity", floor_reflectivity as usize),
            ("setReflectivity:", floor_set_reflectivity as usize),
        ],
    );

    let tube = define_class("SCNTube", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(
        tube,
        &[("tubeWithInnerRadius:outerRadius:height:", tube_create as usize)],
    );
    methods(
        tube,
        &[
            ("init", tube_init as usize),
            ("innerRadius", tube_inner_radius as usize),
            ("setInnerRadius:", tube_set_inner_radius as usize),
            ("outerRadius", tube_outer_radius as usize),
            ("setOuterRadius:", tube_set_outer_radius as usize),
            ("height", tube_height as usize),
            ("setHeight:", tube_set_height as usize),
        ],
    );
    stored_settings(tube, &[HEIGHT_PIECES]);

    let text = define_class("SCNText", "SCNGeometry", PRIMITIVE_INSTANCE_SIZE);
    class_methods(text, &[("textWithString:extrusionDepth:", text_create as usize)]);
    methods(
        text,
        &[
            ("init", text_init as usize),
            ("string", text_string as usize),
            ("setString:", text_set_string as usize),
            ("extrusionDepth", text_extrusion_depth as usize),
            ("setExtrusionDepth:", text_set_extrusion_depth as usize),
            ("font", text_font as usize),
            ("setFont:", text_set_font as usize),
        ],
    );
    shape_pieces::register();
}

macro_rules! dimension_accessor {
    ($get:ident, $set:ident, $key:literal, $default:expr, $rebuild:ident) => {
        extern "C" fn $get(this: Id, _: Sel) -> f64 {
            read_f64(this, $key, $default)
        }
        extern "C" fn $set(this: Id, _: Sel, value: f64) {
            write_f64(this, $key, value);
            $rebuild(this);
        }
    };
}

pub(super) fn rebuild_box(this: Id) {
    set_procedural_mesh(
        this,
        build_box_mesh(
            read_f64(this, "scnBoxWidth", 1.0) as f32,
            read_f64(this, "scnBoxHeight", 1.0) as f32,
            read_f64(this, "scnBoxLength", 1.0) as f32,
            read_f64(this, "scnBoxChamfer", 0.0) as f32,
            read_segments(this, CHAMFER_SEGMENTS, DEFAULT_CHAMFER_SEGMENTS),
        ),
    );
}

fn rebuild_sphere(this: Id) {
    set_procedural_mesh(
        this,
        build_sphere_mesh(
            read_f64(this, "scnSphereRadius", 0.5) as f32,
            read_isize(this, "scnSphereSegments", DEFAULT_SPHERE_SEGMENTS).max(3) as usize,
        ),
    );
}

pub(super) fn rebuild_plane(this: Id) {
    set_procedural_mesh(
        this,
        build_plane_mesh(
            read_f64(this, "scnPlaneWidth", 1.0) as f32,
            read_f64(this, "scnPlaneHeight", 1.0) as f32,
            read_f64(this, "scnPlaneCornerRadius", 0.0) as f32,
            read_segments(this, CORNER_SEGMENTS, DEFAULT_CORNER_SEGMENTS),
        ),
    );
}

fn rebuild_cylinder(this: Id) {
    let radius = read_f64(this, "scnCylinderRadius", 0.5) as f32;
    let height = read_f64(this, "scnCylinderHeight", 1.0) as f32;
    let segments = read_isize(this, "scnCylinderSegments", DEFAULT_RADIAL_SEGMENTS).max(3) as usize;
    set_procedural_mesh(this, build_frustum_mesh(radius, radius, height, segments));
}

pub(super) fn rebuild_cone(this: Id) {
    set_procedural_mesh(
        this,
        build_frustum_mesh(
            read_f64(this, "scnConeTopRadius", 0.0) as f32,
            read_f64(this, "scnConeBottomRadius", 0.5) as f32,
            read_f64(this, "scnConeHeight", 1.0) as f32,
            read_segments(this, CONE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS),
        ),
    );
}

pub(super) fn rebuild_capsule(this: Id) {
    set_procedural_mesh(
        this,
        build_capsule_mesh(
            read_f64(this, "scnCapsuleRadius", 0.5) as f32,
            read_f64(this, "scnCapsuleHeight", 2.0) as f32,
            read_segments(this, CAPSULE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS),
            read_segments(this, CAPSULE_CAP_SEGMENTS, DEFAULT_CAP_SEGMENTS),
        ),
    );
}

pub(super) fn rebuild_torus(this: Id) {
    set_procedural_mesh(
        this,
        build_torus_mesh(
            read_f64(this, "scnTorusRingRadius", 0.5) as f32,
            read_f64(this, "scnTorusPipeRadius", 0.25) as f32,
            read_segments(this, TORUS_RING_SEGMENTS, DEFAULT_RING_SEGMENTS),
            read_segments(this, TORUS_PIPE_SEGMENTS, DEFAULT_PIPE_SEGMENTS),
        ),
    );
}

fn rebuild_pyramid(this: Id) {
    set_procedural_mesh(
        this,
        build_pyramid_mesh(
            read_f64(this, "scnPyramidWidth", 1.0) as f32,
            read_f64(this, "scnPyramidHeight", 1.0) as f32,
            read_f64(this, "scnPyramidLength", 1.0) as f32,
        ),
    );
}

pub(super) fn rebuild_tube(this: Id) {
    set_procedural_mesh(
        this,
        build_tube_mesh(
            read_f64(this, "scnTubeInnerRadius", 0.25) as f32,
            read_f64(this, "scnTubeOuterRadius", 0.5) as f32,
            read_f64(this, "scnTubeHeight", 1.0) as f32,
            read_segments(this, TUBE_SEGMENTS, DEFAULT_RADIAL_SEGMENTS),
        ),
    );
}

extern "C" fn box_init(this: Id, _: Sel) -> Id {
    rebuild_box(this);
    this
}
extern "C" fn box_create(class: Class, _: Sel, width: f64, height: f64, length: f64, chamfer: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnBoxWidth", width);
    write_f64(created, "scnBoxHeight", height);
    write_f64(created, "scnBoxLength", length);
    write_f64(created, "scnBoxChamfer", chamfer);
    rebuild_box(created);
    counted::autorelease(created)
}
dimension_accessor!(box_width, box_set_width, "scnBoxWidth", 1.0, rebuild_box);
dimension_accessor!(box_height, box_set_height, "scnBoxHeight", 1.0, rebuild_box);
dimension_accessor!(box_length, box_set_length, "scnBoxLength", 1.0, rebuild_box);
dimension_accessor!(
    box_chamfer_radius,
    box_set_chamfer_radius,
    "scnBoxChamfer",
    0.0,
    rebuild_box
);

extern "C" fn sphere_init(this: Id, _: Sel) -> Id {
    rebuild_sphere(this);
    this
}
extern "C" fn sphere_create(class: Class, _: Sel, radius: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnSphereRadius", radius);
    rebuild_sphere(created);
    counted::autorelease(created)
}
dimension_accessor!(sphere_radius, sphere_set_radius, "scnSphereRadius", 0.5, rebuild_sphere);
extern "C" fn sphere_segment_count(this: Id, _: Sel) -> isize {
    read_isize(this, "scnSphereSegments", DEFAULT_SPHERE_SEGMENTS)
}
extern "C" fn sphere_set_segment_count(this: Id, _: Sel, value: isize) {
    property_set(this, "scnSphereSegments", value as u64);
    rebuild_sphere(this);
}
define_property!(sphere_geodesic, sphere_set_geodesic, "scnSphereGeodesic", bool, false);

extern "C" fn plane_init(this: Id, _: Sel) -> Id {
    rebuild_plane(this);
    this
}
extern "C" fn plane_create(class: Class, _: Sel, width: f64, height: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnPlaneWidth", width);
    write_f64(created, "scnPlaneHeight", height);
    rebuild_plane(created);
    counted::autorelease(created)
}
dimension_accessor!(plane_width, plane_set_width, "scnPlaneWidth", 1.0, rebuild_plane);
dimension_accessor!(plane_height, plane_set_height, "scnPlaneHeight", 1.0, rebuild_plane);
dimension_accessor!(
    plane_corner_radius,
    plane_set_corner_radius,
    "scnPlaneCornerRadius",
    0.0,
    rebuild_plane
);

extern "C" fn cylinder_init(this: Id, _: Sel) -> Id {
    rebuild_cylinder(this);
    this
}
extern "C" fn cylinder_create(class: Class, _: Sel, radius: f64, height: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnCylinderRadius", radius);
    write_f64(created, "scnCylinderHeight", height);
    rebuild_cylinder(created);
    counted::autorelease(created)
}
dimension_accessor!(
    cylinder_radius,
    cylinder_set_radius,
    "scnCylinderRadius",
    0.5,
    rebuild_cylinder
);
dimension_accessor!(
    cylinder_height,
    cylinder_set_height,
    "scnCylinderHeight",
    1.0,
    rebuild_cylinder
);
extern "C" fn cylinder_radial_segments(this: Id, _: Sel) -> isize {
    read_isize(this, "scnCylinderSegments", DEFAULT_RADIAL_SEGMENTS)
}
extern "C" fn cylinder_set_radial_segments(this: Id, _: Sel, value: isize) {
    property_set(this, "scnCylinderSegments", value as u64);
    rebuild_cylinder(this);
}

extern "C" fn cone_init(this: Id, _: Sel) -> Id {
    rebuild_cone(this);
    this
}
extern "C" fn cone_create(class: Class, _: Sel, top_radius: f64, bottom_radius: f64, height: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnConeTopRadius", top_radius);
    write_f64(created, "scnConeBottomRadius", bottom_radius);
    write_f64(created, "scnConeHeight", height);
    rebuild_cone(created);
    counted::autorelease(created)
}
dimension_accessor!(
    cone_top_radius,
    cone_set_top_radius,
    "scnConeTopRadius",
    0.0,
    rebuild_cone
);
dimension_accessor!(
    cone_bottom_radius,
    cone_set_bottom_radius,
    "scnConeBottomRadius",
    0.5,
    rebuild_cone
);
dimension_accessor!(cone_height, cone_set_height, "scnConeHeight", 1.0, rebuild_cone);

extern "C" fn capsule_init(this: Id, _: Sel) -> Id {
    rebuild_capsule(this);
    this
}
extern "C" fn capsule_create(class: Class, _: Sel, cap_radius: f64, height: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnCapsuleRadius", cap_radius);
    write_f64(created, "scnCapsuleHeight", height);
    rebuild_capsule(created);
    counted::autorelease(created)
}
dimension_accessor!(
    capsule_radius,
    capsule_set_radius,
    "scnCapsuleRadius",
    0.5,
    rebuild_capsule
);
dimension_accessor!(
    capsule_height,
    capsule_set_height,
    "scnCapsuleHeight",
    2.0,
    rebuild_capsule
);

extern "C" fn torus_init(this: Id, _: Sel) -> Id {
    rebuild_torus(this);
    this
}
extern "C" fn torus_create(class: Class, _: Sel, ring_radius: f64, pipe_radius: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnTorusRingRadius", ring_radius);
    write_f64(created, "scnTorusPipeRadius", pipe_radius);
    rebuild_torus(created);
    counted::autorelease(created)
}
dimension_accessor!(
    torus_ring_radius,
    torus_set_ring_radius,
    "scnTorusRingRadius",
    0.5,
    rebuild_torus
);
dimension_accessor!(
    torus_pipe_radius,
    torus_set_pipe_radius,
    "scnTorusPipeRadius",
    0.25,
    rebuild_torus
);

extern "C" fn pyramid_init(this: Id, _: Sel) -> Id {
    rebuild_pyramid(this);
    this
}
extern "C" fn pyramid_create(class: Class, _: Sel, width: f64, height: f64, length: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnPyramidWidth", width);
    write_f64(created, "scnPyramidHeight", height);
    write_f64(created, "scnPyramidLength", length);
    rebuild_pyramid(created);
    counted::autorelease(created)
}
dimension_accessor!(
    pyramid_width,
    pyramid_set_width,
    "scnPyramidWidth",
    1.0,
    rebuild_pyramid
);
dimension_accessor!(
    pyramid_height,
    pyramid_set_height,
    "scnPyramidHeight",
    1.0,
    rebuild_pyramid
);
dimension_accessor!(
    pyramid_length,
    pyramid_set_length,
    "scnPyramidLength",
    1.0,
    rebuild_pyramid
);

extern "C" fn floor_init(this: Id, _: Sel) -> Id {
    set_procedural_mesh(this, build_floor_mesh());
    this
}
extern "C" fn floor_create(class: Class, _: Sel) -> Id {
    counted::autorelease(floor_init(runtime::alloc_instance(class), 0))
}
define_property!(
    floor_reflectivity,
    floor_set_reflectivity,
    "scnFloorReflectivity",
    f64,
    0.25
);

extern "C" fn tube_init(this: Id, _: Sel) -> Id {
    rebuild_tube(this);
    this
}
extern "C" fn tube_create(class: Class, _: Sel, inner_radius: f64, outer_radius: f64, height: f64) -> Id {
    let created = runtime::alloc_instance(class);
    write_f64(created, "scnTubeInnerRadius", inner_radius);
    write_f64(created, "scnTubeOuterRadius", outer_radius);
    write_f64(created, "scnTubeHeight", height);
    rebuild_tube(created);
    counted::autorelease(created)
}
dimension_accessor!(
    tube_inner_radius,
    tube_set_inner_radius,
    "scnTubeInnerRadius",
    0.25,
    rebuild_tube
);
dimension_accessor!(
    tube_outer_radius,
    tube_set_outer_radius,
    "scnTubeOuterRadius",
    0.5,
    rebuild_tube
);
dimension_accessor!(tube_height, tube_set_height, "scnTubeHeight", 1.0, rebuild_tube);

extern "C" fn text_init(this: Id, _: Sel) -> Id {
    rebuild_text(this);
    this
}
extern "C" fn text_create(class: Class, _: Sel, text_object: Id, extrusion_depth: f64) -> Id {
    let created = runtime::alloc_instance(class);
    text_set_string(created, 0, text_object);
    write_f64(created, "scnTextExtrusionDepth", extrusion_depth);
    rebuild_text(created);
    counted::autorelease(created)
}
dimension_accessor!(
    text_extrusion_depth,
    text_set_extrusion_depth,
    "scnTextExtrusionDepth",
    0.2,
    rebuild_text
);
define_property!(text_string, keep_text_string, "scnTextString", copy, 0);
define_property!(kept_text_font, keep_text_font, "scnTextFont", id, 0);

extern "C" fn text_font(this: Id, selector: Sel) -> Id {
    match kept_text_font(this, selector) {
        0 => crate::apple::screens::controls::font("Helvetica", LETTER_SIZE),
        font => font,
    }
}

extern "C" fn text_set_string(this: Id, selector: Sel, words: Id) {
    keep_text_string(this, selector, words);
    rebuild_text(this);
}

extern "C" fn text_set_font(this: Id, selector: Sel, font: Id) {
    keep_text_font(this, selector, font);
    rebuild_text(this);
}
