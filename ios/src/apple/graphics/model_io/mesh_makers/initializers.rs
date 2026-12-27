//! The class methods and initializers that make shape meshes.
//!
//! Used by `super` (`mesh_makers`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) extern "C" fn new_box(
    _class: Class,
    _: Sel,
    dimensions: float32x4_t,
    segments: uint32x4_t,
    geometry_type: isize,
    inward: bool,
    allocator: Id,
) -> Id {
    generate_box(from_float3(dimensions), from_uint3(segments), inward).into_mesh(geometry_type, allocator)
}

pub(super) extern "C" fn init_box(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    segments: uint32x4_t,
    inward: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    generate_box(from_float3(extent), from_uint3(segments), inward).install_into(this, geometry_type, allocator)
}

pub(super) extern "C" fn new_plane(
    _class: Class,
    _: Sel,
    dimensions: float32x2_t,
    segments: uint32x2_t,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let size = from_float2(dimensions);
    let segs = from_uint2(segments);
    generate_plane(size[0], size[1], segs[0], segs[1]).into_mesh(geometry_type, allocator)
}

pub(super) extern "C" fn init_plane(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    segments: uint32x2_t,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let size = from_float3(extent);
    let segs = from_uint2(segments);
    generate_plane(size[0], size[2], segs[0], segs[1]).install_into(this, geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn new_ellipsoid(
    _class: Class,
    _: Sel,
    radii: float32x4_t,
    radial: usize,
    vertical: usize,
    geometry_type: isize,
    inward: bool,
    hemisphere: bool,
    allocator: Id,
) -> Id {
    generate_ellipsoid(from_float3(radii), radial, vertical, hemisphere, hemisphere, inward)
        .into_mesh(geometry_type, allocator)
}

pub(super) extern "C" fn init_sphere(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    segments: uint32x2_t,
    inward: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let ext = from_float3(extent);
    let segs = from_uint2(segments);
    generate_ellipsoid(
        [ext[0] * 0.5, ext[1] * 0.5, ext[2] * 0.5],
        segs[0] as usize,
        segs[1] as usize,
        false,
        false,
        inward,
    )
    .install_into(this, geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_hemisphere(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    segments: uint32x2_t,
    inward: bool,
    cap: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let ext = from_float3(extent);
    let segs = from_uint2(segments);
    generate_ellipsoid(
        [ext[0] * 0.5, ext[1] * 0.5, ext[2] * 0.5],
        segs[0] as usize,
        segs[1] as usize,
        true,
        cap,
        inward,
    )
    .install_into(this, geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn new_cylinder(
    _class: Class,
    _: Sel,
    height: f32,
    radii: float32x2_t,
    radial: usize,
    vertical: usize,
    geometry_type: isize,
    inward: bool,
    allocator: Id,
) -> Id {
    let pair = from_float2(radii);
    generate_tapered_cylinder(height, pair, pair, radial, vertical, true, true, inward)
        .into_mesh(geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_cylinder(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    segments: uint32x2_t,
    inward: bool,
    top_cap: bool,
    bottom_cap: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let ext = from_float3(extent);
    let segs = from_uint2(segments);
    let radii = [ext[0] * 0.5, ext[2] * 0.5];
    generate_tapered_cylinder(
        ext[1],
        radii,
        radii,
        segs[0] as usize,
        segs[1] as usize,
        top_cap,
        bottom_cap,
        inward,
    )
    .install_into(this, geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn new_cone(
    _class: Class,
    _: Sel,
    height: f32,
    radii: float32x2_t,
    radial: usize,
    vertical: usize,
    geometry_type: isize,
    inward: bool,
    allocator: Id,
) -> Id {
    let pair = from_float2(radii);
    generate_tapered_cylinder(height, [0.0, 0.0], pair, radial, vertical, false, true, inward)
        .into_mesh(geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_cone(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    segments: uint32x2_t,
    inward: bool,
    cap: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let ext = from_float3(extent);
    let segs = from_uint2(segments);
    generate_tapered_cylinder(
        ext[1],
        [0.0, 0.0],
        [ext[0] * 0.5, ext[2] * 0.5],
        segs[0] as usize,
        segs[1] as usize,
        false,
        cap,
        inward,
    )
    .install_into(this, geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn new_capsule(
    _class: Class,
    _: Sel,
    height: f32,
    radii: float32x2_t,
    radial: usize,
    vertical: usize,
    hemisphere: usize,
    geometry_type: isize,
    inward: bool,
    allocator: Id,
) -> Id {
    generate_capsule(height, from_float2(radii), radial, vertical, hemisphere, inward)
        .into_mesh(geometry_type, allocator)
}

#[allow(clippy::too_many_arguments)]
pub(super) extern "C" fn init_capsule(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    cylinder_segments: uint32x2_t,
    hemisphere_segments: usize,
    inward: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let ext = from_float3(extent);
    let segs = from_uint2(cylinder_segments);
    generate_capsule(
        ext[1],
        [ext[0] * 0.5, ext[2] * 0.5],
        segs[0] as usize,
        segs[1] as usize,
        hemisphere_segments,
        inward,
    )
    .install_into(this, geometry_type, allocator)
}

pub(super) extern "C" fn new_icosahedron(_class: Class, _: Sel, radius: f32, inward: bool, allocator: Id) -> Id {
    generate_icosahedron([radius, radius, radius], inward).into_mesh(GEOMETRY_TYPE_TRIANGLES, allocator)
}

pub(super) extern "C" fn new_icosahedron_typed(
    _class: Class,
    _: Sel,
    radius: f32,
    inward: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    generate_icosahedron([radius, radius, radius], inward).into_mesh(geometry_type, allocator)
}

pub(super) extern "C" fn init_icosahedron(
    this: Id,
    _: Sel,
    extent: float32x4_t,
    inward: bool,
    geometry_type: isize,
    allocator: Id,
) -> Id {
    let ext = from_float3(extent);
    generate_icosahedron([ext[0] * 0.5, ext[1] * 0.5, ext[2] * 0.5], inward).install_into(
        this,
        geometry_type,
        allocator,
    )
}

pub(super) extern "C" fn new_subdivided(_class: Class, _: Sel, source: Id, submesh_index: usize, levels: usize) -> Id {
    let allocator = if source != 0 {
        runtime::send(source, "allocator", &[])
    } else {
        0
    };
    subdivide_mesh(source, submesh_index, levels).into_mesh(GEOMETRY_TYPE_TRIANGLES, allocator)
}

pub(super) extern "C" fn init_subdivided(
    this: Id,
    _: Sel,
    source: Id,
    submesh_index: usize,
    levels: usize,
    allocator: Id,
) -> Id {
    subdivide_mesh(source, submesh_index, levels).install_into(this, GEOMETRY_TYPE_TRIANGLES, allocator)
}
