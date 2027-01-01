//! Internal Metal execution backend trait and backend-agnostic command/resource descriptors.
//!
//! Used by all Metal Objective-C modules (`buffers_textures`, `commands`, `compute_blit_encoder`,
//! `device`, `layer_view`, `library_pipeline`, `render_encoder`) so the Objective-C layer never
//! depends directly on OpenGL ES 3 or Vulkan, the two ways that carry it out.
//!
//! Uses `super::{constants, gles_backend, MetalClearColor, MetalOrigin, MetalRegion, MetalScissorRect,
//! MetalSize, MetalViewport}`, `crate::apple::graphics::metal_shaders::TranslatedFunction`, and
//! `crate::apple_objects::runtime::Id`.
//!
//! Main parts, in order: resource/pipeline spec types, command recording types, `MetalBackend`
//! trait definition, and the `backend()`, `own_backend()` and `vulkan()` accessors.

use super::backend_extras::{FactorBuffer, PatchDraw, PipelineExtras};
use super::constants::{
    BLEND_FACTOR_ONE, BLEND_FACTOR_ZERO, BLEND_OPERATION_ADD, COLOR_WRITE_MASK_ALL, COMPARE_ALWAYS, COMPARE_NEVER,
    LOAD_ACTION_DONT_CARE, PIXEL_FORMAT_BGRA8_UNORM, SAMPLER_ADDRESS_CLAMP_TO_EDGE, SAMPLER_BORDER_TRANSPARENT_BLACK,
    SAMPLER_FILTER_NEAREST, SAMPLER_MIP_NOT_MIPMAPPED, STENCIL_KEEP, STEP_FUNCTION_PER_VERTEX, STORAGE_MODE_SHARED,
    STORE_ACTION_DONT_CARE, TEXTURE_TYPE_TWO_DIMENSIONAL, TEXTURE_USAGE_SHADER_READ,
};
use super::draws_from_buffers::{CountsPlace, IndexList};
use super::gles_backend::GlesBackend;
use super::gles_held::{address_of, place_of};
use super::gles_views::ViewPlace;
use super::gles_visibility::VisibilityTarget;
use super::vulkan_backend::VulkanBackend;
use super::{MetalClearColor, MetalOrigin, MetalRegion, MetalScissorRect, MetalSize, MetalViewport};
use crate::apple::graphics::metal_shaders::{LinkedFunction, TranslatedFunction};
use crate::apple::graphics::vulkan::device::Features;
use crate::apple_objects::runtime::Id;
use std::sync::OnceLock;

/// Specification for allocating a backend GPU texture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TextureSpec {
    pub texture_type: usize,
    pub pixel_format: usize,
    pub width: usize,
    pub height: usize,
    pub depth: usize,
    pub mipmap_level_count: usize,
    pub sample_count: usize,
    pub array_length: usize,
    pub storage_mode: usize,
    pub usage: usize,
    /// Where a shader gets each channel from.
    pub channels: Channels,
}

impl Default for TextureSpec {
    fn default() -> Self {
        Self {
            texture_type: TEXTURE_TYPE_TWO_DIMENSIONAL,
            pixel_format: PIXEL_FORMAT_BGRA8_UNORM,
            width: 1,
            height: 1,
            depth: 1,
            mipmap_level_count: 1,
            sample_count: 1,
            array_length: 1,
            storage_mode: STORAGE_MODE_SHARED,
            usage: TEXTURE_USAGE_SHADER_READ,
            channels: OWN_CHANNELS,
        }
    }
}

/// `MTLTextureSwizzleChannels`: red, green, blue and alpha, each as an `MTLTextureSwizzle`.
pub(crate) type Channels = [u8; 4];
/// Each channel is the texture's own.
pub(crate) const OWN_CHANNELS: Channels = [2, 3, 4, 5];

/// What a shader sees when it asks `outer` of a texture that already changes its channels as `inner` says.
pub(super) fn channels_within(outer: Channels, inner: Channels) -> Channels {
    outer.map(|channel| match channel.checked_sub(OWN_CHANNELS[0]) {
        Some(place) => inner.get(usize::from(place)).copied().unwrap_or(channel),
        None => channel,
    })
}

/// Specification for allocating a backend GPU sampler object.
#[derive(Clone, Debug)]
pub(super) struct SamplerSpec {
    pub min_filter: usize,
    pub mag_filter: usize,
    pub mip_filter: usize,
    pub max_anisotropy: usize,
    pub address_s: usize,
    pub address_t: usize,
    pub address_r: usize,
    pub border_color: usize,
    pub normalized_coordinates: bool,
    pub lod_min_clamp: f32,
    pub lod_max_clamp: f32,
    pub compare_function: usize,
}

impl Default for SamplerSpec {
    fn default() -> Self {
        Self {
            min_filter: SAMPLER_FILTER_NEAREST,
            mag_filter: SAMPLER_FILTER_NEAREST,
            mip_filter: SAMPLER_MIP_NOT_MIPMAPPED,
            max_anisotropy: 1,
            address_s: SAMPLER_ADDRESS_CLAMP_TO_EDGE,
            address_t: SAMPLER_ADDRESS_CLAMP_TO_EDGE,
            address_r: SAMPLER_ADDRESS_CLAMP_TO_EDGE,
            border_color: SAMPLER_BORDER_TRANSPARENT_BLACK,
            normalized_coordinates: true,
            lod_min_clamp: 0.0,
            lod_max_clamp: f32::MAX,
            compare_function: COMPARE_NEVER,
        }
    }
}

/// Vertex attribute layout entry extracted from `MTLVertexDescriptor`.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct VertexAttributeSpec {
    pub location: u32,
    pub format: usize,
    pub offset: usize,
    pub buffer_index: usize,
}

/// Vertex buffer stride and instancing rule extracted from `MTLVertexDescriptor`.
#[derive(Clone, Copy, Debug)]
pub(super) struct VertexLayoutSpec {
    pub buffer_index: usize,
    pub stride: usize,
    pub step_function: usize,
    pub step_rate: usize,
}

impl Default for VertexLayoutSpec {
    fn default() -> Self {
        Self {
            buffer_index: 0,
            stride: 0,
            step_function: STEP_FUNCTION_PER_VERTEX,
            step_rate: 1,
        }
    }
}

/// Per-color-attachment blend and color-mask state from `MTLRenderPipelineColorAttachmentDescriptor`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ColorAttachmentBlend {
    pub blending_enabled: bool,
    pub source_rgb_factor: usize,
    pub destination_rgb_factor: usize,
    pub rgb_operation: usize,
    pub source_alpha_factor: usize,
    pub destination_alpha_factor: usize,
    pub alpha_operation: usize,
    pub write_mask: usize,
}

impl Default for ColorAttachmentBlend {
    fn default() -> Self {
        Self {
            blending_enabled: false,
            source_rgb_factor: BLEND_FACTOR_ONE,
            destination_rgb_factor: BLEND_FACTOR_ZERO,
            rgb_operation: BLEND_OPERATION_ADD,
            source_alpha_factor: BLEND_FACTOR_ONE,
            destination_alpha_factor: BLEND_FACTOR_ZERO,
            alpha_operation: BLEND_OPERATION_ADD,
            write_mask: COLOR_WRITE_MASK_ALL,
        }
    }
}

/// Compiled shader pair and fixed-function state for `MTLRenderPipelineState`.
#[derive(Clone, Debug)]
pub(super) struct RenderPipelineSpec {
    pub vertex_function: TranslatedFunction,
    pub fragment_function: Option<TranslatedFunction>,
    pub vertex_attributes: Vec<VertexAttributeSpec>,
    pub vertex_layouts: Vec<VertexLayoutSpec>,
    pub color_attachments: Vec<ColorAttachmentBlend>,
    pub alpha_to_coverage: bool,
    pub rasterization_enabled: bool,
    pub extras: PipelineExtras,
}

/// Compiled compute shader specification for `MTLComputePipelineState`.
#[derive(Clone, Debug)]
pub(super) struct ComputePipelineSpec {
    pub compute_function: TranslatedFunction,
    /// The functions its function tables can hold. Vulkan only.
    pub linked: Vec<LinkedFunction>,
}

/// Per-face stencil test and operation rules from `MTLStencilDescriptor`.
#[derive(Clone, Copy, Debug)]
pub(super) struct StencilOpSpec {
    pub compare_function: usize,
    pub stencil_failure: usize,
    pub depth_failure: usize,
    pub depth_stencil_pass: usize,
    pub read_mask: u32,
    pub write_mask: u32,
}

impl Default for StencilOpSpec {
    fn default() -> Self {
        Self {
            compare_function: COMPARE_ALWAYS,
            stencil_failure: STENCIL_KEEP,
            depth_failure: STENCIL_KEEP,
            depth_stencil_pass: STENCIL_KEEP,
            read_mask: u32::MAX,
            write_mask: u32::MAX,
        }
    }
}

/// Combined depth and stencil pipeline state from `MTLDepthStencilDescriptor`.
#[derive(Clone, Copy, Debug)]
pub(super) struct DepthStencilSpec {
    pub depth_compare: usize,
    pub depth_write_enabled: bool,
    pub front_stencil: Option<StencilOpSpec>,
    pub back_stencil: Option<StencilOpSpec>,
}

impl Default for DepthStencilSpec {
    fn default() -> Self {
        Self {
            depth_compare: COMPARE_ALWAYS,
            depth_write_enabled: false,
            front_stencil: None,
            back_stencil: None,
        }
    }
}

/// One color, depth, or stencil attachment in a recorded render pass.
#[derive(Clone, Debug)]
pub(super) struct RenderAttachmentSpec {
    pub texture_handle: u64,
    pub texture_spec: TextureSpec,
    pub level: usize,
    pub slice: usize,
    pub resolve_handle: Option<u64>,
    pub resolve_level: usize,
    pub resolve_slice: usize,
    pub resolve_filter: usize,
    pub load_action: usize,
    pub store_action: usize,
    pub clear_color: MetalClearColor,
    pub clear_depth: f64,
    pub clear_stencil: u32,
}

impl Default for RenderAttachmentSpec {
    fn default() -> Self {
        Self {
            texture_handle: 0,
            texture_spec: TextureSpec::default(),
            level: 0,
            slice: 0,
            resolve_handle: None,
            resolve_level: 0,
            resolve_slice: 0,
            resolve_filter: 0,
            load_action: LOAD_ACTION_DONT_CARE,
            store_action: STORE_ACTION_DONT_CARE,
            clear_color: MetalClearColor::default(),
            clear_depth: 1.0,
            clear_stencil: 0,
        }
    }
}

/// Recorded attachments and dimensions for one `MTLRenderCommandEncoder`.
#[derive(Clone, Debug, Default)]
pub(super) struct RenderPassSpec {
    pub color_attachments: Vec<Option<RenderAttachmentSpec>>,
    pub depth_attachment: Option<RenderAttachmentSpec>,
    pub stencil_attachment: Option<RenderAttachmentSpec>,
    pub width: usize,
    pub height: usize,
    pub render_target_array_length: usize,
    /// Where in a pixel each sample lies, when the game places them itself.
    pub sample_positions: Vec<[f32; 2]>,
    /// `imageblockSampleLength`: bytes of a sample's record in an imageblock the shaders lay out.
    pub imageblock_length: usize,
}

/// Bound buffer source for a vertex, fragment, or compute buffer slot.
#[derive(Clone, Debug)]
pub(super) enum BoundBuffer {
    DeviceBuffer {
        handle: u64,
        offset: usize,
        total_length: usize,
    },
    InlineBytes(Vec<u8>),
}

/// One recorded draw or state-change command inside a render pass.
#[derive(Clone, Debug)]
pub(super) enum RenderAction {
    SetPipeline(u64),
    SetDepthStencil(DepthStencilSpec),
    SetViewport(MetalViewport),
    SetViewports(Vec<MetalViewport>),
    SetScissor(MetalScissorRect),
    SetScissors(Vec<MetalScissorRect>),
    SetCullMode(usize),
    /// Triangles are drawn as their edges only.
    SetFillLines(bool),
    /// A vertex buffer's stride, given with the buffer instead of by the pipeline.
    SetVertexStride {
        index: usize,
        stride: usize,
    },
    SetFrontFacing(usize),
    SetDepthBias {
        bias: f32,
        slope_scale: f32,
        clamp: f32,
    },
    /// Pixels nearer or farther than the range are drawn at its ends instead of cut off.
    SetDepthClamp(bool),
    /// Asks whether the draws that follow can be seen, or stops asking.
    SetVisibility(Option<VisibilityTarget>),
    SetBlendColor([f32; 4]),
    SetStencilReference {
        front: u32,
        back: u32,
    },
    SetVertexBuffer {
        index: usize,
        binding: Option<BoundBuffer>,
    },
    SetVertexBufferOffset {
        index: usize,
        offset: usize,
    },
    SetVertexTexture {
        index: usize,
        handle: u64,
        texture_type: usize,
    },
    SetVertexSampler {
        index: usize,
        handle: u64,
    },
    SetFragmentBuffer {
        index: usize,
        binding: Option<BoundBuffer>,
    },
    SetFragmentBufferOffset {
        index: usize,
        offset: usize,
    },
    SetFragmentTexture {
        index: usize,
        handle: u64,
        texture_type: usize,
    },
    SetFragmentSampler {
        index: usize,
        handle: u64,
    },
    DrawPrimitives {
        primitive_type: usize,
        vertex_start: usize,
        vertex_count: usize,
        instance_count: usize,
        base_instance: usize,
    },
    DrawIndexedPrimitives {
        primitive_type: usize,
        index_count: usize,
        index_type: usize,
        index_buffer_handle: u64,
        index_buffer_offset: usize,
        instance_count: usize,
        base_vertex: isize,
        base_instance: usize,
    },
    /// A draw whose counts are read from a buffer when its turn comes.
    DrawFromBuffer {
        primitive_type: usize,
        indices: Option<IndexList>,
        counts: CountsPlace,
    },
    /// Actions after which the encoder's state is as it was before them.
    Group(Vec<RenderAction>),
    /// Vertex amplification: `views` layers drawn at once from `first` on. Vulkan only.
    SetAmplification {
        views: u32,
        first: u32,
    },
    SetTessellationFactors(FactorBuffer),
    SetTessellationScale(f32),
    /// Vulkan only.
    DrawPatches(PatchDraw),
    /// Ensures earlier shader writes in the pass are visible to later draws.
    MemoryBarrier,
    /// Dispatches a tile compute kernel mid-pass, then restores the render framebuffer.
    DispatchTile {
        actions: Vec<ComputeAction>,
        /// The tile's size in pixels.
        tile: [u32; 2],
    },
    /// Fails the command buffer with the given error message.
    Fail(String),
}

/// One recorded blit operation inside an `MTLBlitCommandEncoder`.
#[derive(Clone, Debug)]
pub(super) enum BlitAction {
    CopyBufferToBuffer {
        source_handle: u64,
        source_offset: usize,
        destination_handle: u64,
        destination_offset: usize,
        size: usize,
    },
    CopyBufferToTexture {
        source_handle: u64,
        source_offset: usize,
        source_bytes_per_row: usize,
        source_bytes_per_image: usize,
        source_size: MetalSize,
        destination_handle: u64,
        destination_spec: TextureSpec,
        destination_slice: usize,
        destination_level: usize,
        destination_origin: MetalOrigin,
    },
    CopyTextureToBuffer {
        source_handle: u64,
        source_spec: TextureSpec,
        source_slice: usize,
        source_level: usize,
        source_origin: MetalOrigin,
        source_size: MetalSize,
        destination_handle: u64,
        destination_offset: usize,
        destination_bytes_per_row: usize,
        destination_bytes_per_image: usize,
    },
    CopyTextureToTexture {
        source_handle: u64,
        source_slice: usize,
        source_level: usize,
        source_origin: MetalOrigin,
        source_size: MetalSize,
        destination_handle: u64,
        destination_slice: usize,
        destination_level: usize,
        destination_origin: MetalOrigin,
    },
    GenerateMipmaps {
        texture_handle: u64,
    },
    FillBuffer {
        buffer_handle: u64,
        location: usize,
        length: usize,
        value: u8,
    },
}

/// One recorded compute command inside an `MTLComputeCommandEncoder`.
#[derive(Clone, Debug)]
pub(super) enum ComputeAction {
    SetPipeline(u64),
    SetBuffer {
        index: usize,
        binding: Option<BoundBuffer>,
    },
    SetBufferOffset {
        index: usize,
        offset: usize,
    },
    SetTexture {
        index: usize,
        handle: u64,
        texture_type: usize,
    },
    SetSampler {
        index: usize,
        handle: u64,
    },
    /// How many bytes the threads of a group share at this index.
    SetSharedMemory {
        index: usize,
        length: usize,
    },
    /// The six words of the stage-in region: its origin, then its size.
    SetStageInRegion(BoundBuffer),
    Dispatch {
        threads: MetalSize,
        per_group: MetalSize,
    },
    /// Like `Dispatch`, with the number of groups in a buffer.
    DispatchFromBuffer {
        counts: CountsPlace,
        per_group: MetalSize,
    },
    /// Like `Dispatch`, with both grid thread count and threadgroup size in a buffer.
    DispatchThreadsFromBuffer {
        counts: CountsPlace,
    },
    /// Ensures earlier shader/buffer writes are visible to subsequent dispatches.
    MemoryBarrier,
}

/// Top-level command batch recorded into an `MTLCommandBuffer`.
#[derive(Clone, Debug)]
pub(super) enum RecordedCommand {
    RenderPass {
        pass: Box<RenderPassSpec>,
        actions: Vec<RenderAction>,
    },
    Blit(Vec<BlitAction>),
    Compute(Vec<ComputeAction>),
    /// Work the processor does between the commands before and after it.
    Processor(ProcessorStep),
}

/// Work recorded among a buffer's commands that the processor runs in its turn.
///
/// The backend's lock is free while it runs, so it may read and write textures and buffers.
#[derive(Clone)]
pub(super) struct ProcessorStep(pub std::sync::Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for ProcessorStep {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ProcessorStep")
    }
}

/// Request to present a `CAMetalDrawable` texture to its `CAMetalLayer` window or PNG capture.
#[derive(Clone, Copy, Debug)]
pub(super) struct PresentRequest {
    pub texture_handle: u64,
    pub width: usize,
    pub height: usize,
    pub pixel_format: usize,
    pub layer: Id,
    /// Open `CATransaction` captured on the submitting thread when `presentsWithTransaction` is enabled.
    pub transaction_id: Option<u64>,
}

/// Abstract GPU execution backend consumed by the Metal Objective-C layer.
pub(super) trait MetalBackend: Send + Sync {
    fn create_buffer(&self, length: usize, initial_bytes: Option<&[u8]>) -> u64;
    /// Whether a texture of this format can be kept at all; Metal gives no texture for the others.
    fn keeps_format(&self, _pixel_format: usize) -> bool {
        true
    }

    fn update_buffer(&self, handle: u64, offset: usize, bytes: &[u8]);

    /// Several updates, each of a buffer from an offset on, for less than one at a time costs.
    fn update_buffers(&self, updates: &[(u64, usize, &[u8])]) {
        for (handle, offset, bytes) in updates {
            self.update_buffer(*handle, *offset, bytes);
        }
    }

    fn read_buffer(&self, handle: u64, offset: usize, output: &mut [u8]);
    fn destroy_buffer(&self, handle: u64);

    fn create_texture(&self, spec: &TextureSpec) -> u64;
    /// A texture that shows a part of another, or `None` when the chip cannot do that.
    fn create_view(&self, spec: &TextureSpec, place: ViewPlace) -> Option<u64>;
    #[allow(clippy::too_many_arguments)]
    fn upload_texture(
        &self,
        handle: u64,
        spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        slice: usize,
        bytes: &[u8],
        bytes_per_row: usize,
        bytes_per_image: usize,
    );
    #[allow(clippy::too_many_arguments)]
    fn read_texture(
        &self,
        handle: u64,
        spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        slice: usize,
        output: &mut [u8],
        bytes_per_row: usize,
        bytes_per_image: usize,
    ) -> bool;
    fn destroy_texture(&self, handle: u64);

    fn create_sampler(&self, spec: &SamplerSpec) -> u64;
    fn destroy_sampler(&self, handle: u64);

    fn create_render_pipeline(&self, spec: &RenderPipelineSpec) -> Result<u64, String>;
    fn destroy_render_pipeline(&self, handle: u64);

    fn create_compute_pipeline(&self, spec: &ComputePipelineSpec) -> Result<u64, String>;
    fn destroy_compute_pipeline(&self, handle: u64);
    /// The most threads one compute group may have.
    fn most_group_threads(&self) -> usize;

    /// How many threads of a kernel run in step, where that is known.
    fn threads_in_step(&self) -> Option<usize> {
        None
    }

    fn execute_commands(&self, commands: &[RecordedCommand], presents: &[PresentRequest]) -> Result<Vec<bool>, String>;
    fn present_texture(&self, request: &PresentRequest) -> bool;
    /// Returns once the chip has finished everything it was given.
    fn wait_until_done(&self);

    /// The 64-bit number a shader holds for a place in a buffer, and `gpuAddress` answers.
    fn buffer_address(&self, handle: u64, offset: usize) -> u64 {
        address_of(handle, offset)
    }

    /// The buffer and the place in it that such a number stands for.
    fn place_of_address(&self, address: u64) -> (u64, usize) {
        place_of(address)
    }

    /// The 8 bytes that name a texture in argument buffers (`gpuResourceID`); 0 for none.
    fn texture_name(&self, handle: u64) -> u64 {
        handle
    }

    /// The texture that such a name stands for.
    fn texture_of_name(&self, name: u64) -> u64 {
        name
    }

    /// The 8 bytes that name a sampler in argument buffers; 0 for none.
    fn sampler_name(&self, handle: u64) -> u64 {
        handle
    }

    /// The sampler that such a name stands for.
    fn sampler_of_name(&self, name: u64) -> u64 {
        name
    }

    /// Where the processor finds a buffer's own bytes, when the chip reads the very same.
    ///
    /// With `None` the Metal objects keep their own copy and send it over.
    fn buffer_contents(&self, _handle: u64) -> Option<*mut u8> {
        None
    }

    /// A mark for all work handed over so far.
    fn completion_mark(&self) -> u64 {
        0
    }

    /// Whether the chip has done all work up to a mark.
    fn is_done(&self, _mark: u64) -> bool {
        true
    }

    /// Returns once it has. Where reading a result back waits by itself, there is nothing to do.
    fn wait_mark(&self, _mark: u64) {}

    /// Has a texture show the bytes a buffer holds from `offset` on, as linear textures do.
    fn link_texture(&self, _texture: u64, _buffer: u64, _offset: usize, _bytes_per_row: usize) {}
}

/// The backend of the game's Metal objects: the way `METAL_WAY` chose, settled once per process.
pub(super) fn backend() -> &'static dyn MetalBackend {
    match vulkan() {
        Some(vulkan) => vulkan,
        None => own_backend(),
    }
}

static OWN_BACKEND: OnceLock<GlesBackend> = OnceLock::new();
static CHOSEN_VULKAN: OnceLock<Option<VulkanBackend>> = OnceLock::new();

/// The backend of the pictures and scenes this project draws with its own shaders: always OpenGL ES.
pub(super) fn own_backend() -> &'static GlesBackend {
    OWN_BACKEND.get_or_init(GlesBackend::new)
}

/// Re-presents the last presented Metal drawable onto a new or resized window, if available.
pub(crate) fn replay_last_frame(expected_generation: u64) -> crate::apple::graphics::eagl::ReplayOutcome {
    if let Some(vulkan) = CHOSEN_VULKAN.get().and_then(Option::as_ref) {
        return super::vulkan_present::replay_last_frame(vulkan, expected_generation);
    }
    OWN_BACKEND
        .get()
        .map_or(crate::apple::graphics::eagl::ReplayOutcome::Failed, |gles| {
            gles.replay_last_frame(expected_generation).outcome()
        })
}

/// What the chip has, when the game's Metal runs over Vulkan.
pub(super) fn chip_features() -> Option<Features> {
    vulkan().map(|vulkan| vulkan.device.features)
}

/// The Vulkan backend, when the game's Metal runs over it.
pub(super) fn vulkan() -> Option<&'static VulkanBackend> {
    CHOSEN_VULKAN.get_or_init(VulkanBackend::chosen).as_ref()
}
