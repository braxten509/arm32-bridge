//! ModelIO transforms, transform operation stacks, skeletons, and joint animation bindings.
//!
//! Used by `super::{objects, asset, formats, register}` to evaluate static and time-sampled local/global matrices
//! and skeletal hierarchies. Uses `super::{animated, alloc_model, define_model_class, double4x4_to_float,
//! float4x4_to_double, from_float3, from_float4x4, invert_double4x4, multiply_double4x4, to_float3, to_float4x4,
//! Double4x4, Float4x4, IDENTITY_DOUBLE4X4, PerObject}`, `crate::apple::core_data`, `crate::apple::shared`, and
//!
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: transform and op state structs, `register`, matrix composition helpers,
//! `MDLTransform` handlers, `MDLTransformStack` and op handlers, and skeleton/joint classes.

use std::arch::aarch64::float32x4_t;

use super::animated::{sample_track, track_times};
use super::{
    alloc_model, define_model_class, double4x4_to_float, float4x4_to_double, from_float3, from_float4x4,
    invert_double4x4, multiply_double4x4, to_float3, to_float4x4, Double4x4, Float4x4, PerObject, IDENTITY_DOUBLE4X4,
};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set_object};
use crate::apple::shared::vector_groups::gives_vectors;
use crate::apple_objects::runtime::{self, Id, Sel};

mod matrices;
pub(crate) use matrices::compose_srt_matrix;
use matrices::*;
mod methods;
use methods::*;
mod stacks;
use stacks::*;
mod timelines;
use timelines::TransformState;

const ORDER_XYZ: usize = 1;
const ORDER_XZY: usize = 2;
const ORDER_YXZ: usize = 3;
const ORDER_YZX: usize = 4;
const ORDER_ZXY: usize = 5;
const ORDER_ZYX: usize = 6;

#[derive(Clone)]
struct TransformSample {
    translation: [f64; 3],
    rotation: [f64; 3],
    scale: [f64; 3],
    shear: [f64; 3],
}

impl Default for TransformSample {
    fn default() -> Self {
        Self {
            translation: [0.0, 0.0, 0.0],
            rotation: [0.0, 0.0, 0.0],
            scale: [1.0, 1.0, 1.0],
            shear: [0.0, 0.0, 0.0],
        }
    }
}

#[derive(Clone, Copy)]
enum OperationKind {
    Translate,
    Scale,
    RotateX,
    RotateY,
    RotateZ,
    Rotate(usize),
    Orient,
    Matrix,
}

#[derive(Clone)]
struct OperationState {
    kind: OperationKind,
    animated_value: Id,
    inverse: bool,
    name: String,
}

impl Default for OperationState {
    fn default() -> Self {
        Self {
            kind: OperationKind::Matrix,
            animated_value: 0,
            inverse: false,
            name: String::new(),
        }
    }
}

#[derive(Default)]
struct StackState {
    operations: Vec<Id>,
    resets_transform: bool,
}

static TRANSFORMS: PerObject<TransformState> = PerObject::new();
static OPERATIONS: PerObject<OperationState> = PerObject::new();
static STACKS: PerObject<StackState> = PerObject::new();
static BIND_MATRICES: PerObject<[[f64; 4]; 4]> = PerObject::new();

/// Registers `MDLTransform`, `MDLTransformStack`, the 8 transform ops, and skeleton classes.
pub(super) fn register() {
    let transform = define_model_class(
        "MDLTransform",
        "NSObject",
        &["MDLComponent", "MDLTransformComponent", "NSCopying"],
    );
    methods(
        transform,
        &[
            ("init", transform_init as usize),
            ("initWithIdentity", transform_init as usize),
            ("initWithMatrix:", transform_init_matrix as usize),
            ("initWithMatrix:resetsTransform:", transform_init_matrix_resets as usize),
            ("initWithTransformComponent:", transform_init_component as usize),
            (
                "initWithTransformComponent:resetsTransform:",
                transform_init_component_resets as usize,
            ),
            ("setIdentity", transform_set_identity as usize),
            ("matrix", gives_vectors!(transform_matrix)),
            ("setMatrix:", transform_set_matrix as usize),
            ("setMatrix:forTime:", transform_set_matrix_at as usize),
            ("localTransformAtTime:", gives_vectors!(transform_local_at)),
            ("setLocalTransform:", transform_set_matrix as usize),
            ("setLocalTransform:forTime:", transform_set_matrix_at as usize),
            ("resetsTransform", transform_resets as usize),
            ("setResetsTransform:", transform_set_resets as usize),
            ("minimumTime", transform_min_time as usize),
            ("maximumTime", transform_max_time as usize),
            ("keyTimes", transform_key_times as usize),
            ("translation", transform_translation as usize),
            ("setTranslation:", transform_set_translation as usize),
            ("translationAtTime:", transform_translation_at as usize),
            ("setTranslation:forTime:", transform_set_translation_at as usize),
            ("rotation", transform_rotation as usize),
            ("setRotation:", transform_set_rotation as usize),
            ("rotationAtTime:", transform_rotation_at as usize),
            ("setRotation:forTime:", transform_set_rotation_at as usize),
            ("scale", transform_scale as usize),
            ("setScale:", transform_set_scale as usize),
            ("scaleAtTime:", transform_scale_at as usize),
            ("setScale:forTime:", transform_set_scale_at as usize),
            ("shear", transform_shear as usize),
            ("setShear:", transform_set_shear as usize),
            ("shearAtTime:", transform_shear_at as usize),
            ("setShear:forTime:", transform_set_shear_at as usize),
            ("rotationMatrixAtTime:", gives_vectors!(transform_rotation_matrix_at)),
            ("copyWithZone:", transform_copy as usize),
        ],
    );

    for class_name in [
        "MDLTransformRotateXOp",
        "MDLTransformRotateYOp",
        "MDLTransformRotateZOp",
        "MDLTransformRotateOp",
        "MDLTransformTranslateOp",
        "MDLTransformScaleOp",
        "MDLTransformMatrixOp",
        "MDLTransformOrientOp",
    ] {
        let operation_class = define_model_class(class_name, "NSObject", &["MDLTransformOp"]);
        methods(
            operation_class,
            &[
                ("name", operation_name as usize),
                ("animatedValue", operation_animated_value as usize),
                ("IsInverseOp", operation_is_inverse as usize),
                ("float4x4AtTime:", gives_vectors!(operation_float4x4_at)),
                ("double4x4AtTime:", operation_double4x4_at as usize),
            ],
        );
    }

    let stack = define_model_class(
        "MDLTransformStack",
        "NSObject",
        &["MDLComponent", "MDLTransformComponent", "NSCopying"],
    );
    methods(
        stack,
        &[
            ("init", stack_init as usize),
            ("count", stack_count as usize),
            ("transformOps", stack_operations as usize),
            ("keyTimes", stack_key_times as usize),
            ("minimumTime", stack_min_time as usize),
            ("maximumTime", stack_max_time as usize),
            ("resetsTransform", stack_resets as usize),
            ("setResetsTransform:", stack_set_resets as usize),
            ("matrix", gives_vectors!(stack_matrix)),
            ("localTransformAtTime:", gives_vectors!(stack_float4x4_at)),
            ("float4x4AtTime:", gives_vectors!(stack_float4x4_at)),
            ("double4x4AtTime:", stack_double4x4_at as usize),
            ("animatedValueWithName:", stack_animated_value_named as usize),
            ("addTranslateOp:inverse:", stack_add_translate as usize),
            ("addRotateXOp:inverse:", stack_add_rotate_x as usize),
            ("addRotateYOp:inverse:", stack_add_rotate_y as usize),
            ("addRotateZOp:inverse:", stack_add_rotate_z as usize),
            ("addRotateOp:order:inverse:", stack_add_rotate as usize),
            ("addScaleOp:inverse:", stack_add_scale as usize),
            ("addMatrixOp:inverse:", stack_add_matrix as usize),
            ("addOrientOp:inverse:", stack_add_orient as usize),
            ("copyWithZone:", stack_copy as usize),
        ],
    );

    let skeleton = define_model_class("MDLSkeleton", "MDLObject", &["NSCopying"]);
    methods(
        skeleton,
        &[
            ("initWithName:jointPaths:", skeleton_init as usize),
            ("jointPaths", skeleton_joint_paths as usize),
            ("jointBindTransforms", skeleton_bind_transforms as usize),
            ("jointRestTransforms", skeleton_rest_transforms as usize),
            ("copyWithZone:", skeleton_copy as usize),
        ],
    );

    let joint_animation = define_model_class(
        "MDLPackedJointAnimation",
        "MDLObject",
        &["MDLJointAnimation", "NSCopying"],
    );
    methods(
        joint_animation,
        &[
            ("initWithName:jointPaths:", joint_animation_init as usize),
            ("jointPaths", joint_animation_paths as usize),
            ("translations", joint_animation_translations as usize),
            ("rotations", joint_animation_rotations as usize),
            ("scales", joint_animation_scales as usize),
            ("copyWithZone:", joint_animation_copy as usize),
        ],
    );

    let bind_component = define_model_class("MDLAnimationBindComponent", "NSObject", &["MDLComponent", "NSCopying"]);
    methods(
        bind_component,
        &[
            ("skeleton", bind_skeleton as usize),
            ("setSkeleton:", bind_set_skeleton as usize),
            ("jointAnimation", bind_joint_animation as usize),
            ("setJointAnimation:", bind_set_joint_animation as usize),
            ("jointPaths", bind_joint_paths as usize),
            ("setJointPaths:", bind_set_joint_paths as usize),
            ("geometryBindTransform", bind_geometry_transform as usize),
            ("setGeometryBindTransform:", bind_set_geometry_transform as usize),
            ("copyWithZone:", bind_copy as usize),
        ],
    );

    runtime::on_object_finished(|dead| {
        TRANSFORMS.forget(dead);
        BIND_MATRICES.forget(dead);
        if let Some(state) = OPERATIONS.forget(dead) {
            if state.animated_value != 0 {
                counted::release(state.animated_value);
            }
        }
        if let Some(state) = STACKS.forget(dead) {
            for operation in state.operations {
                counted::release(operation);
            }
        }
    });
}

define_property!(bind_skeleton, bind_set_skeleton, "skeleton", id, 0);
define_property!(bind_joint_animation, bind_set_joint_animation, "jointAnimation", id, 0);
define_property!(bind_joint_paths, bind_set_joint_paths, "jointPaths", copy, 0);
