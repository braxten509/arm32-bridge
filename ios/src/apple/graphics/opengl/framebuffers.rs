//! Framebuffer, renderbuffer, multisample resolve, discard, and buffer-map translations.
//!
//! Used by `super::{mod, opengl_tests}` and re-exported at `super` for `crate::apple::graphics::eagl`,
//! `crate::apple::media::core_video::texture_cache`, and `crate::iphone_32bit::apple::tests`. Uses
//! `super::{constants, extensions, library}`, `crate::apple::graphics::eagl`, and `crate::loader`.
//!
//! Main parts, in order: tracing limit constant and created-framebuffer set, `framebuffer_system!`
//! ES 1/ES 3 dispatch wrappers, public `framebuffer_function`, sibling C entry points for games,
//! and private context/emulator detection and attachment helpers.

use super::constants::{
    ATTACHMENT_OBJECT_NAME, ATTACHMENT_OBJECT_TYPE, ATTACHMENT_TEXTURE_LEVEL, BUFFER_SIZE, COLOR_ATTACHMENT0,
    COLOR_BUFFER_BIT, DRAW_FRAMEBUFFER, EGL_CONTEXT_CLIENT_VERSION, FRAMEBUFFER, FRAMEBUFFER_COMPLETE, MAP_WRITE_BIT,
    MAX_SAMPLES, NEAREST, READ_FRAMEBUFFER, RENDERBUFFER, RENDERBUFFER_BINDING, RENDERBUFFER_HEIGHT,
    RENDERBUFFER_WIDTH, RENDERER, TEXTURE, TEXTURE_BINDING_TWO_DIMENSIONAL, TEXTURE_HEIGHT, TEXTURE_TWO_DIMENSIONAL,
    TEXTURE_WIDTH,
};
use super::es1_multisample;
use super::extensions::system_has_extension;
use super::library::{
    eglGetCurrentContext, eglGetCurrentDisplay, eglQueryContext, glBindTexture, glBlitFramebuffer,
    glGetBufferParameteriv, glGetIntegerv, glGetString, glGetTexLevelParameteriv, glInvalidateFramebuffer,
    glMapBufferRange, glRenderbufferStorageMultisample, required, system_extension_function, Enum,
};
use crate::apple::graphics::eagl;
use crate::loader::{describe_address, report};
use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Maximum number of framebuffer setup trace lines logged per run.
const MAX_SETUP_LOGS: usize = 80;

static MADE_FRAMEBUFFERS: Mutex<Option<HashSet<u32>>> = Mutex::new(None);

/// Declares framebuffer/blend functions that dispatch to OES names in OpenGL ES 1 contexts.
macro_rules! framebuffer_system {
    ($($name:ident ( $($argument:ident : $kind:ty),* ) $(-> $result:ty)? ;)*) => {
        $(
            #[allow(non_snake_case, dead_code, clippy::too_many_arguments)]
            pub unsafe extern "C" fn $name($($argument: $kind),*) $(-> $result)? {
                static STANDARD: OnceLock<usize> = OnceLock::new();
                static OES: OnceLock<usize> = OnceLock::new();
                let address = pick_framebuffer_function(&STANDARD, &OES, stringify!($name));
                let function: unsafe extern "C" fn($($kind),*) $(-> $result)? = unsafe { std::mem::transmute(address) };
                unsafe { function($($argument),*) }
            }
        )*
        /// Returns every generated function paired with its standard name for symbol registration.
        pub(super) fn framebuffer_family() -> Vec<(&'static str, usize)> {
            vec![$((stringify!($name), $name as usize)),*]
        }
    };
}

framebuffer_system! {
    glBindFramebuffer(target: Enum, framebuffer: u32);
    glGenFramebuffers(count: i32, out: *mut u32);
    glDeleteFramebuffers(count: i32, names: *const u32);
    glIsFramebuffer(framebuffer: u32) -> u8;
    glFramebufferRenderbuffer(target: Enum, attachment: Enum, renderbuffer_target: Enum, renderbuffer: u32);
    glFramebufferTexture2D(target: Enum, attachment: Enum, texture_target: Enum, texture: u32, level: i32);
    glCheckFramebufferStatus(target: Enum) -> Enum;
    glGetFramebufferAttachmentParameteriv(target: Enum, attachment: Enum, name: Enum, out: *mut i32);
    glBindRenderbuffer(target: Enum, renderbuffer: u32);
    glGenRenderbuffers(count: i32, out: *mut u32);
    glDeleteRenderbuffers(count: i32, names: *const u32);
    glIsRenderbuffer(renderbuffer: u32) -> u8;
    glRenderbufferStorage(target: Enum, format: Enum, width: i32, height: i32);
    glGetRenderbufferParameteriv(target: Enum, name: Enum, out: *mut i32);
    glGenerateMipmap(target: Enum);
    glBlendEquation(mode: Enum);
    glBlendEquationSeparate(rgb: Enum, alpha: Enum);
    glBlendFuncSeparate(source_rgb: Enum, destination_rgb: Enum, source_alpha: Enum, destination_alpha: Enum);
    glBindVertexArray(vertex_array: u32);
    glGenVertexArrays(count: i32, out: *mut u32);
    glDeleteVertexArrays(count: i32, names: *const u32);
    glIsVertexArray(vertex_array: u32) -> u8;
    glUnmapBuffer(target: Enum) -> u8;
    glGetBufferPointerv(target: Enum, name: Enum, out: *mut usize);
}

/// Forgets drawable metadata before the driver can reuse a renderbuffer name.
pub(super) extern "C" fn delete_renderbuffers(count: i32, names: *const u32) {
    if count > 0 && !names.is_null() {
        let slice = unsafe { std::slice::from_raw_parts(names, count as usize) };
        eagl::delete_renderbuffers(slice);
    }
    unsafe { glDeleteRenderbuffers(count, names) };
}

/// Resolves the host address for a framebuffer function in the current context.
///
/// An OpenGL ES 1 context receives the `OES_framebuffer_object` symbol because some drivers (such
/// as Pixel's PowerVR) lack the un-suffixed name in ES 1 and jump to null.
pub fn framebuffer_function(name: &'static str) -> usize {
    pick_framebuffer_function(&OnceLock::new(), &OnceLock::new(), name)
}

pub(super) extern "C" fn storage_multisample_apple(target: Enum, samples: i32, format: Enum, width: i32, height: i32) {
    if eagl::current_is_es1() {
        es1_multisample::storage_multisample(target, samples, format, width, height);
        trace_setup(format_args!(
            "ES 1 multisampled renderbuffer {format:#x} {width}x{height}, {samples} samples (single-sample backing)"
        ));
        return;
    }
    let mut most = 0;
    unsafe { glGetIntegerv(MAX_SAMPLES, &mut most) };
    eagl::replace_storage(target, || unsafe {
        glRenderbufferStorageMultisample(target, samples.min(most), format, width, height);
    });
    trace_setup(format_args!(
        "multisampled renderbuffer {format:#x} {width}x{height}, {samples} samples (chip max {most})"
    ));
}

pub(super) extern "C" fn renderbuffer_storage(target: Enum, format: Enum, width: i32, height: i32) {
    eagl::replace_storage(target, || unsafe {
        glRenderbufferStorage(target, format, width, height)
    });
    trace_setup(format_args!("renderbuffer {format:#x} {width}x{height}"));
}

pub(super) extern "C" fn framebuffer_renderbuffer(
    target: Enum,
    attachment: Enum,
    renderbuffer_target: Enum,
    renderbuffer: u32,
) {
    if eagl::current_is_es1() {
        es1_multisample::with_target(target, |mapped| unsafe {
            glFramebufferRenderbuffer(mapped, attachment, renderbuffer_target, renderbuffer);
        });
    } else {
        unsafe { glFramebufferRenderbuffer(target, attachment, renderbuffer_target, renderbuffer) };
    }
    trace_setup(format_args!(
        "framebuffer attachment {attachment:#x} = renderbuffer {renderbuffer}"
    ));
}

pub(super) extern "C" fn framebuffer_texture_two_dimensional(
    target: Enum,
    attachment: Enum,
    texture_target: Enum,
    texture: u32,
    level: i32,
) {
    if eagl::current_is_es1() {
        es1_multisample::with_target(target, |mapped| unsafe {
            glFramebufferTexture2D(mapped, attachment, texture_target, texture, level);
        });
    } else {
        unsafe { glFramebufferTexture2D(target, attachment, texture_target, texture, level) };
    }
    trace_setup(format_args!(
        "framebuffer attachment {attachment:#x} = texture {texture} level {level}"
    ));
}

pub(super) extern "C" fn get_renderbuffer_parameteriv(target: Enum, name: Enum, out: *mut i32) {
    if eagl::current_is_es1() && name == es1_multisample::RENDERBUFFER_SAMPLES_APPLE {
        if !out.is_null() {
            unsafe { *out = es1_multisample::current_renderbuffer_samples() };
        }
        return;
    }
    unsafe { glGetRenderbufferParameteriv(target, name, out) };
}

pub(super) extern "C" fn get_framebuffer_attachment_parameteriv(
    target: Enum,
    attachment: Enum,
    name: Enum,
    out: *mut i32,
) {
    if eagl::current_is_es1() {
        es1_multisample::with_target(target, |mapped| unsafe {
            glGetFramebufferAttachmentParameteriv(mapped, attachment, name, out);
        });
    } else {
        unsafe { glGetFramebufferAttachmentParameteriv(target, attachment, name, out) };
    }
}

#[inline(never)]
pub(super) extern "C" fn gen_framebuffers(count: i32, out: *mut u32) {
    if unsafe { eglGetCurrentContext() } == 0 {
        crate::log!(
            "graphics: glGenFramebuffers with no context current on this thread{}",
            report::call_chain()
        );
    }
    unsafe { glGenFramebuffers(count, out) };
    let mut made = MADE_FRAMEBUFFERS.lock().unwrap();
    let made = made.get_or_insert_with(Default::default);
    for i in 0..count.max(0) as usize {
        let name = unsafe { *out.add(i) };
        made.insert(name);
        trace_setup(format_args!("framebuffer {name} made"));
    }
}

pub(super) extern "C" fn delete_framebuffers(count: i32, names: *const u32) {
    if count > 0 && !names.is_null() {
        let slice = unsafe { std::slice::from_raw_parts(names, count as usize) };
        if eagl::current_is_es1() {
            es1_multisample::forget_framebuffers(slice);
        }
        for &name in slice {
            trace_setup(format_args!("framebuffer {name} deleted"));
        }
    }
    unsafe { glDeleteFramebuffers(count, names) };
}

/// Logs binding a framebuffer name that `glGenFramebuffers` never handed out.
#[inline(never)]
pub(super) extern "C" fn bind_framebuffer(target: Enum, framebuffer: u32) {
    let caller: usize;
    unsafe { std::arch::asm!("mov {}, x30", out(reg) caller, options(nomem, nostack)) };
    if framebuffer != 0
        && !MADE_FRAMEBUFFERS
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|made| made.contains(&framebuffer))
    {
        trace_setup(format_args!(
            "framebuffer {framebuffer} bound without being made, from {}",
            describe_address(caller)
        ));
    }
    if eagl::current_is_es1() {
        es1_multisample::bind_framebuffer(target, framebuffer);
    } else {
        unsafe { glBindFramebuffer(target, framebuffer) };
    }
}

pub(super) extern "C" fn check_framebuffer_status(target: Enum) -> Enum {
    let status = if eagl::current_is_es1() {
        es1_multisample::with_target(target, |mapped| unsafe { glCheckFramebufferStatus(mapped) })
    } else {
        unsafe { glCheckFramebufferStatus(target) }
    };
    if status != FRAMEBUFFER_COMPLETE {
        trace_setup(format_args!(
            "the game checked its framebuffer: not complete ({status:#x})"
        ));
    }
    status
}

/// `glResolveMultisampleFramebufferAPPLE`: blits the multisampled read framebuffer into draw.
///
/// The active scissor box limits the blit, matching Apple's extension behavior.
pub(super) extern "C" fn resolve_multisample_apple() {
    if eagl::current_is_es1() {
        es1_multisample::resolve_multisample();
        return;
    }
    match attachment_size(DRAW_FRAMEBUFFER) {
        Some((width, height)) => unsafe {
            glBlitFramebuffer(0, 0, width, height, 0, 0, width, height, COLOR_BUFFER_BIT, NEAREST);
        },
        None => crate::log!(
            "glResolveMultisampleFramebufferAPPLE: the draw framebuffer has no color attachment; nothing copied"
        ),
    }
}

/// `glDiscardFramebufferEXT`: translates to `glInvalidateFramebuffer` on ES 3 or driver EXT on ES 1.
///
/// Discarding is a driver hint, so doing nothing on ES 1 drivers without the extension is valid.
pub(super) extern "C" fn discard_framebuffer(target: Enum, count: i32, attachments: *const Enum) {
    if !eagl::current_is_es1() {
        unsafe { glInvalidateFramebuffer(target, count, attachments) };
        return;
    }
    static SYSTEM: OnceLock<usize> = OnceLock::new();
    static OFFERED: OnceLock<bool> = OnceLock::new();
    let address = system_extension_function(&SYSTEM, "glDiscardFramebufferEXT");
    if address != 0 && *OFFERED.get_or_init(|| system_has_extension("GL_EXT_discard_framebuffer")) {
        // Apple's ES 1 takes its multisample extension's read and draw
        // names too; an ES 1 context has one binding, which both mean.
        let target = if target == READ_FRAMEBUFFER || target == DRAW_FRAMEBUFFER {
            FRAMEBUFFER
        } else {
            target
        };
        let function: unsafe extern "C" fn(Enum, i32, *const Enum) = unsafe { std::mem::transmute(address) };
        unsafe { function(target, count, attachments) };
    }
}

/// `glMapBufferOES(target, access)`: maps the bound buffer for writing (Apple allows write-only).
pub(super) extern "C" fn map_buffer_oes(target: Enum, access: Enum) -> usize {
    if eagl::current_is_es1() {
        // OpenGL ES 1 has no glMapBufferRange: the system's own glMapBufferOES.
        static SYSTEM: OnceLock<usize> = OnceLock::new();
        let address = system_extension_function(&SYSTEM, "glMapBufferOES");
        if address == 0 {
            return 0;
        }
        let function: unsafe extern "C" fn(Enum, Enum) -> usize = unsafe { std::mem::transmute(address) };
        return unsafe { function(target, access) };
    }
    unsafe {
        let mut size = 0;
        glGetBufferParameteriv(target, BUFFER_SIZE, &mut size);
        if size <= 0 {
            return 0;
        }
        glMapBufferRange(target, 0, size as isize, MAP_WRITE_BIT)
    }
}

fn pick_framebuffer_function(standard: &OnceLock<usize>, oes: &OnceLock<usize>, name: &'static str) -> usize {
    if es1_current() {
        // The Android emulator's ES 1 driver crashes deleting framebuffers and renderbuffers
        // (GLClientState::removeFramebuffers/removeRenderbuffers lock a mutex an ES 1 context
        // never made): there they are left alone. Emulator only; real phones delete them.
        if matches!(name, "glDeleteFramebuffers" | "glDeleteRenderbuffers") && on_emulator() {
            return keep_deleted_names as usize;
        }
        *oes.get_or_init(|| required(&format!("{name}OES")))
    } else {
        *standard.get_or_init(|| required(name))
    }
}

extern "C" fn keep_deleted_names(_count: i32, _names: *const u32) {}

/// Reports whether the active GL driver belongs to the Android emulator.
fn on_emulator() -> bool {
    static EMULATOR: OnceLock<bool> = OnceLock::new();
    *EMULATOR.get_or_init(|| {
        let renderer = unsafe { glGetString(RENDERER) };
        if renderer.is_null() {
            return false;
        }
        let renderer = unsafe { std::ffi::CStr::from_ptr(renderer.cast()) }.to_string_lossy();
        let emulator = renderer.contains("Android Emulator") || renderer.contains("gfxstream");
        if emulator {
            crate::log!(
                "graphics: Android emulator's driver ({renderer}): ES 1 framebuffer and renderbuffer deletes are skipped"
            );
        }
        emulator
    })
}

/// Reports whether this thread's current EGL context is OpenGL ES 1 (cached per context).
fn es1_current() -> bool {
    thread_local! {
        static LAST: std::cell::Cell<(usize, bool)> = const { std::cell::Cell::new((0, false)) };
    }
    let context = unsafe { eglGetCurrentContext() };
    if context == 0 {
        return false;
    }
    LAST.with(|last| {
        let (known, es1) = last.get();
        if known == context {
            return es1;
        }
        let mut version = 0;
        unsafe {
            eglQueryContext(
                eglGetCurrentDisplay(),
                context,
                EGL_CONTEXT_CLIENT_VERSION,
                &mut version,
            )
        };
        let es1 = version == 1;
        last.set((context, es1));
        es1
    })
}

/// Logs the first framebuffer setup calls so build formats, sizes, and attachments are visible.
fn trace_setup(text: std::fmt::Arguments) {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    if COUNT.fetch_add(1, Ordering::Relaxed) < MAX_SETUP_LOGS {
        crate::log!("graphics: {text}");
    }
}

/// Returns the `(width, height)` of a framebuffer's first color attachment, if any.
fn attachment_size(target: Enum) -> Option<(i32, i32)> {
    unsafe {
        let (mut kind, mut name) = (0, 0);
        glGetFramebufferAttachmentParameteriv(target, COLOR_ATTACHMENT0, ATTACHMENT_OBJECT_TYPE, &mut kind);
        glGetFramebufferAttachmentParameteriv(target, COLOR_ATTACHMENT0, ATTACHMENT_OBJECT_NAME, &mut name);
        let (mut width, mut height) = (0, 0);
        if kind as Enum == RENDERBUFFER {
            let mut previous = 0;
            glGetIntegerv(RENDERBUFFER_BINDING, &mut previous);
            glBindRenderbuffer(RENDERBUFFER, name as u32);
            glGetRenderbufferParameteriv(RENDERBUFFER, RENDERBUFFER_WIDTH, &mut width);
            glGetRenderbufferParameteriv(RENDERBUFFER, RENDERBUFFER_HEIGHT, &mut height);
            glBindRenderbuffer(RENDERBUFFER, previous as u32);
        } else if kind as Enum == TEXTURE {
            let mut level = 0;
            glGetFramebufferAttachmentParameteriv(target, COLOR_ATTACHMENT0, ATTACHMENT_TEXTURE_LEVEL, &mut level);
            let mut previous = 0;
            glGetIntegerv(TEXTURE_BINDING_TWO_DIMENSIONAL, &mut previous);
            glBindTexture(TEXTURE_TWO_DIMENSIONAL, name as u32);
            glGetTexLevelParameteriv(TEXTURE_TWO_DIMENSIONAL, level, TEXTURE_WIDTH, &mut width);
            glGetTexLevelParameteriv(TEXTURE_TWO_DIMENSIONAL, level, TEXTURE_HEIGHT, &mut height);
            glBindTexture(TEXTURE_TWO_DIMENSIONAL, previous as u32);
        }
        (width > 0 && height > 0).then_some((width, height))
    }
}
