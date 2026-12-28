//! Nodes that turn out of the picture, textures a game paints into, warp grids, and the pull of a scene's fields.
//!
//! Used by `sprite_kit::register`; `super::node_query` reads the tilt of a node. Uses `super::{bridge, node,
//! physics_fields, state, texture}`, `shared::{described, object}` and `apple_objects::runtime`.
//!
//! `SK3DNode` only keeps its values: its 3D scene isn't drawn inside a 2D one. A warp grid is kept too, but a sprite
//! with one is drawn as it is without.
//!
//! Main parts, in order: `register`, tilted nodes, painted textures, warp grids, and fields.

#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::float32x4_t;
use std::sync::Arc;

use super::bridge::RetainedBlock;
use super::node::{read_node, with_node_mut};
use super::physics_engine::world_time;
use super::physics_fields::pull_at;
use super::texture::{change_texture, make_texture_of_class, texture_state};
use super::{physics_world, OBJECT_INSTANCE_SIZE};
use crate::apple::graphics::drawing::{Bitmap, Space, PREMULTIPLIED_LAST};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Longest side of a texture a game paints into.
const MOST_PIXELS: f64 = 4096.0;
/// Most squares of a warp grid along a side.
const MOST_SQUARES: isize = 256;

type Vector = float32x4_t;

/// Three columns, each in a register of its own.
#[repr(C)]
#[derive(Clone, Copy)]
struct Matrix3 {
    columns: [Vector; 3],
}

const NEW: &[Described] = &[
    Described {
        name: "SKReachConstraints",
        properties: &[
            ("lowerAngleLimit", Real(0.0)),
            ("upperAngleLimit", Real(std::f64::consts::TAU)),
        ],
        of_object: &[(
            "initWithLowerAngleLimit:upperAngleLimit:",
            Fill(&["lowerAngleLimit", "upperAngleLimit"]),
        )],
        ..BARE
    },
    Described {
        name: "SK3DNode",
        parent: "SKNode",
        properties: &[
            ("scnScene", Strong),
            ("pointOfView", Strong),
            ("sceneTime", Real(0.0)),
            ("autoenablesDefaultLighting", Flag(false)),
            ("isPlaying", Flag(false)),
            ("playing", Flag(false)),
            ("loops", Flag(false)),
            ("debugOptions", Whole(0)),
        ],
        ..BARE
    },
];

pub(super) fn register() {
    describe(NEW);
    let tilted = define_class("SKTransformNode", "SKNode", OBJECT_INSTANCE_SIZE);
    methods(
        tilted,
        &[
            ("init", tilted_init as usize),
            ("xRotation", rotation_x as usize),
            ("setXRotation:", set_rotation_x as usize),
            ("yRotation", rotation_y as usize),
            ("setYRotation:", set_rotation_y as usize),
            ("eulerAngles", angles as usize),
            ("setEulerAngles:", set_angles as usize),
            ("rotationMatrix", matrix as usize),
            ("setRotationMatrix:", set_matrix as usize),
            ("quaternion", quaternion as usize),
            ("setQuaternion:", set_quaternion as usize),
        ],
    );
    let painted = define_class("SKMutableTexture", "SKTexture", OBJECT_INSTANCE_SIZE);
    class_methods(painted, &[("mutableTextureWithSize:", painted_texture as usize)]);
    methods(
        painted,
        &[
            ("initWithSize:", painted_init as usize),
            ("initWithSize:pixelFormat:", painted_init as usize),
            ("modifyPixelDataWithBlock:", paint as usize),
        ],
    );
    define_class("SKWarpGeometry", "NSObject", OBJECT_INSTANCE_SIZE);
    let grid = define_class("SKWarpGeometryGrid", "SKWarpGeometry", OBJECT_INSTANCE_SIZE);
    class_methods(
        grid,
        &[
            ("grid", grid_empty as usize),
            ("gridWithColumns:rows:", grid_plain as usize),
            (
                "gridWithColumns:rows:sourcePositions:destPositions:",
                grid_moved as usize,
            ),
        ],
    );
    methods(
        grid,
        &[
            ("numberOfColumns", grid_columns as usize),
            ("numberOfRows", grid_rows as usize),
            ("vertexCount", grid_corners as usize),
            ("copyWithZone:", grid_copy as usize),
        ],
    );
    methods(
        runtime::class_named("SKPhysicsWorld"),
        &[("sampleFieldsAt:", fields_at as usize)],
    );
}

fn numbers(vector: Vector) -> [f32; 4] {
    unsafe { std::mem::transmute(vector) }
}

fn vector(numbers: [f32; 4]) -> Vector {
    unsafe { std::mem::transmute(numbers) }
}

// ----- Tilted nodes -----

extern "C" fn tilted_init(this: Id, _: Sel) -> Id {
    with_node_mut(this, |state| state.tilt = Some([0.0; 2]));
    this
}

/// The angles around the three axes; a node turns around x first and around z last.
fn read_angles(node: Id) -> [f64; 3] {
    read_node(
        node,
        |state| {
            if let Some(angles) = state.quaternion_angles {
                return angles;
            }
            let [x, y] = state.tilt.unwrap_or_default();
            [x, y, state.z_rotation]
        },
        [0.0; 3],
    )
}

fn write_angles(node: Id, [x, y, z]: [f64; 3]) {
    with_node_mut(node, |state| {
        state.tilt = Some([x, y]);
        state.z_rotation = z;
        state.quaternion_angles = None;
    });
}

extern "C" fn rotation_x(this: Id, _: Sel) -> f64 {
    read_node(this, |state| state.tilt.unwrap_or_default()[0], 0.0)
}

extern "C" fn set_rotation_x(this: Id, _: Sel, angle: f64) {
    with_node_mut(this, |state| {
        state.tilt.get_or_insert_default()[0] = angle;
        state.quaternion_angles = None;
    });
}

extern "C" fn rotation_y(this: Id, _: Sel) -> f64 {
    read_node(this, |state| state.tilt.unwrap_or_default()[1], 0.0)
}

extern "C" fn set_rotation_y(this: Id, _: Sel, angle: f64) {
    with_node_mut(this, |state| {
        state.tilt.get_or_insert_default()[1] = angle;
        state.quaternion_angles = None;
    });
}

extern "C" fn angles(this: Id, _: Sel) -> Vector {
    let [x, y, z] = read_angles(this).map(|angle| angle as f32);
    vector([x, y, z, 0.0])
}

extern "C" fn set_angles(this: Id, _: Sel, angles: Vector) {
    let [x, y, z, _] = numbers(angles).map(f64::from);
    write_angles(this, [x, y, z]);
}

/// The columns of the turn.
fn columns_of([x, y, z]: [f64; 3]) -> [[f64; 3]; 3] {
    let ((sx, cx), (sy, cy), (sz, cz)) = (x.sin_cos(), y.sin_cos(), z.sin_cos());
    [
        [cz * cy, sz * cy, -sy],
        [cz * sy * sx - sz * cx, sz * sy * sx + cz * cx, cy * sx],
        [cz * sy * cx + sz * sx, sz * sy * cx - cz * sx, cy * cx],
    ]
}

fn angles_of(columns: [[f64; 3]; 3]) -> [f64; 3] {
    let y = (-columns[0][2]).clamp(-1.0, 1.0).asin();
    if columns[0][2].abs() > 0.999_999 {
        return [0.0, y, (-columns[1][0]).atan2(columns[1][1])];
    }
    let x = columns[1][2].atan2(columns[2][2]);
    [x, y, columns[0][1].atan2(columns[0][0])]
}

extern "C" fn matrix(this: Id, _: Sel) -> Matrix3 {
    let columns = columns_of(read_angles(this));
    Matrix3 {
        columns: columns.map(|[x, y, z]| vector([x as f32, y as f32, z as f32, 0.0])),
    }
}

extern "C" fn set_matrix(this: Id, _: Sel, matrix: Matrix3) {
    let columns = matrix.columns.map(|column| {
        let [x, y, z, _] = numbers(column).map(f64::from);
        [x, y, z]
    });
    let euler = angles_of(columns);
    with_node_mut(this, |state| state.quaternion_angles = Some(euler));
}

extern "C" fn quaternion(this: Id, _: Sel) -> Vector {
    let [x, y, z] = read_angles(this).map(|angle| angle * 0.5);
    let ((sx, cx), (sy, cy), (sz, cz)) = (x.sin_cos(), y.sin_cos(), z.sin_cos());
    let parts = [
        sx * cy * cz - cx * sy * sz,
        cx * sy * cz + sx * cy * sz,
        cx * cy * sz - sx * sy * cz,
        cx * cy * cz + sx * sy * sz,
    ];
    vector(parts.map(|part| part as f32))
}

extern "C" fn set_quaternion(this: Id, _: Sel, quaternion: Vector) {
    let parts = numbers(quaternion).map(f64::from);
    let length = parts.iter().map(|part| part * part).sum::<f64>().sqrt();
    if length < 1e-9 {
        return;
    }
    let [x, y, z, w] = parts.map(|part| part / length);
    let columns = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y + w * z),
            2.0 * (x * z - w * y),
        ],
        [
            2.0 * (x * y - w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z + w * x),
        ],
        [
            2.0 * (x * z + w * y),
            2.0 * (y * z - w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    let euler = angles_of(columns);
    with_node_mut(this, |state| state.quaternion_angles = Some(euler));
}

// ----- Painted textures -----

extern "C" fn painted_texture(class: Class, selector: Sel, size: Size) -> Id {
    counted::autorelease(painted_init(runtime::alloc_instance(class), selector, size))
}

/// Starts empty and see-through.
extern "C" fn painted_init(this: Id, _: Sel, size: Size) -> Id {
    let side = |length: f64| match length.is_nan() {
        true => 1,
        false => length.clamp(1.0, MOST_PIXELS) as usize,
    };
    let (width, height) = (side(size.width), side(size.height));
    let bitmap = Bitmap {
        width,
        height,
        bits_per_pixel: 32,
        bytes_per_row: width * 4,
        info: PREMULTIPLIED_LAST,
        space: Space::Rgb,
        data: vec![0; width * height * 4],
    };
    make_texture_of_class(this, bitmap, 1.0)
}

/// Lets the game change the pixels: the first ones it gets are the bottom row.
extern "C" fn paint(this: Id, _: Sel, block: usize) {
    let (Some(block), Some(state)) = (RetainedBlock::capture(block), texture_state(this)) else {
        return;
    };
    let Some(mut bitmap) = state.bitmap.as_deref().map(copy_of) else {
        return;
    };
    turn_over(&mut bitmap);
    block.call_with_pixels(&mut bitmap.data);
    turn_over(&mut bitmap);
    change_texture(this, Arc::new(bitmap));
}

fn copy_of(bitmap: &Bitmap) -> Bitmap {
    Bitmap {
        data: bitmap.data.clone(),
        ..*bitmap
    }
}

fn turn_over(bitmap: &mut Bitmap) {
    let stride = bitmap.bytes_per_row;
    let (upper, lower) = bitmap.data.split_at_mut(bitmap.height / 2 * stride);
    for (one, other) in upper.chunks_exact_mut(stride).zip(lower.rchunks_exact_mut(stride)) {
        one.swap_with_slice(other);
    }
}

// ----- Warp grids -----

extern "C" fn grid_empty(class: Class, selector: Sel) -> Id {
    grid_plain(class, selector, 1, 1)
}

extern "C" fn grid_plain(class: Class, _: Sel, columns: isize, rows: isize) -> Id {
    let grid = runtime::alloc_instance(class);
    let cols = columns.clamp(1, MOST_SQUARES);
    let rws = rows.clamp(1, MOST_SQUARES);
    let defaults = super::warp_and_reach::default_grid_vertices(cols, rws);
    super::warp_and_reach::store_warp_grid(grid, cols, rws, defaults.clone(), defaults);
    counted::autorelease(grid)
}

extern "C" fn grid_moved(class: Class, _: Sel, columns: isize, rows: isize, from: usize, to: usize) -> Id {
    let grid = runtime::alloc_instance(class);
    let cols = columns.clamp(1, MOST_SQUARES);
    let rws = rows.clamp(1, MOST_SQUARES);
    let defaults = super::warp_and_reach::default_grid_vertices(cols, rws);
    let count = defaults.len();
    let sources = if from == 0 {
        defaults.clone()
    } else {
        unsafe { std::slice::from_raw_parts(from as *const [f32; 2], count).to_vec() }
    };
    let destinations = if to == 0 {
        defaults
    } else {
        unsafe { std::slice::from_raw_parts(to as *const [f32; 2], count).to_vec() }
    };
    super::warp_and_reach::store_warp_grid(grid, cols, rws, sources, destinations);
    counted::autorelease(grid)
}

extern "C" fn grid_columns(this: Id, _: Sel) -> isize {
    property_get(this, "columns").unwrap_or(1) as isize
}

extern "C" fn grid_rows(this: Id, _: Sel) -> isize {
    property_get(this, "rows").unwrap_or(1) as isize
}

extern "C" fn grid_corners(this: Id, selector: Sel) -> isize {
    (grid_columns(this, selector) + 1) * (grid_rows(this, selector) + 1)
}

/// A grid never changes, so its copy is itself.
extern "C" fn grid_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this);
    this
}

// ----- Fields -----

extern "C" fn fields_at(this: Id, _: Sel, place: Vector) -> Vector {
    let [x, y, _, _] = numbers(place).map(f64::from);
    let pull = pull_at(physics_world::scene_of(this), x, y, world_time(this));
    vector([pull.x as f32, pull.y as f32, 0.0, 0.0])
}
