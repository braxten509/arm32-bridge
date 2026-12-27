//! `MDLVoxelArray`: 3D voxel grids from meshes/assets, CSG boolean operations, shell fields, and meshing.
//!
//! Used by `super::register` so apps can voxelize meshes, query or set voxels, combine volumes and make a
//! mesh of the exposed faces. Uses `super`, `apple::core_data`, `apple::shared` and the runtime.
//!
//! Main parts, in order: `VoxelGridState`, `register`, voxelization and meshing helpers, and
//! Objective-C method handlers.

use std::arch::aarch64::{float32x4_t, int32x4_t};
use std::collections::HashSet;

use super::mesh::{build_standard_mesh, read_mesh_positions, read_submesh_triangles, GEOMETRY_TYPE_TRIANGLES};
use super::objects::bounds_to_pair;
use super::{
    define_model_class, from_float3, from_int4, make_bounding_box, to_float3, to_int4, BoundingBox, PerObject,
    VoxelExtent,
};
use crate::apple::core_data::{collections, data};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Id, Sel};

#[derive(Clone)]
struct VoxelGridState {
    voxels: HashSet<[i32; 4]>,
    min_bound: [f32; 3],
    max_bound: [f32; 3],
    voxel_size: [f32; 3],
    interior_thickness: f32,
    exterior_thickness: f32,
    signed_shell_field: bool,
}

impl Default for VoxelGridState {
    fn default() -> Self {
        Self {
            voxels: HashSet::new(),
            min_bound: [0.0; 3],
            max_bound: [1.0; 3],
            voxel_size: [0.1; 3],
            interior_thickness: 0.0,
            exterior_thickness: 0.0,
            signed_shell_field: false,
        }
    }
}

static VOXEL_ARRAYS: PerObject<VoxelGridState> = PerObject::new();

/// Registers the `MDLVoxelArray` Objective-C class.
pub(super) fn register() {
    let voxel_array = define_model_class("MDLVoxelArray", "MDLObject", &[]);
    methods(
        voxel_array,
        &[
            ("initWithAsset:divisions:patchRadius:", init_with_asset as usize),
            (
                "initWithAsset:divisions:interiorShells:exteriorShells:patchRadius:",
                init_with_asset_shells as usize,
            ),
            (
                "initWithAsset:divisions:interiorNBWidth:exteriorNBWidth:patchRadius:",
                init_with_asset_widths as usize,
            ),
            ("initWithData:boundingBox:voxelExtent:", init_with_data as usize),
            ("count", voxel_count as usize),
            ("voxelIndexExtent", gives_vectors!(voxel_index_extent)),
            ("boundingBox", gives_vectors!(voxel_bounding_box)),
            ("isValidSignedShellField", voxel_is_signed_shell as usize),
            ("shellFieldInteriorThickness", voxel_interior_thickness as usize),
            ("setShellFieldInteriorThickness:", voxel_set_interior_thickness as usize),
            ("shellFieldExteriorThickness", voxel_exterior_thickness as usize),
            ("setShellFieldExteriorThickness:", voxel_set_exterior_thickness as usize),
            ("convertToSignedShellField", voxel_convert_signed as usize),
            ("setVoxelAtIndex:", voxel_set_at as usize),
            (
                "voxelExistsAtIndex:allowAnyX:allowAnyY:allowAnyZ:allowAnyShell:",
                voxel_exists as usize,
            ),
            ("voxelIndices", voxel_indices_data as usize),
            ("voxelsWithinExtent:", voxel_indices_within as usize),
            ("indexOfSpatialLocation:", voxel_index_of_location as usize),
            ("spatialLocationOfIndex:", voxel_location_of_index as usize),
            ("voxelBoundingBoxAtIndex:", gives_vectors!(voxel_box_at_index)),
            ("setVoxelsForMesh:divisions:patchRadius:", voxel_set_for_mesh as usize),
            (
                "setVoxelsForMesh:divisions:interiorShells:exteriorShells:patchRadius:",
                voxel_set_for_mesh_shells as usize,
            ),
            (
                "setVoxelsForMesh:divisions:interiorNBWidth:exteriorNBWidth:patchRadius:",
                voxel_set_for_mesh_widths as usize,
            ),
            ("unionWithVoxels:", voxel_union as usize),
            ("differenceWithVoxels:", voxel_difference as usize),
            ("intersectWithVoxels:", voxel_intersect as usize),
            ("coarseMesh", voxel_coarse_mesh as usize),
            ("coarseMeshUsingAllocator:", voxel_coarse_mesh_allocator as usize),
            ("meshUsingAllocator:", voxel_coarse_mesh_allocator as usize),
        ],
    );
    runtime::on_object_finished(|dead| {
        VOXEL_ARRAYS.forget(dead);
    });
}

fn voxelize_mesh_into(state: &mut VoxelGridState, mesh: Id, divisions: i32) {
    let positions = read_mesh_positions(mesh);
    if positions.is_empty() {
        return;
    }
    let steps = divisions.max(1) as f32;
    let mut min_pt = [f32::INFINITY; 3];
    let mut max_pt = [f32::NEG_INFINITY; 3];
    for point in &positions {
        for axis in 0..3 {
            min_pt[axis] = min_pt[axis].min(point[axis]);
            max_pt[axis] = max_pt[axis].max(point[axis]);
        }
    }
    let longest = (max_pt[0] - min_pt[0])
        .max(max_pt[1] - min_pt[1])
        .max(max_pt[2] - min_pt[2])
        .max(1e-4);
    let cell = longest / steps;
    state.min_bound = min_pt;
    state.max_bound = max_pt;
    state.voxel_size = [cell, cell, cell];

    let mut add_point = |point: [f32; 3]| {
        let cell_x = ((point[0] - min_pt[0]) / cell).floor() as i32;
        let cell_y = ((point[1] - min_pt[1]) / cell).floor() as i32;
        let cell_z = ((point[2] - min_pt[2]) / cell).floor() as i32;
        state.voxels.insert([cell_x, cell_y, cell_z, 0]);
    };

    for submesh in collections::array_items(runtime::send(mesh, "submeshes", &[])) {
        for [first, second, third] in read_submesh_triangles(submesh) {
            let (Some(&p0), Some(&p1), Some(&p2)) = (
                positions.get(first as usize),
                positions.get(second as usize),
                positions.get(third as usize),
            ) else {
                continue;
            };
            let first_edge = distance3(p0, p1);
            let second_edge = distance3(p0, p2);
            let samples = ((first_edge.max(second_edge) / (cell * 0.5)).ceil() as usize).clamp(1, 32);
            for step_first in 0..=samples {
                let share_first = step_first as f32 / samples as f32;
                for step_second in 0..=(samples - step_first) {
                    let share_second = step_second as f32 / samples as f32;
                    let share_third = 1.0 - share_first - share_second;
                    add_point([
                        p0[0] * share_third + p1[0] * share_first + p2[0] * share_second,
                        p0[1] * share_third + p1[1] * share_first + p2[1] * share_second,
                        p0[2] * share_third + p1[2] * share_first + p2[2] * share_second,
                    ]);
                }
            }
        }
    }
    for &point in &positions {
        add_point(point);
    }
}

fn distance3(first: [f32; 3], second: [f32; 3]) -> f32 {
    let dx = second[0] - first[0];
    let dy = second[1] - first[1];
    let dz = second[2] - first[2];
    (dx * dx + dy * dy + dz * dz).sqrt()
}

fn build_mesh_from_voxels(state: &VoxelGridState, allocator: Id) -> Id {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut texcoords = Vec::new();
    let mut indices = Vec::new();
    let occupied: HashSet<[i32; 3]> = state
        .voxels
        .iter()
        .map(|entry| [entry[0], entry[1], entry[2]])
        .collect();
    let neighbors: [([i32; 3], [f32; 3], [[f32; 3]; 4]); 6] = [
        (
            [1, 0, 0],
            [1.0, 0.0, 0.0],
            [[1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [1.0, 1.0, 1.0], [1.0, 0.0, 1.0]],
        ),
        (
            [-1, 0, 0],
            [-1.0, 0.0, 0.0],
            [[0.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 0.0]],
        ),
        (
            [0, 1, 0],
            [0.0, 1.0, 0.0],
            [[0.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 1.0, 1.0], [1.0, 1.0, 0.0]],
        ),
        (
            [0, -1, 0],
            [0.0, -1.0, 0.0],
            [[0.0, 0.0, 1.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 0.0, 1.0]],
        ),
        (
            [0, 0, 1],
            [0.0, 0.0, 1.0],
            [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 1.0], [0.0, 1.0, 1.0]],
        ),
        (
            [0, 0, -1],
            [0.0, 0.0, -1.0],
            [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
        ),
    ];
    for &voxel in &occupied {
        for &(offset, normal, corners) in &neighbors {
            let adjacent = [voxel[0] + offset[0], voxel[1] + offset[1], voxel[2] + offset[2]];
            if occupied.contains(&adjacent) {
                continue;
            }
            let base = positions.len() as u32;
            for corner in corners {
                positions.push([
                    state.min_bound[0] + (voxel[0] as f32 + corner[0]) * state.voxel_size[0],
                    state.min_bound[1] + (voxel[1] as f32 + corner[1]) * state.voxel_size[1],
                    state.min_bound[2] + (voxel[2] as f32 + corner[2]) * state.voxel_size[2],
                ]);
                normals.push(normal);
            }
            texcoords.extend_from_slice(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
            indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
    }
    build_standard_mesh(
        &positions,
        &normals,
        &texcoords,
        &indices,
        GEOMETRY_TYPE_TRIANGLES,
        0,
        allocator,
    )
}

fn encode_voxel_list(voxels: &[[i32; 4]]) -> Id {
    let mut bytes = Vec::with_capacity(voxels.len() * 16);
    for entry in voxels {
        for lane in entry {
            bytes.extend_from_slice(&lane.to_le_bytes());
        }
    }
    counted::autorelease(data::make(&bytes))
}

// ----- Objective-C handlers -----

extern "C" fn init_with_asset(this: Id, _: Sel, asset: Id, divisions: i32, _patch_radius: f32) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let mut state = VoxelGridState::default();
    if asset != 0 {
        let mesh_class = runtime::class_named("MDLMesh");
        for mesh in collections::array_items(runtime::send(asset, "childObjectsOfClass:", &[mesh_class])) {
            voxelize_mesh_into(&mut state, mesh, divisions);
        }
    }
    VOXEL_ARRAYS.set(this, state);
    this
}

extern "C" fn init_with_asset_shells(
    this: Id,
    _: Sel,
    asset: Id,
    divisions: i32,
    interior_shells: i32,
    exterior_shells: i32,
    patch_radius: f32,
) -> Id {
    init_with_asset(this, 0, asset, divisions, patch_radius);
    VOXEL_ARRAYS.with(this, |state| {
        state.interior_thickness = interior_shells as f32 * state.voxel_size[0];
        state.exterior_thickness = exterior_shells as f32 * state.voxel_size[0];
    });
    this
}

extern "C" fn init_with_asset_widths(
    this: Id,
    _: Sel,
    asset: Id,
    divisions: i32,
    interior_width: f32,
    exterior_width: f32,
    patch_radius: f32,
) -> Id {
    init_with_asset(this, 0, asset, divisions, patch_radius);
    VOXEL_ARRAYS.with(this, |state| {
        state.interior_thickness = interior_width;
        state.exterior_thickness = exterior_width;
    });
    this
}

extern "C" fn init_with_data(
    this: Id,
    _: Sel,
    raw_data: Id,
    max_bounds: float32x4_t,
    min_bounds: float32x4_t,
    extent: f32,
) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    let (min_bound, max_bound) = bounds_to_pair(BoundingBox { max_bounds, min_bounds });
    let cell = extent.max(1e-4);
    let mut voxels = HashSet::new();
    if raw_data != 0 {
        let bytes = data::bytes(raw_data);
        for chunk in bytes.chunks_exact(16) {
            voxels.insert([
                i32::from_le_bytes(chunk[0..4].try_into().unwrap()),
                i32::from_le_bytes(chunk[4..8].try_into().unwrap()),
                i32::from_le_bytes(chunk[8..12].try_into().unwrap()),
                i32::from_le_bytes(chunk[12..16].try_into().unwrap()),
            ]);
        }
    }
    // Apple takes nothing from a list with a cell before the first one.
    if voxels.iter().any(|voxel| voxel[..3].iter().any(|&place| place < 0)) {
        voxels.clear();
    }
    VOXEL_ARRAYS.set(
        this,
        VoxelGridState {
            voxels,
            min_bound,
            max_bound,
            voxel_size: [cell, cell, cell],
            ..VoxelGridState::default()
        },
    );
    this
}

extern "C" fn voxel_count(this: Id, _: Sel) -> usize {
    VOXEL_ARRAYS.read(this, |state| state.voxels.len()).unwrap_or(0)
}

extern "C" fn voxel_index_extent(this: Id, _: Sel) -> VoxelExtent {
    VOXEL_ARRAYS
        .read(this, |state| {
            if state.voxels.is_empty() {
                return VoxelExtent {
                    minimum_extent: to_int4([0; 4]),
                    maximum_extent: to_int4([0; 4]),
                };
            }
            let mut min_index = [i32::MAX; 4];
            let mut max_index = [i32::MIN; 4];
            for voxel in &state.voxels {
                for axis in 0..4 {
                    min_index[axis] = min_index[axis].min(voxel[axis]);
                    max_index[axis] = max_index[axis].max(voxel[axis]);
                }
            }
            VoxelExtent {
                minimum_extent: to_int4(min_index),
                maximum_extent: to_int4(max_index),
            }
        })
        .unwrap_or_else(|| VoxelExtent {
            minimum_extent: to_int4([0; 4]),
            maximum_extent: to_int4([0; 4]),
        })
}

/// The far corners of the first and the last filled cell; without one the corners are the wrong way round.
extern "C" fn voxel_bounding_box(this: Id, _: Sel) -> BoundingBox {
    let mut minimum = [f32::MAX; 3];
    let mut maximum = [f32::MIN; 3];
    VOXEL_ARRAYS.read(this, |state| {
        for voxel in &state.voxels {
            for axis in 0..3 {
                let corner = (voxel[axis] + 1) as f32 * state.voxel_size[axis];
                minimum[axis] = minimum[axis].min(corner);
                maximum[axis] = maximum[axis].max(corner);
            }
        }
    });
    make_bounding_box(minimum, maximum)
}

extern "C" fn voxel_is_signed_shell(this: Id, _: Sel) -> bool {
    VOXEL_ARRAYS
        .read(this, |state| state.signed_shell_field)
        .unwrap_or(false)
}
extern "C" fn voxel_interior_thickness(this: Id, _: Sel) -> f32 {
    VOXEL_ARRAYS.read(this, |state| state.interior_thickness).unwrap_or(0.0)
}
extern "C" fn voxel_set_interior_thickness(this: Id, _: Sel, value: f32) {
    VOXEL_ARRAYS.with(this, |state| state.interior_thickness = value);
}
extern "C" fn voxel_exterior_thickness(this: Id, _: Sel) -> f32 {
    VOXEL_ARRAYS.read(this, |state| state.exterior_thickness).unwrap_or(0.0)
}
extern "C" fn voxel_set_exterior_thickness(this: Id, _: Sel, value: f32) {
    VOXEL_ARRAYS.with(this, |state| state.exterior_thickness = value);
}
extern "C" fn voxel_convert_signed(this: Id, _: Sel) {
    VOXEL_ARRAYS.with(this, |state| state.signed_shell_field = true);
}

extern "C" fn voxel_set_at(this: Id, _: Sel, index: int32x4_t) {
    VOXEL_ARRAYS.with(this, |state| {
        state.voxels.insert(from_int4(index));
    });
}

extern "C" fn voxel_exists(
    this: Id,
    _: Sel,
    index: int32x4_t,
    any_x: bool,
    any_y: bool,
    any_z: bool,
    any_shell: bool,
) -> bool {
    let wanted = from_int4(index);
    VOXEL_ARRAYS
        .read(this, |state| {
            if !any_x && !any_y && !any_z && !any_shell {
                return state.voxels.contains(&wanted);
            }
            state.voxels.iter().any(|entry| {
                (any_x || entry[0] == wanted[0])
                    && (any_y || entry[1] == wanted[1])
                    && (any_z || entry[2] == wanted[2])
                    && (any_shell || entry[3] == wanted[3])
            })
        })
        .unwrap_or(false)
}

extern "C" fn voxel_indices_data(this: Id, _: Sel) -> Id {
    let list: Vec<[i32; 4]> = VOXEL_ARRAYS
        .read(this, |state| state.voxels.iter().copied().collect())
        .unwrap_or_default();
    encode_voxel_list(&list)
}

extern "C" fn voxel_indices_within(this: Id, _: Sel, minimum: int32x4_t, maximum: int32x4_t) -> Id {
    let min_ext = from_int4(minimum);
    let max_ext = from_int4(maximum);
    let list: Vec<[i32; 4]> = VOXEL_ARRAYS
        .read(this, |state| {
            state
                .voxels
                .iter()
                .copied()
                .filter(|voxel| (0..4).all(|axis| voxel[axis] >= min_ext[axis] && voxel[axis] <= max_ext[axis]))
                .collect()
        })
        .unwrap_or_default();
    encode_voxel_list(&list)
}

extern "C" fn voxel_index_of_location(this: Id, _: Sel, location: float32x4_t) -> int32x4_t {
    let point = from_float3(location);
    VOXEL_ARRAYS
        .read(this, |state| {
            to_int4([
                (point[0] / state.voxel_size[0].max(1e-5)).floor() as i32,
                (point[1] / state.voxel_size[1].max(1e-5)).floor() as i32,
                (point[2] / state.voxel_size[2].max(1e-5)).floor() as i32,
                0,
            ])
        })
        .unwrap_or_else(|| to_int4([0; 4]))
}

extern "C" fn voxel_location_of_index(this: Id, _: Sel, index: int32x4_t) -> float32x4_t {
    let cell = from_int4(index);
    VOXEL_ARRAYS
        .read(this, |state| {
            to_float3([
                (cell[0] as f32 + 0.5) * state.voxel_size[0],
                (cell[1] as f32 + 0.5) * state.voxel_size[1],
                (cell[2] as f32 + 0.5) * state.voxel_size[2],
            ])
        })
        .unwrap_or_else(|| to_float3([0.0; 3]))
}

extern "C" fn voxel_box_at_index(this: Id, _: Sel, index: int32x4_t) -> BoundingBox {
    let cell = from_int4(index);
    VOXEL_ARRAYS
        .read(this, |state| {
            let minimum = [
                cell[0] as f32 * state.voxel_size[0],
                cell[1] as f32 * state.voxel_size[1],
                cell[2] as f32 * state.voxel_size[2],
            ];
            let maximum = [
                minimum[0] + state.voxel_size[0],
                minimum[1] + state.voxel_size[1],
                minimum[2] + state.voxel_size[2],
            ];
            make_bounding_box(minimum, maximum)
        })
        .unwrap_or_else(|| make_bounding_box([0.0; 3], [0.0; 3]))
}

extern "C" fn voxel_set_for_mesh(this: Id, _: Sel, mesh: Id, divisions: i32, _patch_radius: f32) {
    VOXEL_ARRAYS.with(this, |state| voxelize_mesh_into(state, mesh, divisions));
}

extern "C" fn voxel_set_for_mesh_shells(
    this: Id,
    _: Sel,
    mesh: Id,
    divisions: i32,
    interior: i32,
    exterior: i32,
    patch_radius: f32,
) {
    voxel_set_for_mesh(this, 0, mesh, divisions, patch_radius);
    VOXEL_ARRAYS.with(this, |state| {
        state.interior_thickness = interior as f32 * state.voxel_size[0];
        state.exterior_thickness = exterior as f32 * state.voxel_size[0];
    });
}

extern "C" fn voxel_set_for_mesh_widths(
    this: Id,
    _: Sel,
    mesh: Id,
    divisions: i32,
    interior: f32,
    exterior: f32,
    patch_radius: f32,
) {
    voxel_set_for_mesh(this, 0, mesh, divisions, patch_radius);
    VOXEL_ARRAYS.with(this, |state| {
        state.interior_thickness = interior;
        state.exterior_thickness = exterior;
    });
}

extern "C" fn voxel_union(this: Id, _: Sel, other: Id) {
    let other_voxels = VOXEL_ARRAYS
        .read(other, |state| state.voxels.clone())
        .unwrap_or_default();
    VOXEL_ARRAYS.with(this, |state| state.voxels.extend(other_voxels));
}

extern "C" fn voxel_difference(this: Id, _: Sel, other: Id) {
    let other_voxels = VOXEL_ARRAYS
        .read(other, |state| state.voxels.clone())
        .unwrap_or_default();
    VOXEL_ARRAYS.with(this, |state| {
        state.voxels.retain(|entry| !other_voxels.contains(entry));
    });
}

extern "C" fn voxel_intersect(this: Id, _: Sel, other: Id) {
    let other_voxels = VOXEL_ARRAYS
        .read(other, |state| state.voxels.clone())
        .unwrap_or_default();
    VOXEL_ARRAYS.with(this, |state| {
        state.voxels.retain(|entry| other_voxels.contains(entry));
    });
}

extern "C" fn voxel_coarse_mesh(this: Id, _: Sel) -> Id {
    voxel_coarse_mesh_allocator(this, 0, 0)
}

extern "C" fn voxel_coarse_mesh_allocator(this: Id, _: Sel, allocator: Id) -> Id {
    let state = VOXEL_ARRAYS.read(this, Clone::clone).unwrap_or_default();
    counted::autorelease(build_mesh_from_voxels(&state, allocator))
}
