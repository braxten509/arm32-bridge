//! Switching a thread to a Metal EGL context and restoring its prior context on drop.
//!
//! Used by `super::{gles_backend, gles_compile_pool}` around every piece of OpenGL work.
//! Uses `super::{gles_backend::GlesState, gles_symbols}` and `crate::apple::graphics::{eagl, opengl}`.
//!
//! Main parts, in order: `EglContextGuard` with `enter` and `enter_context`, and its drop restoration.

use super::gles_backend::GlesState;
use super::gles_symbols::{EGL_DRAW, EGL_READ};
use crate::apple::graphics::eagl::{self, eglGetCurrentContext, eglGetCurrentSurface, eglGetError, eglMakeCurrent};
use crate::apple::graphics::opengl;

/// RAII guard switching the calling thread to a Metal EGL context and restoring on drop.
pub(super) struct EglContextGuard {
    display: usize,
    previous_display: usize,
    previous_draw: usize,
    previous_read: usize,
    previous_context: usize,
    restored: bool,
}

impl EglContextGuard {
    /// Makes Metal's private drawing context current; `None` when there is none.
    pub(super) fn enter(state: &GlesState) -> Option<Self> {
        Self::enter_context(state.egl.display, state.offscreen_surface(), state.context)
    }

    /// Makes the given EGL `context` and `surface` current on `display`, restoring the caller on drop.
    pub(super) fn enter_context(display: usize, surface: usize, context: usize) -> Option<Self> {
        if context == 0 {
            return None;
        }
        eagl::detach_window_for_metal();
        let previous_context = unsafe { eglGetCurrentContext() };
        let previous_display = unsafe { opengl::eglGetCurrentDisplay() };
        let previous_draw = unsafe { eglGetCurrentSurface(EGL_DRAW) };
        let previous_read = unsafe { eglGetCurrentSurface(EGL_READ) };
        let ok = unsafe { eglMakeCurrent(display, surface, surface, context) };
        if ok == 0 {
            crate::log!("Metal: failed to bind private EGL context (error {:#x})", unsafe {
                eglGetError()
            });
            return None;
        }
        Some(Self {
            display,
            previous_display,
            previous_draw,
            previous_read,
            previous_context,
            restored: false,
        })
    }

    /// Restores the prior EGL context or unbinds this context; returns `false` if this context stays bound.
    pub(super) fn exit(mut self) -> bool {
        self.restore()
    }

    fn restore(&mut self) -> bool {
        if self.restored {
            return true;
        }
        self.restored = true;
        unsafe {
            if self.previous_context != 0 {
                let restore_display = if self.previous_display != 0 {
                    self.previous_display
                } else {
                    self.display
                };
                if eglMakeCurrent(
                    restore_display,
                    self.previous_draw,
                    self.previous_read,
                    self.previous_context,
                ) != 0
                {
                    return true;
                }
                crate::log!(
                    "Metal: failed to restore prior EGL context (error {:#x}); unbinding compile context",
                    eglGetError()
                );
            }
            if eglMakeCurrent(self.display, 0, 0, 0) != 0 {
                return true;
            }
            crate::log!("Metal: failed to unbind EGL context (error {:#x})", eglGetError());
            false
        }
    }
}

impl Drop for EglContextGuard {
    fn drop(&mut self) {
        let _ = self.restore();
    }
}
