//! The methods of transform operations, stacks, skeletons and joint animations.
//!
//! Used by `super` (`transforms`), which registers the classes. Uses what `super` imports.
//!
//! Main parts: the functions below, in the order the parent names them.

use super::*;

pub(super) fn evaluate_operation_double(operation: Id, time: f64) -> [[f64; 4]; 4] {
    let Some(state) = OPERATIONS.read(operation, Clone::clone) else {
        return IDENTITY_DOUBLE4X4;
    };
    let mut matrix = match state.kind {
        OperationKind::Translate => {
            let lanes = sample_track(state.animated_value, time, &[0.0, 0.0, 0.0]);
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [lanes[0], lanes[1], lanes[2], 1.0],
            ]
        }
        OperationKind::Scale => {
            let lanes = sample_track(state.animated_value, time, &[1.0, 1.0, 1.0]);
            [
                [lanes[0], 0.0, 0.0, 0.0],
                [0.0, lanes[1], 0.0, 0.0],
                [0.0, 0.0, lanes[2], 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ]
        }
        OperationKind::RotateX => axis_rotation_x(sample_track(state.animated_value, time, &[0.0])[0]),
        OperationKind::RotateY => axis_rotation_y(sample_track(state.animated_value, time, &[0.0])[0]),
        OperationKind::RotateZ => axis_rotation_z(sample_track(state.animated_value, time, &[0.0])[0]),
        OperationKind::Rotate(order) => {
            let lanes = sample_track(state.animated_value, time, &[0.0, 0.0, 0.0]);
            euler_matrix([lanes[0], lanes[1], lanes[2]], order)
        }
        OperationKind::Orient => {
            let lanes = sample_track(state.animated_value, time, &[0.0, 0.0, 0.0, 1.0]);
            quaternion_matrix([lanes[0], lanes[1], lanes[2], lanes[3]])
        }
        OperationKind::Matrix => {
            let mut default = Vec::with_capacity(16);
            for column in IDENTITY_DOUBLE4X4 {
                default.extend_from_slice(&column);
            }
            let flat = sample_track(state.animated_value, time, &default);
            let mut columns = IDENTITY_DOUBLE4X4;
            for column in 0..4 {
                for row in 0..4 {
                    columns[column][row] = flat[column * 4 + row];
                }
            }
            columns
        }
    };
    if state.inverse {
        matrix = invert_double4x4(matrix);
    }
    matrix
}

pub(super) extern "C" fn operation_name(this: Id, _: Sel) -> Id {
    OPERATIONS
        .read(this, |state| counted::autorelease(string::make(&state.name)))
        .unwrap_or(0)
}

pub(super) extern "C" fn operation_animated_value(this: Id, _: Sel) -> Id {
    OPERATIONS.read(this, |state| state.animated_value).unwrap_or(0)
}

pub(super) extern "C" fn operation_is_inverse(this: Id, _: Sel) -> bool {
    OPERATIONS.read(this, |state| state.inverse).unwrap_or(false)
}

pub(super) extern "C" fn operation_double4x4_at(this: Id, _: Sel, time: f64) -> Double4x4 {
    Double4x4 {
        columns: evaluate_operation_double(this, time),
    }
}

pub(super) extern "C" fn operation_float4x4_at(this: Id, _: Sel, time: f64) -> Float4x4 {
    to_float4x4(double4x4_to_float(evaluate_operation_double(this, time)))
}

pub(super) fn push_stack_operation(
    stack: Id,
    operation_class: &str,
    value_class: &str,
    kind: OperationKind,
    name: Id,
    inverse: bool,
) -> Id {
    let animated = alloc_model(value_class);
    let operation = alloc_model(operation_class);
    OPERATIONS.set(
        operation,
        OperationState {
            kind,
            animated_value: animated,
            inverse,
            name: string::get(name),
        },
    );
    STACKS.with(stack, |state| state.operations.push(operation));
    operation
}

pub(super) extern "C" fn stack_init(this: Id, _: Sel) -> Id {
    if !counted::is_tracked(this) {
        counted::track(this, |_| {});
    }
    STACKS.set(this, StackState::default());
    this
}

pub(super) extern "C" fn stack_count(this: Id, _: Sel) -> usize {
    STACKS.read(this, |state| state.operations.len()).unwrap_or(0)
}

pub(super) extern "C" fn stack_operations(this: Id, _: Sel) -> Id {
    let items = STACKS.read(this, |state| state.operations.clone()).unwrap_or_default();
    collections::array_autoreleased(&items)
}

pub(super) fn stack_all_times(this: Id) -> Vec<f64> {
    let operations = STACKS.read(this, |state| state.operations.clone()).unwrap_or_default();
    let mut times = Vec::new();
    for operation in operations {
        let value = operation_animated_value(operation, 0);
        for time in track_times(value) {
            if !times.iter().any(|&existing: &f64| (existing - time).abs() < 1e-12) {
                times.push(time);
            }
        }
    }
    times.sort_by(f64::total_cmp);
    times
}

pub(super) extern "C" fn stack_key_times(this: Id, _: Sel) -> Id {
    let numbers: Vec<Id> = stack_all_times(this)
        .into_iter()
        .map(collections::number_float)
        .collect();
    collections::array_autoreleased(&numbers)
}

pub(super) extern "C" fn stack_min_time(this: Id, _: Sel) -> f64 {
    stack_all_times(this).first().copied().unwrap_or(0.0)
}

pub(super) extern "C" fn stack_max_time(this: Id, _: Sel) -> f64 {
    stack_all_times(this).last().copied().unwrap_or(0.0)
}

pub(super) extern "C" fn stack_resets(this: Id, _: Sel) -> bool {
    STACKS.read(this, |state| state.resets_transform).unwrap_or(false)
}

pub(super) extern "C" fn stack_set_resets(this: Id, _: Sel, resets: bool) {
    STACKS.with(this, |state| state.resets_transform = resets);
}

pub(super) extern "C" fn stack_double4x4_at(this: Id, _: Sel, time: f64) -> Double4x4 {
    let operations = STACKS.read(this, |state| state.operations.clone()).unwrap_or_default();
    let mut combined = IDENTITY_DOUBLE4X4;
    for operation in operations {
        combined = multiply_double4x4(combined, evaluate_operation_double(operation, time));
    }
    Double4x4 { columns: combined }
}

pub(super) extern "C" fn stack_float4x4_at(this: Id, _: Sel, time: f64) -> Float4x4 {
    to_float4x4(double4x4_to_float(stack_double4x4_at(this, 0, time).columns))
}

pub(super) extern "C" fn stack_matrix(this: Id, _: Sel) -> Float4x4 {
    stack_float4x4_at(this, 0, 0.0)
}

pub(super) extern "C" fn stack_animated_value_named(this: Id, _: Sel, name: Id) -> Id {
    let wanted = string::get(name);
    let operations = STACKS.read(this, |state| state.operations.clone()).unwrap_or_default();
    for operation in operations {
        if OPERATIONS
            .read(operation, |state| state.name == wanted)
            .unwrap_or(false)
        {
            return operation_animated_value(operation, 0);
        }
    }
    0
}

pub(super) extern "C" fn stack_add_translate(this: Id, _: Sel, name: Id, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformTranslateOp",
        "MDLAnimatedVector3",
        OperationKind::Translate,
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_add_rotate_x(this: Id, _: Sel, name: Id, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformRotateXOp",
        "MDLAnimatedScalar",
        OperationKind::RotateX,
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_add_rotate_y(this: Id, _: Sel, name: Id, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformRotateYOp",
        "MDLAnimatedScalar",
        OperationKind::RotateY,
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_add_rotate_z(this: Id, _: Sel, name: Id, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformRotateZOp",
        "MDLAnimatedScalar",
        OperationKind::RotateZ,
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_add_rotate(this: Id, _: Sel, name: Id, order: usize, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformRotateOp",
        "MDLAnimatedVector3",
        OperationKind::Rotate(order),
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_add_scale(this: Id, _: Sel, name: Id, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformScaleOp",
        "MDLAnimatedVector3",
        OperationKind::Scale,
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_add_matrix(this: Id, _: Sel, name: Id, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformMatrixOp",
        "MDLAnimatedMatrix4x4",
        OperationKind::Matrix,
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_add_orient(this: Id, _: Sel, name: Id, inverse: bool) -> Id {
    push_stack_operation(
        this,
        "MDLTransformOrientOp",
        "MDLAnimatedQuaternion",
        OperationKind::Orient,
        name,
        inverse,
    )
}

pub(super) extern "C" fn stack_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLTransformStack");
    let operations = STACKS.read(this, |state| state.operations.clone()).unwrap_or_default();
    let mut copied_operations = Vec::with_capacity(operations.len());
    for operation in operations {
        if let Some(operation_state) = OPERATIONS.read(operation, Clone::clone) {
            let class_name = {
                let runtime = runtime::lock();
                runtime.class_name(runtime.class_of(operation))
            };
            let copied_value = runtime::send(operation_state.animated_value, "copy", &[]);
            let copied_operation = alloc_model(&class_name);
            OPERATIONS.set(
                copied_operation,
                OperationState {
                    kind: operation_state.kind,
                    animated_value: copied_value,
                    inverse: operation_state.inverse,
                    name: operation_state.name,
                },
            );
            copied_operations.push(copied_operation);
        }
    }
    STACKS.set(
        cloned,
        StackState {
            operations: copied_operations,
            resets_transform: stack_resets(this, 0),
        },
    );
    cloned
}

// ----- Skeleton and joint animations -----

pub(super) extern "C" fn skeleton_init(this: Id, _: Sel, name: Id, joint_paths: Id) -> Id {
    runtime::send(this, "setName:", &[name]);
    let count = collections::array_items(joint_paths).len();
    property_set_object(this, "jointPaths", joint_paths);
    let bind_array = runtime::send(
        runtime::send(runtime::class_named("MDLMatrix4x4Array"), "alloc", &[]),
        "initWithElementCount:",
        &[count],
    );
    let rest_array = runtime::send(
        runtime::send(runtime::class_named("MDLMatrix4x4Array"), "alloc", &[]),
        "initWithElementCount:",
        &[count],
    );
    property_set_object(this, "jointBindTransforms", bind_array);
    property_set_object(this, "jointRestTransforms", rest_array);
    counted::release(bind_array);
    counted::release(rest_array);
    this
}

pub(super) extern "C" fn skeleton_joint_paths(this: Id, _: Sel) -> Id {
    property_get(this, "jointPaths").unwrap_or(0) as Id
}

pub(super) extern "C" fn skeleton_bind_transforms(this: Id, _: Sel) -> Id {
    property_get(this, "jointBindTransforms").unwrap_or(0) as Id
}

pub(super) extern "C" fn skeleton_rest_transforms(this: Id, _: Sel) -> Id {
    property_get(this, "jointRestTransforms").unwrap_or(0) as Id
}

pub(super) extern "C" fn skeleton_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let name = runtime::send(this, "name", &[]);
    let paths = skeleton_joint_paths(this, 0);
    let cloned = alloc_model("MDLSkeleton");
    skeleton_init(cloned, 0, name, paths)
}

pub(super) extern "C" fn joint_animation_init(this: Id, _: Sel, name: Id, joint_paths: Id) -> Id {
    runtime::send(this, "setName:", &[name]);
    let count = collections::array_items(joint_paths).len();
    property_set_object(this, "jointPaths", joint_paths);
    for (key, class_name) in [
        ("translations", "MDLAnimatedVector3Array"),
        ("rotations", "MDLAnimatedQuaternionArray"),
        ("scales", "MDLAnimatedVector3Array"),
    ] {
        let track = runtime::send(
            runtime::send(runtime::class_named(class_name), "alloc", &[]),
            "initWithElementCount:",
            &[count],
        );
        property_set_object(this, key, track);
        counted::release(track);
    }
    this
}

pub(super) extern "C" fn joint_animation_paths(this: Id, _: Sel) -> Id {
    property_get(this, "jointPaths").unwrap_or(0) as Id
}

pub(super) extern "C" fn joint_animation_translations(this: Id, _: Sel) -> Id {
    property_get(this, "translations").unwrap_or(0) as Id
}

pub(super) extern "C" fn joint_animation_rotations(this: Id, _: Sel) -> Id {
    property_get(this, "rotations").unwrap_or(0) as Id
}

pub(super) extern "C" fn joint_animation_scales(this: Id, _: Sel) -> Id {
    property_get(this, "scales").unwrap_or(0) as Id
}

pub(super) extern "C" fn joint_animation_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLPackedJointAnimation");
    let name = runtime::send(this, "name", &[]);
    joint_animation_init(cloned, 0, name, joint_animation_paths(this, 0))
}

pub(super) extern "C" fn bind_geometry_transform(this: Id, _: Sel) -> Double4x4 {
    Double4x4 {
        columns: BIND_MATRICES.read(this, |matrix| *matrix).unwrap_or(IDENTITY_DOUBLE4X4),
    }
}

pub(super) extern "C" fn bind_set_geometry_transform(this: Id, _: Sel, matrix: Double4x4) {
    BIND_MATRICES.set(this, matrix.columns);
}

pub(super) extern "C" fn bind_copy(this: Id, _: Sel, _zone: usize) -> Id {
    let cloned = alloc_model("MDLAnimationBindComponent");
    bind_set_skeleton(cloned, 0, bind_skeleton(this, 0));
    bind_set_joint_animation(cloned, 0, bind_joint_animation(this, 0));
    bind_set_joint_paths(cloned, 0, bind_joint_paths(this, 0));
    bind_set_geometry_transform(cloned, 0, bind_geometry_transform(this, 0));
    cloned
}
