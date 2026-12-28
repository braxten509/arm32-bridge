//! A Metal compute encoder over Vulkan.
//!
//! Used by `super::vulkan_backend` and, for tile kernels, `super::vulkan_render`. Uses
//! `super::{backend, vulkan_bindings, vulkan_helpers, vulkan_pipelines}`.
//!
//! Each dispatch sees what the ones before it wrote, as in Metal's serial encoders. The shader is told
//! the grid of threads. A grid the groups do not divide gets smaller groups at its far edges, each
//! size with a pipeline of its own.
//!
//! For group counts in a buffer the chip writes the grid into the root table, cuts the counts to what
//! it takes and dispatches those. Thread counts in a buffer come with the group's size, which is part
//! of the pipeline, so the processor reads those first.
//!
//! Main parts, in order: `Tile`, `run`, `dispatch`, cutting a grid into regions, and reading counts
//! from a buffer.

use std::collections::HashMap;

use ash::vk;

use super::backend::{BoundBuffer, ComputeAction};
use super::draws_from_buffers::CountsPlace;
use super::vulkan_backend::{State, ROOT_STRIDE};
use super::vulkan_bindings::{write_root, Imageblock, Slots, Values};
use super::vulkan_helpers::Job;
use super::{stage_input, vulkan_transfer, MetalSize};
use crate::apple::graphics::metal_shaders::root_table::{GRID_AT, GROUPS_AT};
use crate::apple::graphics::vulkan::recorder::{order_dispatches, Sets};
use crate::apple::graphics::vulkan::transient;

/// How many threadgroups a dispatch runs.
#[derive(Clone, Copy)]
enum Size {
    /// Enough for this grid of threads.
    Threads(MetalSize),
    /// The three counts at a place in a buffer.
    Counted(CountsPlace),
}

/// What a compute encoder has set up so far.
#[derive(Default)]
struct Bindings {
    pipeline: u64,
    slots: Slots,
    shared_bytes: HashMap<usize, usize>,
    tile: Option<Tile>,
    region: Option<BoundBuffer>,
}

/// What a tile dispatch of a render pass brings.
#[derive(Clone, Copy)]
pub(super) struct Tile {
    /// The set of the pass's colours, for kernels that use them.
    pub(super) colors: Option<vk::DescriptorSet>,
    /// The tile's size: each group of the dispatch starts a tile further.
    pub(super) size: [u32; 2],
    pub(super) samples: u32,
    pub(super) imageblock: Imageblock,
}

/// The groups of one size in a dispatch: where they start, how many they are, and their size.
#[derive(Clone, Copy)]
pub(super) struct Region {
    pub(super) base: [u32; 3],
    pub(super) count: [u32; 3],
    pub(super) size: [u32; 3],
}

/// `tile` is what a tile dispatch brings.
pub(super) fn run(state: &mut State, actions: &[ComputeAction], tile: Option<Tile>) -> Result<(), String> {
    let mut bound = Bindings {
        tile,
        ..Bindings::default()
    };
    for action in actions {
        match action {
            ComputeAction::SetPipeline(handle) => bound.pipeline = *handle,
            ComputeAction::SetBuffer { index, binding } => bound.slots.set_buffer(*index, binding),
            ComputeAction::SetBufferOffset { index, offset } => bound.slots.set_offset(*index, *offset),
            &ComputeAction::SetTexture {
                index,
                handle,
                texture_type,
            } => {
                bound.slots.textures.insert(index, (handle, texture_type));
            }
            &ComputeAction::SetSampler { index, handle } => {
                bound.slots.samplers.insert(index, handle);
            }
            &ComputeAction::SetSharedMemory { index, length } => {
                bound.shared_bytes.insert(index, length);
            }
            ComputeAction::SetStageInRegion(region) => bound.region = Some(region.clone()),
            &ComputeAction::Dispatch { threads, per_group } => {
                dispatch(state, &bound, Size::Threads(threads), per_group)?;
            }
            &ComputeAction::DispatchFromBuffer { counts, per_group } => {
                dispatch(state, &bound, Size::Counted(counts), per_group)?;
            }
            &ComputeAction::DispatchThreadsFromBuffer { counts } => {
                let Some(found) = words::<6>(state, counts)? else {
                    continue;
                };
                let [grid_x, grid_y, grid_z, group_x, group_y, group_z] = found.map(|word| word as usize);
                let threads = MetalSize {
                    width: grid_x,
                    height: grid_y,
                    depth: grid_z,
                };
                let per_group = MetalSize {
                    width: group_x,
                    height: group_y,
                    depth: group_z,
                };
                dispatch(state, &bound, Size::Threads(threads), per_group)?;
            }
            ComputeAction::MemoryBarrier => {
                let commands = state.commands()?;
                order_dispatches(&state.device, commands);
            }
        }
    }
    Ok(())
}

/// Cuts a grid of threads into whole groups and, along each axis they do not divide, a row of groups
/// of just the threads left.
pub(super) fn regions(grid: [u32; 3], group: [u32; 3]) -> Vec<Region> {
    let mut regions = vec![Region {
        base: [0; 3],
        count: [0; 3],
        size: group,
    }];
    for axis in 0..3 {
        let (whole, left) = (grid[axis] / group[axis], grid[axis] % group[axis]);
        regions = regions
            .into_iter()
            .flat_map(|region| {
                let mut along = region;
                along.count[axis] = whole;
                let mut edge = region;
                (edge.base[axis], edge.count[axis], edge.size[axis]) = (whole, 1, left);
                [(whole > 0).then_some(along), (left > 0).then_some(edge)]
                    .into_iter()
                    .flatten()
            })
            .collect();
    }
    regions
}

/// Numbers from a buffer, once what was recorded to write them has run.
fn words<const COUNT: usize>(state: &mut State, place: CountsPlace) -> Result<Option<[u32; COUNT]>, String> {
    let mut bytes = vec![0; COUNT * 4];
    let Some(buffer) = state.buffers.get(&place.handle) else {
        return Ok(None);
    };
    if (place.offset as u64).saturating_add(bytes.len() as u64) > buffer.length {
        return Ok(None);
    }
    state.read_buffer(place.handle, place.offset, &mut bytes)?;
    Ok(Some(std::array::from_fn(|index| {
        let at = index * 4;
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    })))
}

fn dispatch(state: &mut State, bound: &Bindings, size: Size, per_group: MetalSize) -> Result<(), String> {
    let Some(pipeline) = state.compute_pipelines.get(&bound.pipeline) else {
        return Ok(());
    };
    let (threads, counted) = match size {
        Size::Threads(threads) => (threads, None),
        Size::Counted(place) => {
            let Some(found) = state.buffers.get(&place.handle) else {
                return Ok(());
            };
            let offset = place.offset as u64;
            if !offset.is_multiple_of(4) || offset.saturating_add(12) > found.length {
                return Ok(());
            }
            // Stands in until the chip writes the real grid.
            let any = MetalSize {
                width: 1,
                height: 1,
                depth: 1,
            };
            (any, Some((offset, found.address + offset)))
        }
    };
    let grid = [threads.width, threads.height, threads.depth].map(|side| u32::try_from(side).unwrap_or(u32::MAX));
    if grid.contains(&0) {
        return Ok(());
    }
    let limits = state.device.properties.limits;
    let asked = [per_group.width, per_group.height, per_group.depth];
    let group: [u32; 3] = std::array::from_fn(|axis| {
        u32::try_from(asked[axis])
            .unwrap_or(u32::MAX)
            .clamp(1, limits.max_compute_work_group_size[axis].max(1))
    });
    let shared_words: Vec<u32> = pipeline
        .shared_slots
        .iter()
        .map(|&slot| bound.shared_bytes.get(&(slot as usize)).copied().unwrap_or(0))
        .map(|bytes| u32::try_from(bytes.div_ceil(4)).unwrap_or(u32::MAX).max(1))
        .collect();
    let shared_bytes: u64 = shared_words.iter().map(|&words| u64::from(words) * 4).sum();
    let invocations: u64 = group.iter().map(|&side| u64::from(side)).product();
    if invocations > u64::from(limits.max_compute_work_group_invocations)
        || shared_bytes > u64::from(limits.max_compute_shared_memory_size)
    {
        return Err("Vulkan: a threadgroup larger than the chip takes".to_string());
    }
    let counts: [u32; 3] = std::array::from_fn(|axis| grid[axis].div_ceil(group[axis]));
    if (0..3).any(|axis| counts[axis] > limits.max_compute_work_group_count[axis]) {
        return Err("Vulkan: more threadgroups than the chip takes".to_string());
    }
    let fixed = pipeline.fixed.places.clone();
    let given = pipeline.shader.stage_in.as_ref();
    let given = given.map(|used| stage_input::bound_for(used, bound.region.as_ref(), &bound.slots.buffers));
    let writes = pipeline.shader.writes_images;
    let colored = pipeline.shader.reads_colors != 0;
    let colors = bound.tile.and_then(|tile| tile.colors).filter(|_| colored);
    if (colored && colors.is_none()) || (pipeline.imageblock && bound.tile.is_none()) {
        return Err("Vulkan: a tile kernel outside a render pass".to_string());
    }
    let mut values = Values {
        grid,
        group,
        groups: counts,
        ..Values::default()
    };
    if let Some(tile) = bound.tile {
        // A thread's place counts from its tile's corner, however few threads the tile gets.
        values.group = [tile.size[0], tile.size[1], 1];
        values.samples = tile.samples;
        values.imageblock = tile.imageblock;
    }
    for (&index, &length) in &bound.shared_bytes {
        if let Some(words) = values.shared_words.get_mut(index) {
            *words = u32::try_from(length.div_ceil(4)).unwrap_or(u32::MAX);
        }
    }
    let cut = if counted.is_some() {
        vec![Region {
            base: [0; 3],
            count: counts,
            size: group,
        }]
    } else {
        regions(grid, group)
    };
    let mut made = Vec::with_capacity(cut.len());
    for region in &cut {
        made.push(state.compute_variant(bound.pipeline, region.size, &shared_words)?);
    }
    let tables = state.slice(ROOT_STRIDE)?;
    match given {
        Some(given) => {
            let mut slots = bound.slots.clone();
            for (slot, buffer) in given {
                slots.set_buffer(slot, &Some(buffer));
            }
            write_root(state, &slots, &fixed, &values, &tables, 0)?;
        }
        None => write_root(state, &bound.slots, &fixed, &values, &tables, 0)?,
    }
    // For counts the chip wrote: the most it takes, which it turns into the counts to dispatch.
    let safe = match counted {
        Some((_, source)) => {
            let safe = state.slice(16)?;
            let most: Vec<u8> = limits
                .max_compute_work_group_count
                .iter()
                .flat_map(|most| most.to_ne_bytes())
                .collect();
            transient::write(&safe, 0, &most);
            let (grid_at, groups_at) = (GRID_AT as usize, GROUPS_AT as usize);
            let into = (tables.address, safe.address);
            state.run_helper(Job::groups(source, into, group, grid_at, groups_at))?;
            Some(safe)
        }
        None => None,
    };
    let commands = state.commands()?;
    let layout = match colors {
        Some(_) => state.big_set.tile_layout,
        None => state.big_set.pipeline_layout,
    };
    let sets = Sets {
        layout,
        root: tables.root_set,
        offsets: [tables.offset as u32; 2],
        big: state.big_set.set,
        own: colors,
    };
    let point = vk::PipelineBindPoint::COMPUTE;
    state.recorder.bind_sets(&state.device, point, &sets);
    for (region, &pipeline) in cut.iter().zip(&made) {
        state.recorder.bind_pipeline(&state.device, point, pipeline);
        let ([x, y, z], [across, down, deep]) = (region.base, region.count);
        let logical = &state.device.logical;
        unsafe {
            match &safe {
                Some(safe) => logical.cmd_dispatch_indirect(commands, safe.buffer, safe.offset),
                None => logical.cmd_dispatch_base(commands, x, y, z, across, down, deep),
            }
        }
    }
    order_dispatches(&state.device, commands);
    if writes {
        for &(handle, _) in bound.slots.textures.values() {
            vulkan_transfer::written(state, handle)?;
        }
    }
    Ok(())
}
