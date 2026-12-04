//! OpenGL ES bindings for 32-bit iPhone games.
//!
//! Used by `apple::register` and verified by `opengl_context_tests` and `opengl_present_tests`.
//! Connects the shared 32-bit GLES handlers to the 64-bit iPhone OpenGL ES and EAGL layers so
//! Apple extensions, BGRA uploads, PVRTC decoding, and shader fixes are shared across 32/64-bit.
//!
//! Uses `arm32_bridge::android::system_calls::gles`, `arm32_bridge::iphone_32bit`,
//! `crate::apple::graphics::{eagl, opengl}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: public `register` (wires EAGL observers, core GLES, extension aliases,
//! and debug-marker functions) and internal `host_gl` lookup.

use arm32_bridge::android::system_calls::gles;
use arm32_bridge::iphone_32bit;

use crate::apple::graphics::{eagl, opengl as host_opengl};
use crate::loader::symbols;

use super::{host_functions, register_all, Ptr, I32, U32};

/// Registers every 32-bit OpenGL ES function and wires EAGL context tracking into GLES.
pub fn register() {
    gles::set_host_lookup(host_gl);
    // 32-bit EAGL uses the host EAGLContext (ios/src/apple/graphics/eagl/):
    // tell the translator's GLES handlers which EGL context is current and
    // which sharegroup a new one belongs to, so bindings and mapped buffers
    // are tracked per context and per sharegroup as on the phone.
    gles::set_current_context_source(eagl::current_egl_context);
    eagl::set_context_created_observer(gles::context_created);
    eagl::set_context_destroyed_observer(gles::context_destroyed);
    for name in gles::names() {
        if let Some(handler) = gles::handler(name) {
            super::super::function(name, handler);
        }
    }
    // Every extension function this layer advertises: one the same as a
    // standard function takes that function's guest handler (it converts
    // pointers, syncs and mapped buffers the same way).
    for name in host_opengl::extension_names() {
        if iphone_32bit::provides_function(name) {
            continue;
        }
        if let Some(handler) = host_opengl::standard_name(name).and_then(gles::handler) {
            super::super::function(name, handler);
        }
    }
    // EXT_debug_label / EXT_debug_marker (no GLES handler: Android lacks them).
    register_all(host_functions! {
        "glLabelObjectEXT" => fn(kind: U32, object: U32, length: I32, label: Ptr);
        "glGetObjectLabelEXT" => fn(kind: U32, object: U32, size: I32, length: Ptr, label: Ptr);
        "glInsertEventMarkerEXT" => fn(length: I32, marker: Ptr);
        "glPushGroupMarkerEXT" => fn(length: I32, marker: Ptr);
        "glPopGroupMarkerEXT" => fn();
    });
}

/// Resolves GL function `name` to this layer's translation, falling back to the system symbol.
fn host_gl(name: &str) -> usize {
    match symbols::lookup(name) {
        Some((address, symbols::Kind::Function)) => address,
        _ => host_opengl::core_function(name).unwrap_or(0),
    }
}
