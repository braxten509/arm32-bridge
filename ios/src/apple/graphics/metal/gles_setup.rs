//! Starts and ends the OpenGL ES 3 Metal backend's state: its own EGL context and first objects.
//!
//! Used by `super::gles_backend`, which holds the [`GlesState`] built here under its lock.
//! The context is made once, on first use, and destroyed with the state.

use std::collections::HashMap;

use super::gles_backend::GlesState;
use super::gles_compile_pool::driver_takes_several_threads;
use super::gles_compute::ComputeLimits;
use super::gles_context::EglContextGuard;
use super::gles_corners::TurnedDraws;
use super::gles_depth_resolve::DepthResolvers;
use super::gles_framebuffers::Framebuffers;
use super::gles_held::HeldCopies;
use super::gles_joined_depth::DepthPairs;
use super::gles_readback::NumberReader;
use super::gles_samplers::Samplers;
use super::gles_shaders::UnitLimits;
use super::gles_state::DrawAbilities;
use super::gles_symbols::{
    EGL_CONTEXT_CLIENT_VERSION, EGL_HEIGHT, EGL_NONE, EGL_WIDTH, GL_MAJOR_VERSION, GL_MINOR_VERSION,
    GL_UNIFORM_BUFFER_OFFSET_ALIGNMENT,
};
use super::gles_uniforms::UniformStream;
use super::gles_views::Views;
use super::gles_visibility::Visibility;
use super::transfer_layout::CompressedBlocks;
use crate::apple::graphics::eagl::{
    self, eglCreateContext, eglCreatePbufferSurface, eglDestroyContext, eglDestroySurface, eglGetError,
};
use crate::apple::graphics::opengl;

const DEFAULT_UBO_ALIGNMENT: usize = 256;

impl GlesState {
    pub(super) fn initialize() -> Self {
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
            framebuffers: Framebuffers::default(),
            read_fbo: 0,
            draw_fbo: 0,
            draw_vao: 0,
            draw_abilities: DrawAbilities::default(),
            compute_limits: ComputeLimits::default(),
            unit_limits: UnitLimits::default(),
            threaded_driver: false,
            pending_barrier_bits: 0,
            number_reader: NumberReader::default(),
            depth_pairs: DepthPairs::default(),
            depth_resolvers: DepthResolvers::default(),
            compressed_blocks: CompressedBlocks::default(),
            turned_draws: TurnedDraws::default(),
            held_copies: HeldCopies::default(),
            views: Views::default(),
            visibility: Visibility::default(),
            scratch_ubos: Vec::new(),
            uniform_stream: UniformStream::default(),
            scratch_vbos: Vec::new(),
            present_program: 0,
            present_turn_uniform: -1,
            present_sampler_uniform: -1,
            present_encode_uniform: -1,
            present_vao: 0,
            last_presented: None,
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
                opengl::glGenFramebuffers(1, &mut state.read_fbo);
                opengl::glGenFramebuffers(1, &mut state.draw_fbo);
                opengl::glGenVertexArrays(1, &mut state.draw_vao);
            }
            state.draw_abilities = DrawAbilities::find((state.gles_major, state.gles_minor));
            state.unit_limits = UnitLimits::read((state.gles_major, state.gles_minor));
            state.threaded_driver = driver_takes_several_threads();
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

    pub(super) fn alloc_handle(&mut self) -> u64 {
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
