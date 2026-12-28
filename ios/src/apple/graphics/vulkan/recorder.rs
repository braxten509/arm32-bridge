//! Command buffers, reused once the chip is done with them, and what waits until then to be destroyed.
//!
//! Used by `crate::apple::graphics::metal::vulkan_backend`. Uses `super::{big_set, device, memory,
//! timeline}` and `ash`.
//!
//! Work is recorded into one open command buffer and handed over at the end of a batch, so that many
//! small uploads cost one submission.
//!
//! What draws and dispatches bind is remembered, because binding the big set again or setting the
//! same state costs a software chip more than the draw.
//!
//! Main parts, in order: `Trash`, `Recorder` with `open`, the binding calls, `submit`, `discard` and
//! `collect`, and `barrier`.

use std::collections::VecDeque;

use ash::vk;

use super::big_set::BigSet;
use super::device::Device;
use super::memory::{Allocation, Allocator};
use super::timeline::Timeline;

/// Something the chip may still be using, to be destroyed when it no longer can be.
pub(crate) enum Trash {
    Buffer(vk::Buffer, Allocation),
    Image(vk::Image, Allocation),
    ImageView(vk::ImageView),
    BufferView(vk::BufferView),
    Sampler(vk::Sampler),
    Pipeline(vk::Pipeline),
    Framebuffer(vk::Framebuffer),
    QueryPool(vk::QueryPool),
    Semaphore(vk::Semaphore),
    Set(vk::DescriptorPool, vk::DescriptorSet),
    TexturePlace(u32),
    SamplerPlace(u32),
}

/// What the open command buffer has bound where draws or where dispatches look.
#[derive(Clone, Copy, Default)]
struct Bound {
    big_set: bool,
    pipeline: vk::Pipeline,
}

/// The sets a draw or dispatch reads from.
pub(crate) struct Sets {
    pub(crate) layout: vk::PipelineLayout,
    /// Set 0, the root tables, and where in their buffer each begins.
    pub(crate) root: vk::DescriptorSet,
    pub(crate) offsets: [u32; 2],
    /// Set 1, the big set.
    pub(crate) big: vk::DescriptorSet,
    /// Set 2, the pass's own colors, for shaders that use them.
    pub(crate) own: Option<vk::DescriptorSet>,
}

/// The command pool and its buffers.
pub(crate) struct Recorder {
    pool: vk::CommandPool,
    idle: Vec<vk::CommandBuffer>,
    busy: VecDeque<(u64, vk::CommandBuffer)>,
    open: Option<vk::CommandBuffer>,
    trash: VecDeque<(u64, Trash)>,
    /// For draws and for dispatches.
    bound: [Bound; 2],
    /// The drawing state last set.
    state: Vec<u32>,
}

impl Recorder {
    pub(crate) fn new(device: &Device) -> Result<Self, vk::Result> {
        let made = vk::CommandPoolCreateInfo::default()
            .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER | vk::CommandPoolCreateFlags::TRANSIENT)
            .queue_family_index(device.family);
        let pool = unsafe { device.logical.create_command_pool(&made, None) }?;
        Ok(Self {
            pool,
            idle: Vec::new(),
            busy: VecDeque::new(),
            open: None,
            trash: VecDeque::new(),
            bound: Default::default(),
            state: Vec::new(),
        })
    }

    /// The command buffer being recorded, started if there is none.
    pub(crate) fn open(&mut self, device: &Device) -> Result<vk::CommandBuffer, vk::Result> {
        if let Some(commands) = self.open {
            return Ok(commands);
        }
        let commands = match self.idle.pop() {
            Some(commands) => commands,
            None => {
                let asked = vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1);
                unsafe { device.logical.allocate_command_buffers(&asked) }?[0]
            }
        };
        let begin = vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT);
        unsafe { device.logical.begin_command_buffer(commands, &begin) }?;
        self.open = Some(commands);
        self.bound = Default::default();
        self.state.clear();
        // Orders this submission after the earlier ones.
        barrier(device, commands);
        Ok(commands)
    }

    /// Binds a pipeline in the open command buffer unless it is bound already.
    pub(crate) fn bind_pipeline(&mut self, device: &Device, point: vk::PipelineBindPoint, pipeline: vk::Pipeline) {
        let Some(commands) = self.open else {
            return;
        };
        let bound = &mut self.bound[usize::from(point == vk::PipelineBindPoint::COMPUTE)];
        if bound.pipeline != pipeline {
            // SAFETY: the command buffer is being recorded.
            unsafe { device.logical.cmd_bind_pipeline(commands, point, pipeline) };
            bound.pipeline = pipeline;
        }
    }

    /// Binds what a draw or dispatch reads from. The big set is bound once and stays: every layout
    /// that reaches here has the same sets 0 and 1.
    pub(crate) fn bind_sets(&mut self, device: &Device, point: vk::PipelineBindPoint, sets: &Sets) {
        let Some(commands) = self.open else {
            return;
        };
        let bound = &mut self.bound[usize::from(point == vk::PipelineBindPoint::COMPUTE)];
        let both = [sets.root, sets.big];
        let first = if bound.big_set { &both[..1] } else { &both[..] };
        let logical = &device.logical;
        // SAFETY: the command buffer is being recorded, and the sets are of this layout.
        unsafe {
            logical.cmd_bind_descriptor_sets(commands, point, sets.layout, 0, first, &sets.offsets);
            if let Some(own) = sets.own {
                logical.cmd_bind_descriptor_sets(commands, point, sets.layout, 2, &[own], &[]);
            }
        }
        bound.big_set = true;
    }

    /// Whether the drawing state these words stand for has to be set, which the caller then does.
    pub(crate) fn state_differs(&mut self, words: Vec<u32>) -> bool {
        let differs = self.state != words;
        self.state = words;
        differs
    }

    /// Hands over what was recorded, if anything; `also` is signaled with it.
    pub(crate) fn submit(
        &mut self,
        device: &Device,
        timeline: &mut Timeline,
        also: Option<vk::Semaphore>,
    ) -> Result<(), vk::Result> {
        if self.open.is_none() && also.is_none() {
            return Ok(());
        }
        let commands = self.open(device)?;
        self.open = None;
        // What the processor reads afterwards has to have left the chip's caches.
        let to_processor = [vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::HOST_READ)];
        unsafe {
            device.logical.cmd_pipeline_barrier(
                commands,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::HOST,
                vk::DependencyFlags::empty(),
                &to_processor,
                &[],
                &[],
            );
        }
        let handed = unsafe { device.logical.end_command_buffer(commands) }
            .and_then(|()| timeline.submit(device, commands, also));
        match handed {
            Ok(number) => {
                self.busy.push_back((number, commands));
                Ok(())
            }
            Err(error) => {
                self.idle.push(commands);
                Err(error)
            }
        }
    }

    /// Whether something recorded has not been handed over.
    pub(crate) fn has_open(&self) -> bool {
        self.open.is_some()
    }

    /// The number of the submission that may be the last to use what exists now.
    pub(crate) fn last_user(&self, timeline: &Timeline) -> u64 {
        timeline.submitted + u64::from(self.open.is_some())
    }

    /// Destroys `item` once nothing recorded so far can use it.
    pub(crate) fn discard(&mut self, timeline: &Timeline, item: Trash) {
        let number = self.last_user(timeline);
        self.trash.push_back((number, item));
    }

    /// Reuses finished command buffers and destroys what waited for them.
    pub(crate) fn collect(&mut self, device: &Device, allocator: &mut Allocator, big_set: &mut BigSet, completed: u64) {
        while let Some(&(number, commands)) = self.busy.front() {
            if number > completed {
                break;
            }
            self.busy.pop_front();
            self.idle.push(commands);
        }
        let logical = &device.logical;
        while self.trash.front().is_some_and(|(number, _)| *number <= completed) {
            let Some((_, item)) = self.trash.pop_front() else {
                break;
            };
            // SAFETY: the submission that last could use the item is done.
            unsafe {
                match item {
                    Trash::Buffer(buffer, allocation) => {
                        logical.destroy_buffer(buffer, None);
                        allocator.free(device, allocation);
                    }
                    Trash::Image(image, allocation) => {
                        logical.destroy_image(image, None);
                        allocator.free(device, allocation);
                    }
                    Trash::ImageView(view) => logical.destroy_image_view(view, None),
                    Trash::BufferView(view) => logical.destroy_buffer_view(view, None),
                    Trash::Sampler(sampler) => logical.destroy_sampler(sampler, None),
                    Trash::Pipeline(pipeline) => logical.destroy_pipeline(pipeline, None),
                    Trash::Framebuffer(framebuffer) => logical.destroy_framebuffer(framebuffer, None),
                    Trash::QueryPool(pool) => logical.destroy_query_pool(pool, None),
                    Trash::Semaphore(semaphore) => logical.destroy_semaphore(semaphore, None),
                    Trash::Set(pool, set) => {
                        let _ = logical.free_descriptor_sets(pool, &[set]);
                    }
                    Trash::TexturePlace(place) => big_set.give_texture_place(place),
                    Trash::SamplerPlace(place) => big_set.give_sampler_place(place),
                }
            }
        }
    }
}

/// Makes everything recorded before visible to everything after, as between Metal's encoders.
pub(crate) fn barrier(device: &Device, commands: vk::CommandBuffer) {
    order(
        device,
        commands,
        (
            vk::PipelineStageFlags::ALL_COMMANDS | vk::PipelineStageFlags::HOST,
            vk::AccessFlags::MEMORY_WRITE,
        ),
        (
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE,
        ),
    );
}

/// Makes what dispatches wrote readable by later ones and by the counts of later dispatches.
pub(crate) fn order_dispatches(device: &Device, commands: vk::CommandBuffer) {
    let shaders = vk::PipelineStageFlags::COMPUTE_SHADER;
    let reading = vk::AccessFlags::SHADER_READ | vk::AccessFlags::SHADER_WRITE;
    order(
        device,
        commands,
        (shaders, vk::AccessFlags::SHADER_WRITE),
        (
            shaders | vk::PipelineStageFlags::DRAW_INDIRECT,
            reading | vk::AccessFlags::INDIRECT_COMMAND_READ,
        ),
    );
}

/// Makes what copies and fills wrote readable by later ones.
pub(crate) fn order_copies(device: &Device, commands: vk::CommandBuffer) {
    let copies = vk::PipelineStageFlags::TRANSFER;
    order(
        device,
        commands,
        (copies, vk::AccessFlags::TRANSFER_WRITE),
        (copies, vk::AccessFlags::TRANSFER_READ | vk::AccessFlags::TRANSFER_WRITE),
    );
}

fn order(
    device: &Device,
    commands: vk::CommandBuffer,
    (from, written): (vk::PipelineStageFlags, vk::AccessFlags),
    (to, wanted): (vk::PipelineStageFlags, vk::AccessFlags),
) {
    let memory = [vk::MemoryBarrier::default()
        .src_access_mask(written)
        .dst_access_mask(wanted)];
    unsafe {
        device
            .logical
            .cmd_pipeline_barrier(commands, from, to, vk::DependencyFlags::empty(), &memory, &[], &[]);
    }
}
