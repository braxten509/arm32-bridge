//! `EAGLContext` state, sharegroup lifecycle, thread ownership, and drawable binding.
//!
//! Used by `super::{capture, mod, present, present_es1, present_es3}`,
//! `crate::apple::graphics::opengl`, and `crate::iphone_32bit::apple::{opengl, tests}`.
//!
//! Uses `super::{display, present, present_es1}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::graphics::{geometry, opengl}`,
//! `crate::apple::shared::{counted, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: lifecycle constants and observer/thread statics, `State` and `Handoff`
//! types, public observer/query/test helpers, sibling `EAGLContext` Objective-C handlers, and
//! private surface, handoff, and ObjC message utilities.

use super::display::{
    egl, eglCreateContext, eglCreatePbufferSurface, eglDestroyContext, eglDestroySurface, eglGetCurrentSurface,
    eglGetError, eglMakeCurrent, Config, Context, Egl, Surface, EGL_CONTEXT_CLIENT_VERSION, EGL_DRAW, EGL_HEIGHT,
    EGL_NONE, EGL_READ, EGL_WIDTH,
};
use super::drawables::{Drawable, Drawables};
use super::present_es1::Es1Features;
use super::window::lock_window;
use crate::apple::core_data::{collections, run_loop, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::opengl::{self, Enum};
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};

const MIN_API_VERSION: usize = 1;
const MAX_API_VERSION: usize = 3;
const DEFAULT_API_VERSION: usize = 2;
const MAX_SET_CURRENT_LOGS: usize = 40;
/// An `EAGLSharegroup`'s property: the context new members share with (0 once that is gone).
const GROUP_CONTEXT: &str = "eaglGroupContext";
const HANDOFF_TIMEOUT_SECONDS: u64 = 10;

/// Observer notified when a context is created, with `(egl_context, share_context)`.
static CONTEXT_CREATED: OnceLock<fn(usize, usize)> = OnceLock::new();
/// Observer notified when a context's EGL handle is destroyed on final release.
static CONTEXT_DESTROYED: OnceLock<fn(usize)> = OnceLock::new();

thread_local! {
    static CURRENT: Cell<Id> = const { Cell::new(0) };
    static CURRENT_API: Cell<usize> = const { Cell::new(0) };
}

/// Per-`EAGLContext` EGL handle, presentation resources, thread owner, and bound drawable.
#[derive(Default)]
pub(super) struct State {
    pub(super) egl: Context,
    /// EGL config used to create this context; private surfaces must match it.
    pub(super) config: Config,
    /// Whether this context uses OpenGL ES 1.1.
    pub(super) es1: bool,
    /// Private 1x1 pbuffer used when headless and surfaceless contexts are unsupported.
    pub(super) pbuffer: Surface,
    /// Internal framebuffer bound for reading the presented renderbuffer.
    pub(super) present_framebuffer: u32,
    pub(super) present_source: u32,
    pub(super) present_storage: std::sync::Weak<Drawable>,
    /// OpenGL ES 1 presentation texture, its allocated size, and cached ES 1 driver features.
    pub(super) present_texture: u32,
    pub(super) present_texture_size: (i32, i32),
    pub(super) es1_features: Option<Es1Features>,
    pub(super) drawables: Arc<Drawables>,
    pub(super) errors: std::collections::VecDeque<Enum>,
    pub(super) api: usize,
    /// Thread currently owning this context (`0` = none).
    pub(super) owner: u64,
    /// Retained peer context: the one the sharegroup was made for.
    pub(super) share_with: Id,
    /// Retained `EAGLSharegroup` (its `GROUP_CONTEXT` is the context it was made for).
    pub(super) group: Id,
    /// OpenGL ES 2/3 rotated-presentation texture, framebuffer, shader, and vertex array.
    pub(super) turn_texture: u32,
    pub(super) turn_texture_size: (i32, i32),
    pub(super) turn_framebuffer: u32,
    pub(super) turn_program: u32,
    pub(super) turn_uniform: i32,
    pub(super) turn_sampler_uniform: i32,
    pub(super) turn_vertex_array: u32,
}

/// State of a request asking the main thread to release an `EAGLContext`.
#[derive(PartialEq)]
enum Handoff {
    Waiting,
    Done,
    GivenUp,
}

/// Registers the 32-bit layer's observer notified of every new context and its share context.
pub fn set_context_created_observer(observer: fn(usize, usize)) {
    let _ = CONTEXT_CREATED.set(observer);
}

/// Registers the 32-bit layer's observer notified when an EGL context is destroyed.
pub fn set_context_destroyed_observer(observer: fn(usize)) {
    let _ = CONTEXT_DESTROYED.set(observer);
}

/// Reports whether this thread's current `EAGLContext` is an OpenGL ES 1 context.
pub fn current_is_es1() -> bool {
    current_api() == 1
}

/// Sets a context's recorded screen-memory dimensions in tests, as `renderbufferStorage:fromDrawable:` does.
#[cfg(feature = "own_tests")]
pub fn set_drawable_size(context: Id, width: i32, height: i32) {
    let mut name = 0;
    unsafe { opengl::glGetIntegerv(opengl::RENDERBUFFER_BINDING, &mut name) };
    state_of(context)
        .lock()
        .unwrap()
        .drawables
        .set(name as u32, Drawable::new(0, (width, height), opengl::RGBA8));
}

/// Returns or creates the context's private 1x1 pbuffer surface.
pub(super) fn hidden_surface(egl: &Egl, state: &mut State) -> Surface {
    if state.pbuffer == 0 {
        state.pbuffer = unsafe {
            eglCreatePbufferSurface(
                egl.display,
                state.config,
                [EGL_WIDTH, 1, EGL_HEIGHT, 1, EGL_NONE].as_ptr(),
            )
        };
    }
    state.pbuffer
}

pub(super) fn this_thread() -> u64 {
    unsafe { libc::pthread_self() as u64 }
}

pub(super) fn state_of(context: Id) -> &'static Mutex<State> {
    if let Some(found) = property_get(context, "eaglState") {
        return unsafe { &*(found as *const Mutex<State>) };
    }
    let made = Box::leak(Box::new(Mutex::new(State::default())));
    property_set(context, "eaglState", made as *const _ as u64);
    made
}

/// Held while a context joins or leaves a sharegroup, so that none joins through one being destroyed.
fn lock_groups() -> MutexGuard<'static, ()> {
    static GROUPS: Mutex<()> = Mutex::new(());
    GROUPS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) extern "C" fn init_with_api_sharegroup(this: Id, _: Sel, api: usize, sharegroup: Id) -> Id {
    if !(MIN_API_VERSION..=MAX_API_VERSION).contains(&api) {
        crate::log!("graphics: OpenGL ES {api} asked for; only 1, 2 and 3 are offered");
        return 0;
    }
    let egl = egl();
    let config = if api == 1 {
        match egl.es1_config {
            Some(config) => config,
            None => {
                crate::log!("graphics: OpenGL ES 1 asked for, but this system's EGL has no OpenGL ES 1 setting");
                return 0;
            }
        }
    } else {
        egl.config
    };
    let group = match sharegroup {
        0 => runtime::send(runtime::class_named("EAGLSharegroup"), "new", &[]),
        given => counted::retain(given),
    };
    let members = lock_groups();
    let peer = match sharegroup {
        0 => 0,
        group => property_get(group, GROUP_CONTEXT).unwrap_or(0) as Id,
    };
    let (share, drawables) = if peer == 0 {
        (0, Arc::default())
    } else {
        let state = state_of(peer).lock().unwrap();
        (state.egl, state.drawables.clone())
    };
    let attributes = [EGL_CONTEXT_CLIENT_VERSION, if api == 1 { 1 } else { 3 }, EGL_NONE];
    let context = unsafe { eglCreateContext(egl.display, config, share, attributes.as_ptr()) };
    if context == 0 {
        crate::log!("graphics: OpenGL ES {api} context not made (error {:#x})", unsafe {
            eglGetError()
        });
        drop(members);
        counted::release(group);
        return 0;
    }
    property_set(this, "api", api as u64);
    if peer == 0 {
        property_set(group, GROUP_CONTEXT, this as u64);
    }
    // The group lock keeps the peer alive while taking an internal reference.
    let peer = if peer == 0 { 0 } else { counted::root_retain(peer) };
    {
        let mut state = state_of(this).lock().unwrap();
        state.egl = context;
        state.config = config;
        state.es1 = api == 1;
        state.api = api;
        state.drawables = drawables;
        state.share_with = peer;
        state.group = group;
    }
    drop(members);
    counted::track(this, free_context);
    if let Some(observer) = CONTEXT_CREATED.get() {
        observer(context, share);
    }
    crate::log!("graphics: OpenGL ES {api} context {this:#x} made");
    this
}

pub(super) extern "C" fn init_with_api(this: Id, selector: Sel, api: usize) -> Id {
    init_with_api_sharegroup(this, selector, api, 0)
}

pub(super) extern "C" fn api(this: Id, _: Sel) -> usize {
    property_get(this, "api").unwrap_or(DEFAULT_API_VERSION as u64) as usize
}

/// The group of contexts that see each other's textures and buffers.
pub(super) extern "C" fn sharegroup(this: Id, _: Sel) -> Id {
    state_of(this).lock().unwrap().group
}

pub(super) extern "C" fn set_current(_: Class, _: Sel, context: Id) -> bool {
    let egl = egl();
    let me = this_thread();
    let previous = CURRENT.with(|cell| cell.get());
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    if CALLS.fetch_add(1, Ordering::Relaxed) < MAX_SET_CURRENT_LOGS {
        let holder = if context == 0 {
            0
        } else {
            state_of(context).lock().unwrap().owner
        };
        crate::log!(
            "graphics: setCurrentContext {context:#x} (this thread had {previous:#x}; context held by {holder:#x}, this thread is {me:#x})"
        );
    }
    if context == 0 {
        let mut window = lock_window();
        if unsafe { eglMakeCurrent(egl.display, 0, 0, 0) } == 0 {
            crate::log!(
                "graphics: this thread's context can't be let go (EGL error {:#x})",
                unsafe { eglGetError() }
            );
            return false;
        }
        if run_loop::is_main_thread() && window.main_bound {
            window.main_bound = false;
            super::present::forget_waiting_frame();
        }
        if previous != 0 {
            state_of(previous).lock().unwrap().owner = 0;
        }
        drop(window);
        set_current_record(0, 0);
        counted::release(previous);
        return true;
    }
    // As on Apple, the current context is retained (and the previous one
    // released): a context released while current stays until let go.
    counted::retain(context);
    let holder = state_of(context).lock().unwrap().owner;
    if holder != 0 && holder != me && !take_from_main_thread(context, holder) {
        crate::log!("graphics: context {context:#x} is in use on another thread and can't be taken");
        counted::release(context);
        return false;
    }
    let (ok, api) = unsafe {
        let mut window = lock_window();
        let mut state = state_of(context).lock().unwrap();
        let main = run_loop::is_main_thread();
        // Keep the first screen binding on the main thread. Other contexts keep
        // their private surface until they actually present.
        let surface = if egl.has_window && main && !window.shared && (!window.main_bound || previous == context) {
            window.surface
        } else {
            0
        };
        let bound_window = surface != 0 && eglMakeCurrent(egl.display, surface, surface, state.egl) != 0;
        let ok = bound_window || make_hidden_current(egl, &mut state);
        if ok {
            state.owner = me;
            if main {
                if window.main_bound && (!bound_window || previous != context) {
                    super::present::forget_waiting_frame();
                }
                window.main_bound = bound_window;
            }
        }
        let api = state.api;
        drop(state);
        if ok && previous != 0 && previous != context {
            state_of(previous).lock().unwrap().owner = 0;
        }
        (ok, api)
    };
    if !ok {
        crate::log!(
            "graphics: context {context:#x} can't be made current on this thread (EGL error {:#x})",
            unsafe { eglGetError() }
        );
        counted::release(context);
        return false;
    }
    set_current_record(context, api);
    // Already held when it was current here before.
    counted::release(if previous == context { context } else { previous });
    true
}

pub(super) extern "C" fn current(_: Class, _: Sel) -> Id {
    current_context_id()
}

pub(super) fn current_context_id() -> Id {
    CURRENT.with(Cell::get)
}

/// Returns the requested EAGL API, or zero when there is no current EAGL context.
pub(crate) fn current_api() -> usize {
    CURRENT_API.with(Cell::get)
}

pub(crate) fn save_error(error: Enum) {
    let context = current_context_id();
    if context != 0 {
        state_of(context).lock().unwrap().errors.push_back(error);
    }
}

pub(crate) fn next_error() -> Option<Enum> {
    let context = current_context_id();
    (context != 0)
        .then(|| state_of(context).lock().unwrap().errors.pop_front())
        .flatten()
}

/// `renderbufferStorage:fromDrawable:`: allocates the bound renderbuffer to the layer's pixel size.
pub(super) extern "C" fn storage_from_drawable(this: Id, _: Sel, target: Enum, layer: Id) -> bool {
    if target != opengl::RENDERBUFFER || this != current_context_id() {
        return false;
    }
    let mut name = 0;
    unsafe { opengl::glGetIntegerv(opengl::RENDERBUFFER_BINDING, &mut name) };
    if name == 0 {
        return false;
    }
    let drawables = state_of(this).lock().unwrap().drawables.clone();
    if layer == 0 {
        drawables.remove(name as u32);
        return true;
    }
    let bounds = send_rect(layer, "bounds");
    let scale = send_f64(layer, "contentsScale").max(1.0);
    let width = (bounds.size.width * scale).round() as i32;
    let height = (bounds.size.height * scale).round() as i32;
    if width <= 0 || height <= 0 {
        return false;
    }
    let properties = runtime::send(layer, "drawableProperties", &[]);
    let color = collections::dictionary_named(properties, "EAGLDrawablePropertyColorFormat");
    let format = if color != 0
        && matches!(
            string::get(color).as_str(),
            "EAGLColorFormat565" | "EAGLColorFormatRGB565"
        ) {
        opengl::RGB565
    } else {
        opengl::RGBA8
    };
    // A drawable callback may have switched the current context or renderbuffer.
    let mut bound = 0;
    if this != current_context_id() {
        return false;
    }
    unsafe { opengl::glGetIntegerv(opengl::RENDERBUFFER_BINDING, &mut bound) };
    if bound != name
        || !opengl::check_operation(|| unsafe { opengl::glRenderbufferStorage(target, format, width, height) })
    {
        return false;
    }
    drawables.set(name as u32, Drawable::new(layer, (width, height), format));
    crate::log!("graphics: screen memory {width}x{height} (GL format {format:#x})");
    true
}

pub(super) extern "C" fn retain(this: Id, _: Sel) -> Id {
    counted::root_retain(this)
}

pub(super) extern "C" fn release(this: Id, _: Sel) {
    counted::root_release(this)
}

pub(super) extern "C" fn autorelease(this: Id, _: Sel) -> Id {
    counted::autorelease(this)
}

pub(super) extern "C" fn retain_count(this: Id, _: Sel) -> usize {
    counted::count(this).unwrap_or(1)
}

/// Keeps the current context and all its GL objects while releasing the window.
pub(super) unsafe fn make_hidden_current(egl: &Egl, state: &mut State) -> bool {
    if egl.surfaceless && unsafe { eglMakeCurrent(egl.display, 0, 0, state.egl) } != 0 {
        return true;
    }
    // Many drivers advertise surfaceless support only for their ES 2/3 contexts.
    let pbuffer = hidden_surface(egl, state);
    pbuffer != 0 && unsafe { eglMakeCurrent(egl.display, pbuffer, pbuffer, state.egl) } != 0
}

pub(super) fn detach_current_window() -> bool {
    let context = current_context_id();
    context != 0 && unsafe { make_hidden_current(egl(), &mut state_of(context).lock().unwrap()) }
}

fn set_current_record(context: Id, api: usize) {
    CURRENT.with(|cell| cell.set(context));
    CURRENT_API.with(|cell| cell.set(api));
}

/// Forgets the ES 1 resolve state of a context that is going, deleting its scratch texture on that
/// context and then giving this thread its own context back.
fn forget_resolve_state(egl: &Egl, context: Context, pbuffer: Surface) {
    let previous = unsafe { opengl::eglGetCurrentContext() };
    if previous == context || !opengl::has_es1_multisample_texture(context) {
        opengl::destroy_es1_multisample_context(context, previous == context);
        return;
    }
    let (draw, read) = unsafe { (eglGetCurrentSurface(EGL_DRAW), eglGetCurrentSurface(EGL_READ)) };
    let bound = (egl.surfaceless && unsafe { eglMakeCurrent(egl.display, 0, 0, context) } != 0)
        || (pbuffer != 0 && unsafe { eglMakeCurrent(egl.display, pbuffer, pbuffer, context) } != 0);
    opengl::destroy_es1_multisample_context(context, bound);
    if bound {
        unsafe { eglMakeCurrent(egl.display, draw, read, previous) };
    }
}

/// Destroys the EGL context and private pbuffer when the `EAGLContext`'s final reference drops.
fn free_context(this: Id) {
    super::present::forget_context(this);
    let members = lock_groups();
    let (context, es1, pbuffer, share_with, group, drawables) = {
        let mut state = state_of(this).lock().unwrap();
        (
            std::mem::take(&mut state.egl),
            state.es1,
            std::mem::take(&mut state.pbuffer),
            std::mem::take(&mut state.share_with),
            std::mem::take(&mut state.group),
            std::mem::take(&mut state.drawables),
        )
    };
    let egl = egl();
    if context != 0 {
        if es1 {
            forget_resolve_state(egl, context, pbuffer);
        }
        if unsafe { eglDestroyContext(egl.display, context) } != 0 {
            if let Some(observer) = CONTEXT_DESTROYED.get() {
                observer(context);
            }
        } else {
            crate::log!(
                "graphics: context {this:#x} could not be destroyed (EGL error {:#x})",
                unsafe { eglGetError() }
            );
        }
    }
    if pbuffer != 0 {
        unsafe { eglDestroySurface(egl.display, pbuffer) };
    }
    if group != 0 && property_get(group, GROUP_CONTEXT) == Some(this as u64) {
        property_set(group, GROUP_CONTEXT, 0);
    }
    drop(members);
    counted::release(group);
    if share_with != 0 {
        counted::root_release(share_with);
    }
    drop(drawables);
}

/// Asks the main run loop to unbind `context` so a worker engine thread can claim it in EGL.
///
/// iOS allows a context set up on the main thread to become current on a render thread directly,
/// whereas EGL requires the previous thread to unbind it first.
fn take_from_main_thread(context: Id, holder: u64) -> bool {
    if !run_loop::is_main_thread_id(holder) {
        return false;
    }
    let handoff = Arc::new((Mutex::new(Handoff::Waiting), Condvar::new()));
    let signal = handoff.clone();
    run_loop::post(run_loop::Work::Native(Box::new(move || {
        let mut status = signal.0.lock().unwrap();
        if *status == Handoff::GivenUp {
            return;
        }
        let mut release_context = false;
        if current_context_id() == context {
            let egl = egl();
            let mut window = lock_window();
            if unsafe { eglMakeCurrent(egl.display, 0, 0, 0) } != 0 {
                window.main_bound = false;
                super::present::forget_waiting_frame();
                set_current_record(0, 0);
                state_of(context).lock().unwrap().owner = 0;
                // This thread's reference (the asking thread holds its own).
                release_context = true;
            }
        } else {
            // Not really current here any more: the record was out of date.
            let mut state = state_of(context).lock().unwrap();
            if state.owner == holder {
                state.owner = 0;
            }
        }
        *status = Handoff::Done;
        signal.1.notify_all();
        drop(status);
        if release_context {
            counted::release(context);
        }
    })));
    let mut status = handoff.0.lock().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(HANDOFF_TIMEOUT_SECONDS);
    while *status == Handoff::Waiting {
        let now = std::time::Instant::now();
        if now >= deadline {
            *status = Handoff::GivenUp;
            crate::log!("graphics: the main thread did not let go of context {context:#x} within 10 s");
            return false;
        }
        status = handoff.1.wait_timeout(status, deadline - now).unwrap().0;
    }
    drop(status);
    if state_of(context).lock().unwrap().owner != 0 {
        return false;
    }
    crate::log!("graphics: context {context:#x} handed from the main thread to this thread");
    true
}

fn send_rect(object: Id, name: &str) -> Rect {
    let selector = runtime::sel(name);
    match runtime::imp_for(object, selector) {
        Some(imp) => {
            let function: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(imp) };
            function(object, selector)
        }
        None => Rect::default(),
    }
}

fn send_f64(object: Id, name: &str) -> f64 {
    let selector = runtime::sel(name);
    match runtime::imp_for(object, selector) {
        Some(imp) => {
            let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(imp) };
            function(object, selector)
        }
        None => 1.0,
    }
}
