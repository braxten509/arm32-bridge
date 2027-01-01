//! Dynamic loading of host OpenGL ES and EGL libraries plus typed system-call wrappers.
//!
//! Used by `super::{constants, es1, extensions, framebuffers, merged_textures, mod, shaders,
//! textures}`, `crate::apple::graphics::eagl`, `crate::apple::media::core_video::texture_cache`,
//! `crate::loader::load`, and `crate::iphone_32bit::apple::opengl`. Uses `libc` and `crate::loader::report`.
//!
//! Main parts, in order: library and ES 1.1 symbol lists, `Enum` type alias, `system!` macro and
//! host GL/EGL bindings, public library and core-function lookup entry points, sibling symbol
//! helpers, and private loader utilities.

use crate::loader::report;
use std::sync::OnceLock;

const GLES_LIBRARY_NAMES: &[&str] = &["libGLESv3.so", "libGLESv2.so", "libGLESv2.so.2"];
const GLES1_LIBRARY_NAMES: &[&str] = &["libGLESv1_CM.so", "libGLESv1_CM.so.1"];
const EGL_LIBRARY_NAMES: &[&str] = &["libEGL.so", "libEGL.so.1"];

const VENDOR_SUFFIXES: &[&str] = &[
    "EXT", "OES", "APPLE", "IMG", "ARB", "KHR", "NV", "AMD", "QCOM", "ARM", "ANGLE",
];

/// OpenGL ES 1.1 functions that OpenGL ES 2 and 3 do not provide.
const ES1_CORE: &[&str] = &[
    "glAlphaFunc",
    "glAlphaFuncx",
    "glClearColorx",
    "glClearDepthx",
    "glClientActiveTexture",
    "glClipPlanef",
    "glClipPlanex",
    "glColor4f",
    "glColor4ub",
    "glColor4x",
    "glColorPointer",
    "glDepthRangex",
    "glDisableClientState",
    "glEnableClientState",
    "glFogf",
    "glFogfv",
    "glFogx",
    "glFogxv",
    "glFrustumf",
    "glFrustumx",
    "glGetClipPlanef",
    "glGetClipPlanex",
    "glGetFixedv",
    "glGetLightfv",
    "glGetLightxv",
    "glGetMaterialfv",
    "glGetMaterialxv",
    "glGetPointerv",
    "glGetTexEnvfv",
    "glGetTexEnviv",
    "glGetTexEnvxv",
    "glGetTexParameterxv",
    "glLightModelf",
    "glLightModelfv",
    "glLightModelx",
    "glLightModelxv",
    "glLightf",
    "glLightfv",
    "glLightx",
    "glLightxv",
    "glLineWidthx",
    "glLoadIdentity",
    "glLoadMatrixf",
    "glLoadMatrixx",
    "glLogicOp",
    "glMaterialf",
    "glMaterialfv",
    "glMaterialx",
    "glMaterialxv",
    "glMatrixMode",
    "glMultMatrixf",
    "glMultMatrixx",
    "glMultiTexCoord4f",
    "glMultiTexCoord4x",
    "glNormal3f",
    "glNormal3x",
    "glNormalPointer",
    "glOrthof",
    "glOrthox",
    "glPointParameterf",
    "glPointParameterfv",
    "glPointParameterx",
    "glPointParameterxv",
    "glPointSize",
    "glPointSizex",
    "glPolygonOffsetx",
    "glPopMatrix",
    "glPushMatrix",
    "glRotatef",
    "glRotatex",
    "glSampleCoveragex",
    "glScalef",
    "glScalex",
    "glShadeModel",
    "glTexCoordPointer",
    "glTexEnvf",
    "glTexEnvfv",
    "glTexEnvi",
    "glTexEnviv",
    "glTexEnvx",
    "glTexEnvxv",
    "glTexParameterx",
    "glTexParameterxv",
    "glTranslatef",
    "glTranslatex",
    "glVertexPointer",
];

/// OpenGL ES `GLenum` value type.
pub type Enum = u32;

/// Declares typed calls into the host OpenGL ES or EGL libraries, resolved on first use.
macro_rules! system {
    ($($name:ident ( $($argument:ident : $kind:ty),* ) $(-> $result:ty)? ;)*) => {
        $(
            #[allow(non_snake_case, dead_code, clippy::too_many_arguments)]
            pub unsafe fn $name($($argument: $kind),*) $(-> $result)? {
                static ADDRESS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
                let address = *ADDRESS.get_or_init(|| $crate::apple::graphics::opengl::required(stringify!($name)));
                let function: unsafe extern "C" fn($($kind),*) $(-> $result)? = std::mem::transmute(address);
                function($($argument),*)
            }
        )*
    };
}
pub(crate) use system;

system! {
    eglGetCurrentContext() -> usize;
    eglGetCurrentDisplay() -> usize;
    eglQueryContext(display: usize, context: usize, attribute: i32, value: *mut i32) -> u32;
    glGetError() -> Enum;
    glGetIntegerv(name: Enum, out: *mut i32);
    glGetInteger64v(name: Enum, out: *mut i64);
    glGetString(name: Enum) -> *const u8;
    glGetStringi(name: Enum, index: u32) -> *const u8;
    glIsEnabled(capability: Enum) -> u8;
    glEnable(capability: Enum);
    glDisable(capability: Enum);
    glColorMask(red: u8, green: u8, blue: u8, alpha: u8);
    glGetBooleanv(name: Enum, out: *mut u8);
    glRenderbufferStorageMultisample(target: Enum, samples: i32, format: Enum, width: i32, height: i32);
    glGetTexLevelParameteriv(target: Enum, level: i32, name: Enum, out: *mut i32);
    glBindTexture(target: Enum, texture: u32);
    glBlitFramebuffer(
        source_x0: i32,
        source_y0: i32,
        source_x1: i32,
        source_y1: i32,
        destination_x0: i32,
        destination_y0: i32,
        destination_x1: i32,
        destination_y1: i32,
        mask: u32,
        filter: Enum
    );
    glInvalidateFramebuffer(target: Enum, count: i32, attachments: *const Enum);
    glReadPixels(x: i32, y: i32, width: i32, height: i32, format: Enum, kind: Enum, out: *mut u8);
    glPixelStorei(name: Enum, value: i32);
    glBindBuffer(target: Enum, buffer: u32);
    glGetBufferParameteriv(target: Enum, name: Enum, out: *mut i32);
    glMapBufferRange(target: Enum, offset: isize, length: isize, access: u32) -> usize;
    glUnmapBuffer(target: Enum) -> u8;
    glGetBufferPointerv(target: Enum, name: Enum, out: *mut usize);
    glTexImage2D(
        target: Enum,
        level: i32,
        internal: i32,
        width: i32,
        height: i32,
        border: i32,
        format: Enum,
        kind: Enum,
        data: *const u8
    );
    glTexSubImage2D(
        target: Enum,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: Enum,
        kind: Enum,
        data: *const u8
    );
    glCompressedTexImage2D(
        target: Enum,
        level: i32,
        internal: Enum,
        width: i32,
        height: i32,
        border: i32,
        size: i32,
        data: *const u8
    );
    glCompressedTexSubImage2D(
        target: Enum,
        level: i32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        format: Enum,
        size: i32,
        data: *const u8
    );
    glTexStorage2D(target: Enum, levels: i32, internal: Enum, width: i32, height: i32);
    glCompileShader(shader: u32);
    glShaderSource(shader: u32, count: i32, sources: *const *const u8, lengths: *const i32);
    glGetShaderiv(shader: u32, name: Enum, out: *mut i32);
    glGetShaderInfoLog(shader: u32, size: i32, length: *mut i32, out: *mut u8);
    glLinkProgram(program: u32);
    glGetProgramiv(program: u32, name: Enum, out: *mut i32);
    glGetProgramInfoLog(program: u32, size: i32, length: *mut i32, out: *mut u8);
    glFinish();
    glClear(mask: u32);
    glClearColor(red: f32, green: f32, blue: f32, alpha: f32);
    glGetFloatv(name: Enum, out: *mut f32);
    glTexParameteri(target: Enum, name: Enum, value: i32);
    glTexParameterf(target: Enum, name: Enum, value: f32);
    glTexParameteriv(target: Enum, name: Enum, values: *const i32);
    glTexParameterfv(target: Enum, name: Enum, values: *const f32);
    glViewport(x: i32, y: i32, width: i32, height: i32);
    glScissor(x: i32, y: i32, width: i32, height: i32);
    glCreateShader(kind: Enum) -> u32;
    glCreateProgram() -> u32;
    glAttachShader(program: u32, shader: u32);
    glDeleteShader(shader: u32);
    glUseProgram(program: u32);
    glGetUniformLocation(program: u32, name: *const libc::c_char) -> i32;
    glUniform1i(location: i32, value: i32);
    glUniform1f(location: i32, value: f32);
    glUniform4fv(location: i32, count: i32, values: *const f32);
    glDrawArrays(mode: Enum, first: i32, count: i32);
    glGenTextures(count: i32, out: *mut u32);
    glActiveTexture(unit: Enum);
    glBindSampler(unit: u32, sampler: u32);
    glGenVertexArrays(count: i32, out: *mut u32);
    glBindVertexArray(vertex_array: u32);
}

/// Returns the loaded handle for the host OpenGL ES 3/2 library (`0` if unavailable).
pub fn gles_library() -> usize {
    static HANDLE: OnceLock<usize> = OnceLock::new();
    *HANDLE.get_or_init(|| open_first(GLES_LIBRARY_NAMES))
}

/// Returns the host OpenGL ES 1 library handle (`0` where EGL lookup serves those functions).
pub fn gles1_library() -> usize {
    static HANDLE: OnceLock<usize> = OnceLock::new();
    *HANDLE.get_or_init(|| open_first(GLES1_LIBRARY_NAMES))
}

/// Returns the loaded handle for the host EGL library (`0` if unavailable).
pub fn egl_library() -> usize {
    static HANDLE: OnceLock<usize> = OnceLock::new();
    *HANDLE.get_or_init(|| open_first(EGL_LIBRARY_NAMES))
}

/// Resolves a GL or EGL function needed by this layer, stopping loudly if the system lacks it.
pub fn required(name: &str) -> usize {
    let found = if name.starts_with("egl") {
        symbol(egl_library(), name)
    } else {
        gles_symbol(name)
    };
    if found != 0 {
        return found;
    }
    let by_egl = get_proc_address(name);
    if by_egl != 0 {
        return by_egl;
    }
    crate::log!("STOP: graphics: the system has no {name}");
    report::finish(1);
}

/// Resolves a standard (non-vendor) GL function from the system library for the loader.
///
/// Extension functions come only through the extension registration tables.
pub fn core_function(name: &str) -> Option<usize> {
    if !name.starts_with("gl") || has_vendor_ending(name) {
        return None;
    }
    let found = gles_symbol(name);
    // EGL's lookup answers any name (glvnd makes a stub for it), so only the
    // OpenGL ES 1.1 functions are asked from it.
    let found = if found == 0 && ES1_CORE.contains(&name) {
        get_proc_address(name)
    } else {
        found
    };
    (found != 0).then_some(found)
}

/// Looks up `name` inside a loaded dynamic library handle (`0` when absent).
pub(super) fn symbol(library: usize, name: &str) -> usize {
    if library == 0 {
        return 0;
    }
    let text = std::ffi::CString::new(name).unwrap();
    unsafe { libc::dlsym(library as *mut _, text.as_ptr()) as usize }
}

/// Looks up a GL or EGL entry point through `eglGetProcAddress` (`0` when absent).
pub(super) fn get_proc_address(name: &str) -> usize {
    let address = symbol(egl_library(), "eglGetProcAddress");
    if address == 0 {
        return 0;
    }
    let function: unsafe extern "C" fn(*const libc::c_char) -> usize = unsafe { std::mem::transmute(address) };
    let text = std::ffi::CString::new(name).unwrap();
    unsafe { function(text.as_ptr()) }
}

/// Looks up an extension's function; ask only when the system lists the extension.
pub fn extension_function(name: &str) -> Option<usize> {
    let found = match symbol(gles1_library(), name) {
        0 => get_proc_address(name),
        found => found,
    };
    (found != 0).then_some(found)
}

/// Resolves and caches the system's own function for an extension name (`0` if absent).
pub(super) fn system_extension_function(slot: &OnceLock<usize>, name: &str) -> usize {
    *slot.get_or_init(|| match symbol(gles1_library(), name) {
        0 => get_proc_address(name),
        found => found,
    })
}

fn open_first(names: &[&str]) -> usize {
    for name in names {
        let text = std::ffi::CString::new(*name).unwrap();
        let handle = unsafe { libc::dlopen(text.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
        if !handle.is_null() {
            return handle as usize;
        }
    }
    0
}

/// Looks up a GL function in the OpenGL ES 3/2 library, falling back to OpenGL ES 1.
fn gles_symbol(name: &str) -> usize {
    match symbol(gles_library(), name) {
        0 => symbol(gles1_library(), name),
        found => found,
    }
}

fn has_vendor_ending(name: &str) -> bool {
    VENDOR_SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}
