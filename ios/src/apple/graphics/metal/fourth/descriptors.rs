//! Metal 4's descriptors, written down as tables.
//!
//! Used by `super::register`. Uses `shared::described`, `super::super::descriptor_parts` (the list of
//! color attachments) and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, the color attachment list, and `register`.

use super::super::descriptor_parts::{
    allow_copies, array_object_at_indexed_subscript, array_set_object_at_indexed_subscript, ensure_child_array,
};
use crate::apple::shared::described::Answer::Make;
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const ATTACHMENTS: usize = 8;

const CLASSES: &[Described] = &[
    Described {
        name: "MTL4CommandQueueDescriptor",
        properties: &[("label", Copied), ("feedbackQueue", Strong)],
        ..BARE
    },
    Described {
        name: "MTL4CommandAllocatorDescriptor",
        properties: &[("label", Copied)],
        ..BARE
    },
    Described {
        name: "MTL4CommandBufferOptions",
        properties: &[("logState", Strong)],
        ..BARE
    },
    Described {
        name: "MTL4ArgumentTableDescriptor",
        properties: &[
            ("maxBufferBindCount", Whole(0)),
            ("maxTextureBindCount", Whole(0)),
            ("maxSamplerStateBindCount", Whole(0)),
            ("initializeBindings", Flag(false)),
            ("supportAttributeStrides", Flag(false)),
            ("label", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MTL4CompilerDescriptor",
        properties: &[("label", Copied), ("pipelineDataSetSerializer", Strong)],
        ..BARE
    },
    Described {
        name: "MTL4CompilerTaskOptions",
        properties: &[("lookupArchives", Copied)],
        ..BARE
    },
    Described {
        name: "MTL4LibraryDescriptor",
        properties: &[
            ("source", Copied),
            ("options", Copied),
            ("name", Copied),
            ("type", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4FunctionDescriptor",
        ..BARE
    },
    Described {
        name: "MTL4LibraryFunctionDescriptor",
        parent: "MTL4FunctionDescriptor",
        properties: &[("name", Copied), ("library", Strong)],
        ..BARE
    },
    Described {
        name: "MTL4SpecializedFunctionDescriptor",
        parent: "MTL4FunctionDescriptor",
        properties: &[
            ("functionDescriptor", Copied),
            ("specializedName", Copied),
            ("constantValues", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MTL4StitchedFunctionDescriptor",
        parent: "MTL4FunctionDescriptor",
        properties: &[("functionGraph", Copied), ("functionDescriptors", Copied)],
        ..BARE
    },
    Described {
        name: "MTL4PipelineOptions",
        properties: &[("shaderValidation", Whole(0)), ("shaderReflection", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTL4PipelineDescriptor",
        properties: &[("label", Copied), ("options", Strong)],
        ..BARE
    },
    Described {
        name: "MTL4RenderPipelineDescriptor",
        parent: "MTL4PipelineDescriptor",
        properties: &[
            ("vertexFunctionDescriptor", Copied),
            ("fragmentFunctionDescriptor", Copied),
            ("vertexDescriptor", Copied),
            ("rasterSampleCount", Whole(1)),
            ("alphaToCoverageState", Whole(0)),
            ("alphaToOneState", Whole(0)),
            ("rasterizationEnabled", Flag(true)),
            ("maxVertexAmplificationCount", Whole(1)),
            ("inputPrimitiveTopology", Whole(0)),
            ("vertexStaticLinkingDescriptor", Copied),
            ("fragmentStaticLinkingDescriptor", Copied),
            ("supportVertexBinaryLinking", Flag(false)),
            ("supportFragmentBinaryLinking", Flag(false)),
            ("colorAttachmentMappingState", Whole(0)),
            ("supportIndirectCommandBuffers", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4ComputePipelineDescriptor",
        parent: "MTL4PipelineDescriptor",
        properties: &[
            ("computeFunctionDescriptor", Copied),
            ("threadGroupSizeIsMultipleOfThreadExecutionWidth", Flag(false)),
            ("maxTotalThreadsPerThreadgroup", Whole(0)),
            ("requiredThreadsPerThreadgroup", Whole(0)),
            ("supportBinaryLinking", Flag(false)),
            ("staticLinkingDescriptor", Copied),
            ("supportIndirectCommandBuffers", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4MeshRenderPipelineDescriptor",
        parent: "MTL4PipelineDescriptor",
        properties: &[
            ("objectFunctionDescriptor", Copied),
            ("meshFunctionDescriptor", Copied),
            ("fragmentFunctionDescriptor", Copied),
            ("rasterSampleCount", Whole(1)),
            ("payloadMemoryLength", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4TileRenderPipelineDescriptor",
        parent: "MTL4PipelineDescriptor",
        properties: &[("tileFunctionDescriptor", Copied), ("rasterSampleCount", Whole(1))],
        ..BARE
    },
    Described {
        name: "MTL4MachineLearningPipelineDescriptor",
        parent: "MTL4PipelineDescriptor",
        properties: &[("machineLearningFunctionDescriptor", Copied)],
        ..BARE
    },
    Described {
        name: "MTL4RenderPipelineColorAttachmentDescriptor",
        properties: &[
            ("pixelFormat", Whole(0)),
            ("blendingState", Whole(0)),
            ("sourceRGBBlendFactor", Whole(1)),
            ("destinationRGBBlendFactor", Whole(0)),
            ("rgbBlendOperation", Whole(0)),
            ("sourceAlphaBlendFactor", Whole(1)),
            ("destinationAlphaBlendFactor", Whole(0)),
            ("alphaBlendOperation", Whole(0)),
            ("writeMask", Whole(15)),
        ],
        ..BARE
    },
    Described {
        name: "MTL4BinaryFunctionDescriptor",
        properties: &[("name", Copied), ("functionDescriptor", Copied), ("options", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTL4CounterHeapDescriptor",
        properties: &[("type", Whole(0)), ("count", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTL4PipelineStageDynamicLinkingDescriptor",
        properties: &[
            ("maxCallStackDepth", Whole(1)),
            ("binaryLinkedFunctions", Copied),
            ("preloadedLibraries", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MTL4StaticLinkingDescriptor",
        properties: &[
            ("functionDescriptors", Copied),
            ("privateFunctionDescriptors", Copied),
            ("groups", Copied),
        ],
        of_class: &[("staticLinkingDescriptor", Make(&[]))],
        ..BARE
    },
];

extern "C" fn color_attachments(this: Id, _: Sel) -> Id {
    ensure_child_array(
        this,
        "colorAttachments",
        "MTL4RenderPipelineColorAttachmentDescriptorArray",
        "MTL4RenderPipelineColorAttachmentDescriptor",
        ATTACHMENTS,
    )
}

pub(super) fn register() {
    describe(CLASSES);
    methods(
        define_class("MTL4RenderPipelineColorAttachmentDescriptorArray", "NSObject", 8),
        &[
            ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
            (
                "setObject:atIndexedSubscript:",
                array_set_object_at_indexed_subscript as usize,
            ),
        ],
    );
    for class in ["MTL4RenderPipelineDescriptor", "MTL4MeshRenderPipelineDescriptor"] {
        methods(
            runtime::class_named(class),
            &[("colorAttachments", color_attachments as usize)],
        );
    }
    allow_copies(&[
        "MTL4CompilerTaskOptions",
        "MTL4LibraryDescriptor",
        "MTL4LibraryFunctionDescriptor",
        "MTL4SpecializedFunctionDescriptor",
        "MTL4StitchedFunctionDescriptor",
        "MTL4RenderPipelineDescriptor",
        "MTL4ComputePipelineDescriptor",
        "MTL4MeshRenderPipelineDescriptor",
        "MTL4TileRenderPipelineDescriptor",
        "MTL4MachineLearningPipelineDescriptor",
        "MTL4RenderPipelineColorAttachmentDescriptor",
        "MTL4BinaryFunctionDescriptor",
        "MTL4PipelineStageDynamicLinkingDescriptor",
        "MTL4StaticLinkingDescriptor",
    ]);
}
