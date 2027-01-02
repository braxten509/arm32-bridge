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

use super::capture::{capture_renderbuffer_bitmap, layer_turn, turn_for_picture};
use super::context::{current_context_id, make_hidden_current, state_of, this_thread};
use super::display::{egl, eglGetCurrentSurface, eglGetError, eglMakeCurrent, eglSwapBuffers, Egl, Surface, EGL_DRAW};
use super::drawables::Drawable;
use super::present_es1::present_es1;
use super::present_es3::present_es3;
use super::window::{lock_window, window_for_present, Window};
use crate::apple::core_data::run_loop;
use crate::apple::graphics::frame_slots::{FrameSlots, FrameSources};
use crate::apple::graphics::{frame_power, layers, metal, opengl, pictures};
use crate::apple::screens::views;
use crate::apple_objects::runtime::{Id, Sel};
use crate::doors::graphics as doors;
use crate::loader::report;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};

/// Gaps longer than this between shown frames are logged as slow frames.
const SLOW_FRAME_MS: f64 = 50.0;
const INITIAL_LOGGED_FRAMES: usize = 3;
const DEFAULT_MARK_EVERY: usize = 300;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

/// Arbitrates which active renderbuffer's frames reach the shared window.
static SOURCES: Mutex<FrameSources> = Mutex::new(FrameSources::new());
/// Pacing state for deferred main-thread swaps when two drawers share the window.
static WAITING: Mutex<Option<FrameSlots>> = Mutex::new(None);
static FRAMES: AtomicUsize = AtomicUsize::new(0);
static SLOW_FRAMES: AtomicUsize = AtomicUsize::new(0);
/// Timestamp of the last shown frame, cleared while the app is backgrounded.
static LAST_FRAME_AT: Mutex<Option<std::time::Instant>> = Mutex::new(None);
/// The innermost lock: the last presented frame's record and its monotonic generation.
///
/// Published under `WINDOW`, so surface replacement and replay stay ordered with live presents. A replay
/// holds it over its draw and swap, so that a removal, resize or route change waits for the swap or stops
/// it. Lock order of a replay: Vulkan presenter, OpenGL ES backend state, `WINDOW`, the EAGL context's
/// state, `gles_present`'s kept texture, this. Whoever drops the frame takes only this one.
static LAST_PRESENTED: Mutex<PresentRecord> = Mutex::new(PresentRecord {
    generation: 0,
    layer: 0,
    size: (0, 0),
    last: None,
});
/// The layer of the last presented frame, so that the end of any other object costs one load.
static PRESENTED_LAYER: AtomicUsize = AtomicUsize::new(0);

struct PresentRecord {
    generation: u64,
    /// The layer whose frame `last` is, and that frame's size in pixels.
    layer: Id,
    size: (usize, usize),
    last: Option<LastPresented>,
}

/// Outcome of attempting to replay the last presented frame onto a replacement or resized surface.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReplayOutcome {
    /// A fresh frame was already presented after the surface changed; no replay or redraw needed.
    AlreadyFresh,
    /// The cached frame was redrawn and `eglSwapBuffers` succeeded.
    Replayed,
    /// Replay could not run or its swap failed; caller must request a view redraw instead.
    Failed,
}

#[derive(Clone)]
enum LastPresented {
    Gl {
        context: Id,
        renderbuffer: u32,
        drawable: Weak<Drawable>,
        turn: Option<(f64, f64, f64, f64)>,
    },
    Metal,
}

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

/// Expires a view-backed window owner when the picture walk replaced or hid it.
pub(crate) fn expire_hidden_frame_layer(direct_layer: Id) {
    let mut sources = SOURCES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some((layer, renderbuffer)) = sources.front() else {
        return;
    };
    if renderbuffer == 0 && layers::view_of(layer) != 0 && layer != direct_layer {
        sources.let_go((layer, 0));
    }
}

/// Swaps a deferred main-thread frame once its hold window expires, returning the next due time.
pub fn show_waiting_frame() -> Option<f64> {
    WAITING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .and_then(|slots| slots.due_at())?;
    let egl = egl();
    let lease = lock_window();
    let window = lease.surface;
    if window == 0 || unsafe { eglGetCurrentSurface(EGL_DRAW) } != window {
        // No window, or it moved to another context: the next frame takes its place.
        frame_wait(|slots| slots.forget());
        return None;
    }
    if frame_wait(|slots| slots.due(run_loop::media_time())) {
        unsafe { eglSwapBuffers(egl.display, window) };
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

/// Publishes a completed Metal window present while the caller holds the `WINDOW` lock.
pub(crate) fn record_metal_present(_window: &Window, layer: Id, size: (usize, usize)) {
    record_present(layer, size, LastPresented::Metal);
}

fn record_present(layer: Id, size: (usize, usize), last: LastPresented) {
    let mut record = LAST_PRESENTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    record.generation = record.generation.wrapping_add(1);
    (record.layer, record.size, record.last) = (layer, size, Some(last));
    PRESENTED_LAYER.store(layer, Ordering::Release);
}

/// Drops any kept presented frame (for example when a cross-shape screen turn swaps sides).
pub fn forget_presented_frame() {
    LAST_PRESENTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .last = None;
}

/// Drops the kept frame of a layer that composites, is removed, resized or destroyed, so it is never shown again.
pub(crate) fn forget_presented_layer(layer: Id) {
    if layer == 0 || PRESENTED_LAYER.load(Ordering::Acquire) != layer {
        return;
    }
    let mut record = LAST_PRESENTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if record.layer == layer {
        record.last = None;
    }
}

/// Drops the kept frame if its layer can't show it now; asked after each walk of the screen.
pub(crate) fn forget_unshowable_frame() {
    let layer = PRESENTED_LAYER.load(Ordering::Acquire);
    if layer == 0 {
        return;
    }
    let size = {
        let record = LAST_PRESENTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if record.layer != layer || record.last.is_none() {
            return;
        }
        record.size
    };
    if !metal::layer_frames::may_show_again(layer, size) {
        forget_presented_layer(layer);
    }
}

/// The kept frame, which stays the one to show for as long as this is held.
pub(crate) struct KeptFrame {
    _record: MutexGuard<'static, PresentRecord>,
}

/// Locks the kept frame of `generation` for a replay, or says why there is none to show.
pub(crate) fn lock_kept_frame(_window: &Window, generation: u64) -> Result<KeptFrame, ReplayOutcome> {
    let record = LAST_PRESENTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if record.generation != generation {
        Err(ReplayOutcome::AlreadyFresh)
    } else if record.last.is_none() {
        Err(ReplayOutcome::Failed)
    } else {
        Ok(KeptFrame { _record: record })
    }
}

/// Returns the current present generation while the caller holds the `WINDOW` lock.
pub(super) fn generation_under_window(_window: &Window) -> u64 {
    LAST_PRESENTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .generation
}

/// Reports whether no newer frame has been presented since `expected`, checked under `WINDOW`.
fn matches_generation(_window: &Window, expected: u64) -> bool {
    LAST_PRESENTED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .generation
        == expected
}

fn record_gl_present(
    _window: &Window,
    context: Id,
    renderbuffer: u32,
    drawable: &Arc<Drawable>,
    turn: Option<(f64, f64, f64, f64)>,
) {
    let (width, height) = drawable.size;
    let frame = LastPresented::Gl {
        context,
        renderbuffer,
        drawable: Arc::downgrade(drawable),
        turn,
    };
    record_present(drawable.layer, (width.max(1) as usize, height.max(1) as usize), frame);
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

pub(super) fn forget_waiting_frame() {
    frame_wait(|slots| slots.forget());
}

pub(super) fn clear_last_frame_time() {
    *LAST_FRAME_AT.lock().unwrap() = None;
}

/// Drops any cached last-frame reference to a destroyed `EAGLContext`.
pub(super) fn forget_context(context: Id) {
    let mut record = LAST_PRESENTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if matches!(record.last.as_ref(), Some(LastPresented::Gl { context: saved, .. }) if *saved == context) {
        record.last = None;
    }
}

/// Posts a main-thread replay of the last presented GL or Metal frame onto a new or resized surface.
///
/// Skips when a fresh frame has already been presented by the time the run loop runs; falls back
/// to asking views to redraw if no saved frame can be safely re-presented on this thread.
pub(super) fn schedule_replay_last_frame(generation: u64) {
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        replay_last_frame_if_stale(generation);
    })));
}

fn replay_last_frame_if_stale(generation: u64) {
    let (layer, size, last) = {
        let record = LAST_PRESENTED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if record.generation != generation {
            return;
        }
        (record.layer, record.size, record.last.clone())
    };
    // A layer no longer on the direct route, or of another size, gets no old frame: its views draw anew.
    let outcome = match last.filter(|_| metal::layer_frames::may_show_again(layer, size)) {
        Some(LastPresented::Metal) => metal::replay_last_frame(generation),
        Some(LastPresented::Gl {
            context,
            renderbuffer,
            drawable,
            turn,
        }) => replay_gl_frame(generation, context, renderbuffer, drawable, turn),
        None => ReplayOutcome::Failed,
    };
    if outcome == ReplayOutcome::Failed {
        doors::request_redraw();
    }
}

fn replay_gl_frame(
    generation: u64,
    context: Id,
    renderbuffer: u32,
    drawable: Weak<Drawable>,
    turn: Option<(f64, f64, f64, f64)>,
) -> ReplayOutcome {
    let Some(drawable) = drawable.upgrade() else {
        return ReplayOutcome::Failed;
    };
    let previous_context = current_context_id();
    let egl = egl();
    let Some(mut lease) = window_for_present() else {
        return ReplayOutcome::Failed;
    };
    if !matches_generation(&lease, generation) {
        return ReplayOutcome::AlreadyFresh;
    }
    let window = lease.surface;
    if window == 0 {
        return ReplayOutcome::Failed;
    }
    let was_current = previous_context == context;
    let previous_had_window = previous_context != 0 && !was_current && lease.main_bound;
    let me = this_thread();
    let swapped = {
        let mut state = state_of(context)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // A context still owned by another thread cannot be safely read or copied here without
        // per-frame fences/copies or racing with unlocked GL draws on that thread; fall back to
        // `doors::request_redraw()` instead.
        if state.egl == 0
            || state.present_framebuffer == 0
            || !state
                .drawables
                .get(renderbuffer)
                .is_some_and(|current| Arc::ptr_eq(&current, &drawable))
            || (state.owner != 0 && state.owner != me)
        {
            return ReplayOutcome::Failed;
        }
        let kept = match lock_kept_frame(&lease, generation) {
            Ok(kept) => kept,
            Err(outcome) => return outcome,
        };
        let (mut viewport, mut scissor) = ([0; 4], [0; 4]);
        let saved_bounds = if was_current && unsafe { eglGetCurrentSurface(EGL_DRAW) } != window {
            unsafe {
                opengl::glGetIntegerv(opengl::VIEWPORT, viewport.as_mut_ptr());
                opengl::glGetIntegerv(opengl::SCISSOR_BOX, scissor.as_mut_ptr());
            }
            true
        } else {
            false
        };
        if !was_current || saved_bounds {
            if unsafe { eglMakeCurrent(egl.display, window, window, state.egl) } == 0 {
                return ReplayOutcome::Failed;
            }
            if saved_bounds {
                unsafe {
                    opengl::glViewport(viewport[0], viewport[1], viewport[2], viewport[3]);
                    opengl::glScissor(scissor[0], scissor[1], scissor[2], scissor[3]);
                }
            }
        }
        let frame = FRAMES.load(Ordering::Relaxed);
        let presented = PresentFrame {
            frame,
            window,
            renderbuffer,
            drawable: &drawable,
            turn,
            keep_window: false,
        };
        let swapped = if state.es1 {
            unsafe { present_es1(egl, &mut state, presented) }
        } else {
            unsafe { present_es3(egl, &mut state, presented) }
        };
        drop(kept);
        if was_current {
            let keep_main = !lease.shared && run_loop::is_main_thread();
            if keep_main {
                lease.main_bound = true;
            } else if unsafe { make_hidden_current(egl, &mut state) } && run_loop::is_main_thread() {
                lease.main_bound = false;
            }
        } else {
            let _ = unsafe { eglMakeCurrent(egl.display, 0, 0, 0) };
            lease.main_bound = false;
        }
        swapped
    };
    if previous_context != 0 && !was_current {
        let mut previous = state_of(previous_context)
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if previous.egl != 0 {
            let rebound_window = previous_had_window
                && !lease.shared
                && unsafe { eglMakeCurrent(egl.display, window, window, previous.egl) } != 0;
            if rebound_window {
                lease.main_bound = true;
            } else {
                let _ = unsafe { make_hidden_current(egl, &mut previous) };
                lease.main_bound = false;
            }
        }
    }
    if swapped {
        ReplayOutcome::Replayed
    } else {
        ReplayOutcome::Failed
    }
}

/// Swaps the drawn frame immediately, or defers it when two main-thread drawers share the window.
///
/// Returns `false` when an immediate `eglSwapBuffers` fails.
pub(super) unsafe fn show_frame(egl: &Egl, window: Surface, keep_window: bool) -> bool {
    if frame_wait(|slots| slots.after_draw(run_loop::media_time(), keep_window)) {
        unsafe { eglSwapBuffers(egl.display, window) != 0 }
    } else {
        true
    }
}

pub(super) struct PresentFrame<'a> {
    pub(super) frame: usize,
    pub(super) window: Surface,
    pub(super) renderbuffer: u32,
    pub(super) drawable: &'a std::sync::Arc<super::drawables::Drawable>,
    pub(super) turn: Option<(f64, f64, f64, f64)>,
    pub(super) keep_window: bool,
}

/// Decides whether a GL view's frames should reach the screen based on picture-list commits.
///
/// Once picture lists have been committed, a GL layer shows from the commit that adds it until the
/// commit that removes it; before any commit, it shows while attached to a window.
pub(super) fn frames_show(in_window: bool, committed: Option<bool>) -> bool {
    committed.unwrap_or(in_window)
}

/// `presentRenderbuffer:`: blits or draws the bound renderbuffer to the host window (or PNG dump).
pub(super) extern "C" fn present(this: Id, _: Sel, target: opengl::Enum) -> bool {
    if target != opengl::RENDERBUFFER || this != current_context_id() {
        return false;
    }
    // An older screen's buffer still drawing while a newer one has the
    // window: its frame stays off the screen, as its layer would be fading
    // out behind the new one on an iPhone.
    let mut renderbuffer = 0;
    unsafe { opengl::glGetIntegerv(opengl::RENDERBUFFER_BINDING, &mut renderbuffer) };
    let renderbuffer = renderbuffer as u32;
    let Some(drawable) = state_of(this).lock().unwrap().drawables.get(renderbuffer) else {
        return false;
    };
    if crate::apple::graphics::metal::layer_frames::should_composite(drawable.layer) {
        let opaque = crate::apple::graphics::metal::layer_frames::layer_is_opaque(drawable.layer);
        let bitmap = {
            let mut state = state_of(this).lock().unwrap();
            capture_renderbuffer_bitmap(&mut state, renderbuffer, &drawable, opaque)
        };
        crate::apple::graphics::metal::layer_frames::submit_bitmap(drawable.layer, bitmap);
        return true;
    }
    let (source, on_screen) = frame_source((this, renderbuffer), drawable.layer);
    let turn = turn_for_picture(layer_turn(drawable.layer), drawable.size);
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
    let mut lease = window_for_present();
    let mut state = state_of(this).lock().unwrap();
    let (width, height) = drawable.size;
    let window = lease.as_ref().map_or(0, |lease| lease.surface);
    let keep_window = lease
        .as_ref()
        .is_some_and(|lease| !lease.shared && run_loop::is_main_thread());
    let current = unsafe { eglGetCurrentSurface(EGL_DRAW) };
    if window != 0 && current != window {
        // A context without the window shows a frame: it takes the window
        // over (rare: games show frames from their screen context), or the
        // app came back with a new window.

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
            "graphics: frame {frame}: the game's framebuffer {bound} (drawable format {:#x}) is {}",
            drawable.format,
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
    let presented = PresentFrame {
        frame,
        window,
        renderbuffer,
        drawable: &drawable,
        turn,
        keep_window,
    };
    let shown = if state.es1 {
        unsafe { present_es1(egl, &mut state, presented) }
    } else {
        unsafe { present_es3(egl, &mut state, presented) }
    };
    if let Some(lease) = lease.as_mut() {
        if shown {
            record_gl_present(lease, this, renderbuffer, &drawable, turn);
        }
        if keep_window {
            lease.main_bound = true;
        } else if !unsafe { make_hidden_current(egl, &mut state) } {
            // Stop offering a window that this driver could not detach.
            crate::log!("graphics: couldn't release the window after a frame");
            if run_loop::is_main_thread() {
                lease.main_bound = true;
            }
        } else if run_loop::is_main_thread() {
            lease.main_bound = false;
        }
    }
    drop(state);
    drop(lease);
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
fn frame_source(buffer: (usize, u32), layer: Id) -> ((usize, u32), bool) {
    let view = layers::view_of(layer);
    let shown = view == 0 || frames_show(views::window_of(view) != 0, pictures::gl_committed(layer));
    (if layer == 0 { buffer } else { (layer, 0) }, shown)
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
