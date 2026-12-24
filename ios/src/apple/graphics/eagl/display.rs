//! EGL display initialization, config selection, native window surfaces, and EGL bindings.
//!
//! Used by `super::{context, mod, present, present_es1, present_es3}`, `crate::loader::android`,
//! and `crate::iphone_32bit::apple::{opengl, tests}`. Uses `super::present`, `crate::apple::graphics::opengl`,
//! and `crate::loader::report`.
//!
//! Main parts, in order: EGL attribute constants and window-surface statics, EGL handle type
//! aliases and `Egl` struct, `system!` EGL entry points, public window and context lifecycle
//! functions, and sibling `egl()` singleton accessor.

use super::present;
use crate::apple::graphics::opengl::{system, Enum};
use crate::loader::report;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

pub(super) const EGL_NONE: i32 = 0x3038;
const EGL_RED_SIZE: i32 = 0x3024;
const EGL_GREEN_SIZE: i32 = 0x3023;
const EGL_BLUE_SIZE: i32 = 0x3022;
const EGL_ALPHA_SIZE: i32 = 0x3021;
const EGL_SURFACE_TYPE: i32 = 0x3033;
const EGL_PBUFFER_BIT: i32 = 0x1;
const EGL_WINDOW_BIT: i32 = 0x4;
const EGL_RENDERABLE_TYPE: i32 = 0x3040;
const EGL_OPENGL_ES3_BIT: i32 = 0x40;
const EGL_OPENGL_ES_BIT: i32 = 0x1;
pub(super) const EGL_CONTEXT_CLIENT_VERSION: i32 = 0x3098;
pub(super) const EGL_WIDTH: i32 = 0x3057;
pub(super) const EGL_HEIGHT: i32 = 0x3056;
const EGL_OPENGL_ES_API: Enum = 0x30A0;
const EGL_PLATFORM_SURFACELESS_MESA: Enum = 0x31DD;
const EGL_EXTENSIONS: i32 = 0x3055;
pub(super) const EGL_DRAW: i32 = 0x3059;

const WINDOW_RELEASE_ATTEMPTS: usize = 50;
const WINDOW_RELEASE_POLL_MS: u64 = 10;

static WINDOW: AtomicUsize = AtomicUsize::new(0);
/// The active window surface frames are shown in; `0` while the app is backgrounded or headless.
pub(super) static WINDOW_SURFACE: AtomicUsize = AtomicUsize::new(0);
/// The surface the window's owning context last drew with, used to detect release.
pub(super) static SHOWN_SURFACE: AtomicUsize = AtomicUsize::new(0);

pub(super) type Display = usize;
pub(super) type Config = usize;
pub(super) type Context = usize;
pub(super) type Surface = usize;

/// Process-wide EGL display and config state initialized on first use.
pub(super) struct Egl {
    pub(super) display: Display,
    pub(super) config: Config,
    /// Config used by OpenGL ES 1 contexts (`None` when the system lacks ES 1 support).
    pub(super) es1_config: Option<Config>,
    /// True when started with an Android native window rather than headless PC test mode.
    pub(super) has_window: bool,
    /// True when the EGL display supports `EGL_KHR_surfaceless_context`.
    pub(super) surfaceless: bool,
}

system! {
    eglGetDisplay(native: usize) -> Display;
    eglGetPlatformDisplayEXT(platform: Enum, native: usize, attributes: *const i32) -> Display;
    eglInitialize(display: Display, major: *mut i32, minor: *mut i32) -> u32;
    eglBindAPI(api: Enum) -> u32;
    eglChooseConfig(display: Display, attributes: *const i32, configs: *mut Config, size: i32, count: *mut i32) -> u32;
    eglCreateContext(display: Display, config: Config, share: Context, attributes: *const i32) -> Context;
    eglCreatePbufferSurface(display: Display, config: Config, attributes: *const i32) -> Surface;
    eglCreateWindowSurface(display: Display, config: Config, window: usize, attributes: *const i32) -> Surface;
    eglMakeCurrent(display: Display, draw: Surface, read: Surface, context: Context) -> u32;
    eglSwapBuffers(display: Display, surface: Surface) -> u32;
    eglQuerySurface(display: Display, surface: Surface, name: i32, value: *mut i32) -> u32;
    eglQueryString(display: Display, name: i32) -> *const libc::c_char;
    eglGetError() -> i32;
    eglGetCurrentSurface(which: i32) -> Surface;
    eglGetCurrentContext() -> Context;
    eglSwapInterval(display: Display, interval: i32) -> u32;
    eglDestroySurface(display: Display, surface: Surface) -> u32;
    eglDestroyContext(display: Display, context: Context) -> u32;
}

/// Shared host EGL handles exported to sibling graphics backends such as Metal.
#[derive(Clone, Copy)]
pub(crate) struct SharedEgl {
    pub display: Display,
    pub config: Config,
    pub has_window: bool,
    pub surfaceless: bool,
}

/// Returns the shared host EGL display, ES 3 config, and window/surfaceless flags.
pub(crate) fn shared_egl() -> SharedEgl {
    let info = egl();
    SharedEgl {
        display: info.display,
        config: info.config,
        has_window: info.has_window,
        surfaceless: info.surfaceless,
    }
}

/// Returns the active Android native window EGL surface (`0` when headless or backgrounded).
pub(crate) fn window_surface() -> Surface {
    WINDOW_SURFACE.load(Ordering::SeqCst)
}

/// Records the EGL surface most recently bound to the window for safe background release.
pub(crate) fn set_shown_surface(surface: Surface) {
    SHOWN_SURFACE.store(surface, Ordering::SeqCst);
}

/// Returns the host EGL context current on this thread (`0` if none).
pub fn current_egl_context() -> usize {
    unsafe { eglGetCurrentContext() }
}

/// Detaches the native window surface when the app moves into the background.
///
/// Waits up to half a second for the drawing thread to release the old window surface before
/// destroying it so Android can reclaim the native window cleanly.
pub fn release_window() {
    let old = WINDOW_SURFACE.swap(0, Ordering::SeqCst);
    present::forget_waiting_frame();
    if old == 0 {
        return;
    }
    for _ in 0..WINDOW_RELEASE_ATTEMPTS {
        if SHOWN_SURFACE.load(Ordering::SeqCst) != old {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(WINDOW_RELEASE_POLL_MS));
    }
    // Freed now, or (if still current on the drawing thread) once it moves.
    unsafe { eglDestroySurface(egl().display, old) };
    crate::log!("graphics: window let go");
}

/// Attaches a fresh Android native window surface so subsequent frames present into it.
pub fn attach_window(window: usize) {
    let egl = egl();
    if !egl.has_window || window == 0 {
        return;
    }
    let surface = unsafe { eglCreateWindowSurface(egl.display, egl.config, window, [EGL_NONE].as_ptr()) };
    if surface == 0 {
        crate::log!("graphics: the new window can't be drawn into (error {:#x})", unsafe {
            eglGetError()
        });
        return;
    }
    present::clear_last_frame_time();
    WINDOW_SURFACE.store(surface, Ordering::SeqCst);
    crate::log!("graphics: window back");
}

/// Records the Android `ANativeWindow` pointer handed over before the game starts.
pub fn set_native_window(window: usize) {
    WINDOW.store(window, Ordering::SeqCst);
}

/// Replaces the window surface with a headless pbuffer of `width` x `height` for tests.
///
/// Passing `0, 0` clears the test window surface again.
#[cfg(test)]
pub fn use_test_window(width: i32, height: i32) {
    let egl = egl();
    let surface = if width > 0 && height > 0 {
        let surface = unsafe {
            eglCreatePbufferSurface(
                egl.display,
                egl.config,
                [EGL_WIDTH, width, EGL_HEIGHT, height, EGL_NONE].as_ptr(),
            )
        };
        assert_ne!(surface, 0, "a test window surface was made (EGL error {:#x})", unsafe {
            eglGetError()
        });
        surface
    } else {
        0
    };
    let old = WINDOW_SURFACE.swap(surface, Ordering::SeqCst);
    if old != 0 {
        // Freed once no context has it current.
        unsafe { eglDestroySurface(egl.display, old) };
    }
}

/// Initializes and returns the shared host EGL display and configs.
pub(super) fn egl() -> &'static Egl {
    static EGL: OnceLock<Egl> = OnceLock::new();
    EGL.get_or_init(|| unsafe {
        let window = WINDOW.load(Ordering::SeqCst);
        let mut display = 0;
        if window == 0 && !cfg!(target_os = "android") {
            // PC tests: Mesa's display that needs no screen.
            display = eglGetPlatformDisplayEXT(EGL_PLATFORM_SURFACELESS_MESA, 0, std::ptr::null());
        }
        if display == 0 {
            display = eglGetDisplay(0);
        }
        let (mut major, mut minor) = (0, 0);
        if display == 0 || eglInitialize(display, &mut major, &mut minor) == 0 {
            crate::log!("STOP: graphics: EGL would not start (error {:#x})", eglGetError());
            report::finish(1);
        }
        eglBindAPI(EGL_OPENGL_ES_API);
        let extensions = std::ffi::CStr::from_ptr(eglQueryString(display, EGL_EXTENSIONS))
            .to_string_lossy()
            .into_owned();
        let surfaceless = extensions
            .split_whitespace()
            .any(|extension| extension == "EGL_KHR_surfaceless_context");
        // With a window, contexts that don't show anything (loading threads)
        // get a small private surface, so the same setting must allow both.
        let choices: &[i32] = if window != 0 {
            &[EGL_WINDOW_BIT | EGL_PBUFFER_BIT, EGL_WINDOW_BIT]
        } else {
            &[EGL_PBUFFER_BIT]
        };
        let choose = |renderable: i32| -> Option<Config> {
            for &surface_type in choices {
                let attributes = [
                    EGL_RED_SIZE,
                    8,
                    EGL_GREEN_SIZE,
                    8,
                    EGL_BLUE_SIZE,
                    8,
                    EGL_ALPHA_SIZE,
                    8,
                    EGL_SURFACE_TYPE,
                    surface_type,
                    EGL_RENDERABLE_TYPE,
                    renderable,
                    EGL_NONE,
                ];
                let (mut config, mut count) = (0, 0);
                eglChooseConfig(display, attributes.as_ptr(), &mut config, 1, &mut count);
                if count > 0 {
                    return Some(config);
                }
            }
            None
        };
        // One setting for OpenGL ES 3 and 1 where there is one: an ES 1 game's
        // context then draws into the same window.
        let both = choose(EGL_OPENGL_ES3_BIT | EGL_OPENGL_ES_BIT);
        let chosen = both.or_else(|| choose(EGL_OPENGL_ES3_BIT));
        let no_config = window == 0 && surfaceless && extensions.contains("EGL_KHR_no_config_context");
        if chosen.is_none() && !no_config {
            crate::log!("STOP: graphics: no OpenGL ES 3 setting fits (EGL {major}.{minor})");
            report::finish(1);
        }
        let config = chosen.unwrap_or(0);
        let es1_config = both.or_else(|| choose(EGL_OPENGL_ES_BIT)).or(no_config.then_some(0));
        let mut surface = 0;
        if window != 0 {
            surface = eglCreateWindowSurface(display, config, window, [EGL_NONE].as_ptr());
            if surface == 0 {
                crate::log!(
                    "STOP: graphics: the window can't be drawn into (error {:#x})",
                    eglGetError()
                );
                report::finish(1);
            }
        }
        crate::log!(
            "graphics: EGL {major}.{minor} ready ({})",
            if window != 0 { "window" } else { "no window" }
        );
        WINDOW_SURFACE.store(surface, Ordering::SeqCst);
        Egl {
            display,
            config,
            es1_config,
            has_window: window != 0,
            surfaceless,
        }
    })
}
