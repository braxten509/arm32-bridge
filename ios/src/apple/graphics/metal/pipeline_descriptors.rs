//! Metal vertex and render/compute pipeline descriptor classes.
//!
//! Used by `super::{device, pass_descriptors}` to configure vertex attribute layouts and
//! per-attachment blend states on `MTLRenderPipelineDescriptor` and `MTLComputePipelineDescriptor`.
//!
//! Uses `super::{backend, constants, libraries, alloc_tracked, define_metal_class,
//! define_usize_property}`,
//! `crate::apple::shared::{counted, object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: shared indexed-array helpers, `render_pipeline_spec`, `register`,
//! vertex/pipeline handlers, and descriptor property accessors.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::backend::{ColorAttachmentBlend, RenderPipelineSpec, VertexAttributeSpec, VertexLayoutSpec};
use super::constants::{
    BLEND_FACTOR_ONE, BLEND_FACTOR_ZERO, BLEND_OPERATION_ADD, COLOR_WRITE_MASK_ALL, STEP_FUNCTION_PER_VERTEX,
};
use super::libraries::function_translated;
use super::{alloc_tracked, define_metal_class, define_usize_property};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const MAX_VERTEX_SLOTS: usize = 31;
pub(super) const MAX_COLOR_ATTACHMENTS: usize = 8;

static INDEXED_ARRAYS: OnceLock<Mutex<HashMap<Id, (&'static str, Vec<Id>)>>> = OnceLock::new();

fn indexed_arrays() -> &'static Mutex<HashMap<Id, (&'static str, Vec<Id>)>> {
    INDEXED_ARRAYS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers vertex and render/compute pipeline descriptor classes.
pub(super) fn register() {
    register_vertex_descriptors();
    register_pipeline_descriptors();
}

/// Lazily creates and attaches a fixed-size descriptor array to `owner` under `key`.
pub(super) fn ensure_child_array(
    owner: Id,
    key: &'static str,
    array_class: &str,
    element_class: &'static str,
    capacity: usize,
) -> Id {
    if let Some(existing) = property_get(owner, key) {
        if existing != 0 {
            return existing as Id;
        }
    }
    let array = runtime::alloc_instance(runtime::class_named(array_class));
    indexed_arrays()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(array, (element_class, vec![0; capacity]));
    counted::track(array, free_indexed_array);
    property_set_object(owner, key, array);
    counted::release(array);
    array
}

/// Returns the already-allocated element at `index` inside a descriptor array, or `0`.
pub(super) fn array_slot_existing(array: Id, index: usize) -> Id {
    indexed_arrays()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&array)
        .and_then(|(_, items)| items.get(index).copied())
        .unwrap_or(0)
}

/// Shared `-objectAtIndexedSubscript:` handler for all Metal descriptor array classes.
pub(super) extern "C" fn array_object_at_indexed_subscript(this: Id, _selector: Sel, index: usize) -> Id {
    let mut guard = indexed_arrays().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((element_class, items)) = guard.get_mut(&this) else {
        return 0;
    };
    if index >= items.len() {
        return 0;
    }
    if items[index] == 0 {
        items[index] = alloc_tracked(element_class);
    }
    items[index]
}

/// Shared `-setObject:atIndexedSubscript:` handler for all Metal descriptor array classes.
pub(super) extern "C" fn array_set_object_at_indexed_subscript(this: Id, _selector: Sel, object: Id, index: usize) {
    let old = {
        let mut guard = indexed_arrays().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some((_, items)) = guard.get_mut(&this) else { return };
        if index >= items.len() {
            return;
        }
        let replaced = items[index];
        items[index] = if object != 0 { counted::retain(object) } else { 0 };
        replaced
    };
    if old != 0 {
        counted::release(old);
    }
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
    })
}

fn free_indexed_array(array: Id) {
    // The lock must be free while items end: ending one releases whatever it holds.
    let removed = indexed_arrays()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&array);
    if let Some((_, items)) = removed {
        for item in items {
            if item != 0 {
                counted::release(item);
            }
        }
    }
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
            ("reset", render_pipeline_reset as usize),
        ],
    );
    let compute = define_metal_class("MTLComputePipelineDescriptor", "NSObject", &[]);
    methods(
        compute,
        &[
            ("label", prop_label as usize),
            ("setLabel:", prop_set_label as usize),
            ("computeFunction", prop_compute_function as usize),
            ("setComputeFunction:", prop_set_compute_function as usize),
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
define_property!(
    prop_vertex_descriptor,
    prop_set_vertex_descriptor,
    "vertexDescriptor",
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
define_usize_property!(prop_max_threads, prop_set_max_threads, "maxTotalThreads", 256);
