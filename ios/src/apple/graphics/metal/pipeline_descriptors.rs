//! Metal vertex and render/compute pipeline descriptor classes.
//!
//! Used by `super::{device, pass_descriptors}` to configure vertex attribute layouts and
//! per-attachment blend states on `MTLRenderPipelineDescriptor` and `MTLComputePipelineDescriptor`.
//!
//! Uses `super::{backend, constants, descriptor_parts, libraries}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `render_pipeline_spec`, the classes' method tables,
//! vertex/pipeline handlers, and descriptor property accessors.

use super::backend::{ColorAttachmentBlend, RenderPipelineSpec, VertexAttributeSpec, VertexLayoutSpec};
use super::constants::{
    BLEND_FACTOR_ONE, BLEND_FACTOR_ZERO, BLEND_OPERATION_ADD, COLOR_WRITE_MASK_ALL, STEP_FUNCTION_PER_VERTEX,
};
use super::descriptor_parts::{
    allow_copies, array_object_at_indexed_subscript, array_set_object_at_indexed_subscript, array_slot_existing,
    ensure_child_array, ensure_child_object, set_copy,
};
use super::libraries::function_translated;
use super::{alloc_tracked, define_metal_class, define_usize_property, tessellation};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{Class, Id, Sel};

const MAX_VERTEX_SLOTS: usize = 31;
pub(super) const MAX_COLOR_ATTACHMENTS: usize = 8;

/// Registers vertex and render/compute pipeline descriptor classes.
pub(super) fn register() {
    register_vertex_descriptors();
    register_pipeline_descriptors();
    allow_copies(&[
        "MTLVertexBufferLayoutDescriptor",
        "MTLVertexAttributeDescriptor",
        "MTLVertexDescriptor",
        "MTLPipelineBufferDescriptor",
        "MTLRenderPipelineColorAttachmentDescriptor",
        "MTLRenderPipelineDescriptor",
        "MTLComputePipelineDescriptor",
    ]);
}

/// Extracts a backend `RenderPipelineSpec` from an `MTLRenderPipelineDescriptor`.
pub(super) fn render_pipeline_spec(descriptor: Id) -> Result<RenderPipelineSpec, String> {
    if descriptor == 0 {
        return Err("MTLRenderPipelineDescriptor is nil".to_string());
    }
    let vertex_id = property_get(descriptor, "vertexFunction").unwrap_or(0) as Id;
    let vertex_function =
        function_translated(vertex_id).ok_or_else(|| "Render pipeline missing valid vertexFunction".to_string())?;
    let fragment_id = property_get(descriptor, "fragmentFunction").unwrap_or(0) as Id;
    let fragment_function = if fragment_id != 0 {
        Some(
            function_translated(fragment_id)
                .ok_or_else(|| "Render pipeline fragmentFunction is not valid".to_string())?,
        )
    } else {
        None
    };
    let (vertex_attributes, vertex_layouts) =
        extract_vertex_descriptor(property_get(descriptor, "vertexDescriptor").unwrap_or(0) as Id);
    let colors_array = ensure_child_array(
        descriptor,
        "colorAttachments",
        "MTLRenderPipelineColorAttachmentDescriptorArray",
        "MTLRenderPipelineColorAttachmentDescriptor",
        MAX_COLOR_ATTACHMENTS,
    );
    let mut color_attachments = Vec::with_capacity(MAX_COLOR_ATTACHMENTS);
    for slot in 0..MAX_COLOR_ATTACHMENTS {
        let item = array_slot_existing(colors_array, slot);
        color_attachments.push(if item != 0 {
            ColorAttachmentBlend {
                blending_enabled: property_get(item, "blendingEnabled").unwrap_or(0) != 0,
                source_rgb_factor: property_get(item, "sourceRGBBlendFactor").unwrap_or(BLEND_FACTOR_ONE as u64)
                    as usize,
                destination_rgb_factor: property_get(item, "destinationRGBBlendFactor")
                    .unwrap_or(BLEND_FACTOR_ZERO as u64) as usize,
                rgb_operation: property_get(item, "rgbBlendOperation").unwrap_or(BLEND_OPERATION_ADD as u64) as usize,
                source_alpha_factor: property_get(item, "sourceAlphaBlendFactor").unwrap_or(BLEND_FACTOR_ONE as u64)
                    as usize,
                destination_alpha_factor: property_get(item, "destinationAlphaBlendFactor")
                    .unwrap_or(BLEND_FACTOR_ZERO as u64) as usize,
                alpha_operation: property_get(item, "alphaBlendOperation").unwrap_or(BLEND_OPERATION_ADD as u64)
                    as usize,
                write_mask: property_get(item, "writeMask").unwrap_or(COLOR_WRITE_MASK_ALL as u64) as usize,
            }
        } else {
            ColorAttachmentBlend::default()
        });
    }
    // Only targets up to the last one with a picture need blend rules.
    let is_used = |slot: &usize| {
        let item = array_slot_existing(colors_array, *slot);
        item != 0 && property_get(item, "pixelFormat").unwrap_or(0) != 0
    };
    let used = (0..MAX_COLOR_ATTACHMENTS)
        .rev()
        .find(is_used)
        .map_or(1, |last| last + 1);
    color_attachments.truncate(used);
    Ok(RenderPipelineSpec {
        vertex_function,
        fragment_function,
        vertex_attributes,
        vertex_layouts,
        color_attachments,
        alpha_to_coverage: property_get(descriptor, "alphaToCoverageEnabled").unwrap_or(0) != 0,
        rasterization_enabled: property_get(descriptor, "rasterizationEnabled").unwrap_or(1) != 0,
        extras: tessellation::pipeline_extras(descriptor),
    })
}

/// `rasterSampleCount` of a render pipeline descriptor, however it was set.
pub(super) fn sample_count(descriptor: Id) -> usize {
    property_get(descriptor, "sampleCount").unwrap_or(1) as usize
}

fn extract_vertex_descriptor(descriptor: Id) -> (Vec<VertexAttributeSpec>, Vec<VertexLayoutSpec>) {
    if descriptor == 0 {
        return (Vec::new(), Vec::new());
    }
    let mut attributes = Vec::new();
    let mut layouts = Vec::new();
    let attribute_array = property_get(descriptor, "attributes").unwrap_or(0) as Id;
    if attribute_array != 0 {
        for slot in 0..MAX_VERTEX_SLOTS {
            let item = array_slot_existing(attribute_array, slot);
            if item == 0 {
                continue;
            }
            let format = property_get(item, "format").unwrap_or(0) as usize;
            if format != 0 {
                attributes.push(VertexAttributeSpec {
                    location: slot as u32,
                    format,
                    offset: property_get(item, "offset").unwrap_or(0) as usize,
                    buffer_index: property_get(item, "bufferIndex").unwrap_or(0) as usize,
                });
            }
        }
    }
    let layout_array = property_get(descriptor, "layouts").unwrap_or(0) as Id;
    if layout_array != 0 {
        for slot in 0..MAX_VERTEX_SLOTS {
            let item = array_slot_existing(layout_array, slot);
            if item == 0 {
                continue;
            }
            let stride = property_get(item, "stride").unwrap_or(0) as usize;
            if stride > 0 {
                layouts.push(VertexLayoutSpec {
                    buffer_index: slot,
                    stride,
                    step_function: property_get(item, "stepFunction").unwrap_or(STEP_FUNCTION_PER_VERTEX as u64)
                        as usize,
                    step_rate: property_get(item, "stepRate").unwrap_or(1) as usize,
                });
            }
        }
    }
    (attributes, layouts)
}

fn register_vertex_descriptors() {
    let layout = define_metal_class("MTLVertexBufferLayoutDescriptor", "NSObject", &[]);
    methods(
        layout,
        &[
            ("stride", prop_stride as usize),
            ("setStride:", prop_set_stride as usize),
            ("stepFunction", prop_step_function as usize),
            ("setStepFunction:", prop_set_step_function as usize),
            ("stepRate", prop_step_rate as usize),
            ("setStepRate:", prop_set_step_rate as usize),
        ],
    );
    let layout_array = define_metal_class("MTLVertexBufferLayoutDescriptorArray", "NSObject", &[]);
    methods(
        layout_array,
        &[
            ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );
    let attribute = define_metal_class("MTLVertexAttributeDescriptor", "NSObject", &[]);
    methods(
        attribute,
        &[
            ("format", prop_format as usize),
            ("setFormat:", prop_set_format as usize),
            ("offset", prop_offset as usize),
            ("setOffset:", prop_set_offset as usize),
            ("bufferIndex", prop_buffer_index as usize),
            ("setBufferIndex:", prop_set_buffer_index as usize),
        ],
    );
    let attribute_array = define_metal_class("MTLVertexAttributeDescriptorArray", "NSObject", &[]);
    methods(
        attribute_array,
        &[
            ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );
    let descriptor = define_metal_class("MTLVertexDescriptor", "NSObject", &[]);
    class_methods(descriptor, &[("vertexDescriptor", vertex_descriptor_factory as usize)]);
    methods(
        descriptor,
        &[
            ("layouts", vertex_descriptor_layouts as usize),
            ("attributes", vertex_descriptor_attributes as usize),
            ("reset", vertex_descriptor_reset as usize),
        ],
    );
}

fn register_pipeline_descriptors() {
    let buffer = define_metal_class("MTLPipelineBufferDescriptor", "NSObject", &[]);
    methods(
        buffer,
        &[
            ("mutability", prop_mutability as usize),
            ("setMutability:", prop_set_mutability as usize),
        ],
    );
    let buffer_array = define_metal_class("MTLPipelineBufferDescriptorArray", "NSObject", &[]);
    methods(
        buffer_array,
        &[
            ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );
    let color = define_metal_class("MTLRenderPipelineColorAttachmentDescriptor", "NSObject", &[]);
    methods(
        color,
        &[
            ("pixelFormat", prop_pixel_format as usize),
            ("setPixelFormat:", prop_set_pixel_format as usize),
            ("isBlendingEnabled", prop_blending_enabled as usize),
            ("setBlendingEnabled:", prop_set_blending_enabled as usize),
            ("sourceRGBBlendFactor", prop_source_rgb as usize),
            ("setSourceRGBBlendFactor:", prop_set_source_rgb as usize),
            ("destinationRGBBlendFactor", prop_destination_rgb as usize),
            ("setDestinationRGBBlendFactor:", prop_set_destination_rgb as usize),
            ("rgbBlendOperation", prop_rgb_operation as usize),
            ("setRgbBlendOperation:", prop_set_rgb_operation as usize),
            ("sourceAlphaBlendFactor", prop_source_alpha as usize),
            ("setSourceAlphaBlendFactor:", prop_set_source_alpha as usize),
            ("destinationAlphaBlendFactor", prop_destination_alpha as usize),
            ("setDestinationAlphaBlendFactor:", prop_set_destination_alpha as usize),
            ("alphaBlendOperation", prop_alpha_operation as usize),
            ("setAlphaBlendOperation:", prop_set_alpha_operation as usize),
            ("writeMask", prop_write_mask as usize),
            ("setWriteMask:", prop_set_write_mask as usize),
        ],
    );
    let color_array = define_metal_class("MTLRenderPipelineColorAttachmentDescriptorArray", "NSObject", &[]);
    methods(
        color_array,
        &[
            ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );
    let render = define_metal_class("MTLRenderPipelineDescriptor", "NSObject", &[]);
    methods(
        render,
        &[
            ("label", prop_label as usize),
            ("setLabel:", prop_set_label as usize),
            ("vertexFunction", prop_vertex_function as usize),
            ("setVertexFunction:", prop_set_vertex_function as usize),
            ("fragmentFunction", prop_fragment_function as usize),
            ("setFragmentFunction:", prop_set_fragment_function as usize),
            ("vertexDescriptor", prop_vertex_descriptor as usize),
            ("setVertexDescriptor:", prop_set_vertex_descriptor as usize),
            ("vertexBuffers", render_vertex_buffers as usize),
            ("fragmentBuffers", render_fragment_buffers as usize),
            ("binaryArchives", prop_binary_archives as usize),
            ("setBinaryArchives:", prop_set_binary_archives as usize),
            ("colorAttachments", render_pipeline_colors as usize),
            ("depthAttachmentPixelFormat", prop_depth_format as usize),
            ("setDepthAttachmentPixelFormat:", prop_set_depth_format as usize),
            ("stencilAttachmentPixelFormat", prop_stencil_format as usize),
            ("setStencilAttachmentPixelFormat:", prop_set_stencil_format as usize),
            ("sampleCount", prop_sample_count as usize),
            ("setSampleCount:", prop_set_sample_count as usize),
            ("rasterSampleCount", prop_sample_count as usize),
            ("setRasterSampleCount:", prop_set_sample_count as usize),
            ("isAlphaToCoverageEnabled", prop_alpha_to_coverage as usize),
            ("setAlphaToCoverageEnabled:", prop_set_alpha_to_coverage as usize),
            ("supportIndirectCommandBuffers", prop_recorded_draws as usize),
            ("setSupportIndirectCommandBuffers:", prop_set_recorded_draws as usize),
            ("isAlphaToOneEnabled", prop_alpha_to_one as usize),
            ("setAlphaToOneEnabled:", prop_set_alpha_to_one as usize),
            ("isRasterizationEnabled", prop_rasterization as usize),
            ("setRasterizationEnabled:", prop_set_rasterization as usize),
            ("inputPrimitiveTopology", prop_topology as usize),
            ("setInputPrimitiveTopology:", prop_set_topology as usize),
            ("maxTessellationFactor", prop_max_tessellation as usize),
            ("setMaxTessellationFactor:", prop_set_max_tessellation as usize),
            ("maxVertexAmplificationCount", prop_max_amplification as usize),
            ("setMaxVertexAmplificationCount:", prop_set_max_amplification as usize),
            ("maxVertexCallStackDepth", prop_max_call_depth as usize),
            ("setMaxVertexCallStackDepth:", prop_set_max_call_depth as usize),
            ("reset", render_pipeline_reset as usize),
        ],
    );
    tessellation::register_properties(render);
    let compute = define_metal_class("MTLComputePipelineDescriptor", "NSObject", &[]);
    methods(
        compute,
        &[
            ("label", prop_label as usize),
            ("setLabel:", prop_set_label as usize),
            ("computeFunction", prop_compute_function as usize),
            ("setComputeFunction:", prop_set_compute_function as usize),
            ("stageInputDescriptor", compute_stage_input as usize),
            ("setStageInputDescriptor:", compute_set_stage_input as usize),
            ("buffers", compute_buffers as usize),
            ("binaryArchives", prop_binary_archives as usize),
            ("setBinaryArchives:", prop_set_binary_archives as usize),
            (
                "threadGroupSizeIsMultipleOfThreadExecutionWidth",
                prop_threadgroup_multiple as usize,
            ),
            (
                "setThreadGroupSizeIsMultipleOfThreadExecutionWidth:",
                prop_set_threadgroup_multiple as usize,
            ),
            ("maxTotalThreadsPerThreadgroup", prop_max_threads as usize),
            ("setMaxTotalThreadsPerThreadgroup:", prop_set_max_threads as usize),
            ("reset", compute_pipeline_reset as usize),
        ],
    );
}

extern "C" fn vertex_descriptor_factory(_class: Class, _: Sel) -> Id {
    counted::autorelease(alloc_tracked("MTLVertexDescriptor"))
}
extern "C" fn vertex_descriptor_layouts(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "layouts",
        "MTLVertexBufferLayoutDescriptorArray",
        "MTLVertexBufferLayoutDescriptor",
        MAX_VERTEX_SLOTS,
    )
}
extern "C" fn vertex_descriptor_attributes(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "attributes",
        "MTLVertexAttributeDescriptorArray",
        "MTLVertexAttributeDescriptor",
        MAX_VERTEX_SLOTS,
    )
}
extern "C" fn vertex_descriptor_reset(this: Id, _: Sel) {
    property_set_object(this, "layouts", 0);
    property_set_object(this, "attributes", 0);
}
extern "C" fn render_pipeline_colors(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "colorAttachments",
        "MTLRenderPipelineColorAttachmentDescriptorArray",
        "MTLRenderPipelineColorAttachmentDescriptor",
        MAX_COLOR_ATTACHMENTS,
    )
}
extern "C" fn render_vertex_buffers(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "vertexBuffers",
        "MTLPipelineBufferDescriptorArray",
        "MTLPipelineBufferDescriptor",
        MAX_VERTEX_SLOTS,
    )
}
extern "C" fn render_fragment_buffers(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "fragmentBuffers",
        "MTLPipelineBufferDescriptorArray",
        "MTLPipelineBufferDescriptor",
        MAX_VERTEX_SLOTS,
    )
}
extern "C" fn compute_buffers(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "buffers",
        "MTLPipelineBufferDescriptorArray",
        "MTLPipelineBufferDescriptor",
        MAX_VERTEX_SLOTS,
    )
}
extern "C" fn compute_stage_input(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "stageInputDescriptor", "MTLStageInputOutputDescriptor")
}
extern "C" fn compute_set_stage_input(this: Id, _: Sel, value: Id) {
    set_copy(this, "stageInputDescriptor", value);
}
/// Never nil: engines fill in the one a new descriptor has.
extern "C" fn prop_vertex_descriptor(this: Id, _: Sel) -> Id {
    ensure_child_object(this, "vertexDescriptor", "MTLVertexDescriptor")
}
extern "C" fn prop_set_vertex_descriptor(this: Id, _: Sel, value: Id) {
    set_copy(this, "vertexDescriptor", value);
}
extern "C" fn render_pipeline_reset(this: Id, _: Sel) {
    property_set_object(this, "vertexFunction", 0);
    property_set_object(this, "fragmentFunction", 0);
    property_set_object(this, "vertexDescriptor", 0);
    property_set_object(this, "colorAttachments", 0);
    property_set(this, "depthAttachmentPixelFormat", 0);
    property_set(this, "stencilAttachmentPixelFormat", 0);
}
extern "C" fn compute_pipeline_reset(this: Id, _: Sel) {
    property_set_object(this, "computeFunction", 0);
}

define_usize_property!(prop_stride, prop_set_stride, "stride", 0);
define_usize_property!(
    prop_step_function,
    prop_set_step_function,
    "stepFunction",
    STEP_FUNCTION_PER_VERTEX
);
define_usize_property!(prop_step_rate, prop_set_step_rate, "stepRate", 1);
define_usize_property!(prop_format, prop_set_format, "format", 0);
define_usize_property!(prop_offset, prop_set_offset, "offset", 0);
define_usize_property!(prop_buffer_index, prop_set_buffer_index, "bufferIndex", 0);
define_usize_property!(prop_pixel_format, prop_set_pixel_format, "pixelFormat", 0);
define_property!(
    prop_blending_enabled,
    prop_set_blending_enabled,
    "blendingEnabled",
    bool,
    false
);
define_usize_property!(
    prop_source_rgb,
    prop_set_source_rgb,
    "sourceRGBBlendFactor",
    BLEND_FACTOR_ONE
);
define_usize_property!(
    prop_destination_rgb,
    prop_set_destination_rgb,
    "destinationRGBBlendFactor",
    BLEND_FACTOR_ZERO
);
define_usize_property!(
    prop_rgb_operation,
    prop_set_rgb_operation,
    "rgbBlendOperation",
    BLEND_OPERATION_ADD
);
define_usize_property!(
    prop_source_alpha,
    prop_set_source_alpha,
    "sourceAlphaBlendFactor",
    BLEND_FACTOR_ONE
);
define_usize_property!(
    prop_destination_alpha,
    prop_set_destination_alpha,
    "destinationAlphaBlendFactor",
    BLEND_FACTOR_ZERO
);
define_usize_property!(
    prop_alpha_operation,
    prop_set_alpha_operation,
    "alphaBlendOperation",
    BLEND_OPERATION_ADD
);
define_usize_property!(prop_write_mask, prop_set_write_mask, "writeMask", COLOR_WRITE_MASK_ALL);
define_property!(prop_label, prop_set_label, "label", copy, 0);
define_property!(prop_vertex_function, prop_set_vertex_function, "vertexFunction", id, 0);
define_property!(
    prop_fragment_function,
    prop_set_fragment_function,
    "fragmentFunction",
    id,
    0
);
define_usize_property!(
    prop_depth_format,
    prop_set_depth_format,
    "depthAttachmentPixelFormat",
    0
);
define_usize_property!(
    prop_stencil_format,
    prop_set_stencil_format,
    "stencilAttachmentPixelFormat",
    0
);
define_usize_property!(prop_sample_count, prop_set_sample_count, "sampleCount", 1);
define_property!(
    prop_recorded_draws,
    prop_set_recorded_draws,
    "supportIndirectCommandBuffers",
    bool,
    false
);
define_property!(
    prop_alpha_to_coverage,
    prop_set_alpha_to_coverage,
    "alphaToCoverageEnabled",
    bool,
    false
);
define_property!(
    prop_alpha_to_one,
    prop_set_alpha_to_one,
    "alphaToOneEnabled",
    bool,
    false
);
define_property!(
    prop_rasterization,
    prop_set_rasterization,
    "rasterizationEnabled",
    bool,
    true
);
define_usize_property!(prop_topology, prop_set_topology, "inputPrimitiveTopology", 0);
define_usize_property!(prop_mutability, prop_set_mutability, "mutability", 0);
define_property!(
    prop_binary_archives,
    prop_set_binary_archives,
    "binaryArchives",
    copy,
    0
);
define_usize_property!(
    prop_max_tessellation,
    prop_set_max_tessellation,
    "maxTessellationFactor",
    16
);
define_usize_property!(
    prop_max_amplification,
    prop_set_max_amplification,
    "maxVertexAmplificationCount",
    1
);
define_usize_property!(
    prop_max_call_depth,
    prop_set_max_call_depth,
    "maxVertexCallStackDepth",
    1
);
define_property!(
    prop_compute_function,
    prop_set_compute_function,
    "computeFunction",
    id,
    0
);
define_property!(
    prop_threadgroup_multiple,
    prop_set_threadgroup_multiple,
    "threadGroupSizeIsMultiple",
    bool,
    false
);
define_usize_property!(prop_max_threads, prop_set_max_threads, "maxTotalThreads", 0);
