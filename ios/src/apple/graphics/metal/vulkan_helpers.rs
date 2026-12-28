//! Small jobs the chip does itself, so that the processor need not wait for it.
//!
//! Used by `super::vulkan_queries` (adding answers), `super::vulkan_joined` (depth kinds),
//! `super::vulkan_draws`, `super::vulkan_patches` and `super::vulkan_compute` (counts kept in buffers).
//! The shader is `super::vulkan_helper_words`; it reaches everything by address.
//!
//! Main parts, in order: `Job` with a maker for each job, `Helpers`, and `State::run_helper`.

use ash::vk;

use super::vulkan_backend::{said, State};
use super::vulkan_helper_words::WORDS;
use crate::apple::graphics::vulkan::device::Device;

const JOB_ANY: u32 = 0;
const JOB_SUM: u32 = 1;
const JOB_GATHER: u32 = 2;
const JOB_DEPTH: u32 = 3;
const JOB_GROUPS: u32 = 4;
const JOB_PATCHES: u32 = 5;
/// Threads of the helper's group, as its source says.
const GROUP_THREADS: u32 = 64;
const ASKED_BYTES: usize = 56;

/// One job, laid out as the shader reads it.
#[derive(Clone, Copy, Default)]
pub(super) struct Job {
    source: u64,
    destination: u64,
    other: u64,
    kind: u32,
    count: u32,
    values: [u32; 6],
}

/// Which elements a gather takes: each place's own run, step by step, or those an index list names.
#[derive(Clone, Copy, Default)]
pub(super) struct Gather {
    /// Words of one element.
    pub(super) words: u32,
    pub(super) first: u32,
    /// Places that share one element; 0 when all of them take `first`.
    pub(super) run: u32,
    pub(super) step: u32,
    /// Bytes of one index, or 0 to go by the runs.
    pub(super) index_bytes: u32,
    /// Elements the source holds, past which nothing is read.
    pub(super) most: u32,
}

/// How a patch draw's counts become the chip's.
#[derive(Clone, Copy)]
pub(super) struct PatchWords {
    pub(super) points: u32,
    /// Bytes of one patch's factors.
    pub(super) factor_bytes: u32,
    pub(super) indexed: bool,
}

/// How a depth value lies in a buffer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DepthWords {
    Sixteen = 0,
    Float = 1,
    TwentyFour = 2,
}

impl Job {
    /// Adds `count` 64 bit answers into one; with `any_only`, says whether one of them was not 0.
    pub(super) fn add(source: u64, destination: u64, count: u32, any_only: bool) -> Self {
        Self {
            source,
            destination,
            kind: if any_only { JOB_ANY } else { JOB_SUM },
            count,
            ..Self::default()
        }
    }

    /// Writes `count` elements side by side into `destination`.
    pub(super) fn gather(source: u64, destination: u64, indices: u64, count: u32, how: Gather) -> Self {
        Self {
            source,
            destination,
            other: indices,
            kind: JOB_GATHER,
            count,
            values: [how.words, how.first, how.run, how.step, how.index_bytes, how.most],
        }
    }

    /// Writes depth values of one kind as another.
    pub(super) fn depth(source: u64, destination: u64, from: DepthWords, to: DepthWords, texels: u32) -> Self {
        Self {
            source,
            destination,
            kind: JOB_DEPTH,
            count: texels.div_ceil(2),
            values: [from as u32, to as u32, texels, 0, 0, 0],
            ..Self::default()
        }
    }

    /// Writes a dispatch's group counts and grid into the root table at `table`. The counts the chip
    /// takes at most lie at `safe` and become the counts to dispatch.
    pub(super) fn groups(
        source: u64,
        (table, safe): (u64, u64),
        group: [u32; 3],
        grid_at: usize,
        groups_at: usize,
    ) -> Self {
        let [across, down, deep] = group;
        Self {
            source,
            destination: table,
            other: safe,
            kind: JOB_GROUPS,
            count: 1,
            values: [across, down, deep, grid_at as u32 / 4, groups_at as u32 / 4, 0],
        }
    }

    /// Turns a patch draw's counts into those of its control points, and moves the factors'
    /// address kept at `factors` to the first patch drawn.
    pub(super) fn patches(source: u64, destination: u64, factors: u64, patch: PatchWords) -> Self {
        let PatchWords {
            points,
            factor_bytes,
            indexed,
        } = patch;
        Self {
            source,
            destination,
            other: factors,
            kind: JOB_PATCHES,
            count: 1,
            values: [points, factor_bytes, u32::from(indexed), 0, 0, 0],
        }
    }

    fn bytes(&self) -> [u8; ASKED_BYTES] {
        let mut bytes = [0; ASKED_BYTES];
        let longs = [self.source, self.destination, self.other];
        let words = [self.kind, self.count].into_iter().chain(self.values);
        let all = longs
            .into_iter()
            .flat_map(u64::to_ne_bytes)
            .chain(words.flat_map(u32::to_ne_bytes));
        for (into, byte) in bytes.iter_mut().zip(all) {
            *into = byte;
        }
        bytes
    }
}

/// The helper's pipeline.
pub(super) struct Helpers {
    layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
}

impl Helpers {
    pub(super) fn new(device: &Device, cache: vk::PipelineCache) -> Result<Self, String> {
        let logical = &device.logical;
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::COMPUTE)
            .size(ASKED_BYTES as u32)];
        let made = vk::PipelineLayoutCreateInfo::default().push_constant_ranges(&ranges);
        let layout = unsafe { logical.create_pipeline_layout(&made, None) }.map_err(said)?;
        let code = vk::ShaderModuleCreateInfo::default().code(&WORDS);
        let module = unsafe { logical.create_shader_module(&code, None) }.map_err(said)?;
        let stage = vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::COMPUTE)
            .module(module)
            .name(c"main");
        let made = [vk::ComputePipelineCreateInfo::default().stage(stage).layout(layout)];
        let pipelines = unsafe { logical.create_compute_pipelines(cache, &made, None) };
        unsafe { logical.destroy_shader_module(module, None) };
        let pipeline = pipelines.map_err(|(_, error)| said(error))?[0];
        Ok(Self { layout, pipeline })
    }
}

impl State {
    /// Records a job, after everything recorded before and before everything after. Only outside a
    /// render pass.
    pub(super) fn run_helper(&mut self, job: Job) -> Result<(), String> {
        if job.count == 0 {
            return Ok(());
        }
        let commands = self.barrier()?;
        let across = matches!(job.kind, JOB_GATHER | JOB_DEPTH);
        let groups = if across { job.count.div_ceil(GROUP_THREADS) } else { 1 };
        let point = vk::PipelineBindPoint::COMPUTE;
        self.recorder.bind_pipeline(&self.device, point, self.helpers.pipeline);
        let logical = &self.device.logical;
        unsafe {
            logical.cmd_push_constants(
                commands,
                self.helpers.layout,
                vk::ShaderStageFlags::COMPUTE,
                0,
                &job.bytes(),
            );
            logical.cmd_dispatch(commands, groups, 1, 1);
        }
        self.barrier()?;
        Ok(())
    }
}
