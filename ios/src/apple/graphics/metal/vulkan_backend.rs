//! Metal carried out by Vulkan: the backend's state and the calls the Metal objects make.
//!
//! Used by `super::backend`, which picks it once per process when `METAL_WAY` is `vulkan` and the chip
//! has what is needed. The work itself is in the other `vulkan_*` files; `crate::apple::graphics::vulkan`
//! holds the chip, its memory, the big descriptor set and the queue.
//!
//! Main parts, in order: `State` and what every part of it needs (commands, short-lived bytes, errors),
//! `VulkanBackend::chosen`, and the `MetalBackend` implementation.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use ash::vk;

use super::backend::{
    ComputePipelineSpec, MetalBackend, PresentRequest, RecordedCommand, RenderPipelineSpec, SamplerSpec, TextureSpec,
};
use super::gles_views::ViewPlace;
use super::vulkan_buffers::Buffer;
use super::vulkan_helpers::Helpers;
use super::vulkan_joined::{Joined, JoinedKey};
use super::vulkan_passes::PassKey;
use super::vulkan_pipelines::{ComputePipeline, RenderPipeline};
use super::vulkan_readback::Place;
use super::vulkan_samplers::Sampler;
use super::vulkan_textures::{Picture, Texture};
use super::{vulkan_blit, vulkan_compute, vulkan_formats, vulkan_present, vulkan_render, vulkan_transfer, MetalRegion};
use crate::apple::core_data::foundation;
use crate::apple::graphics::vulkan::big_set::BigSet;
use crate::apple::graphics::vulkan::device::Device;
use crate::apple::graphics::vulkan::memory::Allocator;
use crate::apple::graphics::vulkan::pipeline_store::PipelineStore;
use crate::apple::graphics::vulkan::recorder::{barrier, order_copies, Recorder, Trash};
use crate::apple::graphics::vulkan::timeline::{self, Timeline};
use crate::apple::graphics::vulkan::transient::{Slice, Transient};

/// The bytes a stage's root table takes, rounded so that the next one may start right after.
pub(super) const ROOT_STRIDE: u64 =
    (crate::apple::graphics::metal_shaders::root_table::IMAGEBLOCK_ROOT_BYTES as u64).next_multiple_of(256);

/// Everything the backend keeps, behind its lock.
pub(super) struct State {
    pub(super) device: Arc<Device>,
    pub(super) allocator: Allocator,
    pub(super) big_set: BigSet,
    pub(super) recorder: Recorder,
    pub(super) timeline: Timeline,
    transient: Transient,
    pub(super) store: PipelineStore,
    pub(super) buffers: HashMap<u64, Buffer>,
    /// Each buffer's handle under its first address.
    pub(super) addresses: BTreeMap<u64, u64>,
    pub(super) textures: HashMap<u64, Texture>,
    pub(super) pictures: HashMap<u64, Picture>,
    /// The game's blocks of pictures whose packed format was opened.
    pub(super) originals: HashMap<Place, Vec<u8>>,
    /// What stands for tile memory, once a tile kernel asked for it.
    pub(super) tile_buffer: Buffer,
    /// The texture at each place of the big set.
    pub(super) texture_places: HashMap<u32, u64>,
    pub(super) samplers: HashMap<u64, Sampler>,
    pub(super) render_pipelines: HashMap<u64, RenderPipeline>,
    pub(super) compute_pipelines: HashMap<u64, ComputePipeline>,
    pub(super) passes: HashMap<PassKey, vk::RenderPass>,
    /// Zeros for a slot nothing was bound to.
    pub(super) nothing: Buffer,
    /// Depth and stencil textures drawn into as one, by what they stand in for.
    pub(super) joined: HashMap<JoinedKey, Joined>,
    pub(super) helpers: Helpers,
    next_handle: u64,
    /// Set once the chip stops answering; every later batch fails.
    lost: bool,
    /// Set while a blit encoder is recorded, which has nothing but copies to order among themselves.
    pub(super) copying: bool,
}

/// Words an error of the chip for a command buffer or the log.
pub(super) fn said(error: vk::Result) -> String {
    format!("Vulkan: {error}")
}

/// Logs a failure that a call without an answer cannot hand on, a few times at most.
pub(super) fn complain(what: &str, message: &str) {
    static TOLD: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    if TOLD.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 20 {
        crate::log!("Metal over Vulkan: {what}: {message}");
    }
}

impl State {
    pub(super) fn take_handle(&mut self) -> u64 {
        self.next_handle += 1;
        self.next_handle
    }

    /// The command buffer being recorded.
    pub(super) fn commands(&mut self) -> Result<vk::CommandBuffer, String> {
        if self.lost {
            return Err("Vulkan: the chip was lost".to_string());
        }
        let device = Arc::clone(&self.device);
        self.recorder.open(&device).map_err(said)
    }

    /// Orders what was recorded so far before what comes after: the copies of a blit encoder among
    /// themselves, everything else wholly.
    pub(super) fn barrier(&mut self) -> Result<vk::CommandBuffer, String> {
        let commands = self.commands()?;
        if self.copying {
            order_copies(&self.device, commands);
        } else {
            barrier(&self.device, commands);
        }
        Ok(commands)
    }

    /// A piece of mapped memory that lasts as long as the submission being recorded.
    pub(super) fn slice(&mut self, size: u64) -> Result<Slice, String> {
        self.commands()?;
        let device = Arc::clone(&self.device);
        let user = self.recorder.last_user(&self.timeline);
        let timeline = &self.timeline;
        let completed = || timeline.completed(&device);
        self.transient
            .take(
                &device,
                &mut self.allocator,
                &mut self.big_set,
                size,
                user,
                completed,
                ROOT_STRIDE,
            )
            .map_err(said)
    }

    /// Destroys something once the chip can no longer be using it.
    pub(super) fn discard(&mut self, item: Trash) {
        self.recorder.discard(&self.timeline, item);
    }

    fn note(&mut self, error: vk::Result) -> String {
        if error == vk::Result::ERROR_DEVICE_LOST && !self.lost {
            self.lost = true;
            crate::log!("Metal over Vulkan: the chip was lost; command buffers fail from here on");
        }
        said(error)
    }

    /// Hands what was recorded to the queue.
    pub(super) fn submit(&mut self, also: Option<vk::Semaphore>) -> Result<(), String> {
        let device = Arc::clone(&self.device);
        let handed = self.recorder.submit(&device, &mut self.timeline, also);
        handed.map_err(|error| self.note(error))
    }

    /// Hands over what was recorded and returns once the chip has done all of it.
    pub(super) fn finish(&mut self) -> Result<(), String> {
        self.submit(None)?;
        let device = Arc::clone(&self.device);
        let waited = timeline::wait(&device, self.timeline.semaphore, self.timeline.submitted);
        waited.map_err(|error| self.note(error))?;
        self.collect();
        Ok(())
    }

    /// Reuses and destroys what the chip is done with.
    pub(super) fn collect(&mut self) {
        let device = Arc::clone(&self.device);
        let completed = self.timeline.completed(&device);
        self.recorder
            .collect(&device, &mut self.allocator, &mut self.big_set, completed);
        self.transient.retire(&mut self.recorder, &self.timeline, completed);
    }
}

pub(super) struct VulkanBackend {
    pub(super) device: Arc<Device>,
    state: Mutex<State>,
    pub(super) presenter: Mutex<vulkan_present::Presenter>,
}

impl VulkanBackend {
    /// The backend if `METAL_WAY` asks for it and the chip can carry it, saying which way and why.
    pub(super) fn chosen() -> Option<Self> {
        let wanted = std::env::var("METAL_WAY").unwrap_or_default();
        let why = match wanted.as_str() {
            "vulkan" => match Self::open() {
                Ok(backend) => {
                    let chip = backend.device.name();
                    crate::log!("Metal: runs over Vulkan on {chip}, as METAL_WAY asks");
                    return Some(backend);
                }
                Err(reason) => format!("METAL_WAY asks for Vulkan, but {reason}"),
            },
            "gles" => "as METAL_WAY asks".to_string(),
            "" => "METAL_WAY is not set".to_string(),
            other => format!("METAL_WAY is {other:?}, which is neither vulkan nor gles"),
        };
        crate::log!("Metal: runs over OpenGL ES 3 ({why})");
        None
    }

    fn open() -> Result<Self, String> {
        let device = Arc::new(Device::open()?);
        let big_set = BigSet::new(&device).map_err(said)?;
        let recorder = Recorder::new(&device).map_err(said)?;
        let timeline = Timeline::new(&device).map_err(said)?;
        let folder = Some(format!("{}/Library/Caches/GameBridge pipelines", foundation::home()));
        let store = PipelineStore::open(&device, folder).map_err(said)?;
        let helpers = Helpers::new(&device, store.cache)?;
        let mut state = State {
            joined: HashMap::new(),
            helpers,
            device: Arc::clone(&device),
            allocator: Allocator::default(),
            big_set,
            recorder,
            timeline,
            transient: Transient::default(),
            store,
            buffers: HashMap::new(),
            addresses: BTreeMap::new(),
            textures: HashMap::new(),
            pictures: HashMap::new(),
            originals: HashMap::new(),
            tile_buffer: Buffer::none(),
            texture_places: HashMap::new(),
            samplers: HashMap::new(),
            render_pipelines: HashMap::new(),
            compute_pipelines: HashMap::new(),
            passes: HashMap::new(),
            nothing: Buffer::none(),
            next_handle: 0,
            lost: false,
            copying: false,
        };
        state.make_stand_ins()?;
        // A chip that takes the objects but cannot run them is found out here, not in mid-game.
        state.barrier()?;
        state.finish()?;
        Ok(Self {
            device,
            state: Mutex::new(state),
            presenter: Mutex::default(),
        })
    }

    pub(super) fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn run(&self, commands: &[RecordedCommand]) -> Result<(), String> {
        let mut state = self.state();
        for command in commands {
            vulkan_transfer::refresh_linked(&mut state)?;
            match command {
                RecordedCommand::RenderPass { pass, actions } => vulkan_render::run(&mut state, pass, actions)?,
                RecordedCommand::Blit(actions) => {
                    state.copying = true;
                    let copied = vulkan_blit::run(&mut state, actions);
                    state.copying = false;
                    copied?;
                }
                RecordedCommand::Compute(actions) => vulkan_compute::run(&mut state, actions, None)?,
                RecordedCommand::Processor(step) => {
                    state.finish()?;
                    drop(state);
                    (step.0)();
                    state = self.state();
                }
            }
            state.barrier()?;
        }
        Ok(())
    }
}

impl MetalBackend for VulkanBackend {
    fn create_buffer(&self, length: usize, initial_bytes: Option<&[u8]>) -> u64 {
        self.state()
            .make_buffer(length, initial_bytes)
            .unwrap_or_else(|message| {
                complain("no buffer", &message);
                0
            })
    }

    fn update_buffer(&self, handle: u64, offset: usize, bytes: &[u8]) {
        if let Err(message) = self.state().write_buffer(handle, offset, bytes) {
            complain("a buffer was not written", &message);
        }
    }

    fn read_buffer(&self, handle: u64, offset: usize, output: &mut [u8]) {
        if let Err(message) = self.state().read_buffer(handle, offset, output) {
            complain("a buffer was not read", &message);
        }
    }

    fn destroy_buffer(&self, handle: u64) {
        self.state().drop_buffer(handle);
    }

    fn keeps_format(&self, pixel_format: usize) -> bool {
        vulkan_formats::stored(&self.device, pixel_format).is_some()
    }

    fn create_texture(&self, spec: &TextureSpec) -> u64 {
        self.state().make_texture(spec).unwrap_or_else(|message| {
            complain("no texture", &message);
            0
        })
    }

    fn create_view(&self, spec: &TextureSpec, place: ViewPlace) -> Option<u64> {
        self.state()
            .make_view(spec, place)
            .map_err(|message| complain("no texture view", &message))
            .ok()
    }

    fn upload_texture(
        &self,
        handle: u64,
        _spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        slice: usize,
        bytes: &[u8],
        bytes_per_row: usize,
        bytes_per_image: usize,
    ) {
        let mut state = self.state();
        let place = vulkan_transfer::Part { level, slice, region };
        let rows = vulkan_transfer::Rows {
            bytes_per_row,
            bytes_per_image,
        };
        if let Err(message) = vulkan_transfer::upload(&mut state, handle, place, bytes, rows) {
            complain("a texture was not written", &message);
        }
    }

    fn read_texture(
        &self,
        handle: u64,
        _spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        slice: usize,
        output: &mut [u8],
        bytes_per_row: usize,
        bytes_per_image: usize,
    ) -> bool {
        let mut state = self.state();
        let place = vulkan_transfer::Part { level, slice, region };
        let rows = vulkan_transfer::Rows {
            bytes_per_row,
            bytes_per_image,
        };
        match vulkan_transfer::read(&mut state, handle, place, output, rows) {
            Ok(()) => true,
            Err(message) => {
                complain("a texture was not read", &message);
                false
            }
        }
    }

    fn destroy_texture(&self, handle: u64) {
        self.state().drop_texture(handle);
    }

    fn create_sampler(&self, spec: &SamplerSpec) -> u64 {
        self.state().make_sampler(spec).unwrap_or_else(|message| {
            complain("no sampler", &message);
            0
        })
    }

    fn destroy_sampler(&self, handle: u64) {
        self.state().drop_sampler(handle);
    }

    fn create_render_pipeline(&self, spec: &RenderPipelineSpec) -> Result<u64, String> {
        self.state().make_render_pipeline(spec)
    }

    fn destroy_render_pipeline(&self, handle: u64) {
        self.state().drop_render_pipeline(handle);
    }

    fn create_compute_pipeline(&self, spec: &ComputePipelineSpec) -> Result<u64, String> {
        self.state().make_compute_pipeline(spec)
    }

    fn destroy_compute_pipeline(&self, handle: u64) {
        self.state().drop_compute_pipeline(handle);
    }

    fn most_group_threads(&self) -> usize {
        self.device.properties.limits.max_compute_work_group_invocations as usize
    }

    fn threads_in_step(&self) -> Option<usize> {
        let size = self.device.features.subgroup_size;
        (size > 0).then_some(size as usize)
    }

    fn execute_commands(&self, commands: &[RecordedCommand], presents: &[PresentRequest]) -> Result<Vec<bool>, String> {
        let outcome = self.run(commands);
        {
            // What was recorded before a failure is handed over too, so that its resources stay in step.
            let mut state = self.state();
            let handed = state.submit(None);
            state.collect();
            let device = Arc::clone(&state.device);
            state.store.save_if_due(&device);
            outcome.and(handed)?;
        }
        let shown = presents
            .iter()
            .map(|present| vulkan_present::present(self, present))
            .collect();
        Ok(shown)
    }

    fn present_texture(&self, request: &PresentRequest) -> bool {
        vulkan_present::present(self, request)
    }

    fn wait_until_done(&self) {
        let mark = {
            let mut state = self.state();
            if let Err(message) = state.submit(None) {
                complain("work was not handed over", &message);
            }
            state.timeline.submitted
        };
        self.wait_mark(mark);
        self.state().collect();
    }

    fn buffer_address(&self, handle: u64, offset: usize) -> u64 {
        let state = self.state();
        let found = state.buffers.get(&handle);
        found.map_or(0, |buffer| buffer.address + offset as u64)
    }

    fn place_of_address(&self, address: u64) -> (u64, usize) {
        self.state().buffer_at(address).unwrap_or((0, 0))
    }

    fn texture_name(&self, handle: u64) -> u64 {
        let state = self.state();
        let found = state.textures.get(&handle);
        found.map_or(0, |texture| u64::from(texture.place) + 1)
    }

    fn texture_of_name(&self, name: u64) -> u64 {
        let Some(place) = name.checked_sub(1).and_then(|place| u32::try_from(place).ok()) else {
            return 0;
        };
        self.state().texture_places.get(&place).copied().unwrap_or(0)
    }

    fn sampler_name(&self, handle: u64) -> u64 {
        let state = self.state();
        let found = state.samplers.get(&handle);
        found.map_or(0, |sampler| u64::from(sampler.place) + 1)
    }

    fn sampler_of_name(&self, name: u64) -> u64 {
        let state = self.state();
        let found = state
            .samplers
            .iter()
            .find(|(_, sampler)| u64::from(sampler.place) + 1 == name);
        found.map_or(0, |(&handle, _)| handle)
    }

    fn buffer_contents(&self, handle: u64) -> Option<*mut u8> {
        let state = self.state();
        state.buffers.get(&handle).map(|buffer| buffer.allocation.mapped)
    }

    fn completion_mark(&self) -> u64 {
        // What is still being recorded belongs to no command buffer that has run.
        self.state().timeline.submitted
    }

    fn is_done(&self, mark: u64) -> bool {
        let state = self.state();
        state.timeline.completed(&state.device) >= mark
    }

    fn wait_mark(&self, mark: u64) {
        // Waited without the lock, so that other threads can go on recording.
        let semaphore = self.state().timeline.semaphore;
        if let Err(error) = timeline::wait(&self.device, semaphore, mark) {
            let message = self.state().note(error);
            complain("waiting for the chip failed", &message);
        }
    }

    fn link_texture(&self, texture: u64, buffer: u64, offset: usize, bytes_per_row: usize) {
        if let Err(message) = self.state().link_texture(texture, buffer, offset, bytes_per_row) {
            complain("a texture does not follow its buffer", &message);
        }
    }
}
