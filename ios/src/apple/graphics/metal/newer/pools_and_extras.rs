//! Resource view pools, texture views, shared handles and extra pipeline descriptors.
//!
//! Used by `super::register` to expose the remaining public Metal 3 and Metal 4 classes and
//! protocol methods so apps can inspect architecture, build texture view pools, configure
//! tile/mesh/buffer pipeline descriptors, and create texture views via `MTLTextureViewDescriptor`.
//!
//! Uses `super::super::{alloc_tracked, define_metal_class, descriptor_parts, MetalRange}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::{counted, described, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `PoolState`, descriptor tables, `register`, view-pool handlers,
//! texture-view/shared-handle handlers, and attachment-map/tensor-plane handlers.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use super::super::descriptor_parts::{
    allow_copies, array_object_at_indexed_subscript, array_set_object_at_indexed_subscript, ensure_child_array,
};
use super::super::{alloc_tracked, define_metal_class, define_usize_property, MetalRange};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use rustc_hash::FxHashMap;

mod handlers;
use handlers::*;

const MAX_ATTACHMENTS: usize = 8;
const MAX_BUFFERS: usize = 31;

static NEXT_POOL_BASE_ID: AtomicU64 = AtomicU64::new(0x1_0000_0000);

#[derive(Default)]
struct PoolState {
    base_id: u64,
    views: Vec<Id>,
}

#[derive(Default)]
struct AttachmentMapState {
    mapping: FxHashMap<usize, usize>,
}

#[derive(Default)]
struct PlaneMapState {
    planes: FxHashMap<usize, Id>,
    offsets: FxHashMap<usize, usize>,
}

static VIEW_POOLS: Mutex<Option<FxHashMap<Id, PoolState>>> = Mutex::new(None);
static ATTACHMENT_MAPS: Mutex<Option<FxHashMap<Id, AttachmentMapState>>> = Mutex::new(None);
static PLANE_MAPS: Mutex<Option<FxHashMap<Id, PlaneMapState>>> = Mutex::new(None);

const EXTRA_DESCRIPTORS: &[Described] = &[
    Described {
        name: "MTLResourceViewPoolDescriptor",
        properties: &[("resourceViewCount", Whole(0)), ("label", Copied)],
        ..BARE
    },
    Described {
        name: "MTLRenderPipelineFunctionsDescriptor",
        properties: &[
            ("vertexAdditionalBinaryFunctions", Copied),
            ("fragmentAdditionalBinaryFunctions", Copied),
            ("tileAdditionalBinaryFunctions", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MTL4RenderPipelineBinaryFunctionsDescriptor",
        properties: &[
            ("vertexAdditionalBinaryFunctions", Copied),
            ("fragmentAdditionalBinaryFunctions", Copied),
            ("tileAdditionalBinaryFunctions", Copied),
            ("objectAdditionalBinaryFunctions", Copied),
            ("meshAdditionalBinaryFunctions", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MTL4RenderPipelineDynamicLinkingDescriptor",
        properties: &[
            ("vertexLinkingDescriptor", Copied),
            ("fragmentLinkingDescriptor", Copied),
            ("tileLinkingDescriptor", Copied),
            ("objectLinkingDescriptor", Copied),
            ("meshLinkingDescriptor", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MTL4PipelineDataSetSerializerDescriptor",
        properties: &[("configuration", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLPipelineBufferDescriptor",
        properties: &[("mutability", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLTileRenderPipelineColorAttachmentDescriptor",
        properties: &[("pixelFormat", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLTileRenderPipelineDescriptor",
        properties: &[
            ("label", Copied),
            ("tileFunction", Strong),
            ("rasterSampleCount", Whole(1)),
            ("threadgroupSizeMatchesTileSize", Flag(false)),
            ("maxTotalThreadsPerThreadgroup", Whole(0)),
            ("binaryArchives", Copied),
            ("linkedFunctions", Copied),
            ("preloadedLibraries", Copied),
            ("maxCallStackDepth", Whole(1)),
            ("supportAddingBinaryFunctions", Flag(false)),
            ("shaderValidation", Whole(0)),
            ("requiredThreadsPerThreadgroup", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTLMeshRenderPipelineDescriptor",
        properties: &[
            ("label", Copied),
            ("objectFunction", Strong),
            ("meshFunction", Strong),
            ("fragmentFunction", Strong),
            ("maxTotalThreadsPerObjectThreadgroup", Whole(0)),
            ("maxTotalThreadsPerMeshThreadgroup", Whole(0)),
            ("objectThreadgroupSizeIsMultipleOfThreadExecutionWidth", Flag(false)),
            ("meshThreadgroupSizeIsMultipleOfThreadExecutionWidth", Flag(false)),
            ("payloadMemoryLength", Whole(0)),
            ("maxTotalThreadgroupsPerMeshGrid", Whole(0)),
            ("depthAttachmentPixelFormat", Whole(0)),
            ("stencilAttachmentPixelFormat", Whole(0)),
            ("rasterSampleCount", Whole(1)),
            ("isAlphaToCoverageEnabled", Flag(false)),
            ("isAlphaToOneEnabled", Flag(false)),
            ("isRasterizationEnabled", Flag(true)),
            ("maxVertexAmplificationCount", Whole(1)),
            ("binaryArchives", Copied),
            ("objectLinkedFunctions", Copied),
            ("meshLinkedFunctions", Copied),
            ("fragmentLinkedFunctions", Copied),
            ("supportIndirectCommandBuffers", Flag(false)),
            ("shaderValidation", Whole(0)),
            ("requiredThreadsPerObjectThreadgroup", Whole(0)),
            ("requiredThreadsPerMeshThreadgroup", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTLTensorAuxiliaryPlaneDescriptor",
        properties: &[("dataType", Whole(0)), ("blockFactors", Copied)],
        ..BARE
    },
];

/// Registers resource view pools, texture views, shared texture handles, architecture, and extra descriptors.
pub(super) fn register() {
    describe(EXTRA_DESCRIPTORS);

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

    let tile_color_array = define_metal_class("MTLTileRenderPipelineColorAttachmentDescriptorArray", "NSObject", &[]);
    methods(
        tile_color_array,
        &[
            ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );

    methods(
        runtime::class_named("MTLTileRenderPipelineDescriptor"),
        &[
            ("colorAttachments", tile_color_attachments as usize),
            ("tileBuffers", tile_buffers as usize),
            ("reset", noop as usize),
        ],
    );
    methods(
        runtime::class_named("MTLMeshRenderPipelineDescriptor"),
        &[
            ("colorAttachments", mesh_color_attachments as usize),
            ("objectBuffers", object_buffers as usize),
            ("meshBuffers", mesh_buffers as usize),
            ("fragmentBuffers", fragment_buffers as usize),
            ("reset", noop as usize),
        ],
    );
    methods(
        runtime::class_named("MTL4RenderPipelineBinaryFunctionsDescriptor"),
        &[("reset", noop as usize)],
    );

    let architecture = define_metal_class("MTLArchitecture", "NSObject", &["NSCopying"]);
    methods(
        architecture,
        &[("name", arch_name as usize), ("copyWithZone:", copy_retain as usize)],
    );

    let shared_handle = define_metal_class("MTLSharedTextureHandle", "NSObject", &["NSSecureCoding"]);
    methods(
        shared_handle,
        &[("device", prop_device as usize), ("label", prop_label as usize)],
    );

    let view_descriptor = define_metal_class("MTLTextureViewDescriptor", "NSObject", &["NSCopying"]);
    methods(
        view_descriptor,
        &[
            ("pixelFormat", tvd_pixel_format as usize),
            ("setPixelFormat:", tvd_set_pixel_format as usize),
            ("textureType", tvd_texture_type as usize),
            ("setTextureType:", tvd_set_texture_type as usize),
            ("levelRange", tvd_level_range as usize),
            ("setLevelRange:", tvd_set_level_range as usize),
            ("sliceRange", tvd_slice_range as usize),
            ("setSliceRange:", tvd_set_slice_range as usize),
            ("swizzle", tvd_swizzle as usize),
            ("setSwizzle:", tvd_set_swizzle as usize),
            ("minLOD", tvd_min_lod as usize),
            ("setMinLOD:", tvd_set_min_lod as usize),
        ],
    );
    allow_copies(&["MTLTextureViewDescriptor"]);

    let pool = define_metal_class(
        "MTLTextureViewPool",
        "NSObject",
        &["MTLTextureViewPool", "MTLResourceViewPool"],
    );
    methods(
        pool,
        &[
            ("baseResourceID", pool_base_id as usize),
            ("resourceViewCount", pool_count as usize),
            ("device", prop_device as usize),
            ("label", prop_label as usize),
            (
                "copyResourceViewsFromPool:sourceRange:destinationIndex:",
                pool_copy_views as usize,
            ),
            ("setTextureView:atIndex:", pool_set_texture as usize),
            ("setTextureView:descriptor:atIndex:", pool_set_texture_desc as usize),
            (
                "setTextureViewFromBuffer:descriptor:offset:bytesPerRow:atIndex:",
                pool_set_from_buffer as usize,
            ),
        ],
    );

    let attachment_map = define_metal_class("MTLLogicalToPhysicalColorAttachmentMap", "NSObject", &["NSCopying"]);
    methods(
        attachment_map,
        &[
            ("setPhysicalIndex:forLogicalIndex:", map_set_physical as usize),
            ("getPhysicalIndexForLogicalIndex:", map_get_physical as usize),
            ("reset", map_reset as usize),
            ("copyWithZone:", map_copy as usize),
        ],
    );

    let plane_map = define_metal_class("MTLTensorAuxiliaryPlaneDescriptorMap", "NSObject", &["NSCopying"]);
    methods(
        plane_map,
        &[
            ("descriptorForPlane:", plane_get_descriptor as usize),
            ("setDescriptor:forPlane:", plane_set_descriptor as usize),
            ("reset", plane_reset as usize),
            ("copyWithZone:", copy_retain as usize),
        ],
    );

    let buffer_attachments = define_metal_class("MTLTensorBufferAttachments", "NSObject", &["NSCopying"]);
    methods(
        buffer_attachments,
        &[
            ("bufferForPlane:", plane_get_descriptor as usize),
            ("offsetForPlane:", plane_get_offset as usize),
            ("setBuffer:offset:forPlane:", plane_set_buffer as usize),
            ("reset", plane_reset as usize),
            ("copyWithZone:", copy_retain as usize),
        ],
    );

    // Wire device, texture, and resource state encoder additions.
    methods(
        runtime::class_named("MTLDevice"),
        &[
            ("architecture", device_architecture as usize),
            ("newTextureViewPoolWithDescriptor:error:", device_new_view_pool as usize),
            ("newSharedTextureWithHandle:", device_new_shared_texture as usize),
        ],
    );
    methods(
        runtime::class_named("MTLTexture"),
        &[
            (
                "newTextureViewWithDescriptor:",
                texture_new_view_with_descriptor as usize,
            ),
            ("newSharedTextureHandle", texture_new_shared_handle as usize),
        ],
    );
    methods(
        runtime::class_named("MTLResourceStateCommandEncoder"),
        &[
            (
                "updateTextureMapping:mode:indirectBuffer:indirectBufferOffset:",
                ignore_four as usize,
            ),
            ("device", prop_device as usize),
            ("label", prop_label as usize),
            ("setLabel:", prop_set_label as usize),
        ],
    );

    runtime::on_object_finished(|dead| {
        let removed_pool = VIEW_POOLS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&dead));
        if let Some(state) = removed_pool {
            for view in state.views {
                if view != 0 {
                    counted::release(view);
                }
            }
        }
        ATTACHMENT_MAPS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&dead));
        let removed_planes = PLANE_MAPS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()
            .and_then(|map| map.remove(&dead));
        if let Some(state) = removed_planes {
            for object in state.planes.into_values() {
                if object != 0 {
                    counted::release(object);
                }
            }
        }
    });
}

// ----- Architecture, shared handles, texture view descriptors -----

define_usize_property!(tvd_pixel_format, tvd_set_pixel_format, "pixelFormat", 0);
define_usize_property!(tvd_texture_type, tvd_set_texture_type, "textureType", 2);

extern "C" fn prop_device(this: Id, _: Sel) -> Id {
    property_get(this, "device").unwrap_or(0) as Id
}

define_property!(prop_label, prop_set_label, "label", copy, 0);
