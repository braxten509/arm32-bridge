//! The `simd` calls of `SCNNode`: the same settings and moves, passed in vector registers.
//!
//! Used by `super::node` (`register`). Swift games use these calls far more than the older ones,
//! which do the work: every function here only changes how the numbers are passed.
//!
//! Uses `super::{math, node, node_hierarchy, node_methods, node_world}` and `crate::apple::shared::object`.
//!
//! Main parts, in order: the types that are passed, changing them to ours and back, the calls
//! that pass a matrix, `register_methods`, and the calls with more than one argument.

// Passing vector registers is the whole point here; Rust only warns that C has no name for them.
#![allow(improper_ctypes_definitions)]

use std::arch::aarch64::float32x4_t;

use super::math::{ScnMatrix4, ScnVector3, ScnVector4};
use super::node::{node_euler, node_local_matrix, node_world_matrix};
use super::{node_hierarchy, node_methods, node_world};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{Class, Id, Sel};

/// Three or four numbers in one register; of three, the last one means nothing.
type Vector = float32x4_t;

/// A type of ours that is passed in vector registers here.
trait Passed: Copy {
    type Registers;
    fn pack(self) -> Self::Registers;
    fn unpack(registers: Self::Registers) -> Self;
}

fn numbers(vector: Vector) -> [f32; 4] {
    unsafe { std::mem::transmute(vector) }
}

fn vector(numbers: [f32; 4]) -> Vector {
    unsafe { std::mem::transmute(numbers) }
}

impl Passed for ScnVector3 {
    type Registers = Vector;
    fn pack(self) -> Vector {
        vector([self.x, self.y, self.z, 0.0])
    }
    fn unpack(registers: Vector) -> Self {
        let [x, y, z, _] = numbers(registers);
        Self { x, y, z }
    }
}

impl Passed for ScnVector4 {
    type Registers = Vector;
    fn pack(self) -> Vector {
        vector([self.x, self.y, self.z, self.w])
    }
    fn unpack(registers: Vector) -> Self {
        let [x, y, z, w] = numbers(registers);
        Self { x, y, z, w }
    }
}

/// Makes a getter or a setter that passes one value of `$kind` on.
macro_rules! passed {
    ($kind:ty, get $getter:ident = $read:expr) => {
        extern "C" fn $getter(this: Id, _: Sel) -> <$kind as Passed>::Registers {
            let read: fn(Id) -> $kind = $read;
            read(this).pack()
        }
    };
    ($kind:ty, set $setter:ident = $write:expr) => {
        extern "C" fn $setter(this: Id, _: Sel, value: <$kind as Passed>::Registers) {
            let write: fn(Id, $kind) = $write;
            write(this, <$kind>::unpack(value));
        }
    };
}

passed!(ScnVector3, get position = |node| node_methods::node_position(node, 0));
passed!(ScnVector3, set set_position = |node, value| node_methods::node_set_position_method(node, 0, value));
passed!(ScnVector3, get scale = |node| node_methods::node_scale(node, 0));
passed!(ScnVector3, set set_scale = |node, value| node_methods::node_set_scale_method(node, 0, value));
passed!(ScnVector3, get euler = node_euler);
passed!(ScnVector3, set set_euler = |node, value| node_methods::node_set_euler_angles(node, 0, value));
passed!(ScnVector4, get rotation = |node| node_methods::node_rotation(node, 0));
passed!(ScnVector4, set set_rotation = |node, value| node_methods::node_set_rotation(node, 0, value));
passed!(ScnVector4, get orientation = |node| node_methods::node_orientation(node, 0));
passed!(ScnVector4, set set_orientation = |node, value| node_methods::node_set_orientation_method(node, 0, value));
passed!(ScnVector3, get world_position = |node| node_methods::node_world_position(node, 0));
passed!(ScnVector3, set set_world_position = |node, value| node_methods::node_set_world_position_method(node, 0, value));
passed!(ScnVector4, get world_orientation = |node| node_world::world_orientation(node, 0));
passed!(ScnVector4, set set_world_orientation = |node, value| node_world::set_world_orientation(node, 0, value));
passed!(ScnVector3, get world_front = |node| node_world::world_front(node, 0));
passed!(ScnVector3, get world_up = |node| node_world::world_up(node, 0));
passed!(ScnVector3, get world_right = |node| node_world::world_right(node, 0));
passed!(ScnVector3, get local_front = |class| node_world::local_front(class, 0));
passed!(ScnVector3, get local_up = |class| node_world::local_up(class, 0));
passed!(ScnVector3, get local_right = |class| node_world::local_right(class, 0));
passed!(ScnVector3, set look_at = |node, target| node_methods::node_look_at(node, 0, target));
passed!(ScnVector3, set local_translate = |node, by| node_world::local_translate(node, 0, by));
passed!(ScnVector4, set local_rotate = |node, by| node_world::local_rotate(node, 0, by));

/// Declares the call `$entry`, which takes or gives a matrix as Apple's `simd_float4x4`.
///
/// That has a column in each of the registers v0 to v3. Rust would pass those through memory. A few instructions put them there, `$work` reads or changes
/// them, and they go back. A getter ignores what came in, a caller of a setter what goes out.
macro_rules! with_matrix {
    ($entry:ident, $work:ident, |$node:ident, $other:ident, $matrix:ident| $body:expr) => {
        extern "C" fn $work($node: Id, _: Sel, $other: Id, $matrix: &mut ScnMatrix4) {
            $body
        }
        std::arch::global_asm!(
            concat!(".globl ", stringify!($entry)),
            ".p2align 2",
            concat!(stringify!($entry), ":"),
            "stp x29, x30, [sp, #-80]!",
            "mov x29, sp",
            "stp q0, q1, [sp, #16]",
            "stp q2, q3, [sp, #48]",
            "add x3, sp, #16",
            "bl {work}",
            "ldp q0, q1, [sp, #16]",
            "ldp q2, q3, [sp, #48]",
            "ldp x29, x30, [sp], #80",
            "ret",
            work = sym $work,
        );
        extern "C" {
            fn $entry();
        }
    };
}

with_matrix!(ios_node_transform, read_transform, |node, _other, matrix| *matrix =
    node_local_matrix(node));
with_matrix!(ios_node_set_transform, write_transform, |node, _other, matrix| {
    node_methods::node_set_transform(node, 0, *matrix)
});
with_matrix!(ios_node_pivot, read_pivot, |node, _other, matrix| *matrix =
    node_methods::node_pivot(node, 0));
with_matrix!(ios_node_set_pivot, write_pivot, |node, _other, matrix| {
    node_methods::node_set_pivot(node, 0, *matrix)
});
with_matrix!(ios_node_world, read_world, |node, _other, matrix| *matrix =
    node_world_matrix(node));
with_matrix!(ios_node_set_world, write_world, |node, _other, matrix| {
    node_world::set_world_transform(node, 0, *matrix)
});
with_matrix!(ios_node_transform_to, change_to, |node, other, matrix| *matrix =
    node_hierarchy::node_convert_transform_to(node, 0, *matrix, other));
with_matrix!(ios_node_transform_from, change_from, |node, other, matrix| *matrix =
    node_hierarchy::node_convert_transform_from(node, 0, *matrix, other));

/// Gives `SCNNode` the methods.
pub(super) fn register_methods(node_class: Class) {
    class_methods(
        node_class,
        &[
            ("simdLocalFront", local_front as usize),
            ("simdLocalUp", local_up as usize),
            ("simdLocalRight", local_right as usize),
        ],
    );
    methods(
        node_class,
        &[
            ("simdPosition", position as usize),
            ("setSimdPosition:", set_position as usize),
            ("simdScale", scale as usize),
            ("setSimdScale:", set_scale as usize),
            ("simdEulerAngles", euler as usize),
            ("setSimdEulerAngles:", set_euler as usize),
            ("simdRotation", rotation as usize),
            ("setSimdRotation:", set_rotation as usize),
            ("simdOrientation", orientation as usize),
            ("setSimdOrientation:", set_orientation as usize),
            ("simdTransform", ios_node_transform as usize),
            ("setSimdTransform:", ios_node_set_transform as usize),
            ("simdPivot", ios_node_pivot as usize),
            ("setSimdPivot:", ios_node_set_pivot as usize),
            ("simdWorldTransform", ios_node_world as usize),
            ("setSimdWorldTransform:", ios_node_set_world as usize),
            ("simdWorldPosition", world_position as usize),
            ("setSimdWorldPosition:", set_world_position as usize),
            ("simdWorldOrientation", world_orientation as usize),
            ("setSimdWorldOrientation:", set_world_orientation as usize),
            ("simdWorldFront", world_front as usize),
            ("simdWorldUp", world_up as usize),
            ("simdWorldRight", world_right as usize),
            ("simdLookAt:", look_at as usize),
            ("simdLookAt:up:localFront:", look_at_up_front as usize),
            ("simdLocalTranslateBy:", local_translate as usize),
            ("simdLocalRotateBy:", local_rotate as usize),
            ("simdRotateBy:aroundTarget:", rotate_around as usize),
            ("simdConvertPosition:toNode:", position_to as usize),
            ("simdConvertPosition:fromNode:", position_from as usize),
            ("simdConvertVector:toNode:", vector_to as usize),
            ("simdConvertVector:fromNode:", vector_from as usize),
            ("simdConvertTransform:toNode:", ios_node_transform_to as usize),
            ("simdConvertTransform:fromNode:", ios_node_transform_from as usize),
        ],
    );
}

extern "C" fn look_at_up_front(this: Id, selector: Sel, target: Vector, up: Vector, front: Vector) {
    let [target, up, front] = [target, up, front].map(ScnVector3::unpack);
    node_methods::node_look_at_up_front(this, selector, target, up, front);
}

extern "C" fn rotate_around(this: Id, selector: Sel, by: Vector, target: Vector) {
    node_world::rotate_around(this, selector, ScnVector4::unpack(by), ScnVector3::unpack(target));
}

/// Makes a call that changes a value from one node's view to another's.
macro_rules! converted {
    ($name:ident, $kind:ty, $older:ident) => {
        extern "C" fn $name(
            this: Id,
            selector: Sel,
            value: <$kind as Passed>::Registers,
            other: Id,
        ) -> <$kind as Passed>::Registers {
            node_hierarchy::$older(this, selector, <$kind>::unpack(value), other).pack()
        }
    };
}

converted!(position_to, ScnVector3, node_convert_position_to);
converted!(position_from, ScnVector3, node_convert_position_from);
converted!(vector_to, ScnVector3, node_convert_vector_to);
converted!(vector_from, ScnVector3, node_convert_vector_from);
