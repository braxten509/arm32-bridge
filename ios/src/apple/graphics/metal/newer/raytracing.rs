//! Metal and Metal 4 acceleration structure descriptors, CPU BVH storage, and `MTLAccelerationStructureCommandEncoder`.
//!
//! Used by `super::register` and `super::super::fourth::encoders` to provide all Metal 3 and
//! Metal 4 acceleration-structure descriptor classes, size estimation, CPU build/copy/compact
//! operations, and ray-triangle intersection queries. `MTLDevice.supportsRaytracing` remains `NO`
//! since the OpenGL ES 3 backend has no hardware RT cores.
//!
//! Uses `super::super::{alloc_tracked, buffers, commands, define_metal_class}`,
//! `crate::apple::shared::{counted, described, object, properties}`, `crate::apple::core_data`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: acceleration structure size ABI struct, CPU BVH state, descriptor class
//! definitions, `register`, CPU build/compact helpers, and encoder/device Objective-C handlers.

use std::sync::Mutex;

use super::super::{alloc_tracked, define_metal_class, read_buffer_bytes, record_processor_step, write_buffer_bytes};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Single, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use rustc_hash::FxHashMap;

mod building;
use building::*;
pub(crate) use building::{record_build_structure, record_copy_structure, record_write_structure_size};

const HEADER_BYTES: usize = 256;
const NODE_BYTES: usize = 64;

/// Apple's `MTLAccelerationStructureSizes` (3 pointer-sized unsigned integers).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct AccelerationSizes {
    pub acceleration_structure_size: usize,
    pub build_scratch_buffer_size: usize,
    pub refit_scratch_buffer_size: usize,
}

#[derive(Clone, Default)]
struct BuiltStructure {
    byte_size: usize,
}

static STRUCTURES: Mutex<Option<FxHashMap<Id, BuiltStructure>>> = Mutex::new(None);

const DESCRIPTOR_CLASSES: &[Described] = &[
    Described {
        name: "MTLAccelerationStructureDescriptor",
        properties: &[("usage", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructureGeometryDescriptor",
        properties: &[
            ("intersectionFunctionTableOffset", Whole(0)),
            ("opaque", Flag(true)),
            ("allowDuplicateIntersectionFunctionInvocation", Flag(true)),
            ("label", Copied),
            ("primitiveDataBuffer", Strong),
            ("primitiveDataBufferOffset", Whole(0)),
            ("primitiveDataStride", Whole(0)),
            ("primitiveDataElementSize", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTLPrimitiveAccelerationStructureDescriptor",
        parent: "MTLAccelerationStructureDescriptor",
        properties: &[
            ("geometryDescriptors", Copied),
            ("motionStartBorderMode", Whole(0)),
            ("motionEndBorderMode", Whole(0)),
            ("motionStartTime", Single(0.0)),
            ("motionEndTime", Single(1.0)),
            ("motionKeyframeCount", Whole(1)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructureTriangleGeometryDescriptor",
        parent: "MTLAccelerationStructureGeometryDescriptor",
        properties: &[
            ("vertexBuffer", Strong),
            ("vertexBufferOffset", Whole(0)),
            ("vertexFormat", Whole(30)),
            ("vertexStride", Whole(12)),
            ("indexBuffer", Strong),
            ("indexBufferOffset", Whole(0)),
            ("indexType", Whole(1)),
            ("triangleCount", Whole(0)),
            ("transformationMatrixBuffer", Strong),
            ("transformationMatrixBufferOffset", Whole(0)),
            ("transformationMatrixLayout", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructureBoundingBoxGeometryDescriptor",
        parent: "MTLAccelerationStructureGeometryDescriptor",
        properties: &[
            ("boundingBoxBuffer", Strong),
            ("boundingBoxBufferOffset", Whole(0)),
            ("boundingBoxStride", Whole(24)),
            ("boundingBoxCount", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLMotionKeyframeData",
        properties: &[("buffer", Strong), ("offset", Whole(0))],
        of_class: &[("data", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructureMotionTriangleGeometryDescriptor",
        parent: "MTLAccelerationStructureGeometryDescriptor",
        properties: &[
            ("vertexBuffers", Copied),
            ("vertexFormat", Whole(30)),
            ("vertexStride", Whole(12)),
            ("indexBuffer", Strong),
            ("indexBufferOffset", Whole(0)),
            ("indexType", Whole(1)),
            ("triangleCount", Whole(0)),
            ("transformationMatrixBuffer", Strong),
            ("transformationMatrixBufferOffset", Whole(0)),
            ("transformationMatrixLayout", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructureMotionBoundingBoxGeometryDescriptor",
        parent: "MTLAccelerationStructureGeometryDescriptor",
        properties: &[
            ("boundingBoxBuffers", Copied),
            ("boundingBoxStride", Whole(24)),
            ("boundingBoxCount", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructureCurveGeometryDescriptor",
        parent: "MTLAccelerationStructureGeometryDescriptor",
        properties: &[
            ("controlPointBuffer", Strong),
            ("controlPointBufferOffset", Whole(0)),
            ("controlPointCount", Whole(0)),
            ("controlPointStride", Whole(12)),
            ("controlPointFormat", Whole(30)),
            ("radiusBuffer", Strong),
            ("radiusBufferOffset", Whole(0)),
            ("radiusFormat", Whole(28)),
            ("radiusStride", Whole(4)),
            ("indexBuffer", Strong),
            ("indexBufferOffset", Whole(0)),
            ("indexType", Whole(1)),
            ("segmentCount", Whole(0)),
            ("segmentControlPointCount", Whole(4)),
            ("curveType", Whole(0)),
            ("curveBasis", Whole(0)),
            ("curveEndCaps", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructureMotionCurveGeometryDescriptor",
        parent: "MTLAccelerationStructureGeometryDescriptor",
        properties: &[
            ("controlPointBuffers", Copied),
            ("controlPointCount", Whole(0)),
            ("controlPointStride", Whole(12)),
            ("controlPointFormat", Whole(30)),
            ("radiusBuffers", Copied),
            ("radiusFormat", Whole(28)),
            ("radiusStride", Whole(4)),
            ("indexBuffer", Strong),
            ("indexBufferOffset", Whole(0)),
            ("indexType", Whole(1)),
            ("segmentCount", Whole(0)),
            ("segmentControlPointCount", Whole(4)),
            ("curveType", Whole(0)),
            ("curveBasis", Whole(0)),
            ("curveEndCaps", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLInstanceAccelerationStructureDescriptor",
        parent: "MTLAccelerationStructureDescriptor",
        properties: &[
            ("instanceDescriptorBuffer", Strong),
            ("instanceDescriptorBufferOffset", Whole(0)),
            ("instanceDescriptorStride", Whole(64)),
            ("instanceCount", Whole(0)),
            ("instancedAccelerationStructures", Copied),
            ("instanceDescriptorType", Whole(0)),
            ("motionTransformBuffer", Strong),
            ("motionTransformBufferOffset", Whole(0)),
            ("motionTransformCount", Whole(0)),
            ("instanceTransformationMatrixLayout", Whole(0)),
            ("motionTransformType", Whole(0)),
            ("motionTransformStride", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLIndirectInstanceAccelerationStructureDescriptor",
        parent: "MTLAccelerationStructureDescriptor",
        properties: &[
            ("instanceDescriptorBuffer", Strong),
            ("instanceDescriptorBufferOffset", Whole(0)),
            ("instanceDescriptorStride", Whole(64)),
            ("maxInstanceCount", Whole(0)),
            ("instanceCountBuffer", Strong),
            ("instanceCountBufferOffset", Whole(0)),
            ("instanceDescriptorType", Whole(0)),
            ("motionTransformBuffer", Strong),
            ("motionTransformBufferOffset", Whole(0)),
            ("maxMotionTransformCount", Whole(0)),
            ("motionTransformCountBuffer", Strong),
            ("motionTransformCountBufferOffset", Whole(0)),
            ("instanceTransformationMatrixLayout", Whole(0)),
            ("motionTransformType", Whole(0)),
            ("motionTransformStride", Whole(0)),
        ],
        of_class: &[("descriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructurePassDescriptor",
        properties: &[("sampleBufferAttachments", Strong)],
        of_class: &[("accelerationStructurePassDescriptor", Make(&[]))],
        ..BARE
    },
    // Metal 4 acceleration structure descriptors.
    Described {
        name: "MTL4AccelerationStructureDescriptor",
        ..BARE
    },
    Described {
        name: "MTL4AccelerationStructureGeometryDescriptor",
        properties: &[
            ("intersectionFunctionTableOffset", Whole(0)),
            ("opaque", Flag(true)),
            ("allowDuplicateIntersectionFunctionInvocation", Flag(true)),
            ("label", Copied),
            ("primitiveDataBuffer", Whole(0)),
            ("primitiveDataStride", Whole(0)),
            ("primitiveDataElementSize", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4PrimitiveAccelerationStructureDescriptor",
        parent: "MTL4AccelerationStructureDescriptor",
        properties: &[
            ("geometryDescriptors", Copied),
            ("motionStartBorderMode", Whole(0)),
            ("motionEndBorderMode", Whole(0)),
            ("motionStartTime", Single(0.0)),
            ("motionEndTime", Single(1.0)),
            ("motionKeyframeCount", Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4AccelerationStructureTriangleGeometryDescriptor",
        parent: "MTL4AccelerationStructureGeometryDescriptor",
        properties: &[
            ("vertexBuffer", Whole(0)),
            ("vertexFormat", Whole(30)),
            ("vertexStride", Whole(12)),
            ("indexBuffer", Whole(0)),
            ("indexType", Whole(1)),
            ("triangleCount", Whole(0)),
            ("transformationMatrixBuffer", Whole(0)),
            ("transformationMatrixLayout", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4AccelerationStructureBoundingBoxGeometryDescriptor",
        parent: "MTL4AccelerationStructureGeometryDescriptor",
        properties: &[
            ("boundingBoxBuffer", Whole(0)),
            ("boundingBoxStride", Whole(24)),
            ("boundingBoxCount", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4AccelerationStructureMotionTriangleGeometryDescriptor",
        parent: "MTL4AccelerationStructureGeometryDescriptor",
        properties: &[
            ("vertexBuffers", Whole(0)),
            ("vertexFormat", Whole(30)),
            ("vertexStride", Whole(12)),
            ("indexBuffer", Whole(0)),
            ("indexType", Whole(1)),
            ("triangleCount", Whole(0)),
            ("transformationMatrixBuffer", Whole(0)),
            ("transformationMatrixLayout", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4AccelerationStructureMotionBoundingBoxGeometryDescriptor",
        parent: "MTL4AccelerationStructureGeometryDescriptor",
        properties: &[
            ("boundingBoxBuffers", Whole(0)),
            ("boundingBoxStride", Whole(24)),
            ("boundingBoxCount", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4AccelerationStructureCurveGeometryDescriptor",
        parent: "MTL4AccelerationStructureGeometryDescriptor",
        properties: &[
            ("controlPointBuffer", Whole(0)),
            ("controlPointCount", Whole(0)),
            ("controlPointStride", Whole(12)),
            ("controlPointFormat", Whole(30)),
            ("radiusBuffer", Whole(0)),
            ("radiusFormat", Whole(28)),
            ("radiusStride", Whole(4)),
            ("indexBuffer", Whole(0)),
            ("indexType", Whole(1)),
            ("segmentCount", Whole(0)),
            ("segmentControlPointCount", Whole(4)),
            ("curveType", Whole(0)),
            ("curveBasis", Whole(0)),
            ("curveEndCaps", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4AccelerationStructureMotionCurveGeometryDescriptor",
        parent: "MTL4AccelerationStructureGeometryDescriptor",
        properties: &[
            ("controlPointBuffers", Whole(0)),
            ("controlPointCount", Whole(0)),
            ("controlPointStride", Whole(12)),
            ("controlPointFormat", Whole(30)),
            ("radiusBuffers", Whole(0)),
            ("radiusFormat", Whole(28)),
            ("radiusStride", Whole(4)),
            ("indexBuffer", Whole(0)),
            ("indexType", Whole(1)),
            ("segmentCount", Whole(0)),
            ("segmentControlPointCount", Whole(4)),
            ("curveType", Whole(0)),
            ("curveBasis", Whole(0)),
            ("curveEndCaps", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4InstanceAccelerationStructureDescriptor",
        parent: "MTL4AccelerationStructureDescriptor",
        properties: &[
            ("instanceDescriptorBuffer", Whole(0)),
            ("instanceDescriptorStride", Whole(64)),
            ("instanceCount", Whole(0)),
            ("instanceDescriptorType", Whole(0)),
            ("motionTransformBuffer", Whole(0)),
            ("motionTransformCount", Whole(0)),
            ("instanceTransformationMatrixLayout", Whole(0)),
            ("motionTransformType", Whole(0)),
            ("motionTransformStride", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4IndirectInstanceAccelerationStructureDescriptor",
        parent: "MTL4AccelerationStructureDescriptor",
        properties: &[
            ("instanceDescriptorBuffer", Whole(0)),
            ("instanceDescriptorStride", Whole(64)),
            ("maxInstanceCount", Whole(0)),
            ("instanceCountBuffer", Whole(0)),
            ("instanceDescriptorType", Whole(0)),
            ("motionTransformBuffer", Whole(0)),
            ("maxMotionTransformCount", Whole(0)),
            ("motionTransformCountBuffer", Whole(0)),
            ("instanceTransformationMatrixLayout", Whole(0)),
            ("motionTransformType", Whole(0)),
            ("motionTransformStride", Whole(0)),
        ],
        ..BARE
    },
];

/// Registers all acceleration structure descriptors, encoder, and `MTLDevice`/`MTLCommandBuffer` makers.
pub(super) fn register() {
    describe(DESCRIPTOR_CLASSES);
    class_methods(
        runtime::class_named("MTLAccelerationStructureDescriptor"),
        &[("descriptor", descriptor_factory as usize)],
    );

    let encoder = define_metal_class(
        "MTLAccelerationStructureCommandEncoder",
        "NSObject",
        &["MTLAccelerationStructureCommandEncoder", "MTLCommandEncoder"],
    );
    methods(
        encoder,
        &[
            (
                "buildAccelerationStructure:descriptor:scratchBuffer:scratchBufferOffset:",
                encoder_build as usize,
            ),
            (
                "refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:",
                encoder_refit as usize,
            ),
            (
                "refitAccelerationStructure:descriptor:destination:scratchBuffer:scratchBufferOffset:options:",
                encoder_refit_options as usize,
            ),
            (
                "copyAccelerationStructure:toAccelerationStructure:",
                encoder_copy as usize,
            ),
            (
                "copyAndCompactAccelerationStructure:toAccelerationStructure:",
                encoder_copy as usize,
            ),
            (
                "writeCompactedAccelerationStructureSize:toBuffer:offset:",
                encoder_write_size as usize,
            ),
            (
                "writeCompactedAccelerationStructureSize:toBuffer:offset:sizeDataType:",
                encoder_write_size_typed as usize,
            ),
            ("updateFence:", ignore_one as usize),
            ("waitForFence:", ignore_one as usize),
            ("useResource:usage:", ignore_two as usize),
            ("useResources:count:usage:", ignore_three as usize),
            ("useHeap:", ignore_one as usize),
            ("useHeaps:count:", ignore_two as usize),
            (
                "sampleCountersInBuffer:atSampleIndex:withBarrier:",
                ignore_three as usize,
            ),
            ("insertDebugSignpost:", ignore_one as usize),
            ("pushDebugGroup:", ignore_one as usize),
            ("popDebugGroup", ignore_none as usize),
            ("endEncoding", ignore_none as usize),
            ("device", prop_device as usize),
            ("label", prop_label as usize),
            ("setLabel:", prop_set_label as usize),
        ],
    );

    methods(
        runtime::class_named("MTLDevice"),
        &[
            (
                "accelerationStructureSizesWithDescriptor:",
                device_acceleration_sizes as usize,
            ),
            (
                "newAccelerationStructureWithSize:",
                device_new_acceleration_size as usize,
            ),
            (
                "newAccelerationStructureWithDescriptor:",
                device_new_acceleration_descriptor as usize,
            ),
        ],
    );

    methods(
        runtime::class_named("MTLCommandBuffer"),
        &[
            (
                "accelerationStructureCommandEncoder",
                command_buffer_accel_encoder as usize,
            ),
            (
                "accelerationStructureCommandEncoderWithDescriptor:",
                command_buffer_accel_encoder_desc as usize,
            ),
        ],
    );

    runtime::on_object_finished(|dead| {
        STRUCTURES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&dead));
    });
}
