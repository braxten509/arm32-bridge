//! The phone's one window: which thread may draw in it, and giving it up when the app goes away.
//!
//! Used by `super::{context, display, present}` and by Metal's presenter. Uses `super::display`'s EGL
//! calls and the main run loop.
//!
//! Main parts, in order: `Window` and its lock, taking it for one frame, asking the main thread to let
//! go of it, and putting another window in its place.

use super::context::detach_current_window;
use super::display::{eglDestroySurface, eglGetCurrentSurface, Display, Surface, EGL_DRAW};
use super::present::forget_waiting_frame;
use crate::apple::core_data::run_loop;
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
pub(crate) struct Window {
    pub(crate) surface: Surface,
    pub(super) display: Display,
    /// Only the main EAGL thread can keep the window bound between frames.
    pub(super) main_bound: bool,
    /// Once another thread presents, every presenter gives the surface back.
    pub(super) shared: bool,
    request_posted: bool,
}

static WINDOW: Mutex<Window> = Mutex::new(Window {
    surface: 0,
    display: 0,
    main_bound: false,
    shared: false,
    request_posted: false,
});

pub(super) fn lock_window() -> MutexGuard<'static, Window> {
    WINDOW.lock().unwrap()
}

/// Takes the window for one present, keeping it alive until the guard is dropped.
pub(crate) fn window_for_present() -> Option<MutexGuard<'static, Window>> {
    let mut window = lock_window();
    if window.surface == 0 {
        return None;
    }
    if !run_loop::is_main_thread() {
        window.shared = true;
        if window.main_bound {
            if !window.request_posted {
                window.request_posted = true;
                // The current thread cannot unbind another thread's EGL surface.
                run_loop::post(run_loop::Work::Native(Box::new(yield_main_window)));
            }
            // The main thread may be waiting on this worker. Its run loop
            // releases the surface when it can, and the next frame can claim it.
            return None;
        }
    }
    Some(window)
}

fn yield_main_window() {
    let mut window = lock_window();
    window.request_posted = false;
    if window.shared {
        detach_main_window(&mut window);
    }
}

fn detach_main_window(window: &mut Window) {
    if window.main_bound && detach_current_window() {
        window.main_bound = false;
        forget_waiting_frame();
    }
}

/// Releases an idle EAGL surface before a temporary Metal context takes over.
pub(crate) fn detach_window_for_metal() {
    if run_loop::is_main_thread() {
        detach_main_window(&mut lock_window());
    }
}

/// Replaces the active surface after any ongoing EGL drawing or swap has finished, returning the
/// current present generation recorded under the window lock.
pub(super) fn replace_window(surface: Surface) -> u64 {
    let mut window = lock_window();
    if surface == 0 {
        super::display::clear_native_window();
    }
    let generation = super::present::generation_under_window(&window);
    let old = std::mem::replace(&mut window.surface, surface);
    if surface == 0 {
        crate::apple::graphics::metal::notify_surface_lost();
    } else {
        crate::apple::graphics::metal::notify_surface_available();
    }
    if old == 0 || old == surface {
        return generation;
    }
    forget_waiting_frame();
    if window.main_bound {
        if run_loop::is_main_thread() {
            detach_current_window();
        } else {
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                if unsafe { eglGetCurrentSurface(EGL_DRAW) } == old {
                    detach_current_window();
                }
            })));
        }
        window.main_bound = false;
    }
    // EGL can defer freeing a current surface until its owning thread unbinds.
    // No presenter can start work against the old handle after it leaves this slot.
    unsafe { eglDestroySurface(window.display, old) };
    generation
}
