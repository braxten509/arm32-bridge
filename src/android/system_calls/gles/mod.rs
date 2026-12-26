//! OpenGL ES 1, 2, and 3.x host bridge, context tracking, and buffer mapping.
//!
//! Used by `super::handler_for`, `super::gles_generated`, `super::egl`, `super::threads`,
//! `crate::engine::runtime`, and `ios/src/iphone_32bit/`. Uses `crate::engine::{log, runtime}`,
//! `super::{egl, gles_generated}`, and its submodules (`dispatch`, `extensions`, `textures`).
//!
//! Most GL functions live in `gles_generated.rs`; this module tracks per-context buffer bindings,
//! share-group buffer mappings, `GLsync` handles, and embedder lookup hooks. Texture decoding and
//! texture-pack uploads live in `textures`, and special GL call handlers live in `dispatch`.
//!
//! Main parts, in order: `host!` macro, submodules, host lookup and `names`, context/share-group
//! tracking, buffer pointer and mapping helpers, `check_error`, and `handler`.

macro_rules! host {
    ($name:literal, fn($($t:ty),*) $(-> $r:ty)?) => {{
        static ADDRESS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        // Only used inside `unsafe` blocks at the call sites.
        let function: unsafe extern "C" fn($($t),*) $(-> $r)? =
            std::mem::transmute($crate::android::system_calls::gles::host_function(&ADDRESS, $name));
        function
    }};
}

mod dispatch;
mod errors;
mod extensions;
mod textures;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use super::{egl, gles_generated};
use crate::engine::log;
use crate::engine::runtime::{self, mem, Handler};

pub(super) const GL_ARRAY_BUFFER: u32 = 0x8892;
pub(super) const GL_ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
pub(super) const GL_PIXEL_PACK_BUFFER: u32 = 0x88EB;
pub(super) const GL_PIXEL_UNPACK_BUFFER: u32 = 0x88EC;
pub(super) const GL_DRAW_INDIRECT_BUFFER: u32 = 0x8F3F;
pub(super) const GL_MAP_READ_BIT: u32 = 0x0001;
pub(super) const GL_MAP_WRITE_BIT: u32 = 0x0002;
pub(super) const GL_MAP_INVALIDATE_RANGE_BIT: u32 = 0x0004;
pub(super) const GL_MAP_INVALIDATE_BUFFER_BIT: u32 = 0x0008;
pub(super) const GL_MAP_FLUSH_EXPLICIT_BIT: u32 = 0x0010;
pub(super) const GL_BUFFER_SIZE: u32 = 0x8764;

/// Where host GL functions come from when an embedder has its own (the
/// iPhone layer: Apple's extensions translated, PVRTC decoded); names it
/// doesn't know fall back to the system's library.
static HOST_LOOKUP: std::sync::OnceLock<fn(&str) -> usize> = std::sync::OnceLock::new();

/// Where the host context current on this thread comes from when the
/// embedder runs its own EGL (the iPhone layer's EAGL on Linux, where the
/// translator's EGL is absent). Unset: the translator's EGL.
static CURRENT_CONTEXT: std::sync::OnceLock<fn() -> usize> = std::sync::OnceLock::new();

/// Every host EGL context seen, by its pointer. Contexts the game did not
/// make (Java's GLSurfaceView makes them) get their own group on first sight.
static CONTEXTS: Mutex<Option<HashMap<usize, Context>>> = Mutex::new(None);
/// Bumped when a context is made (it may reuse a destroyed one's pointer).
static CONTEXT_CHANGES: AtomicU64 = AtomicU64::new(0);
pub(super) static SYNCS: Mutex<Option<Syncs>> = Mutex::new(None);

thread_local! {
    /// The context current on this thread, as last looked up: (host context,
    /// CONTEXT_CHANGES then, its state).
    static CURRENT: RefCell<Option<(usize, u64, Context)>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub(super) struct Bindings {
    /// Bound buffer per target, except the element buffer (that one belongs to
    /// the vertex array object).
    pub(super) buffers: HashMap<u32, u32>,
    pub(super) vertex_array: u32,
    /// Element buffer binding per vertex array object (0 = the default one).
    pub(super) element_buffers: HashMap<u32, u32>,
    /// Filtered `GL_EXTENSIONS` list cached per context for `glGetStringi` / `GL_NUM_EXTENSIONS`.
    pub(super) extensions: Option<Vec<String>>,
    pub(super) errors: std::collections::VecDeque<u32>,
}

/// What contexts sharing objects share.
#[derive(Default)]
pub(super) struct ShareGroup {
    /// Mapped buffers by buffer name. GL keeps a buffer mapped after another
    /// buffer is bound to the same target, so the target can't be the key.
    pub(super) mapped: HashMap<u32, Mapped>,
}

#[derive(Clone)]
struct Context {
    bindings: Arc<Mutex<Bindings>>,
    group: Arc<Mutex<ShareGroup>>,
}

/// A guest copy standing in for mapped buffer memory.
pub(super) struct Mapped {
    pub(super) target: u32,
    pub(super) copy: u32,
    pub(super) offset: u32,
    pub(super) length: u32,
    /// Upload the whole copy on unmap (else only flushed ranges were uploaded).
    pub(super) upload_on_unmap: bool,
}

/// GLsync handles (shared: a fence made on one context can be waited on in another).
#[derive(Default)]
pub(super) struct Syncs {
    pub(super) objects: HashMap<u32, usize>,
    pub(super) next: u32,
}

pub fn guest_pointer(guest: u32) -> *mut c_void {
    mem().host_or_null(guest) as *mut c_void
}

/// Sets the embedder's host GL lookup (once, before the first GL call).
pub fn set_host_lookup(lookup: fn(&str) -> usize) {
    let _ = HOST_LOOKUP.set(lookup);
}

/// Sets the embedder's current-context lookup (once, before the first GL call).
pub fn set_current_context_source(source: fn() -> usize) {
    let _ = CURRENT_CONTEXT.set(source);
}

/// Every GL name `handler` knows.
pub fn names() -> Vec<&'static str> {
    let mut names: Vec<&'static str> = [
        include_str!("dispatch.rs"),
        include_str!("extensions.rs"),
        include_str!("textures.rs"),
        include_str!("../gles_generated.rs"),
    ]
    .iter()
    .flat_map(|source| source.lines())
    .filter_map(|line| line.split_once("=>").map(|(arms, _)| arms))
    .flat_map(|arms| arms.split('"').skip(1).step_by(2))
    .filter(|name| name.starts_with("gl") && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
    .filter(|name| handler(name).is_some())
    .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// The host GL function `name`, looked up once and cached in `slot`.
pub fn host_function(slot: &AtomicUsize, name: &str) -> usize {
    let cached = slot.load(Ordering::Relaxed);
    if cached != 0 {
        return cached;
    }
    let address = HOST_LOOKUP.get().map_or(0, |embedder| embedder(name));
    let address = if address != 0 { address } else { lookup(name) };
    if address == 0 {
        panic!("GL function {name} is not available on this phone");
    }
    slot.store(address, Ordering::Relaxed);
    address
}

fn symbol_available(name: &str) -> bool {
    if HOST_LOOKUP.get().is_some_and(|embedder| embedder(name) != 0) {
        return true;
    }
    #[cfg(target_os = "android")]
    {
        lookup(name) != 0
    }
    #[cfg(not(target_os = "android"))]
    {
        true
    }
}

/// Whether the host phone (or embedder) can execute GL function `name`.
///
/// Used by `eglGetProcAddress` and `dlsym` so probing an absent vendor extension returns `NULL`
/// instead of handing out a stub that would panic on the first call.
pub fn proc_available(name: &str) -> bool {
    match name {
        "glMapBufferRange" | "glMapBufferRangeEXT" => {
            symbol_available("glMapBufferRange")
                && symbol_available("glUnmapBuffer")
                && symbol_available("glBufferSubData")
        }
        "glFlushMappedBufferRange" | "glFlushMappedBufferRangeEXT" | "glUnmapBuffer" | "glUnmapBufferOES" => {
            symbol_available("glBufferSubData")
        }
        "glMapBufferOES" => symbol_available("glGetBufferParameteriv") && symbol_available("glBufferSubData"),
        "glTexImage3DOES"
        | "glTexSubImage3DOES"
        | "glCompressedTexImage3DOES"
        | "glCompressedTexSubImage3DOES"
        | "glDebugMessageCallback"
        | "glDebugMessageCallbackKHR"
        | "glGetVertexAttribPointerv"
        | "glGetBufferPointervOES"
        | "glGetBufferPointerv" => true,
        _ => symbol_available(name),
    }
}

pub fn context_created(context: usize, share: usize) {
    let mut contexts = CONTEXTS.lock().unwrap_or_else(|poison| poison.into_inner());
    let contexts = contexts.get_or_insert_with(HashMap::new);
    let group = match share {
        0 => None,
        share => Some(Arc::clone(&contexts.entry(share).or_insert_with(new_context).group)),
    };
    let entry = Context {
        bindings: Arc::default(),
        group: group.unwrap_or_default(),
    };
    contexts.insert(context, entry);
    CONTEXT_CHANGES.fetch_add(1, Ordering::Release);
}

/// A thread that still has it current keeps its state until it moves on
/// (EGL deletes a current context only once released): its cached lookup
/// stays valid, as only a new context made at the same address bumps
/// CONTEXT_CHANGES.
pub fn context_destroyed(context: usize) {
    if let Some(contexts) = CONTEXTS.lock().unwrap_or_else(|poison| poison.into_inner()).as_mut() {
        contexts.remove(&context);
    }
}

/// Whether host context `context` has tracking entries (for tests and diagnostics).
pub fn context_tracked(context: usize) -> bool {
    CONTEXTS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_ref()
        .is_some_and(|contexts| contexts.contains_key(&context))
}

/// The buffer tracked as bound to `target` in the context current on this
/// thread (for tests and diagnostics).
pub fn bound_buffer(target: u32) -> u32 {
    bound(target)
}

/// A vertex array pointer.
pub fn array_pointer(pointer: u32) -> *mut c_void {
    offset_or_guest(bound(GL_ARRAY_BUFFER), pointer)
}

/// The indices of an indexed draw.
pub fn index_pointer(pointer: u32) -> *mut c_void {
    offset_or_guest(element_buffer(), pointer)
}

/// The command of an indirect draw.
pub fn indirect_pointer(pointer: u32) -> *mut c_void {
    offset_or_guest(bound(GL_DRAW_INDIRECT_BUFFER), pointer)
}

/// Pixels read from (texture uploads).
pub fn unpack_pointer(pointer: u32) -> *mut c_void {
    offset_or_guest(bound(GL_PIXEL_UNPACK_BUFFER), pointer)
}

/// Pixels written to (glReadPixels).
pub fn pack_pointer(pointer: u32) -> *mut c_void {
    offset_or_guest(bound(GL_PIXEL_PACK_BUFFER), pointer)
}

pub fn sync_host(handle: u32) -> *mut c_void {
    let syncs = SYNCS.lock().unwrap();
    syncs
        .as_ref()
        .and_then(|table| table.objects.get(&handle).copied())
        .unwrap_or(0) as *mut c_void
}

/// For debug.arm32bridge.glcheck=1: logs a GL error right after the call that
/// made it, with the call's first arguments (the first 300 errors).
pub fn check_error(name: &str, registers: &[u32]) {
    // A shader the driver refuses doesn't raise a GL error; it just draws nothing.
    if name == "glCompileShader" || name == "glLinkProgram" {
        let object = registers[0];
        let (status_name, log_name) = if name == "glCompileShader" {
            (0x8B81, 0x8B84)
        } else {
            (0x8B82, 0x8B84)
        };
        let mut status = 1i32;
        let mut length = 0i32;
        unsafe {
            if name == "glCompileShader" {
                host!("glGetShaderiv", fn(u32, u32, *mut i32))(object, status_name, &mut status);
                host!("glGetShaderiv", fn(u32, u32, *mut i32))(object, log_name, &mut length);
            } else {
                host!("glGetProgramiv", fn(u32, u32, *mut i32))(object, status_name, &mut status);
                host!("glGetProgramiv", fn(u32, u32, *mut i32))(object, log_name, &mut length);
            }
        }
        if status == 0 {
            let mut text = vec![0u8; length.clamp(1, 4096) as usize];
            unsafe {
                if name == "glCompileShader" {
                    host!("glGetShaderInfoLog", fn(u32, i32, *mut i32, *mut u8))(
                        object,
                        text.len() as i32,
                        std::ptr::null_mut(),
                        text.as_mut_ptr(),
                    );
                } else {
                    host!("glGetProgramInfoLog", fn(u32, i32, *mut i32, *mut u8))(
                        object,
                        text.len() as i32,
                        std::ptr::null_mut(),
                        text.as_mut_ptr(),
                    );
                }
            }
            let text = String::from_utf8_lossy(&text).trim_end_matches('\0').trim().to_string();
            log::line(&format!("[gl error] {name}({object}) failed: {text}"));
        }
    }
    let error = errors::capture_error();
    if error == 0 {
        return;
    }
    static REPORTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if REPORTED.fetch_add(1, Ordering::Relaxed) < 300 {
        let shown: Vec<String> = registers.iter().take(4).map(|reg| format!("{reg:#x}")).collect();
        log::line(&format!("[gl error] {error:#x} after {name}({})", shown.join(", ")));
    }
}

pub fn handler(name: &str) -> Option<Handler> {
    textures::handler(name)
        .or_else(|| dispatch::handler(name))
        .or_else(|| extensions::handler(name))
        .or_else(|| gles_generated::handler(name))
}

pub(super) fn with_bindings<ResultValue>(work: impl FnOnce(&mut Bindings) -> ResultValue) -> ResultValue {
    let context = current();
    let mut bindings = context.bindings.lock().unwrap_or_else(|poison| poison.into_inner());
    work(&mut bindings)
}

pub(super) fn with_group<ResultValue>(work: impl FnOnce(&mut ShareGroup) -> ResultValue) -> ResultValue {
    let context = current();
    let mut group = context.group.lock().unwrap_or_else(|poison| poison.into_inner());
    work(&mut group)
}

pub(super) fn bound(target: u32) -> u32 {
    with_bindings(|bindings| bindings.buffers.get(&target).copied().unwrap_or(0))
}

/// The buffer the context has bound to `target` right now (asked from GL, as
/// glBindBufferBase/Range binds aren't tracked here).
pub(super) fn buffer_bound_to(target: u32) -> u32 {
    let binding = match target {
        0x8892 => 0x8894, // array
        0x8893 => 0x8895, // element array
        0x88EB => 0x88ED, // pixel pack
        0x88EC => 0x88EF, // pixel unpack
        0x8A11 => 0x8A28, // uniform
        0x8C8E => 0x8C8F, // transform feedback
        0x90D2 => 0x90D3, // shader storage
        0x8F3F => 0x8F43, // draw indirect
        0x90EE => 0x90EF, // dispatch indirect
        0x92C0 => 0x92C1, // atomic counter
        other => other,   // copy read/write and texture buffer use their own name
    };
    let mut buffer = 0i32;
    unsafe { host!("glGetIntegerv", fn(u32, *mut i32))(binding, &mut buffer) };
    buffer as u32
}

/// The guest's view of a pointer GL hands back: guest memory as a guest
/// address, a buffer offset as itself, anything else as NULL.
pub(super) fn guest_pointer_or_offset(pointer: *mut c_void) -> u32 {
    let in_guest = (pointer as usize).wrapping_sub(mem().host(0) as usize);
    if !pointer.is_null() && in_guest < (1usize << 32) {
        in_guest as u32
    } else if (pointer as usize) < (1usize << 32) {
        pointer as usize as u32
    } else {
        0
    }
}

pub(super) fn element_buffer() -> u32 {
    with_bindings(|bindings| {
        bindings
            .element_buffers
            .get(&bindings.vertex_array)
            .copied()
            .unwrap_or(0)
    })
}

pub(super) fn bind_vertex_array(array: u32) {
    with_bindings(|bindings| bindings.vertex_array = array);
}

pub(super) fn forget_vertex_arrays(count: i32, arrays: u32) {
    with_bindings(|bindings| {
        for i in 0..count.max(0) as u32 {
            let array = mem().read_u32(arrays + i * 4);
            bindings.element_buffers.remove(&array);
            if bindings.vertex_array == array {
                bindings.vertex_array = 0;
            }
        }
    });
}

/// Maps `length` bytes at `offset` into a fresh guest copy. Unless the game
/// said it will overwrite the range, the copy starts with the current contents,
/// because the copy is uploaded whole.
pub(super) fn map_into_copy(
    target: u32,
    offset: u32,
    length: u32,
    access: u32,
    allow_read_fallback: bool,
) -> Option<u32> {
    if access & (GL_MAP_INVALIDATE_RANGE_BIT | GL_MAP_INVALIDATE_BUFFER_BIT) == 0 {
        if allow_read_fallback {
            errors::preserve_errors();
        }
        let current = unsafe {
            host!("glMapBufferRange", fn(u32, isize, isize, u32) -> *mut c_void)(
                target,
                offset as isize,
                length as isize,
                GL_MAP_READ_BIT,
            )
        };
        if current.is_null() {
            if !allow_read_fallback {
                return None;
            }
            // A GLES2-only context can't read buffers back; drop the error that left.
            errors::drop_probe_errors();
            let copy = runtime::heap().malloc(length.max(1));
            if copy == 0 {
                return None;
            }
            unsafe { std::ptr::write_bytes(guest_pointer(copy) as *mut u8, 0, length as usize) };
            return Some(copy);
        }
        let copy = runtime::heap().malloc(length.max(1));
        if copy != 0 {
            unsafe {
                std::ptr::copy_nonoverlapping(current as *const u8, guest_pointer(copy) as *mut u8, length as usize);
            }
        }
        unsafe { host!("glUnmapBuffer", fn(u32) -> u8)(target) };
        return (copy != 0).then_some(copy);
    }
    let mut size = -1i32;
    unsafe { host!("glGetBufferParameteriv", fn(u32, u32, *mut i32))(target, GL_BUFFER_SIZE, &mut size) };
    if size < 0 || u64::from(offset).saturating_add(u64::from(length)) > size as u64 {
        let rejected = unsafe {
            host!("glMapBufferRange", fn(u32, isize, isize, u32) -> *mut c_void)(
                target,
                offset as isize,
                length as isize,
                access,
            )
        };
        if !rejected.is_null() {
            unsafe { host!("glUnmapBuffer", fn(u32) -> u8)(target) };
        }
        return None;
    }
    let copy = runtime::heap().malloc(length.max(1));
    (copy != 0).then_some(copy)
}

/// Records a new mapping of the buffer bound to its target.
pub(super) fn remember_mapping(mapped: Mapped) {
    static OVERLAPS_REPORTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let buffer = buffer_bound_to(mapped.target);
    with_group(|group| {
        let others = group
            .mapped
            .iter()
            .filter(|(&other, entry)| other != buffer && entry.target == mapped.target)
            .count();
        if others > 0 && OVERLAPS_REPORTED.fetch_add(1, Ordering::Relaxed) < 10 {
            log::line(&format!(
                "[gles] buffer {buffer} mapped on target {:#x} while {others} other buffer(s) there are still mapped",
                mapped.target
            ));
        }
        // Mapping a buffer that is already mapped is a GL error; the old copy
        // may still be in use, so it is kept (leaked) rather than freed.
        group.mapped.insert(buffer, mapped);
    });
}

pub(super) fn upload(target: u32, offset: u32, length: u32, data: u32) {
    unsafe {
        host!("glBufferSubData", fn(u32, isize, isize, *mut c_void))(
            target,
            offset as isize,
            length as isize,
            guest_pointer(data),
        )
    };
}

pub(super) fn unmap(target: u32) -> u32 {
    let buffer = buffer_bound_to(target);
    let Some(mapped) = with_group(|group| group.mapped.remove(&buffer)) else {
        return 0;
    };
    if mapped.upload_on_unmap {
        upload(target, mapped.offset, mapped.length, mapped.copy);
    }
    runtime::heap().free(mapped.copy);
    1
}

#[cfg(target_os = "android")]
fn lookup(name: &str) -> usize {
    #[link(name = "EGL")]
    extern "C" {
        fn eglGetProcAddress(name: *const libc::c_char) -> *mut c_void;
    }
    let symbol = std::ffi::CString::new(name).unwrap();
    unsafe {
        // GLES2's library also serves GLES1 contexts for the names both have;
        // GLES1-only functions (glMatrixMode, ...) come from libGLESv1_CM.
        for library_name in [c"libGLESv2.so", c"libGLESv1_CM.so"] {
            let library = libc::dlopen(library_name.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD);
            let library = if library.is_null() {
                libc::dlopen(library_name.as_ptr(), libc::RTLD_NOW)
            } else {
                library
            };
            let direct = if library.is_null() {
                std::ptr::null_mut()
            } else {
                libc::dlsym(library, symbol.as_ptr())
            };
            if !direct.is_null() {
                return direct as usize;
            }
        }
        eglGetProcAddress(symbol.as_ptr()) as usize
    }
}

#[cfg(not(target_os = "android"))]
fn lookup(_name: &str) -> usize {
    0
}

fn new_context() -> Context {
    Context {
        bindings: Arc::default(),
        group: Arc::default(),
    }
}

/// The state of the context current on this thread (checked against EGL each
/// time, so a MakeCurrent from Java is seen too).
fn current() -> Context {
    let host = match CURRENT_CONTEXT.get() {
        Some(source) => source(),
        None => egl::current_context(),
    };
    let changes = CONTEXT_CHANGES.load(Ordering::Acquire);
    CURRENT.with(|current| {
        let mut current = current.borrow_mut();
        if let Some((context, seen, state)) = current.as_ref() {
            if *context == host && *seen == changes {
                return state.clone();
            }
        }
        let state = {
            let mut contexts = CONTEXTS.lock().unwrap_or_else(|poison| poison.into_inner());
            contexts
                .get_or_insert_with(HashMap::new)
                .entry(host)
                .or_insert_with(new_context)
                .clone()
        };
        *current = Some((host, changes, state.clone()));
        state
    })
}

/// `pointer` as a buffer offset if `buffer` is bound, else as a guest address.
fn offset_or_guest(buffer: u32, pointer: u32) -> *mut c_void {
    if buffer != 0 {
        pointer as usize as *mut c_void
    } else {
        guest_pointer(pointer)
    }
}
