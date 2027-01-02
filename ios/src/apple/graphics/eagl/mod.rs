//! `EAGLContext` Objective-C class backed by host EGL for OpenGL ES 1, 2, and 3 contexts.
//!
//! Used by `crate::apple::register`, `crate::apple::graphics::{opengl, pictures}`,
//! `crate::apple::core_data::run_loop`, `crate::apple::screens::touch`, `crate::loader::{android, report}`,
//! and `crate::iphone_32bit::apple::{opengl, tests}`.
//!
//! An `EAGLContext` created for OpenGL ES 2 or 3 maps to an OpenGL ES 3 EGL context, while API 1
//! maps to OpenGL ES 1.1. `renderbufferStorage:fromDrawable:` backs the bound renderbuffer with
//! storage matching the layer's pixel size, and `presentRenderbuffer:` presents to the window or
//! dumps PNG frames when running headless.
//!
//! Main parts, in order: submodule declarations, public re-exports, class-size constant, and
//! `register` for installing `EAGLContext` methods and `kEAGL*` drawable property constants.

pub mod capture;
pub mod context;
pub mod display;
mod drawables;
pub mod present;
mod present_es1;
mod present_es3;
mod window;

#[cfg(feature = "own_tests")]
mod eagl_tests;

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::loader::symbols::{leak, Registry};

pub use capture::{last_frame_image, picture_area};
pub(crate) use capture::{layer_turn, save_top_down_frame_if_asked, turn_for_picture};
#[cfg(feature = "own_tests")]
pub use context::set_drawable_size;
pub(crate) use context::{current_api, next_error, save_error};
pub use context::{current_is_es1, set_context_created_observer, set_context_destroyed_observer};
#[cfg(feature = "own_tests")]
pub use display::use_test_window;
pub use display::{
    attach_window, current_egl_context, eglBindAPI, eglChooseConfig, eglCreateContext, eglCreatePbufferSurface,
    eglCreateWindowSurface, eglDestroyContext, eglDestroySurface, eglGetCurrentContext, eglGetCurrentSurface,
    eglGetDisplay, eglGetError, eglGetPlatformDisplayEXT, eglInitialize, eglMakeCurrent, eglQueryString,
    eglQuerySurface, eglSwapBuffers, eglSwapInterval, release_window, set_native_window, window_resized,
};
pub(crate) use display::{shared_egl, SharedEgl};
pub(crate) use drawables::{delete_renderbuffers, replace_storage};
pub(crate) use present::{
    begin_metal_frame, expire_hidden_frame_layer, finish_metal_frame, forget_presented_layer, forget_unshowable_frame,
    lock_kept_frame, record_metal_present, ReplayOutcome,
};
pub use present::{forget_presented_frame, frames_shown, show_waiting_frame, shown_frame_layer};
pub(crate) use window::{detach_window_for_metal, window_for_present};

const CONTEXT_INSTANCE_SIZE: usize = 8;

/// Registers the `EAGLContext` and `EAGLSharegroup` classes, their Objective-C methods, and `kEAGL*` string constants.
pub fn register(registry: &mut Registry) {
    define_class("EAGLSharegroup", "NSObject", CONTEXT_INSTANCE_SIZE);
    let context_class = define_class("EAGLContext", "NSObject", CONTEXT_INSTANCE_SIZE);
    // Contexts count references, so a freed one gives back its EGL context.
    counted::count_class(context_class);
    class_methods(
        context_class,
        &[
            ("setCurrentContext:", context::set_current as usize),
            ("currentContext", context::current as usize),
        ],
    );
    methods(
        context_class,
        &[
            ("initWithAPI:", context::init_with_api as usize),
            ("initWithAPI:sharegroup:", context::init_with_api_sharegroup as usize),
            ("API", context::api as usize),
            ("sharegroup", context::sharegroup as usize),
            (
                "renderbufferStorage:fromDrawable:",
                context::storage_from_drawable as usize,
            ),
            ("presentRenderbuffer:", present::present as usize),
            ("retain", context::retain as usize),
            ("release", context::release as usize),
            ("autorelease", context::autorelease as usize),
            ("retainCount", context::retain_count as usize),
        ],
    );
    registry.data(
        "kEAGLDrawablePropertyRetainedBacking",
        leak(string::make("EAGLDrawablePropertyRetained")),
    );
    registry.data(
        "kEAGLDrawablePropertyColorFormat",
        leak(string::make("EAGLDrawablePropertyColorFormat")),
    );
    registry.data("kEAGLColorFormatRGBA8", leak(string::make("EAGLColorFormat8888")));
    registry.data("kEAGLColorFormatRGB565", leak(string::make("EAGLColorFormat565")));
}
