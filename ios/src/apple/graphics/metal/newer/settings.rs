//! Metal's descriptors that only hold settings, written down as tables, with their numbered lists.
//!
//! Used by `super::register`. Uses `shared::described`, `super::super::descriptor_parts` (numbered lists
//! and copies) and `apple_objects::runtime`.
//!
//! Main parts, in order: the classes, the sample buffer attachment classes, the lists those hold, and
//! `register`.

use super::super::descriptor_parts::{
    allow_copies, array_object_at_indexed_subscript, array_set_object_at_indexed_subscript, ensure_child_array,
};
use crate::apple::shared::described::Answer::{Fill, Make};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Places for sample buffers, vertex attributes or buffer layouts in one descriptor.
const MOST_SAMPLE_ATTACHMENTS: usize = 4;
const MOST_ATTRIBUTES: usize = 31;
/// `MTLCounterDontSample`.
pub(super) const DONT_SAMPLE: isize = -1;

const ENCODER_ATTACHMENT: &[(&str, Kind)] = &[
    ("sampleBuffer", Strong),
    ("startOfEncoderSampleIndex", Whole(DONT_SAMPLE)),
    ("endOfEncoderSampleIndex", Whole(DONT_SAMPLE)),
];

const CLASSES: &[Described] = &[
    Described {
        name: "MTLCommandBufferDescriptor",
        properties: &[
            ("retainedReferences", Flag(true)),
            ("errorOptions", Whole(0)),
            ("logState", Strong),
        ],
        ..BARE
    },
    Described {
        name: "MTLComputePassDescriptor",
        properties: &[("dispatchType", Whole(0))],
        of_class: &[("computePassDescriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLBlitPassDescriptor",
        of_class: &[("blitPassDescriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLResourceStatePassDescriptor",
        of_class: &[("resourceStatePassDescriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLComputePassSampleBufferAttachmentDescriptor",
        properties: ENCODER_ATTACHMENT,
        ..BARE
    },
    Described {
        name: "MTLBlitPassSampleBufferAttachmentDescriptor",
        properties: ENCODER_ATTACHMENT,
        ..BARE
    },
    Described {
        name: "MTLResourceStatePassSampleBufferAttachmentDescriptor",
        properties: ENCODER_ATTACHMENT,
        ..BARE
    },
    Described {
        name: "MTLAccelerationStructurePassSampleBufferAttachmentDescriptor",
        properties: ENCODER_ATTACHMENT,
        ..BARE
    },
    Described {
        name: "MTLRenderPassSampleBufferAttachmentDescriptor",
        properties: &[
            ("sampleBuffer", Strong),
            ("startOfVertexSampleIndex", Whole(DONT_SAMPLE)),
            ("endOfVertexSampleIndex", Whole(DONT_SAMPLE)),
            ("startOfFragmentSampleIndex", Whole(DONT_SAMPLE)),
            ("endOfFragmentSampleIndex", Whole(DONT_SAMPLE)),
        ],
        ..BARE
    },
    Described {
        name: "MTLCounterSampleBufferDescriptor",
        properties: &[
            ("counterSet", Strong),
            ("label", Copied),
            ("storageMode", Whole(0)),
            ("sampleCount", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "MTLCaptureDescriptor",
        properties: &[
            ("captureObject", Strong),
            ("destination", Whole(1)),
            ("outputURL", Copied),
        ],
        ..BARE
    },
    Described {
        name: "MTLAttributeDescriptor",
        properties: &[("format", Whole(0)), ("offset", Whole(0)), ("bufferIndex", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLBufferLayoutDescriptor",
        properties: &[("stride", Whole(0)), ("stepFunction", Whole(1)), ("stepRate", Whole(1))],
        ..BARE
    },
    Described {
        name: "MTLStageInputOutputDescriptor",
        properties: &[("indexType", Whole(0)), ("indexBufferIndex", Whole(0))],
        of_class: &[("stageInputOutputDescriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLLogStateDescriptor",
        properties: &[("level", Whole(0)), ("bufferSize", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLResidencySetDescriptor",
        properties: &[("label", Copied), ("initialCapacity", Whole(0))],
        ..BARE
    },
    Described {
        name: "MTLVisibleFunctionTableDescriptor",
        properties: &[("functionCount", Whole(0))],
        of_class: &[("visibleFunctionTableDescriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLIntersectionFunctionTableDescriptor",
        properties: &[("functionCount", Whole(0))],
        of_class: &[("intersectionFunctionTableDescriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLLinkedFunctions",
        properties: &[
            ("functions", Copied),
            ("binaryFunctions", Copied),
            ("groups", Copied),
            ("privateFunctions", Copied),
        ],
        of_class: &[("linkedFunctions", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLFunctionDescriptor",
        properties: &[
            ("name", Copied),
            ("specializedName", Copied),
            ("constantValues", Copied),
            ("options", Whole(0)),
            ("binaryArchives", Copied),
        ],
        of_class: &[("functionDescriptor", Make(&[]))],
        ..BARE
    },
    Described {
        name: "MTLIntersectionFunctionDescriptor",
        parent: "MTLFunctionDescriptor",
        ..BARE
    },
    Described {
        name: "MTLBinaryArchiveDescriptor",
        properties: &[("url", Copied)],
        ..BARE
    },
    Described {
        name: "MTLIOCommandQueueDescriptor",
        properties: &[
            ("maxCommandBufferCount", Whole(64)),
            ("priority", Whole(1)),
            ("type", Whole(0)),
            ("maxCommandsInFlight", Whole(0)),
            ("scratchBufferAllocator", Strong),
        ],
        ..BARE
    },
    Described {
        name: "MTLFunctionStitchingAttributeAlwaysInline",
        ..BARE
    },
    Described {
        name: "MTLFunctionStitchingInputNode",
        properties: &[("argumentIndex", Whole(0))],
        of_object: &[("initWithArgumentIndex:", Fill(&["argumentIndex"]))],
        ..BARE
    },
    Described {
        name: "MTLFunctionStitchingFunctionNode",
        properties: &[("name", Copied), ("arguments", Copied), ("controlDependencies", Copied)],
        of_object: &[(
            "initWithName:arguments:controlDependencies:",
            Fill(&["name", "arguments", "controlDependencies"]),
        )],
        ..BARE
    },
    Described {
        name: "MTLFunctionStitchingGraph",
        properties: &[
            ("functionName", Copied),
            ("nodes", Copied),
            ("outputNode", Strong),
            ("attributes", Copied),
        ],
        of_object: &[(
            "initWithFunctionName:nodes:outputNode:attributes:",
            Fill(&["functionName", "nodes", "outputNode", "attributes"]),
        )],
        ..BARE
    },
    Described {
        name: "MTLStitchedLibraryDescriptor",
        properties: &[
            ("functionGraphs", Copied),
            ("functions", Copied),
            ("binaryArchives", Copied),
            ("options", Whole(0)),
        ],
        ..BARE
    },
];

/// A numbered list class and the class of what it holds.
const LISTS: [(&str, &str); 7] = [
    (
        "MTLComputePassSampleBufferAttachmentDescriptorArray",
        "MTLComputePassSampleBufferAttachmentDescriptor",
    ),
    (
        "MTLBlitPassSampleBufferAttachmentDescriptorArray",
        "MTLBlitPassSampleBufferAttachmentDescriptor",
    ),
    (
        "MTLResourceStatePassSampleBufferAttachmentDescriptorArray",
        "MTLResourceStatePassSampleBufferAttachmentDescriptor",
    ),
    (
        "MTLAccelerationStructurePassSampleBufferAttachmentDescriptorArray",
        "MTLAccelerationStructurePassSampleBufferAttachmentDescriptor",
    ),
    (
        "MTLRenderPassSampleBufferAttachmentDescriptorArray",
        "MTLRenderPassSampleBufferAttachmentDescriptor",
    ),
    ("MTLAttributeDescriptorArray", "MTLAttributeDescriptor"),
    ("MTLBufferLayoutDescriptorArray", "MTLBufferLayoutDescriptor"),
];

fn list(this: Id, key: &'static str, place: usize, capacity: usize) -> Id {
    ensure_child_array(this, key, LISTS[place].0, LISTS[place].1, capacity)
}

extern "C" fn compute_attachments(this: Id, _: Sel) -> Id {
    list(this, "sampleBufferAttachments", 0, MOST_SAMPLE_ATTACHMENTS)
}

extern "C" fn blit_attachments(this: Id, _: Sel) -> Id {
    list(this, "sampleBufferAttachments", 1, MOST_SAMPLE_ATTACHMENTS)
}

extern "C" fn state_attachments(this: Id, _: Sel) -> Id {
    list(this, "sampleBufferAttachments", 2, MOST_SAMPLE_ATTACHMENTS)
}

extern "C" fn render_attachments(this: Id, _: Sel) -> Id {
    list(this, "sampleBufferAttachments", 4, MOST_SAMPLE_ATTACHMENTS)
}

extern "C" fn attributes(this: Id, _: Sel) -> Id {
    list(this, "attributes", 5, MOST_ATTRIBUTES)
}

extern "C" fn layouts(this: Id, _: Sel) -> Id {
    list(this, "layouts", 6, MOST_ATTRIBUTES)
}

/// `-[MTLStageInputOutputDescriptor reset]`: every setting goes back to what it started as.
extern "C" fn reset_stage_input(this: Id, _: Sel) {
    for key in ["indexType", "indexBufferIndex"] {
        property_set(this, key, 0);
    }
    for key in ["attributes", "layouts"] {
        crate::apple::shared::properties::property_set_object(this, key, 0);
    }
}

pub(super) fn register() {
    describe(CLASSES);
    for (name, _) in LISTS {
        methods(
            define_class(name, "NSObject", 8),
            &[
                ("objectAtIndexedSubscript:", array_object_at_indexed_subscript as usize),
                (
                    "setObject:atIndexedSubscript:",
                    array_set_object_at_indexed_subscript as usize,
                ),
            ],
        );
    }
    for (class, function) in [
        ("MTLComputePassDescriptor", compute_attachments as usize),
        ("MTLBlitPassDescriptor", blit_attachments as usize),
        ("MTLResourceStatePassDescriptor", state_attachments as usize),
        ("MTLRenderPassDescriptor", render_attachments as usize),
    ] {
        methods(runtime::class_named(class), &[("sampleBufferAttachments", function)]);
    }
    methods(
        runtime::class_named("MTLStageInputOutputDescriptor"),
        &[
            ("attributes", attributes as usize),
            ("layouts", layouts as usize),
            ("reset", reset_stage_input as usize),
        ],
    );
    allow_copies(&[
        "MTLComputePassDescriptor",
        "MTLBlitPassDescriptor",
        "MTLResourceStatePassDescriptor",
        "MTLStageInputOutputDescriptor",
        "MTLStitchedLibraryDescriptor",
        "MTLFunctionStitchingGraph",
        "MTLFunctionStitchingFunctionNode",
        "MTLFunctionStitchingInputNode",
    ]);
}
