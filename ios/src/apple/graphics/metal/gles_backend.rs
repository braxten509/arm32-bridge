//! OpenGL ES 3 backend implementing `MetalBackend` on a dedicated private EGL context.
//!
//! Used by `super::backend` to manage GLES 3 buffers, textures, samplers, compiled shader
//! programs, and safe EGL context switching without disturbing OpenGL ES games on the calling thread.
//!
//! Uses `super::{backend, constants, gles_blit_compute, gles_draw, gles_present, gles_symbols,
//! gles_textures, MetalRegion}`, `crate::apple::graphics::{eagl, metal_shaders, opengl}`, and
//! `std::sync::Mutex`.
//!
//! Main parts, in order: shader constants, compiled pipeline and `GlesState` types,
//! `EglContextGuard`, `GlesBackend` implementing `MetalBackend`, and shader compile/link helpers.

use std::collections::HashMap;
use std::sync::Mutex;

use super::backend::{
    ColorAttachmentBlend, ComputePipelineSpec, MetalBackend, PresentRequest, RecordedCommand, RenderPipelineSpec,
    SamplerSpec, TextureSpec, VertexAttributeSpec, VertexLayoutSpec,
};
use super::constants::{
    pixel_format_info, COMPARE_NEVER, SAMPLER_FILTER_LINEAR, SAMPLER_MIP_LINEAR, SAMPLER_MIP_NEAREST,
};
use super::gles_shaders::{build_compute_pipeline, build_render_pipeline};
use super::gles_symbols::{
    glBufferData, glBufferSubData, glDeleteBuffers, glDeleteProgram, glDeleteSamplers, glDeleteTextures, glGenBuffers,
    glGenSamplers, glSamplerParameterf, glSamplerParameteri, gl_address_mode, gl_compare_func,
    EGL_CONTEXT_CLIENT_VERSION, EGL_DRAW, EGL_HEIGHT, EGL_NONE, EGL_READ, EGL_WIDTH, GL_ARRAY_BUFFER,
    GL_COMPARE_REF_TO_TEXTURE, GL_COPY_READ_BUFFER, GL_DYNAMIC_DRAW, GL_LINEAR, GL_LINEAR_MIPMAP_LINEAR,
    GL_LINEAR_MIPMAP_NEAREST, GL_MAJOR_VERSION, GL_MAP_READ_BIT, GL_MINOR_VERSION, GL_NEAREST,
    GL_NEAREST_MIPMAP_LINEAR, GL_NEAREST_MIPMAP_NEAREST, GL_TEXTURE_COMPARE_FUNC, GL_TEXTURE_COMPARE_MODE,
    GL_TEXTURE_MAG_FILTER, GL_TEXTURE_MAX_LOD, GL_TEXTURE_MIN_FILTER, GL_TEXTURE_MIN_LOD, GL_TEXTURE_WRAP_DEPTH,
    GL_TEXTURE_WRAP_HORIZONTAL, GL_TEXTURE_WRAP_VERTICAL, GL_UNIFORM_BUFFER_OFFSET_ALIGNMENT,
};
use super::gles_textures::{
    allocate_gl_texture, read_texture_with_current_context, upload_texture_with_current_context,
};
use super::{gles_blit_compute, gles_draw, gles_present, MetalRegion};
use crate::apple::graphics::eagl::{
    self, eglCreateContext, eglCreatePbufferSurface, eglDestroyContext, eglDestroySurface, eglGetCurrentContext,
    eglGetCurrentSurface, eglGetError, eglMakeCurrent, SharedEgl,
};
use crate::apple::graphics::metal_shaders::ShaderStage;
use crate::apple::graphics::opengl::{self, Enum};

const DEFAULT_UBO_ALIGNMENT: usize = 256;
const GL_SRGB8_ALPHA8: u32 = 0x8C43;

/// Cached GLES 3 UBO/SSBO binding for one Metal stage buffer slot.
pub(super) struct BoundBlockInfo {
    pub stage: ShaderStage,
    pub metal_index: usize,
    pub binding_point: u32,
    pub byte_size: usize,
}

/// Cached GLES 3 texture unit mapping for one Metal stage texture slot.
pub(super) struct BoundTextureInfo {
    pub stage: ShaderStage,
    pub metal_index: usize,
    pub texture_unit: u32,
    pub default_target: Enum,
    /// Set for a texture the shader writes: the format of the image unit it is bound to.
    pub image_format: Option<Enum>,
}

/// Compiled OpenGL ES 3 render program and its cached reflection/fixed-function state.
pub(super) struct CompiledRenderPipeline {
    pub program: u32,
    pub blocks: Vec<BoundBlockInfo>,
    pub textures: Vec<BoundTextureInfo>,
    pub vertex_attributes: Vec<VertexAttributeSpec>,
    pub vertex_layouts: Vec<VertexLayoutSpec>,
    pub shader_integer_locations: Vec<u32>,
    pub color_attachments: Vec<ColorAttachmentBlend>,
    pub alpha_to_coverage: bool,
    pub rasterization_enabled: bool,
}

/// Compiled OpenGL ES 3.1 compute program and its cached SSBO/texture bindings.
pub(super) struct CompiledComputePipeline {
    pub program: u32,
    pub blocks: Vec<BoundBlockInfo>,
    pub textures: Vec<BoundTextureInfo>,
}

/// Metadata stored per backend GLES 3 texture object.
pub(super) struct GlesTexture {
    pub gl_name: u32,
    pub target: Enum,
    pub srgb: bool,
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
    pub samplers: HashMap<u64, u32>,
    pub render_pipelines: HashMap<u64, CompiledRenderPipeline>,
    pub compute_pipelines: HashMap<u64, CompiledComputePipeline>,
    pub render_fbo: u32,
    pub read_fbo: u32,
    pub draw_fbo: u32,
    pub draw_vao: u32,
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
            samplers: HashMap::new(),
            render_pipelines: HashMap::new(),
            compute_pipelines: HashMap::new(),
            render_fbo: 0,
            read_fbo: 0,
            draw_fbo: 0,
            draw_vao: 0,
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
            crate::log!(
                "Metal: GLES {}.{} backend ready (UBO alignment {} bytes)",
                state.gles_major,
                state.gles_minor,
                state.ubo_alignment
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

    pub(super) fn scratch_ubo(&mut self, slot: usize) -> u32 {
        while self.scratch_ubos.len() <= slot {
            let mut buffer = 0;
            unsafe { glGenBuffers(1, &mut buffer) };
            self.scratch_ubos.push(buffer);
        }
        self.scratch_ubos[slot]
    }

    pub(super) fn scratch_vbo(&mut self, slot: usize) -> u32 {
        while self.scratch_vbos.len() <= slot {
            let mut buffer = 0;
            unsafe { glGenBuffers(1, &mut buffer) };
            self.scratch_vbos.push(buffer);
        }
        self.scratch_vbos[slot]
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
            let (gl_name, target) = allocate_gl_texture(spec);
            let handle = state.alloc_handle();
            let srgb = pixel_format_info(spec.pixel_format).gl_internal == GL_SRGB8_ALPHA8;
            state.textures.insert(handle, GlesTexture { gl_name, target, srgb });
            handle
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
            let Some(texture) = state.textures.get(&handle) else {
                return;
            };
            let (gl_name, target, read_fbo) = (texture.gl_name, texture.target, state.read_fbo);
            let Some(_guard) = EglContextGuard::enter(state) else {
                return;
            };
            read_texture_with_current_context(
                read_fbo,
                gl_name,
                target,
                spec,
                region,
                level,
                slice,
                output,
                bytes_per_row,
            );
        });
    }

    fn destroy_texture(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(texture) = state.textures.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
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
            let mut sampler = 0;
            let min_filter = match (spec.min_filter, spec.mip_filter) {
                (SAMPLER_FILTER_LINEAR, SAMPLER_MIP_LINEAR) => GL_LINEAR_MIPMAP_LINEAR,
                (SAMPLER_FILTER_LINEAR, SAMPLER_MIP_NEAREST) => GL_LINEAR_MIPMAP_NEAREST,
                (SAMPLER_FILTER_LINEAR, _) => GL_LINEAR,
                (_, SAMPLER_MIP_LINEAR) => GL_NEAREST_MIPMAP_LINEAR,
                (_, SAMPLER_MIP_NEAREST) => GL_NEAREST_MIPMAP_NEAREST,
                _ => GL_NEAREST,
            };
            let mag_filter = if spec.mag_filter == SAMPLER_FILTER_LINEAR {
                GL_LINEAR
            } else {
                GL_NEAREST
            };
            unsafe {
                glGenSamplers(1, &mut sampler);
                glSamplerParameteri(sampler, GL_TEXTURE_MIN_FILTER, min_filter);
                glSamplerParameteri(sampler, GL_TEXTURE_MAG_FILTER, mag_filter);
                glSamplerParameteri(sampler, GL_TEXTURE_WRAP_HORIZONTAL, gl_address_mode(spec.address_s));
                glSamplerParameteri(sampler, GL_TEXTURE_WRAP_VERTICAL, gl_address_mode(spec.address_t));
                glSamplerParameteri(sampler, GL_TEXTURE_WRAP_DEPTH, gl_address_mode(spec.address_r));
                glSamplerParameterf(sampler, GL_TEXTURE_MIN_LOD, spec.lod_min_clamp);
                glSamplerParameterf(sampler, GL_TEXTURE_MAX_LOD, spec.lod_max_clamp);
                if spec.compare_function != COMPARE_NEVER {
                    glSamplerParameteri(sampler, GL_TEXTURE_COMPARE_MODE, GL_COMPARE_REF_TO_TEXTURE);
                    glSamplerParameteri(
                        sampler,
                        GL_TEXTURE_COMPARE_FUNC,
                        gl_compare_func(spec.compare_function) as i32,
                    );
                }
            }
            let handle = state.alloc_handle();
            state.samplers.insert(handle, sampler);
            handle
        })
    }

    fn destroy_sampler(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(sampler) = state.samplers.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
                    unsafe { glDeleteSamplers(1, &sampler) };
                }
            }
        });
    }

    fn create_render_pipeline(&self, spec: &RenderPipelineSpec) -> Result<u64, String> {
        self.with_state(|state| {
            let Some(_guard) = EglContextGuard::enter(state) else {
                return Err("Metal EGL context unavailable".to_string());
            };
            let compiled = build_render_pipeline(spec)?;
            let handle = state.alloc_handle();
            state.render_pipelines.insert(handle, compiled);
            Ok(handle)
        })
    }

    fn destroy_render_pipeline(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(pipeline) = state.render_pipelines.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
                    unsafe { glDeleteProgram(pipeline.program) };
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
            let compiled = build_compute_pipeline(spec)?;
            let handle = state.alloc_handle();
            state.compute_pipelines.insert(handle, compiled);
            Ok(handle)
        })
    }

    fn destroy_compute_pipeline(&self, handle: u64) {
        self.with_state(|state| {
            if let Some(pipeline) = state.compute_pipelines.remove(&handle) {
                if let Some(_guard) = EglContextGuard::enter(state) {
                    unsafe { glDeleteProgram(pipeline.program) };
                }
            }
        });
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
                    RecordedCommand::Blit(actions) => gles_blit_compute::execute_blit_actions(state, actions),
                    RecordedCommand::Compute(actions) => gles_blit_compute::execute_compute_actions(state, actions),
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
