//! The Metal reflection types beside the shader descriptions: texture and tensor references and function logs.
//!
//! Used by `super::register`. `super::super::reflection` makes the descriptions themselves from the shaders.
//!
//! Uses `super::super::{alloc_tracked, define_metal_class}`, `crate::apple::core_data`,
//! `crate::apple::shared`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, then the queue descriptor's settings; `answers` has the other handlers.

use super::super::{alloc_tracked, define_metal_class, define_usize_property};
use crate::apple::core_data::collections;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get};
use crate::apple_objects::runtime::{self, Id, Sel};

mod answers;
use answers::*;

/// `MTLDataType` values.
const DATA_TYPE_FLOAT: usize = 3;

/// Registers reflection classes, binding classes, function logs, and `MTLCommandQueueDescriptor`.
pub(super) fn register() {
    // `super::super::reflection` makes these and fills them from the shaders; this adds what it leaves out.
    methods(
        runtime::class_named("MTLStructMember"),
        &[
            ("textureReferenceType", member_texture_ref as usize),
            ("tensorReferenceType", member_tensor_ref as usize),
        ],
    );
    methods(
        runtime::class_named("MTLArrayType"),
        &[
            ("elementTextureReferenceType", member_texture_ref as usize),
            ("elementPointerType", member_pointer_type as usize),
            ("elementTensorReferenceType", member_tensor_ref as usize),
        ],
    );
    let argument = define_metal_class(
        "MTLArgument",
        "NSObject",
        &[
            "MTLTextureBinding",
            "MTLThreadgroupBinding",
            "MTLTensorBinding",
            "MTLObjectPayloadBinding",
        ],
    );
    methods(
        argument,
        &[
            ("isArgument", prop_is_argument as usize),
            ("tensorDataType", prop_tensor_data_type as usize),
            ("indexType", prop_index_type as usize),
            ("dimensions", prop_dimensions as usize),
            ("auxiliaryPlanes", prop_auxiliary_planes as usize),
            ("objectPayloadAlignment", prop_alignment as usize),
            ("objectPayloadDataSize", prop_data_size as usize),
        ],
    );
    methods(
        runtime::class_named("MTLRenderPipelineReflection"),
        &[
            ("objectBindings", reflection_object_bindings as usize),
            ("meshBindings", reflection_mesh_bindings as usize),
        ],
    );

    let texture_ref = define_metal_class("MTLTextureReferenceType", "MTLType", &[]);
    methods(
        texture_ref,
        &[
            ("textureDataType", prop_texture_data_type as usize),
            ("textureType", prop_texture_type as usize),
            ("access", prop_access as usize),
            ("isDepthTexture", prop_is_depth as usize),
        ],
    );

    let aux_plane_type = define_metal_class("MTLTensorAuxiliaryPlaneType", "MTLType", &[]);
    methods(
        aux_plane_type,
        &[
            ("dataType", prop_data_type as usize),
            ("planeType", prop_plane_type as usize),
            ("blockFactors", prop_block_factors as usize),
        ],
    );

    let tensor_ref = define_metal_class("MTLTensorReferenceType", "MTLType", &[]);
    methods(
        tensor_ref,
        &[
            ("tensorDataType", prop_tensor_data_type as usize),
            ("indexType", prop_index_type as usize),
            ("dimensions", prop_dimensions as usize),
            ("access", prop_access as usize),
            ("auxiliaryPlanes", prop_auxiliary_planes as usize),
        ],
    );

    let function_reflection = define_metal_class("MTLFunctionReflection", "NSObject", &[]);
    methods(
        function_reflection,
        &[
            ("bindings", reflection_bindings as usize),
            ("userAnnotation", reflection_user_annotation as usize),
        ],
    );

    let ml_reflection = define_metal_class("MTL4MachineLearningPipelineReflection", "NSObject", &[]);
    methods(ml_reflection, &[("bindings", reflection_bindings as usize)]);

    // Function logs and log state.
    let debug_loc = define_metal_class(
        "MTLFunctionLogDebugLocation",
        "NSObject",
        &["MTLFunctionLogDebugLocation"],
    );
    methods(
        debug_loc,
        &[
            ("functionName", prop_name as usize),
            ("URL", prop_url as usize),
            ("line", prop_line as usize),
            ("column", prop_column as usize),
        ],
    );

    let function_log = define_metal_class("MTLFunctionLog", "NSObject", &["MTLFunctionLog"]);
    methods(
        function_log,
        &[
            ("type", prop_binding_type as usize),
            ("encoderLabel", prop_encoder_label as usize),
            ("function", prop_function as usize),
            ("debugLocation", prop_debug_location as usize),
        ],
    );

    let log_container = define_metal_class("MTLLogContainer", "NSObject", &["MTLLogContainer", "NSFastEnumeration"]);
    methods(
        log_container,
        &[(
            "countByEnumeratingWithState:objects:count:",
            log_container_fast_enum as usize,
        )],
    );

    let queue_desc = define_metal_class("MTLCommandQueueDescriptor", "NSObject", &["NSCopying"]);
    methods(
        queue_desc,
        &[
            ("maxCommandBufferCount", prop_max_cb_count as usize),
            ("setMaxCommandBufferCount:", prop_set_max_cb_count as usize),
            ("logState", prop_log_state as usize),
            ("setLogState:", prop_set_log_state as usize),
            ("copyWithZone:", queue_desc_copy as usize),
        ],
    );

    methods(
        runtime::class_named("MTLDevice"),
        &[("newCommandQueueWithDescriptor:", device_new_command_queue_desc as usize)],
    );
}

// ----- Objective-C property handlers -----

define_usize_property!(prop_max_cb_count, prop_set_max_cb_count, "maxCommandBufferCount", 64);
define_property!(prop_log_state, prop_set_log_state, "logState", id, 0);
