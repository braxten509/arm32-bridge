//! Frame presentation coordination, layer arbitration, swap pacing, and slow-frame logging.
//!
//! Used by `super::{capture, context, display, eagl_tests, mod, present_es1, present_es3}`,
//! `crate::apple::core_data::run_loop::loop_core`, `crate::apple::graphics::pictures`,
//! `crate::apple::screens::touch`, and `crate::loader::report`.
//!
//! Uses `super::{capture, context, display, present_es1, present_es3}`,
//! `crate::apple::core_data::run_loop`, `crate::apple::graphics`, `crate::apple::screens::views`, and
//! `crate::loader::report`.
//!
//! Main parts, in order: frame-pacing constants and layer/frame statics, public queries and
//! deferred swap entry (`shown_frame_layer`, `show_waiting_frame`, `frames_shown`), sibling buffer
//! registration and `presentRenderbuffer:` handler, and private arbitration and gap-timing helpers.

use super::capture::{layer_turn, turn_for_picture};
use super::context::{hidden_surface, state_of, WINDOW_OWNER};
use super::display::{
    egl, eglGetCurrentSurface, eglGetError, eglMakeCurrent, eglSwapBuffers, Egl, Surface, EGL_DRAW, SHOWN_SURFACE,
    WINDOW_SURFACE,
};
use super::present_es1::present_es1;
use super::present_es3::present_es3;
use crate::apple::core_data::run_loop;
use crate::apple::graphics::frame_slots::{FrameSlots, FrameSources};
use crate::apple::graphics::{frame_power, layers, opengl, pictures};
use crate::apple::screens::views;
use crate::apple_objects::runtime::{Id, Sel};
use crate::loader::report;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Gaps longer than this between shown frames are logged as slow frames.
const SLOW_FRAME_MS: f64 = 50.0;
const INITIAL_LOGGED_FRAMES: usize = 3;
const DEFAULT_MARK_EVERY: usize = 300;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// Maps each `(context, renderbuffer)` pair to its `CAEAGLLayer` from `renderbufferStorage:fromDrawable:`.
static BUFFER_LAYERS: Mutex<Vec<((usize, u32), Id)>> = Mutex::new(Vec::new());
/// Arbitrates which active renderbuffer's frames reach the shared window.
static SOURCES: Mutex<FrameSources> = Mutex::new(FrameSources::new());
/// Pacing state for deferred main-thread swaps when two drawers share the window.
static WAITING: Mutex<Option<FrameSlots>> = Mutex::new(None);
static FRAMES: AtomicUsize = AtomicUsize::new(0);
static SLOW_FRAMES: AtomicUsize = AtomicUsize::new(0);
/// Timestamp of the last shown frame, cleared while the app is backgrounded.
static LAST_FRAME_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);

/// Returns the view-backed `CAEAGLLayer` whose frame currently owns the window, if any.
///
/// On iOS a presented frame becomes the layer's contents and shows only while that layer does;
/// `pictures` composites over it whenever the layer is hidden.
pub fn shown_frame_layer() -> Option<Id> {
    let (layer, renderbuffer) = SOURCES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .front()?;
    (renderbuffer == 0 && layers::view_of(layer) != 0).then_some(layer)
}

/// Swaps a deferred main-thread frame once its hold window expires, returning the next due time.
pub fn show_waiting_frame() -> Option<f64> {
    WAITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|slots| slots.due_at())?;
    let window = WINDOW_SURFACE.load(Ordering::SeqCst);
    if window == 0 || unsafe { eglGetCurrentSurface(EGL_DRAW) } != window {
        // No window, or it moved to another context: the next frame takes its place.
        frame_wait(|slots| slots.forget());
        return None;
    }
    if frame_wait(|slots| slots.due(run_loop::media_time())) {
        unsafe { eglSwapBuffers(egl().display, window) };
    }
    frame_wait(|slots| slots.due_at())
}

/// Returns the total number of frames presented so far.
pub fn frames_shown() -> usize {
    FRAMES.load(Ordering::Relaxed)
}

/// Arbitrates and begins presenting a Metal frame for `layer`, returning its 1-based frame index.
pub(crate) fn begin_metal_frame(layer: Id) -> Option<usize> {
    let view = if layer != 0 { layers::view_of(layer) } else { 0 };
    let on_screen = view == 0
        || frames_show(
            views::window_of(view) != 0,
            (layer != 0).then(|| pictures::gl_committed(layer)).flatten(),
        );
    let source = (layer, 0);
    {
        let mut sources = SOURCES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = sources.front();
        if !sources.shows(source, run_loop::media_time(), on_screen) {
            return None;
        }
        if before != Some(source) {
            pictures::draw_soon();
        }
    }
    Some(FRAMES.fetch_add(1, Ordering::Relaxed) + 1)
}

/// Records slow-frame timing, periodic logs, and `IOS_FRAME_LIMIT` after a Metal frame presents.
pub(crate) fn finish_metal_frame(frame: usize, width: i32, height: i32) {
    let slow_frames = note_frame_gap(frame);
    static MARK_EVERY: OnceLock<usize> = OnceLock::new();
    let mark_every = *MARK_EVERY.get_or_init(|| {
        std::env::var("IOS_FRAME_MARK_EVERY")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|&count| count > 0)
            .unwrap_or(DEFAULT_MARK_EVERY)
    });
    if frame <= INITIAL_LOGGED_FRAMES || frame.is_multiple_of(mark_every) {
        crate::log!(
            "graphics: metal frame {frame} shown ({width}x{height}) at {:.1} s, {slow_frames} slow so far",
            report::seconds_since_start()
        );
    }
    if let Some(limit) = std::env::var("IOS_FRAME_LIMIT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
    {
        if frame >= limit {
            crate::log!("graphics: {frame} frames shown; stopping as asked (IOS_FRAME_LIMIT)");
            report::finish(0);
        }
    }
}

pub(super) fn remember_buffer_layer(context: Id, renderbuffer: u32, layer: Id) {
    let mut stored = BUFFER_LAYERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    stored.retain(|(buffer, _)| *buffer != (context, renderbuffer));
    stored.push(((context, renderbuffer), layer));
}

pub(super) fn find_buffer_for_layer(layer: Id) -> Option<(Id, u32)> {
    BUFFER_LAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|(_, found)| *found == layer)
        .map(|&(buffer, _)| buffer)
}

pub(super) fn forget_waiting_frame() {
    frame_wait(|slots| slots.forget());
}

pub(super) fn clear_last_frame_time() {
    *LAST_FRAME_AT.lock().unwrap() = None;
}

/// Swaps the drawn frame immediately, or defers it when two main-thread drawers share the window.
pub(super) unsafe fn show_frame(egl: &Egl, window: Surface) {
    let main = run_loop::is_main_thread();
    if frame_wait(|slots| slots.after_draw(run_loop::media_time(), main)) {
        unsafe { eglSwapBuffers(egl.display, window) };
    }
}

/// Decides whether a GL view's frames should reach the screen based on picture-list commits.
///
/// Once picture lists have been committed, a GL layer shows from the commit that adds it until the
/// commit that removes it; before any commit, it shows while attached to a window.
pub(super) fn frames_show(in_window: bool, committed: Option<bool>) -> bool {
    committed.unwrap_or(in_window)
}

/// `presentRenderbuffer:`: blits or draws the bound renderbuffer to the host window (or PNG dump).
pub(super) extern "C" fn present(this: Id, _: Sel, _target: opengl::Enum) -> bool {
    // An older screen's buffer still drawing while a newer one has the
    // window: its frame stays off the screen, as its layer would be fading
    // out behind the new one on an iPhone.
    let mut renderbuffer = 0;
    unsafe { opengl::glGetIntegerv(opengl::RENDERBUFFER_BINDING, &mut renderbuffer) };
    let (source, on_screen) = frame_source((this, renderbuffer as u32));
    {
        let mut sources = SOURCES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let before = sources.front();
        if !sources.shows(source, run_loop::media_time(), on_screen) {
            return true;
        }
        if before != Some(source) {
            // A new layer's frame: the picture list says so soon (pictures.rs gl_shown).
            pictures::draw_soon();
        }
    }
    let egl = egl();
    let frame = FRAMES.fetch_add(1, Ordering::Relaxed) + 1;
    let mut state = state_of(this).lock().unwrap();
    let (width, height) = state.size;
    let window = WINDOW_SURFACE.load(Ordering::SeqCst);
    let current = unsafe { eglGetCurrentSurface(EGL_DRAW) };
    if window != 0 && current != window {
        // A context without the window shows a frame: it takes the window
        // over (rare: games show frames from their screen context), or the
        // app came back with a new window.
        WINDOW_OWNER.store(this, Ordering::SeqCst);
        // A context's first surface sets its viewport and scissor box to the
        // surface's size (EGL); the game's own ones stay.
        let (mut viewport, mut scissor) = ([0; 4], [0; 4]);
        unsafe {
            opengl::glGetIntegerv(opengl::VIEWPORT, viewport.as_mut_ptr());
            opengl::glGetIntegerv(opengl::SCISSOR_BOX, scissor.as_mut_ptr());
        }
        if unsafe { eglMakeCurrent(egl.display, window, window, state.egl) } == 0 {
            crate::log!(
                "graphics: frame {frame} can't be shown: the window is in use (EGL error {:#x})",
                unsafe { eglGetError() }
            );
            SOURCES
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .let_go(source);
            return false;
        }
        unsafe {
            opengl::glViewport(viewport[0], viewport[1], viewport[2], viewport[3]);
            opengl::glScissor(scissor[0], scissor[1], scissor[2], scissor[3]);
        }
    } else if egl.has_window
        && window == 0
        && WINDOW_OWNER.load(Ordering::SeqCst) == this
        && current != 0
        && current != state.pbuffer
    {
        // The app went away: let go of the old window.
        let hidden = if egl.surfaceless {
            0
        } else {
            hidden_surface(egl, &mut state)
        };
        unsafe { eglMakeCurrent(egl.display, hidden, hidden, state.egl) };
    }
    if WINDOW_OWNER.load(Ordering::SeqCst) == this {
        SHOWN_SURFACE.store(unsafe { eglGetCurrentSurface(EGL_DRAW) }, Ordering::SeqCst);
    }
    if frame <= INITIAL_LOGGED_FRAMES {
        // OpenGL ES 1 has one framebuffer binding (the same number as ES 3's draw one).
        let target = if state.es1 {
            opengl::FRAMEBUFFER
        } else {
            opengl::DRAW_FRAMEBUFFER
        };
        let status = unsafe { opengl::glCheckFramebufferStatus(target) };
        let mut bound = 0;
        unsafe { opengl::glGetIntegerv(opengl::DRAW_FRAMEBUFFER_BINDING, &mut bound) };
        crate::log!(
            "graphics: frame {frame}: the game's framebuffer {bound} is {}",
            if status == opengl::FRAMEBUFFER_COMPLETE {
                "complete".to_string()
            } else {
                format!("not complete ({status:#x})")
            }
        );
    }
    // A frame still waiting from an earlier refresh reaches the screen
    // before this one is drawn over it.
    if window != 0
        && unsafe { eglGetCurrentSurface(EGL_DRAW) } == window
        && frame_wait(|slots| slots.before_draw(run_loop::media_time()))
    {
        unsafe { eglSwapBuffers(egl.display, window) };
    }
    let turn = turn_for_picture(layer_turn(state.drawable), state.size);
    if state.es1 {
        unsafe { present_es1(egl, &mut state, frame, window, turn) };
    } else {
        unsafe { present_es3(egl, &mut state, frame, window, turn) };
    }
    drop(state);
    opengl::check_errors(&format!("in frame {frame}"));
    let slow_frames = note_frame_gap(frame);
    // Test switch IOS_FRAME_MARK_EVERY: these lines more often, for test taps
    // timed by frame without saving pictures (which is slow on the PC).
    static MARK_EVERY: OnceLock<usize> = OnceLock::new();
    let mark_every = *MARK_EVERY.get_or_init(|| {
        std::env::var("IOS_FRAME_MARK_EVERY")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
            .filter(|&count| count > 0)
            .unwrap_or(DEFAULT_MARK_EVERY)
    });
    if frame <= INITIAL_LOGGED_FRAMES || frame.is_multiple_of(mark_every) {
        crate::log!(
            "graphics: frame {frame} shown ({width}x{height}) at {:.1} s, {slow_frames} slow so far",
            report::seconds_since_start()
        );
    }
    if let Some(limit) = std::env::var("IOS_FRAME_LIMIT")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
    {
        if frame >= limit {
            crate::log!("graphics: {frame} frames shown; stopping as asked (IOS_FRAME_LIMIT)");
            report::finish(0);
        }
    }
    true
}

/// Identifies the `FrameSources` key for `buffer` and whether its layer is currently on screen.
///
/// Two renderbuffers alternating on the same `CAEAGLLayer` share one source key `(layer, 0)`.
fn frame_source(buffer: (usize, u32)) -> ((usize, u32), bool) {
    let layer = BUFFER_LAYERS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter()
        .find(|(stored, _)| *stored == buffer)
        .map(|&(_, layer)| layer);
    let view = layer.map_or(0, layers::view_of);
    let shown = view == 0 || frames_show(views::window_of(view) != 0, layer.and_then(pictures::gl_committed));
    (layer.map_or(buffer, |layer| (layer, 0)), shown)
}

fn frame_wait<ResultValue>(action: impl FnOnce(&mut FrameSlots) -> ResultValue) -> ResultValue {
    let mut slots = WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    action(slots.get_or_insert_with(|| FrameSlots::new(run_loop::refresh_seconds())))
}

/// Logs the inter-frame gap when it exceeds `SLOW_FRAME_MS` and returns the total slow-frame count;
/// `frame_power` hears of the frame too.
fn note_frame_gap(frame: usize) -> usize {
    frame_power::frame_shown();
    let now = std::time::Instant::now();
    let previous = LAST_FRAME_AT.lock().unwrap().replace(now);
    if let Some(previous) = previous {
        let gap_ms = now.duration_since(previous).as_secs_f64() * MILLISECONDS_PER_SECOND;
        if gap_ms > SLOW_FRAME_MS {
            SLOW_FRAMES.fetch_add(1, Ordering::Relaxed);
            crate::log!(
                "graphics: slow frame {gap_ms:.1} ms before frame {frame} at {:.1} s",
                report::seconds_since_start()
            );
        }
    }
    SLOW_FRAMES.load(Ordering::Relaxed)
}
