//! OpenGL ES 3 backend implementing `MetalBackend` on a dedicated private EGL context.
//!
//! Used by `super::backend` to manage GLES 3 buffers, textures, samplers, compiled shader
//! programs, and safe EGL context switching without disturbing OpenGL ES games on the calling thread.
//!
//! Uses `super::{backend, constants, gles_blit, gles_compute, gles_draw, gles_present,
//! gles_readback, gles_samplers, gles_shaders, gles_symbols, gles_textures, MetalRegion}`, `crate::apple::graphics::{eagl, metal_shaders, opengl}`, and
//! `std::sync::Mutex`.
//!
//! Main parts, in order: shader constants, compiled pipeline and `GlesState` types,
//! `EglContextGuard`, `GlesBackend` implementing `MetalBackend`, and shader compile/link helpers.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::backend::{
    ColorAttachmentBlend, ComputePipelineSpec, MetalBackend, PresentRequest, RecordedCommand, RenderPipelineSpec,
    SamplerSpec, TextureSpec, VertexAttributeSpec, VertexLayoutSpec,
};
use super::gles_compute::{
    CompiledComputePipeline, ComputeLimits, GL_BUFFER_UPDATE_BARRIER_BIT, GL_FRAMEBUFFER_BARRIER_BIT,
    GL_TEXTURE_FETCH_BARRIER_BIT, GL_TEXTURE_UPDATE_BARRIER_BIT,
};
use super::gles_corners::TurnedDraws;
use super::gles_held::HeldCopies;
use super::gles_images::RenderImages;
use super::gles_readback::{read_texture, NumberReader};
use super::gles_samplers::Samplers;
use super::gles_shaders::{build_render_pipeline, UnitLimits};
use super::gles_state::DrawAbilities;
use super::gles_symbols::{
    glBufferData, glBufferSubData, glDeleteBuffers, glDeleteProgram, glDeleteTextures, glGenBuffers,
    EGL_CONTEXT_CLIENT_VERSION, EGL_DRAW, EGL_HEIGHT, EGL_NONE, EGL_READ, EGL_WIDTH, GL_ARRAY_BUFFER,
    GL_COPY_READ_BUFFER, GL_DYNAMIC_DRAW, GL_MAJOR_VERSION, GL_MAP_READ_BIT, GL_MINOR_VERSION,
    GL_UNIFORM_BUFFER_OFFSET_ALIGNMENT,
};
use super::gles_textures::{allocate_gl_texture, describe_texture, upload_texture_with_current_context};
use super::gles_views::{add_mirror, add_shared, make_view, refresh, written, ViewPlace, Views};
use super::gles_visibility::Visibility;
use super::{gles_blit, gles_compute, gles_draw, gles_present, MetalRegion};
use crate::apple::graphics::eagl::{
    self, eglCreateContext, eglCreatePbufferSurface, eglDestroyContext, eglDestroySurface, eglGetCurrentContext,
    eglGetCurrentSurface, eglGetError, eglMakeCurrent, SharedEgl,
};
use crate::apple::graphics::metal_shaders::{HeldResource, SamplerChoice, ShaderStage};
use crate::apple::graphics::opengl::{self, Enum};

const DEFAULT_UBO_ALIGNMENT: usize = 256;

/// Cached GLES 3 UBO/SSBO binding for one Metal stage buffer slot.
pub(super) struct BoundBlockInfo {
    pub stage: ShaderStage,
    pub metal_index: usize,
    pub binding_point: u32,
    pub byte_size: usize,
    /// True when backed by a `std430` shader storage buffer instead of a `std140` uniform block.
    pub is_storage: bool,
    /// Uniform location of the starting word offset for a `std430` storage buffer, or -1.
    pub start_location: i32,
}

/// Cached GLES 3 texture unit mapping for one Metal stage texture slot.
pub(super) struct BoundTextureInfo {
    pub stage: ShaderStage,
    pub metal_index: usize,
    pub texture_unit: u32,
    pub default_target: Enum,
    /// Which sampler it is looked at with, and whether that compares depths.
    pub sampler: SamplerChoice,
    pub compares: bool,
    /// The uniform that wants its number of levels, or -1.
    pub levels_location: i32,
    /// Set for a texture the shader writes: the image unit it is bound to.
    pub image_unit: Option<u32>,
}

/// Compiled OpenGL ES 3 render program and its cached reflection/fixed-function state.
pub(super) struct CompiledRenderPipeline {
    pub program: u32,
    /// A value that is not blended can differ between corners; see `gles_corners`.
    pub turns_corners: bool,
    pub writes_layer: bool,
    pub writes_viewport: bool,
    /// What each stage takes out of argument buffers.
    pub held: Vec<(ShaderStage, Vec<HeldResource>)>,
    pub blocks: Vec<BoundBlockInfo>,
    pub textures: Vec<BoundTextureInfo>,
    pub vertex_attributes: Vec<VertexAttributeSpec>,
    pub vertex_layouts: Vec<VertexLayoutSpec>,
    pub shader_integer_locations: Vec<u32>,
    /// Uniforms for draw offsets, layered/viewport pass selection, and MSAA sample positions, or -1.
    pub first_instance_location: i32,
    pub first_vertex_location: i32,
    pub target_layer_location: i32,
    pub target_viewport_location: i32,
    pub sample_positions_location: i32,
    pub color_attachments: Vec<ColorAttachmentBlend>,
    pub alpha_to_coverage: bool,
    pub rasterization_enabled: bool,
    /// How many clipping planes the vertex shader sets.
    pub clip_planes: u32,
    /// For shaders that write textures, whose pixel formats their source has to name.
    pub images: Option<RenderImages>,
}

/// Metadata stored per backend GLES 3 texture object.
pub(super) struct GlesTexture {
    pub gl_name: u32,
    pub target: Enum,
    /// Original Metal-mapped GL internal format before any image storage substitution.
    pub original_internal: Enum,
    /// The actual GL internal format allocated (may be a GLES image substitute).
    pub stored_internal: Enum,
    pub srgb: bool,
    /// Whether OpenGL can smooth it.
    pub smoothable: bool,
    pub levels: i32,
}

/// Metadata stored per backend GLES 3 buffer object.
pub(super) struct GlesBuffer {
    pub gl_name: u32,
    pub length: usize,
}

/// Mutable state owned exclusively under the Metal backend mutex.
pub(super) struct GlesState {
    pub egl: SharedEgl,
    pub context: usize,
    pub pbuffer: usize,
    pub gles_major: i32,
    pub gles_minor: i32,
    pub ubo_alignment: usize,
    pub next_handle: u64,
    pub buffers: HashMap<u64, GlesBuffer>,
    pub textures: HashMap<u64, GlesTexture>,
    pub samplers: Samplers,
    pub render_pipelines: HashMap<u64, Arc<CompiledRenderPipeline>>,
    pub compute_pipelines: HashMap<u64, CompiledComputePipeline>,
    pub render_fbo: u32,
    /// How many color slots of `render_fbo` the last pass left something in.
    pub colors_attached: usize,
    pub read_fbo: u32,
    pub draw_fbo: u32,
    pub draw_vao: u32,
    pub draw_abilities: DrawAbilities,
    pub compute_limits: ComputeLimits,
    pub unit_limits: UnitLimits,
    /// Pending GLES memory barrier bits for incoherent SSBO or image writes not yet synchronized.
    pub pending_barrier_bits: u32,
    pub number_reader: NumberReader,
    pub turned_draws: TurnedDraws,
    pub held_copies: HeldCopies,
    pub views: Views,
    pub visibility: Visibility,
    pub scratch_ubos: Vec<u32>,
    pub scratch_vbos: Vec<u32>,
    pub present_program: u32,
    pub present_turn_uniform: i32,
    pub present_sampler_uniform: i32,
    pub present_encode_uniform: i32,
    pub present_vao: u32,
}

impl GlesState {
    fn initialize() -> Self {
        let egl = eagl::shared_egl();
        let attributes = [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE];
        let context = unsafe { eglCreateContext(egl.display, egl.config, 0, attributes.as_ptr()) };
        if context == 0 {
            crate::log!("Metal: failed to create EGL ES 3 context (error {:#x})", unsafe {
                eglGetError()
            });
        }
        let pbuffer = if !egl.surfaceless && context != 0 {
            unsafe {
                eglCreatePbufferSurface(
                    egl.display,
                    egl.config,
                    [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE].as_ptr(),
                )
            }
        } else {
            0
        };
        let mut state = Self {
            egl,
            context,
            pbuffer,
            gles_major: 3,
            gles_minor: 0,
            ubo_alignment: DEFAULT_UBO_ALIGNMENT,
            next_handle: 1,
            buffers: HashMap::new(),
            textures: HashMap::new(),
            samplers: Samplers::default(),
            render_pipelines: HashMap::new(),
            compute_pipelines: HashMap::new(),
            render_fbo: 0,
            colors_attached: 0,
            read_fbo: 0,
            draw_fbo: 0,
            draw_vao: 0,
            draw_abilities: DrawAbilities::default(),
            compute_limits: ComputeLimits::default(),
            unit_limits: UnitLimits::default(),
            pending_barrier_bits: 0,
            number_reader: NumberReader::default(),
            turned_draws: TurnedDraws::default(),
            held_copies: HeldCopies::default(),
            views: Views::default(),
            visibility: Visibility::default(),
            scratch_ubos: Vec::new(),
            scratch_vbos: Vec::new(),
            present_program: 0,
            present_turn_uniform: -1,
            present_sampler_uniform: -1,
            present_encode_uniform: -1,
            present_vao: 0,
        };
        if let Some(_guard) = EglContextGuard::enter(&state) {
            unsafe {
                let (mut major, mut minor, mut align) = (3, 0, DEFAULT_UBO_ALIGNMENT as i32);
                opengl::glGetIntegerv(GL_MAJOR_VERSION, &mut major);
                opengl::glGetIntegerv(GL_MINOR_VERSION, &mut minor);
                opengl::glGetIntegerv(GL_UNIFORM_BUFFER_OFFSET_ALIGNMENT, &mut align);
                state.gles_major = major;
                state.gles_minor = minor;
                state.ubo_alignment = align.max(1) as usize;
                opengl::glGenFramebuffers(1, &mut state.render_fbo);
                opengl::glGenFramebuffers(1, &mut state.read_fbo);
                opengl::glGenFramebuffers(1, &mut state.draw_fbo);
                opengl::glGenVertexArrays(1, &mut state.draw_vao);
            }
            state.draw_abilities = DrawAbilities::find((state.gles_major, state.gles_minor));
            state.unit_limits = UnitLimits::read((state.gles_major, state.gles_minor));
            if (state.gles_major, state.gles_minor) >= (3, 1) {
                state.compute_limits = ComputeLimits::read();
            }
            crate::log!(
                "Metal: GLES {}.{} backend ready (UBO alignment {} bytes, textures {}/{}/{}/{} combined, images {})",
                state.gles_major,
                state.gles_minor,
                state.ubo_alignment,
                state.unit_limits.vertex_textures,
                state.unit_limits.fragment_textures,
                state.unit_limits.compute_textures,
                state.unit_limits.combined_textures,
                state.unit_limits.image_units
            );
        }
        state
    }

    fn alloc_handle(&mut self) -> u64 {
        let handle = self.next_handle;
        self.next_handle += 1;
        handle
    }

    pub(super) fn offscreen_surface(&self) -> usize {
        if self.egl.surfaceless {
            0
        } else {
            self.pbuffer
        }
    }
}

impl Drop for GlesState {
    fn drop(&mut self) {
        if self.context != 0 {
            unsafe { eglDestroyContext(self.egl.display, self.context) };
        }
        if self.pbuffer != 0 {
            unsafe { eglDestroySurface(self.egl.display, self.pbuffer) };
        }
    }
}

/// RAII guard switching the calling thread to Metal's private EGL context and restoring on drop.
struct EglContextGuard {
    display: usize,
    previous_display: usize,
    previous_draw: usize,
    previous_read: usize,
    previous_context: usize,
}

impl EglContextGuard {
    fn enter(state: &GlesState) -> Option<Self> {
        if state.context == 0 {
            return None;
        }
        eagl::detach_window_for_metal();
        let previous_context = unsafe { eglGetCurrentContext() };
        let previous_display = unsafe { opengl::eglGetCurrentDisplay() };
        let previous_draw = unsafe { eglGetCurrentSurface(EGL_DRAW) };
        let previous_read = unsafe { eglGetCurrentSurface(EGL_READ) };
        let surface = state.offscreen_surface();
        let ok = unsafe { eglMakeCurrent(state.egl.display, surface, surface, state.context) };
        if ok == 0 {
            crate::log!("Metal: failed to bind private EGL context (error {:#x})", unsafe {
                eglGetError()
            });
            return None;
        }
        Some(Self {
            display: state.egl.display,
            previous_display,
            previous_draw,
            previous_read,
            previous_context,
        })
    }
}

impl Drop for EglContextGuard {
    fn drop(&mut self) {
        unsafe {
            if self.previous_context != 0 {
                let restore_display = if self.previous_display != 0 {
                    self.previous_display
                } else {
                    self.display
                };
                let _ = eglMakeCurrent(
                    restore_display,
                    self.previous_draw,
                    self.previous_read,
                    self.previous_context,
                );
            } else {
                let _ = eglMakeCurrent(self.display, 0, 0, 0);
            }
        }
    }
}

/// Process-wide OpenGL ES 3 Metal backend synchronized behind one mutex.
pub(super) struct GlesBackend {
    state: Mutex<Option<GlesState>>,
}

impl GlesBackend {
    pub(super) fn new() -> Self {
        Self {
            state: Mutex::new(None),
        }
    }

    fn with_state<Output>(&self, action: impl FnOnce(&mut GlesState) -> Output) -> Output {
        let mut guard = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let state = guard.get_or_insert_with(GlesState::initialize);
        action(state)
    }
}

impl MetalBackend for GlesBackend {
    fn create_buffer(&self, length: usize, initial_bytes: Option<&[u8]>) -> u64 {
        self.with_state(|state| {
            let Some(_guard) = EglContextGuard::enter(state) else {
                return 0;
            };
            let mut gl_name = 0;
            let alloc_length = length.max(1);
            unsafe {
                glGenBuffers(1, &mut gl_name);
                opengl::glBindBuffer(GL_ARRAY_BUFFER, gl_name);
                if let Some(bytes) = initial_bytes {
                    if bytes.len() >= alloc_length {
                        glBufferData(GL_ARRAY_BUFFER, alloc_length as isize, bytes.as_ptr(), GL_DYNAMIC_DRAW);
                    } else {
                        let mut padded = vec![0u8; alloc_length];
                        padded[..bytes.len()].copy_from_slice(bytes);
                        glBufferData(GL_ARRAY_BUFFER, alloc_length as isize, padded.as_ptr(), GL_DYNAMIC_DRAW);
                    }
                } else {
                    let zeros = vec![0u8; alloc_length];
                    glBufferData(GL_ARRAY_BUFFER, alloc_length as isize, zeros.as_ptr(), GL_DYNAMIC_DRAW);
                }
                opengl::glBindBuffer(GL_ARRAY_BUFFER, 0);
            }
            let handle = state.alloc_handle();
            state.buffers.insert(handle, GlesBuffer { gl_name, length });
            handle
        })
    }

    fn update_buffer(&self, handle: u64, offset: usize, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.with_state(|state| {
            let Some(buffer) = state.buffers.get(&handle) else {
                return;
            };
            let gl_name = buffer.gl_name;
            let max_copy = buffer.length.saturating_sub(offset).min(bytes.len());
            if max_copy == 0 {
                return;
            }
            let Some(_guard) = EglContextGuard::enter(state) else {
                return;
            };
            state.sync_writes(GL_BUFFER_UPDATE_BARRIER_BIT);
            state.turned_draws.forget(handle);
            state.held_copies.update(handle, offset, &bytes[..max_copy]);
            unsafe {
                opengl::glBindBuffer(GL_ARRAY_BUFFER, gl_name);
                glBufferSubData(GL_ARRAY_BUFFER, offset as isize, max_copy as isize, bytes.as_ptr());
                opengl::glBindBuffer(GL_ARRAY_BUFFER, 0);
            }
        });
    }

    fn read_buffer(&self, handle: u64, offset: usize, output: &mut [u8]) {
        if output.is_empty() {
            return;
        }
        self.with_state(|state| {
            let Some(buffer) = state.buffers.get(&handle) else {
                return;
            };
            let gl_name = buffer.gl_name;
            let max_copy = buffer.length.saturating_sub(offset).min(output.len());
            if max_copy == 0 {
                return;
            }
            let Some(_guard) = EglContextGuard::enter(state) else {
                return;
            };
            state.sync_writes(GL_BUFFER_UPDATE_BARRIER_BIT);
            unsafe {
                opengl::glBindBuffer(GL_COPY_READ_BUFFER, gl_name);
                let mapped =
                    opengl::glMapBufferRange(GL_COPY_READ_BUFFER, offset as isize, max_copy as isize, GL_MAP_READ_BIT);
                if mapped != 0 {
                    output[..max_copy].copy_from_slice(std::slice::from_raw_parts(mapped as *const u8, max_copy));
                    opengl::glUnmapBuffer(GL_COPY_READ_BUFFER);
                }
                opengl::glBindBuffer(GL_COPY_READ_BUFFER, 0);
            }
        });
    }

    fn destroy_buffer(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(buffer) = state.buffers.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
                    state.turned_draws.forget(handle);
                    state.held_copies.forget(handle);
                    unsafe { glDeleteBuffers(1, &buffer.gl_name) };
                }
            }
        });
    }

    fn create_texture(&self, spec: &TextureSpec) -> u64 {
        self.with_state(|state| {
            let Some(_guard) = EglContextGuard::enter(state) else {
                return 0;
            };
            let (gl_name, target) = allocate_gl_texture(spec, (state.gles_major, state.gles_minor));
            let handle = state.alloc_handle();
            state.textures.insert(handle, describe_texture(gl_name, target, spec));
            handle
        })
    }

    fn create_view(&self, spec: &TextureSpec, place: ViewPlace) -> Option<u64> {
        self.with_state(|state| {
            let _guard = EglContextGuard::enter(state)?;
            let (texture, is_mirror) = make_view(state, spec, place)?;
            let handle = state.alloc_handle();
            state.textures.insert(handle, texture);
            if is_mirror {
                add_mirror(state, handle, spec, place);
            } else {
                add_shared(state, handle, place);
            }
            Some(handle)
        })
    }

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
    ) {
        self.with_state(|state| {
            let Some(texture) = state.textures.get(&handle) else {
                return;
            };
            let (gl_name, target) = (texture.gl_name, texture.target);
            let Some(_guard) = EglContextGuard::enter(state) else {
                return;
            };
            state.sync_writes(GL_TEXTURE_UPDATE_BARRIER_BIT);
            refresh(state, handle);
            upload_texture_with_current_context(
                gl_name,
                target,
                spec,
                region,
                level,
                slice,
                bytes,
                bytes_per_row,
                bytes_per_image,
            );
            written(state, handle);
        });
    }

    fn read_texture(
        &self,
        handle: u64,
        spec: &TextureSpec,
        region: MetalRegion,
        level: usize,
        slice: usize,
        output: &mut [u8],
        bytes_per_row: usize,
        _bytes_per_image: usize,
    ) {
        self.with_state(|state| {
            if let Some(_guard) = EglContextGuard::enter(state) {
                state.sync_writes(
                    GL_FRAMEBUFFER_BARRIER_BIT | GL_TEXTURE_FETCH_BARRIER_BIT | GL_TEXTURE_UPDATE_BARRIER_BIT,
                );
                refresh(state, handle);
                read_texture(state, handle, spec, region, level, slice, output, bytes_per_row);
            }
        });
    }

    fn destroy_texture(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(texture) = state.textures.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
                    state.views.forget(handle);
                    unsafe { glDeleteTextures(1, &texture.gl_name) };
                }
            }
        });
    }

    fn create_sampler(&self, spec: &SamplerSpec) -> u64 {
        self.with_state(|state| {
            let Some(_guard) = EglContextGuard::enter(state) else {
                return 0;
            };
            let handle = state.alloc_handle();
            state.samplers.add(handle, spec.clone());
            handle
        })
    }

    fn destroy_sampler(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(_guard) = EglContextGuard::enter(state) {
                state.samplers.remove(handle);
            }
        });
    }

    fn create_render_pipeline(&self, spec: &RenderPipelineSpec) -> Result<u64, String> {
        self.with_state(|state| {
            let Some(_guard) = EglContextGuard::enter(state) else {
                return Err("Metal EGL context unavailable".to_string());
            };
            let compiled = build_render_pipeline(spec, (state.gles_major, state.gles_minor), state.unit_limits)?;
            let handle = state.alloc_handle();
            state.render_pipelines.insert(handle, Arc::new(compiled));
            Ok(handle)
        })
    }

    fn destroy_render_pipeline(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(pipeline) = state.render_pipelines.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
                    if pipeline.program != 0 {
                        unsafe { glDeleteProgram(pipeline.program) };
                    }
                    for program in pipeline.images.iter().flat_map(|images| images.programs()) {
                        unsafe { glDeleteProgram(program) };
                    }
                }
            }
        });
    }

    fn create_compute_pipeline(&self, spec: &ComputePipelineSpec) -> Result<u64, String> {
        self.with_state(|state| {
            if state.gles_major < 3 || (state.gles_major == 3 && state.gles_minor < 1) {
                return Err(format!(
                    "Compute shaders require OpenGL ES 3.1+ (host is GLES {}.{})",
                    state.gles_major, state.gles_minor
                ));
            }
            let Some(_guard) = EglContextGuard::enter(state) else {
                return Err("Metal EGL context unavailable".to_string());
            };
            let compiled = CompiledComputePipeline::new(spec, state.unit_limits)?;
            let handle = state.alloc_handle();
            state.compute_pipelines.insert(handle, compiled);
            Ok(handle)
        })
    }

    fn destroy_compute_pipeline(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(pipeline) = state.compute_pipelines.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
                    pipeline.delete();
                }
            }
        });
    }

    fn most_group_threads(&self) -> usize {
        self.with_state(|state| state.compute_limits.group_threads)
    }

    fn threads_in_step(&self) -> Option<usize> {
        self.with_state(|state| state.compute_limits.threads_in_step)
    }

    fn execute_commands(&self, commands: &[RecordedCommand], presents: &[PresentRequest]) -> Result<(), String> {
        self.with_state(|state| {
            let Some(_guard) = EglContextGuard::enter(state) else {
                return Err("Metal EGL context unavailable".to_string());
            };
            for command in commands {
                match command {
                    RecordedCommand::RenderPass { pass, actions } => {
                        gles_draw::execute_render_pass(state, pass, actions)
                    }
                    RecordedCommand::Blit(actions) => gles_blit::execute_blit_actions(state, actions),
                    RecordedCommand::Compute(actions) => gles_compute::execute_compute_actions(state, actions),
                }
            }
            for request in presents {
                gles_present::present_drawable_texture(state, request);
            }
            Ok(())
        })
    }

    fn present_texture(&self, request: &PresentRequest) {
        self.with_state(|state| {
            if let Some(_guard) = EglContextGuard::enter(state) {
                gles_present::present_drawable_texture(state, request);
            }
        });
    }
}
