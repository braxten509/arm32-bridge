//! A kernel's stage input: the pipeline descriptor's layout and the encoder's stage-in region.
//!
//! Used by `pipelines` and `newer::linking` when a compute pipeline is made, by `compute_encoder`
//! for the region calls, and by both drawing sides for the region they bind. Uses `gles_state`'s
//! table of vertex formats and `metal_shaders`, which turns the stage input into buffer reads.
//!
//! Main parts, in order: reading the descriptor, making the kernel with it, what a dispatch binds,
//! then the region calls.

use std::collections::HashMap;
use std::sync::Arc;

use super::backend::{BoundBuffer, ComputeAction};
use super::buffers::buffer_info;
use super::compute_encoder::{note_sync_buffer, push_action};
use super::gles_state::decode_vertex_format;
use super::{vulkan_origins, MetalRegion};
use crate::apple::graphics::metal_shaders::{
    ConstantValues, ShaderLibrary, StageAttribute, StageBuffer, StageInLayout, StageInUse, TranslatedFunction,
};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

const ATTRIBUTES: usize = 31;
/// `MTLVertexFormatUChar4Normalized_BGRA`.
const BLUE_FIRST_FORMAT: usize = 42;
const INDEX_TYPE_UINT16: usize = 0;
/// `MTLStageInRegionIndirectArguments`: the origin's three words, then the size's.
const REGION_BYTES: usize = 24;
/// What an empty slot is given in place of a buffer; the kernel reads only its first word.
const STAND_IN_BYTES: usize = 16;

fn read(object: Id, name: &str) -> usize {
    runtime::send(object, name, &[])
}

fn narrow(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// What a `MTLComputePipelineDescriptor`'s `stageInputDescriptor` says, or `None` without one.
///
/// One that describes no attribute counts as none, as Metal counts it.
pub(super) fn layout_of(descriptor: Id) -> Option<Arc<StageInLayout>> {
    if descriptor == 0 {
        return None;
    }
    let stage_input = property_get(descriptor, "stageInputDescriptor").unwrap_or(0) as Id;
    if stage_input == 0 {
        return None;
    }
    let element = |list: Id, place: usize| runtime::send(list, "objectAtIndexedSubscript:", &[place]);
    let attributes = runtime::send(stage_input, "attributes", &[]);
    let layouts = runtime::send(stage_input, "layouts", &[]);
    let mut layout = StageInLayout {
        index_bytes: if read(stage_input, "indexType") == INDEX_TYPE_UINT16 {
            2
        } else {
            4
        },
        index_buffer: narrow(read(stage_input, "indexBufferIndex")),
        ..StageInLayout::default()
    };
    for location in 0..ATTRIBUTES {
        let item = element(attributes, location);
        let format = read(item, "format");
        if format == 0 {
            continue;
        }
        let (components, kind, normalized, _) = decode_vertex_format(format);
        layout.attributes.push(StageAttribute {
            location: location as u32,
            components: components as u32,
            element: kind,
            normalized,
            blue_first: format == BLUE_FIRST_FORMAT,
            offset: narrow(read(item, "offset")),
            buffer: narrow(read(item, "bufferIndex")),
        });
    }
    let mut buffers: Vec<u32> = layout.attributes.iter().map(|attribute| attribute.buffer).collect();
    buffers.sort_unstable();
    buffers.dedup();
    for buffer in buffers.into_iter().filter(|&buffer| (buffer as usize) < ATTRIBUTES) {
        let item = element(layouts, buffer as usize);
        layout.buffers.push(StageBuffer {
            buffer,
            stride: narrow(read(item, "stride")),
            step_function: narrow(read(item, "stepFunction")),
            step_rate: narrow(read(item, "stepRate")),
        });
    }
    (!layout.attributes.is_empty()).then(|| Arc::new(layout))
}

/// The kernel as this pipeline runs it: one that reads stage-input attributes is made again with the
/// pipeline's layout.
pub(super) fn with_layout(
    translated: TranslatedFunction,
    library: Option<&Arc<ShaderLibrary>>,
    constants: &ConstantValues,
    layout: Option<&Arc<StageInLayout>>,
) -> Result<TranslatedFunction, String> {
    let Some(used) = translated.stage_in.as_ref().filter(|used| !used.attributes.is_empty()) else {
        return Ok(translated);
    };
    let layout = layout.ok_or("Function requires stage_in attributes but no descriptor was set.")?;
    if let Some(left_out) = used.attributes.iter().find(|&&at| layout.attribute(at).is_none()) {
        return Err(format!(
            "Vertex attribute {left_out} is not defined in the vertex descriptor."
        ));
    }
    let library = library.ok_or("the function's library is gone")?;
    let made = library.with_stage_input(&translated, constants, layout)?;
    vulkan_origins::remember(&made, library, constants);
    Ok(made)
}

/// The region of an encoder that has set none: origin and size of zero.
pub(super) fn unset_region() -> BoundBuffer {
    BoundBuffer::InlineBytes(vec![0; REGION_BYTES])
}

/// The six words of a region.
pub(super) fn region_of(region: MetalRegion) -> BoundBuffer {
    let sides = [
        region.origin.x,
        region.origin.y,
        region.origin.z,
        region.size.width,
        region.size.height,
        region.size.depth,
    ];
    BoundBuffer::InlineBytes(sides.iter().flat_map(|&side| narrow(side).to_le_bytes()).collect())
}

/// The bytes of a buffer from where it is bound to its end.
fn length_of(bound: &BoundBuffer) -> u64 {
    match bound {
        BoundBuffer::DeviceBuffer {
            offset, total_length, ..
        } => total_length.saturating_sub(*offset) as u64,
        BoundBuffer::InlineBytes(bytes) => bytes.len() as u64,
    }
}

/// What a dispatch of a kernel with a stage input binds over what the encoder has set, by slot.
///
/// The region, how far each buffer may be read, and zeros for a buffer with nothing left.
pub(super) fn bound_for(
    used: &StageInUse,
    region: Option<&BoundBuffer>,
    buffers: &HashMap<usize, BoundBuffer>,
) -> Vec<(usize, BoundBuffer)> {
    let mut given = Vec::new();
    if let Some(slot) = used.region_slot {
        given.push((slot as usize, region.cloned().unwrap_or_else(unset_region)));
    }
    let (Some(slot), Some(layout)) = (used.limits_slot, used.layout.as_ref()) else {
        return given;
    };
    let remaining = |slot: u32| buffers.get(&(slot as usize)).map_or(0, length_of);
    let mut read = Vec::new();
    let mut indexed = false;
    let mut limits: Vec<u32> = Vec::with_capacity(used.attributes.len() + 1);
    for &location in &used.attributes {
        let found = layout.attribute(location);
        limits.push(found.map_or(0, |(_, buffer)| layout.readable(location, remaining(buffer.buffer))));
        if let Some((_, buffer)) = found {
            read.push(buffer.buffer);
            indexed |= buffer.indexed();
        }
    }
    let index_bytes = u64::from(layout.index_bytes.max(1));
    let indices = match indexed {
        true => remaining(layout.index_buffer) / index_bytes,
        false => 0,
    };
    limits.push(narrow(usize::try_from(indices).unwrap_or(usize::MAX)));
    if indexed {
        read.push(layout.index_buffer);
    }
    let bytes = limits.iter().flat_map(|limit| limit.to_le_bytes()).collect();
    given.push((slot as usize, BoundBuffer::InlineBytes(bytes)));
    read.sort_unstable();
    read.dedup();
    for slot in read.into_iter().filter(|&slot| remaining(slot) == 0) {
        let zeros = BoundBuffer::InlineBytes(vec![0; STAND_IN_BYTES]);
        given.push((slot as usize, zeros));
    }
    given
}

/// Adds the region calls to the compute encoder's class.
pub(super) fn register_region_calls(compute: runtime::Class) {
    methods(
        compute,
        &[
            ("setStageInRegion:", set_region as usize),
            (
                "setStageInRegionWithIndirectBuffer:indirectBufferOffset:",
                set_region_from_buffer as usize,
            ),
        ],
    );
}

extern "C" fn set_region(this: Id, _: Sel, region: MetalRegion) {
    push_action(this, ComputeAction::SetStageInRegion(region_of(region)));
}

/// The region is read from the buffer when the dispatch runs, so a kernel may have written it.
extern "C" fn set_region_from_buffer(this: Id, _: Sel, buffer: Id, offset: usize) {
    let Some((handle, total_length)) = buffer_info(buffer) else {
        return;
    };
    // Six whole words have to lie in the buffer; Metal's check stops the program otherwise.
    let end = offset.checked_add(REGION_BYTES);
    if !offset.is_multiple_of(4) || end.is_none_or(|end| end > total_length) {
        return;
    }
    note_sync_buffer(this, buffer);
    let bound = BoundBuffer::DeviceBuffer {
        handle,
        offset,
        total_length,
    };
    push_action(this, ComputeAction::SetStageInRegion(bound));
}
