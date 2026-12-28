//! Draws with counts in a buffer, for a chip whose own indirect draws cannot start at a later instance.
//!
//! Used by `super::vulkan_render`. Uses `super::{vulkan_frame, vulkan_draws}`.
//!
//! Metal's counts name a base instance. A chip without `drawIndirectFirstInstance` must be given 0
//! there, so the CPU waits for the chip to have written the counts, reads them, and makes the draw a
//! direct one, which may start at any instance. The pass is ended for the wait and started again.
//!
//! Main parts, in order: `counts` for plain and indexed draws, `patches`, and the wait that reads.

use super::backend_extras::PatchDraw;
use super::constants::INDEX_TYPE_UINT16;
use super::draws_from_buffers::{CountsPlace, IndexList};
use super::vulkan_backend::State;
use super::vulkan_draws::Draw;
use super::vulkan_frame::Encoder;

/// The direct draw the counts stand for, or `None` when there is nothing to draw.
pub(super) fn counts(
    state: &mut State,
    encoder: &mut Encoder,
    indices: Option<IndexList>,
    place: CountsPlace,
) -> Result<Option<Draw>, String> {
    let Some(list) = indices else {
        let found = read::<4>(state, encoder, place)?;
        return Ok(found.and_then(|[count, instances, first, base_instance]| {
            (count > 0 && instances > 0).then_some(Draw::Counted {
                first,
                count,
                instances,
                base_instance,
            })
        }));
    };
    let found = read::<5>(state, encoder, place)?;
    Ok(found.and_then(|[count, instances, start, base_vertex, base_instance]| {
        let size = if list.index_type == INDEX_TYPE_UINT16 { 2 } else { 4 };
        (count > 0 && instances > 0).then_some(Draw::Indexed {
            count: count as usize,
            index_type: list.index_type,
            buffer: list.handle,
            offset: list.offset.saturating_add((start as usize).saturating_mul(size)),
            instances,
            base_vertex: base_vertex as i32,
            base_instance,
        })
    }))
}

/// The same patch draw with its counts in place of the buffer that held them.
pub(super) fn patches(
    state: &mut State,
    encoder: &mut Encoder,
    patch: &PatchDraw,
) -> Result<Option<PatchDraw>, String> {
    let Some(place) = patch.counts else {
        return Ok(Some(*patch));
    };
    let found = read::<4>(state, encoder, place)?;
    Ok(found.map(|[patches, instances, first_patch, base_instance]| PatchDraw {
        patches,
        instances,
        first_patch,
        base_instance,
        counts: None,
        ..*patch
    }))
}

/// The numbers at a place in a buffer once all drawn and computed before has run, or `None` when the
/// buffer does not reach that far.
fn read<const COUNT: usize>(
    state: &mut State,
    encoder: &mut Encoder,
    place: CountsPlace,
) -> Result<Option<[u32; COUNT]>, String> {
    let fits = state.buffers.get(&place.handle).is_some_and(|found| {
        let end = (place.offset as u64).saturating_add(COUNT as u64 * 4);
        place.offset.is_multiple_of(4) && end <= found.length
    });
    if !fits {
        return Ok(None);
    }
    encoder.pause(state);
    let mut bytes = vec![0; COUNT * 4];
    let read = state.read_buffer(place.handle, place.offset, &mut bytes);
    encoder.begin(state, None)?;
    read?;
    let mut words = [0; COUNT];
    for (word, four) in words.iter_mut().zip(bytes.chunks_exact(4)) {
        *word = u32::from_le_bytes([four[0], four[1], four[2], four[3]]);
    }
    Ok(Some(words))
}
