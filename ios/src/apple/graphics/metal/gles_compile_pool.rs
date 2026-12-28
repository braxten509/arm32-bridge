//! Pool of shared OpenGL ES 3 EGL contexts for parallel shader compilation and linking.
//!
//! Used by `super::gles_backend` so render and compute pipelines compile and link concurrently
//! without holding the main Metal backend state lock.
//!
//! Uses `super::{gles_context::EglContextGuard, gles_shaders::UnitLimits, gles_symbols}` and
//! `crate::apple::graphics::{eagl, opengl}`.
//!
//! Main parts, in order: pool size limits, `CompileInfo`, `CompilePool` and its lazy shared-context
//! checkout, and `CompileLease` which flushes shared objects and restores the calling thread on drop.

use std::ffi::CStr;
use std::sync::{Arc, Condvar, Mutex};

use super::backend::{ComputePipelineSpec, RenderPipelineSpec};
use super::gles_backend::{CompiledRenderPipeline, GlesBackend};
use super::gles_compute::CompiledComputePipeline;
use super::gles_context::EglContextGuard;
use super::gles_shaders::{build_render_pipeline, UnitLimits};
use super::gles_symbols::{EGL_CONTEXT_CLIENT_VERSION, EGL_HEIGHT, EGL_NONE, EGL_WIDTH};
use crate::apple::graphics::eagl::{
    eglCreateContext, eglCreatePbufferSurface, eglDestroyContext, eglDestroySurface, eglGetError, SharedEgl,
};
use crate::apple::graphics::opengl;

const GL_RENDERER: u32 = 0x1F01;
const MIN_POOL_CONTEXTS: usize = 1;
const MAX_POOL_CONTEXTS: usize = 6;

/// Immutable GLES capabilities copied once out of `GlesState` for lock-free pipeline compilation.
#[derive(Clone, Copy)]
pub(super) struct CompileInfo {
    pub egl: SharedEgl,
    pub share_context: usize,
    pub version: (i32, i32),
    pub unit_limits: UnitLimits,
    pub threaded_driver: bool,
}

/// Whether the current context's driver can work for several threads at the same time.
///
/// Drivers that hand every call over one connection to another process (virgl) mix up the
/// calls of two threads, so there everything stays on the drawing context.
pub(super) fn driver_takes_several_threads() -> bool {
    let name = unsafe { opengl::glGetString(GL_RENDERER) };
    if name.is_null() {
        return false;
    }
    let name = unsafe { CStr::from_ptr(name.cast()) }.to_string_lossy();
    let threaded = !name.to_ascii_lowercase().contains("virgl");
    if !threaded {
        crate::log!("Metal: {name} takes one thread at a time; pipelines compile on the drawing context");
    }
    threaded
}

struct CompileSlot {
    context: usize,
    pbuffer: usize,
}

impl CompileSlot {
    fn surface(&self, surfaceless: bool) -> usize {
        if surfaceless {
            0
        } else {
            self.pbuffer
        }
    }
}

struct PoolState {
    display: usize,
    free: Vec<CompileSlot>,
    created: usize,
    creation_failed: bool,
    fallback_logged: bool,
}

/// Bounded pool of shared EGL compile contexts created lazily up to half the CPU cores (1..=6).
pub(super) struct CompilePool {
    state: Mutex<PoolState>,
    available: Condvar,
    capacity: usize,
}

impl CompilePool {
    /// Creates an empty pool whose contexts are allocated on first pipeline compile demand.
    pub(super) fn new() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |count| count.get());
        let capacity = (cores / 2).clamp(MIN_POOL_CONTEXTS, MAX_POOL_CONTEXTS);
        Self {
            state: Mutex::new(PoolState {
                display: 0,
                free: Vec::new(),
                created: 0,
                creation_failed: false,
                fallback_logged: false,
            }),
            available: Condvar::new(),
            capacity,
        }
    }

    /// Runs `compile` on a shared compile context and passes the result to `store`, falling back to `fallback`.
    pub(super) fn build_and_store<Output>(
        &self,
        info: CompileInfo,
        compile: impl FnOnce() -> Result<Output, String>,
        store: impl FnOnce(Output) -> u64,
        fallback: impl FnOnce() -> Result<u64, String>,
    ) -> Result<u64, String> {
        if info.share_context == 0 {
            return Err("Metal EGL context unavailable".to_string());
        }
        if !info.threaded_driver {
            return fallback();
        }
        match self.run(info, compile) {
            Some(result) => Ok(store(result?)),
            None => fallback(),
        }
    }

    /// Runs `compile` on an exclusive shared compile context, flushing program objects before returning.
    ///
    /// Returns `None` if no shared compile context can be created or made current so the caller can
    /// fall back to the main Metal context.
    pub(super) fn run<Output>(
        &self,
        info: CompileInfo,
        compile: impl FnOnce() -> Result<Output, String>,
    ) -> Option<Result<Output, String>> {
        let lease = self.enter(info.egl, info.share_context)?;
        let result = compile();
        if result.is_ok() {
            lease.publish_programs();
        }
        drop(lease);
        Some(result)
    }

    /// Checks out a free compile context (creating one lazily if below capacity) and binds it.
    fn enter(&self, egl: SharedEgl, share_context: usize) -> Option<CompileLease<'_>> {
        if share_context == 0 {
            return None;
        }
        let slot = self.acquire_slot(egl, share_context)?;
        let surface = slot.surface(egl.surfaceless);
        let Some(guard) = EglContextGuard::enter_context(egl.display, surface, slot.context) else {
            self.release_slot(slot);
            return None;
        };
        Some(CompileLease {
            pool: self,
            slot: Some(slot),
            guard: Some(guard),
        })
    }

    fn acquire_slot(&self, egl: SharedEgl, share_context: usize) -> Option<CompileSlot> {
        let mut pool = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.display = egl.display;
        loop {
            if let Some(slot) = pool.free.pop() {
                return Some(slot);
            }
            if pool.created < self.capacity && !pool.creation_failed {
                pool.created += 1;
                drop(pool);
                match create_shared_slot(egl, share_context) {
                    Ok(slot) => return Some(slot),
                    Err(error) => {
                        pool = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        pool.created -= 1;
                        pool.creation_failed = true;
                        if pool.created == 0 {
                            if !pool.fallback_logged {
                                pool.fallback_logged = true;
                                crate::log!(
                                    "Metal: failed to create shared EGL compile context (error {error:#x}); falling back to single-context pipeline compilation"
                                );
                            }
                            self.available.notify_all();
                            return None;
                        }
                        self.available.notify_all();
                        continue;
                    }
                }
            }
            if pool.created == 0 {
                return None;
            }
            pool = self
                .available
                .wait(pool)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
        }
    }

    fn release_slot(&self, slot: CompileSlot) {
        let mut pool = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.free.push(slot);
        drop(pool);
        self.available.notify_one();
    }

    fn retire_slot(&self, _slot: CompileSlot) {
        let mut pool = self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.created = pool.created.saturating_sub(1);
        pool.creation_failed = true;
        if pool.created == 0 && !pool.fallback_logged {
            pool.fallback_logged = true;
            crate::log!(
                "Metal: retired shared EGL compile context after unbind failure; falling back to single-context pipeline compilation"
            );
        }
        drop(pool);
        self.available.notify_all();
    }
}

impl Drop for CompilePool {
    fn drop(&mut self) {
        let pool = self.state.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        for slot in pool.free.drain(..) {
            if slot.context != 0 {
                unsafe { eglDestroyContext(pool.display, slot.context) };
            }
            if slot.pbuffer != 0 {
                unsafe { eglDestroySurface(pool.display, slot.pbuffer) };
            }
        }
    }
}

/// Exclusive lease on one shared EGL compile context; unbinds and returns the slot even on panic.
struct CompileLease<'pool> {
    pool: &'pool CompilePool,
    slot: Option<CompileSlot>,
    guard: Option<EglContextGuard>,
}

impl CompileLease<'_> {
    /// Unbinds any active program and flushes completed link and uniform state to the sharegroup.
    fn publish_programs(&self) {
        unsafe {
            opengl::glUseProgram(0);
            opengl::glFinish();
        }
    }
}

impl Drop for CompileLease<'_> {
    fn drop(&mut self) {
        // Restore the calling thread's prior EGL context before returning this slot to other threads.
        let unbound = match self.guard.take() {
            Some(guard) => {
                unsafe { opengl::glUseProgram(0) };
                guard.exit()
            }
            None => true,
        };
        if let Some(slot) = self.slot.take() {
            if unbound {
                self.pool.release_slot(slot);
            } else {
                self.pool.retire_slot(slot);
            }
        }
    }
}

impl GlesBackend {
    /// Compiles and stores a render pipeline on a shared compile context, falling back if unavailable.
    pub(super) fn compile_render_pipeline(&self, spec: &RenderPipelineSpec) -> Result<u64, String> {
        let info = self.compile_info();
        self.compile_pool().build_and_store(
            info,
            || build_render_pipeline(spec, info.version, info.unit_limits),
            |compiled| self.store_render_pipeline(compiled),
            || {
                self.with_state(|state| {
                    let Some(_guard) = EglContextGuard::enter(state) else {
                        return Err("Metal EGL context unavailable".to_string());
                    };
                    let compiled =
                        build_render_pipeline(spec, (state.gles_major, state.gles_minor), state.unit_limits)?;
                    let handle = state.alloc_handle();
                    state.render_pipelines.insert(handle, Arc::new(compiled));
                    Ok(handle)
                })
            },
        )
    }

    /// Compiles and stores a compute pipeline on a shared compile context, falling back if unavailable.
    pub(super) fn compile_compute_pipeline(&self, spec: &ComputePipelineSpec) -> Result<u64, String> {
        let info = self.compile_info();
        if info.version < (3, 1) {
            return Err(format!(
                "Compute shaders require OpenGL ES 3.1+ (host is GLES {}.{})",
                info.version.0, info.version.1
            ));
        }
        self.compile_pool().build_and_store(
            info,
            || CompiledComputePipeline::new(spec, info.unit_limits),
            |compiled| self.store_compute_pipeline(compiled),
            || {
                self.with_state(|state| {
                    let Some(_guard) = EglContextGuard::enter(state) else {
                        return Err("Metal EGL context unavailable".to_string());
                    };
                    let compiled = CompiledComputePipeline::new(spec, state.unit_limits)?;
                    let handle = state.alloc_handle();
                    state.compute_pipelines.insert(handle, compiled);
                    Ok(handle)
                })
            },
        )
    }

    fn store_render_pipeline(&self, compiled: CompiledRenderPipeline) -> u64 {
        self.with_state(|state| {
            let handle = state.alloc_handle();
            state.render_pipelines.insert(handle, Arc::new(compiled));
            handle
        })
    }

    fn store_compute_pipeline(&self, compiled: CompiledComputePipeline) -> u64 {
        self.with_state(|state| {
            let handle = state.alloc_handle();
            state.compute_pipelines.insert(handle, compiled);
            handle
        })
    }
}

fn create_shared_slot(egl: SharedEgl, share_context: usize) -> Result<CompileSlot, i32> {
    let attributes = [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE];
    let context = unsafe { eglCreateContext(egl.display, egl.config, share_context, attributes.as_ptr()) };
    if context == 0 {
        return Err(unsafe { eglGetError() });
    }
    let pbuffer = if !egl.surfaceless {
        let surface = unsafe {
            eglCreatePbufferSurface(
                egl.display,
                egl.config,
                [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE].as_ptr(),
            )
        };
        if surface == 0 {
            let error = unsafe { eglGetError() };
            unsafe { eglDestroyContext(egl.display, context) };
            return Err(error);
        }
        surface
    } else {
        0
    };
    Ok(CompileSlot { context, pbuffer })
}
