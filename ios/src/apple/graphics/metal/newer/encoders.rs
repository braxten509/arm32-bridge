//! Command buffers and encoders made from descriptors, and the encoder of sparse texture mappings.
//!
//! Used by `super::register` and by the encoders when they end. Uses `super::counters`,
//! `super::super::commands`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `ended`, the queue's and the command buffer's makers, and the
//! resource state encoder.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::super::{alloc_tracked, commands, define_metal_class};
use super::counters;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::methods;
use crate::apple::shared::{counted, properties};
use crate::apple_objects::runtime::{self, Id, Sel};

/// The command buffer each resource state encoder records into.
static STATE_ENCODERS: Mutex<Option<HashMap<Id, Id>>> = Mutex::new(None);
/// Signposts put into encoders that have not ended yet.
static SIGNPOSTS: Mutex<Option<HashMap<Id, Vec<Id>>>> = Mutex::new(None);

fn state_encoders() -> MutexGuard<'static, Option<HashMap<Id, Id>>> {
    STATE_ENCODERS.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn register() {
    methods(
        runtime::class_named("MTLCommandQueue"),
        &[("commandBufferWithDescriptor:", command_buffer_with_descriptor as usize)],
    );
    methods(
        runtime::class_named("MTLCommandBuffer"),
        &[
            ("computeCommandEncoderWithDescriptor:", compute_encoder as usize),
            ("blitCommandEncoderWithDescriptor:", blit_encoder as usize),
            ("resourceStateCommandEncoder", state_encoder as usize),
            (
                "resourceStateCommandEncoderWithDescriptor:",
                state_encoder_with_descriptor as usize,
            ),
            ("GPUStartTime", start_time as usize),
            ("GPUEndTime", end_time as usize),
            ("kernelStartTime", start_time as usize),
            ("kernelEndTime", end_time as usize),
            ("logs", logs as usize),
            ("errorOptions", error_options as usize),
        ],
    );
    let state = define_metal_class(
        "MTLResourceStateCommandEncoder",
        "NSObject",
        &["MTLResourceStateCommandEncoder", "MTLCommandEncoder"],
    );
    methods(
        state,
        &[
            ("updateFence:", ignore_one as usize),
            ("waitForFence:", ignore_one as usize),
            ("insertDebugSignpost:", ignore_one as usize),
            ("pushDebugGroup:", ignore_one as usize),
            ("popDebugGroup", ignore as usize),
            ("updateTextureMapping:mode:region:mipLevel:slice:", ignore_mapping as usize),
            (
                "updateTextureMappings:mode:regions:mipLevels:slices:numRegions:",
                ignore_mapping as usize,
            ),
            (
                "moveTextureMappingsFromTexture:sourceSlice:sourceLevel:sourceOrigin:sourceSize:toTexture:destinationSlice:destinationLevel:destinationOrigin:",
                ignore_mapping as usize,
            ),
            ("endEncoding", end_state_encoding as usize),
        ],
    );
    for class in [
        "MTLRenderCommandEncoder",
        "MTLComputeCommandEncoder",
        "MTLBlitCommandEncoder",
    ] {
        methods(
            runtime::class_named(class),
            &[("insertDebugSignpost:", add_signpost as usize)],
        );
    }
    crate::apple::shared::described::describe(&[crate::apple::shared::described::Described {
        name: "MTLCommandBufferEncoderInfo",
        properties: &[
            ("label", crate::apple::shared::described::Kind::Copied),
            ("debugSignposts", crate::apple::shared::described::Kind::Copied),
            ("errorState", crate::apple::shared::described::Kind::Whole(0)),
        ],
        ..crate::apple::shared::described::BARE
    }]);
}

/// Keeps an ended encoder's label for the errors of its command buffer.
pub(in crate::apple::graphics::metal) fn ended(encoder: Id, command_buffer: Id) {
    let label = runtime::send(encoder, "label", &[]);
    let text = if label == 0 { String::new() } else { string::get(label) };
    commands::note_encoder(command_buffer, &text);
    let gone = SIGNPOSTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
        .and_then(|all| all.remove(&encoder));
    gone.into_iter().flatten().for_each(counted::release);
}

extern "C" fn add_signpost(this: Id, _: Sel, text: Id) {
    let mut all = SIGNPOSTS.lock().unwrap_or_else(PoisonError::into_inner);
    all.get_or_insert_with(HashMap::new)
        .entry(this)
        .or_default()
        .push(counted::retain(text));
}

extern "C" fn command_buffer_with_descriptor(this: Id, _: Sel, descriptor: Id) -> Id {
    let retained = properties::property_get(descriptor, "retainedReferences") != Some(0);
    let maker = if retained {
        "commandBuffer"
    } else {
        "commandBufferWithUnretainedReferences"
    };
    let buffer = runtime::send(this, maker, &[]);
    let options = properties::property_get(descriptor, "errorOptions").unwrap_or(0) as usize;
    commands::set_options(buffer, options);
    buffer
}

extern "C" fn compute_encoder(this: Id, _: Sel, descriptor: Id) -> Id {
    counters::note_pass_samples(
        this,
        descriptor,
        &[("startOfEncoderSampleIndex", false), ("endOfEncoderSampleIndex", true)],
    );
    runtime::send(this, "computeCommandEncoder", &[])
}

extern "C" fn blit_encoder(this: Id, _: Sel, descriptor: Id) -> Id {
    counters::note_pass_samples(
        this,
        descriptor,
        &[("startOfEncoderSampleIndex", false), ("endOfEncoderSampleIndex", true)],
    );
    runtime::send(this, "blitCommandEncoder", &[])
}

extern "C" fn state_encoder(this: Id, _: Sel) -> Id {
    let encoder = alloc_tracked("MTLResourceStateCommandEncoder");
    state_encoders().get_or_insert_with(HashMap::new).insert(encoder, this);
    counted::autorelease(encoder)
}

extern "C" fn state_encoder_with_descriptor(this: Id, selector: Sel, descriptor: Id) -> Id {
    counters::note_pass_samples(
        this,
        descriptor,
        &[("startOfEncoderSampleIndex", false), ("endOfEncoderSampleIndex", true)],
    );
    state_encoder(this, selector)
}

extern "C" fn end_state_encoding(this: Id, _: Sel) {
    if let Some(command_buffer) = state_encoders().as_mut().and_then(|all| all.remove(&this)) {
        ended(this, command_buffer);
    }
}

fn seconds(command_buffer: Id, end: bool) -> f64 {
    let (started, ended) = commands::times_of(command_buffer);
    (if end { ended } else { started }) as f64 / 1e9
}

extern "C" fn start_time(this: Id, _: Sel) -> f64 {
    seconds(this, false)
}

extern "C" fn end_time(this: Id, _: Sel) -> f64 {
    seconds(this, true)
}

/// Shaders here write no messages, so there is nothing to tell.
extern "C" fn logs(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn error_options(this: Id, _: Sel) -> usize {
    commands::error_options_of(this)
}

// Sparse textures here keep every tile mapped, so mapping changes leave the picture as it is.
extern "C" fn ignore_mapping(_: Id, _: Sel) {}

extern "C" fn ignore(_: Id, _: Sel) {}
extern "C" fn ignore_one(_: Id, _: Sel, _first: usize) {}
