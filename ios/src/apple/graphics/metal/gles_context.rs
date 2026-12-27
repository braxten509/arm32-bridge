//! Switching a thread to Metal's private EGL context and back.
//!
//! Used by `super::gles_backend` around every piece of OpenGL work. Uses `super::gles_backend::GlesState`
//! and `crate::apple::graphics::{eagl, opengl}`.
//!
//! Main parts, in order: `EglContextGuard` with `enter`, and what its drop puts back.

use super::gles_backend::GlesState;
use super::gles_symbols::{EGL_DRAW, EGL_READ};
use crate::apple::graphics::eagl::{self, eglGetCurrentContext, eglGetCurrentSurface, eglGetError, eglMakeCurrent};
use crate::apple::graphics::opengl;

/// RAII guard switching the calling thread to Metal's private EGL context and restoring on drop.
pub(super) struct EglContextGuard {
    display: usize,
    previous_display: usize,
    previous_draw: usize,
    previous_read: usize,
    previous_context: usize,
}

impl EglContextGuard {
    /// Makes the private context current; `None` when there is none.
    pub(super) fn enter(state: &GlesState) -> Option<Self> {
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
