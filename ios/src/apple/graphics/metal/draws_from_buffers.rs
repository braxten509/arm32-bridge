//! Draws and compute runs whose counts a Metal buffer holds, often one a shader filled just before.
//!
//! Used by `super::{render_encoder, compute_encoder}`, whose classes get the methods here, and by
//! `super::{gles_draw, gles_compute}`, which ask for the counts when the draw's turn comes.
//!
//! Uses `super::{backend, buffers, compute_encoder, constants, gles_backend, gles_blit,
//! render_encoder}`, `crate::apple::shared::object` and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: the methods, and `draw_with_counts` and `threads_from`, which read a buffer.
//!
//! OpenGL ES has such draws too, but without Metal's first instance, so the counts are read back.

use super::backend::{ComputeAction, RenderAction};
use super::buffers::buffer_info;
use super::constants::INDEX_TYPE_UINT16;
use super::gles_backend::GlesState;
use super::gles_blit::buffer_bytes;
use super::render_encoder::{note_sync_buffer, push_action};
use super::{compute_encoder, MetalSize};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{Class, Id, Sel};

const WORD: usize = 4;
/// How many numbers a buffer holds for a draw, one with an index list, and a compute run.
const DRAW_WORDS: usize = 4;
const INDEXED_WORDS: usize = 5;
const GROUP_WORDS: usize = 3;
const THREADS_WORDS: usize = 6;

/// The index list of a draw: its number type, buffer and the place it starts at.
#[derive(Clone, Copy, Debug)]
pub(super) struct IndexList {
    pub(super) index_type: usize,
    pub(super) handle: u64,
    pub(super) offset: usize,
}

/// A place in a buffer where counts are.
#[derive(Clone, Copy, Debug)]
pub(super) struct CountsPlace {
    pub(super) handle: u64,
    pub(super) offset: usize,
}

/// Gives `MTLRenderCommandEncoder` the draws.
pub(super) fn register_draws(encoder: Class) {
    methods(
        encoder,
        &[
            ("drawPrimitives:indirectBuffer:indirectBufferOffset:", draw as usize),
            (
                "drawIndexedPrimitives:indexType:indexBuffer:indexBufferOffset:indirectBuffer:indirectBufferOffset:",
                draw_indexed as usize,
            ),
        ],
    );
}

/// Gives `MTLComputeCommandEncoder` the compute run.
pub(super) fn register_runs(encoder: Class) {
    methods(
        encoder,
        &[(
            "dispatchThreadgroupsWithIndirectBuffer:indirectBufferOffset:threadsPerThreadgroup:",
            dispatch as usize,
        )],
    );
}

extern "C" fn draw(this: Id, _: Sel, primitive_type: usize, counts: Id, offset: usize) {
    let Some((handle, _)) = buffer_info(counts) else {
        return;
    };
    note_sync_buffer(this, counts);
    push_action(
        this,
        RenderAction::DrawFromBuffer {
            primitive_type,
            indices: None,
            counts: CountsPlace { handle, offset },
        },
    );
}

extern "C" fn draw_indexed(
    this: Id,
    _: Sel,
    primitive_type: usize,
    index_type: usize,
    index_buffer: Id,
    index_offset: usize,
    counts: Id,
    offset: usize,
) {
    let (Some((index_handle, _)), Some((handle, _))) = (buffer_info(index_buffer), buffer_info(counts)) else {
        return;
    };
    note_sync_buffer(this, index_buffer);
    note_sync_buffer(this, counts);
    push_action(
        this,
        RenderAction::DrawFromBuffer {
            primitive_type,
            indices: Some(IndexList {
                index_type,
                handle: index_handle,
                offset: index_offset,
            }),
            counts: CountsPlace { handle, offset },
        },
    );
}

extern "C" fn dispatch(this: Id, _: Sel, counts: Id, offset: usize, per_group: MetalSize) {
    let Some((handle, _)) = buffer_info(counts) else {
        return;
    };
    compute_encoder::note_sync_buffer(this, counts);
    compute_encoder::push_action(
        this,
        ComputeAction::DispatchFromBuffer {
            counts: CountsPlace { handle, offset },
            per_group,
        },
    );
}

/// The numbers at a place in a buffer, or `None` if it does not reach that far.
fn words<const COUNT: usize>(state: &GlesState, place: CountsPlace) -> Option<[u32; COUNT]> {
    let buffer = state.buffers.get(&place.handle)?;
    let length = COUNT * WORD;
    if place.offset.checked_add(length)? > buffer.length {
        return None;
    }
    let bytes = buffer_bytes(buffer.gl_name, place.offset, length);
    let word = |index: usize| {
        let at = index * WORD;
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    };
    Some(std::array::from_fn(word))
}

/// The plain draw that the numbers in a buffer describe.
pub(super) fn draw_with_counts(
    state: &GlesState,
    primitive_type: usize,
    indices: Option<IndexList>,
    counts: CountsPlace,
) -> Option<RenderAction> {
    let Some(indices) = indices else {
        let [vertex_count, instance_count, vertex_start, base_instance] =
            words::<DRAW_WORDS>(state, counts)?.map(|word| word as usize);
        return Some(RenderAction::DrawPrimitives {
            primitive_type,
            vertex_start,
            vertex_count,
            instance_count,
            base_instance,
        });
    };
    let [index_count, instance_count, first_index, base_vertex, base_instance] = words::<INDEXED_WORDS>(state, counts)?;
    let index_size = if indices.index_type == INDEX_TYPE_UINT16 {
        2
    } else {
        WORD
    };
    Some(RenderAction::DrawIndexedPrimitives {
        primitive_type,
        index_count: index_count as usize,
        index_type: indices.index_type,
        index_buffer_handle: indices.handle,
        index_buffer_offset: indices.offset.saturating_add(first_index as usize * index_size),
        instance_count: instance_count as usize,
        // The one number that may be less than zero.
        base_vertex: base_vertex as i32 as isize,
        base_instance: base_instance as usize,
    })
}

/// How many threads run when a buffer says how many groups of `per_group` there are.
pub(super) fn threads_from(state: &GlesState, counts: CountsPlace, per_group: MetalSize) -> Option<MetalSize> {
    let [across, down, deep] = words::<GROUP_WORDS>(state, counts)?.map(|word| word as usize);
    Some(MetalSize {
        width: across.saturating_mul(per_group.width),
        height: down.saturating_mul(per_group.height),
        depth: deep.saturating_mul(per_group.depth),
    })
}

/// Grid thread count and threadgroup size from `MTLDispatchThreadsIndirectArguments`.
pub(super) fn threads_and_group_from(state: &GlesState, counts: CountsPlace) -> Option<(MetalSize, MetalSize)> {
    let [grid_x, grid_y, grid_z, group_x, group_y, group_z] =
        words::<THREADS_WORDS>(state, counts)?.map(|word| word as usize);
    if group_x == 0 || group_y == 0 || group_z == 0 {
        return None;
    }
    Some((
        MetalSize {
            width: grid_x,
            height: grid_y,
            depth: grid_z,
        },
        MetalSize {
            width: group_x,
            height: group_y,
            depth: group_z,
        },
    ))
}
