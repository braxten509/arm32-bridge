//! What a stage has bound, and the root table a shader reads it from.
//!
//! Used by `super::vulkan_draws` and `super::vulkan_compute`. Uses `super::backend` and the offsets in
//! `crate::apple::graphics::metal_shaders::root_table`.
//!
//! A shader finds buffers by their addresses and textures and samplers by their places, all written
//! into one table for each stage before each draw or dispatch.
//!
//! Main parts, in order: `Slots`, `Values`, `write_root`, and the sample positions.

use std::collections::HashMap;

use super::backend::BoundBuffer;
use super::vulkan_backend::State;
use crate::apple::graphics::metal_shaders::root_table as at;
use crate::apple::graphics::vulkan::transient::{self, Slice};

const MOST_BUFFERS: usize = 31;
const MOST_TEXTURES: usize = 128;
const MOST_SAMPLERS: usize = 16;

/// The buffers, textures and samplers of one stage, by Metal index.
#[derive(Clone, Default)]
pub(super) struct Slots {
    pub(super) buffers: HashMap<usize, BoundBuffer>,
    pub(super) textures: HashMap<usize, (u64, usize)>,
    pub(super) samplers: HashMap<usize, u64>,
}

impl Slots {
    pub(super) fn set_buffer(&mut self, index: usize, binding: &Option<BoundBuffer>) {
        match binding {
            Some(binding) => {
                self.buffers.insert(index, binding.clone());
            }
            None => {
                self.buffers.remove(&index);
            }
        }
    }

    pub(super) fn set_offset(&mut self, index: usize, new_offset: usize) {
        if let Some(BoundBuffer::DeviceBuffer { offset, .. }) = self.buffers.get_mut(&index) {
            *offset = new_offset;
        }
    }
}

/// The numbers of a root table that are not bindings.
#[derive(Clone, Copy, Default)]
pub(super) struct Values {
    pub(super) first_vertex: i32,
    pub(super) first_instance: u32,
    pub(super) grid: [u32; 3],
    pub(super) group: [u32; 3],
    pub(super) groups: [u32; 3],
    pub(super) layer: u32,
    pub(super) viewport: u32,
    pub(super) samples: u32,
    /// The places the pass asked its samples to lie at, when it did and the chip places them there.
    pub(super) places: Option<[[f32; 2]; 16]>,
    pub(super) shared_words: [u32; MOST_BUFFERS],
    pub(super) factors: Factors,
    pub(super) imageblock: Imageblock,
}

/// Where the buffer that stands for tile memory lies, for tile kernels that lay it out themselves.
#[derive(Clone, Copy, Default)]
pub(super) struct Imageblock {
    pub(super) address: u64,
    /// Pixels in a row of the pass.
    pub(super) row: u32,
    /// Bytes from one sample's record to the next.
    pub(super) stride: u32,
}

/// What only the shaders of a patch pipeline read.
#[derive(Clone, Copy, Default)]
pub(super) struct Factors {
    /// The address of the first factor the draw reads.
    pub(super) address: u64,
    pub(super) scale: f32,
    /// Patches from one instance's factors to the next's; 0 when all share them.
    pub(super) instance_stride: u32,
}

/// Writes a stage's root table at `start` in `slice`, which is large enough for it.
pub(super) fn write_root(
    state: &mut State,
    slots: &Slots,
    fixed: &[u32],
    values: &Values,
    slice: &Slice,
    start: usize,
) -> Result<(), String> {
    let mut table = [0u8; at::IMAGEBLOCK_ROOT_BYTES as usize];
    let mut put = |base: u32, past: usize, bytes: &[u8]| {
        let offset = base as usize + past;
        if let Some(into) = table.get_mut(offset..offset + bytes.len()) {
            into.copy_from_slice(bytes);
        }
    };
    for index in 0..MOST_BUFFERS {
        let address = address_of(state, slots.buffers.get(&index))?;
        put(at::BUFFERS_AT, index * 8, &address.to_le_bytes());
    }
    for (&index, &(handle, _)) in &slots.textures {
        if index < MOST_TEXTURES {
            let place = state.texture_place(handle);
            put(at::TEXTURES_AT, index * 4, &place.to_le_bytes());
        }
    }
    for (&index, &handle) in &slots.samplers {
        if index < MOST_SAMPLERS {
            let place = state.sampler_place(handle);
            put(at::SAMPLERS_AT, index * 4, &place.to_le_bytes());
        }
    }
    for (index, place) in fixed.iter().take(MOST_SAMPLERS).enumerate() {
        put(at::FIXED_SAMPLERS_AT, index * 4, &place.to_le_bytes());
    }
    put(at::FIRST_VERTEX_AT, 0, &values.first_vertex.to_le_bytes());
    put(at::FIRST_INSTANCE_AT, 0, &values.first_instance.to_le_bytes());
    for axis in 0..3 {
        put(at::GRID_AT, axis * 4, &values.grid[axis].to_le_bytes());
        put(at::GROUP_AT, axis * 4, &values.group[axis].to_le_bytes());
        put(at::GROUPS_AT, axis * 4, &values.groups[axis].to_le_bytes());
    }
    put(at::TARGET_LAYER_AT, 0, &values.layer.to_le_bytes());
    put(at::TARGET_VIEWPORT_AT, 0, &values.viewport.to_le_bytes());
    put(at::SAMPLE_COUNT_AT, 0, &values.samples.max(1).to_le_bytes());
    let places = values.places.unwrap_or_else(|| sample_positions(values.samples));
    for (index, [across, down]) in places.iter().enumerate() {
        put(at::SAMPLE_POSITIONS_AT, index * 8, &across.to_le_bytes());
        put(at::SAMPLE_POSITIONS_AT, index * 8 + 4, &down.to_le_bytes());
    }
    for (index, words) in values.shared_words.iter().enumerate() {
        put(at::SHARED_WORDS_AT, index * 4, &words.to_le_bytes());
    }
    let factors = values.factors;
    put(at::TESSELLATION_FACTORS_AT, 0, &factors.address.to_le_bytes());
    put(at::TESSELLATION_SCALE_AT, 0, &factors.scale.to_le_bytes());
    put(
        at::TESSELLATION_INSTANCE_STRIDE_AT,
        0,
        &factors.instance_stride.to_le_bytes(),
    );
    let imageblock = values.imageblock;
    put(at::IMAGEBLOCK_AT, 0, &imageblock.address.to_le_bytes());
    put(at::IMAGEBLOCK_ROW_AT, 0, &imageblock.row.to_le_bytes());
    put(at::IMAGEBLOCK_STRIDE_AT, 0, &imageblock.stride.to_le_bytes());
    transient::write(slice, start, &table);
    Ok(())
}

/// The address a slot's shader pointer holds: the buffer's, that of a copy of inline bytes, or the
/// stand-in's zeros.
fn address_of(state: &mut State, bound: Option<&BoundBuffer>) -> Result<u64, String> {
    Ok(match bound {
        Some(&BoundBuffer::DeviceBuffer { handle, offset, .. }) => state
            .buffers
            .get(&handle)
            .filter(|buffer| (offset as u64) < buffer.length)
            .map_or(state.nothing.address, |buffer| buffer.address + offset as u64),
        Some(BoundBuffer::InlineBytes(bytes)) => {
            let slice = state.slice(bytes.len().next_multiple_of(16).max(16) as u64)?;
            transient::write(&slice, 0, bytes);
            slice.address
        }
        None => state.nothing.address,
    })
}

/// Where each sample lies in a pixel: Vulkan's standard places, which are Metal's as well.
fn sample_positions(count: u32) -> [[f32; 2]; 16] {
    const TWO: [[u8; 2]; 2] = [[12, 12], [4, 4]];
    const FOUR: [[u8; 2]; 4] = [[6, 2], [14, 6], [2, 10], [10, 14]];
    const EIGHT: [[u8; 2]; 8] = [[9, 5], [7, 11], [13, 9], [5, 3], [3, 13], [1, 7], [11, 15], [15, 1]];
    let sixteenths: &[[u8; 2]] = match count {
        2 => &TWO,
        4 => &FOUR,
        8 => &EIGHT,
        _ => &[],
    };
    let mut positions = [[0.5; 2]; 16];
    for (position, [across, down]) in positions.iter_mut().zip(sixteenths) {
        *position = [f32::from(*across) / 16.0, f32::from(*down) / 16.0];
    }
    positions
}
