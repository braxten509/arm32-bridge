//! `libandroid` Choreographer, shared memory, SurfaceTexture, tracing, and multinetwork bridges.
//!
//! Used by `super::host::handler` on Android builds. Uses `super::super::{egl, jni_host, sockets}`,
//! `crate::engine::{log, runtime}`, and `libandroid.so`.
//!
//! Frame callbacks (`AChoreographer_postFrameCallback*`) run through a one-shot token trampoline
//! that passes 32-bit `long` timestamps to legacy callbacks and full 64-bit `int64_t` timestamps
//! (`r0`/`r1`, with `data` in `r2`) to API 29+ `*64` callbacks. `ASurfaceTexture` and
//! `AChoreographer` pointers share `egl`'s opaque handle table.
//!
//! Main parts, in order: callback and refcount state, `libandroid` FFI declarations, `handler`
//! dispatch, and private choreographer, errno, refcount, and network-resolver helpers.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use super::super::egl::{forget_handle, handle_for, object_for};
use super::super::{jni_host, sockets};
use crate::engine::log;
use crate::engine::runtime::{self, call_guest, engine, hold_gil, mem, ArgSource, Handler, Ret, Uc};
use crate::handler;

type FrameCallback64 = extern "C" fn(i64, *mut c_void);
type PostFrameCallback64Function = unsafe extern "C" fn(*mut c_void, FrameCallback64, *mut c_void);
type PostFrameCallbackDelayed64Function = unsafe extern "C" fn(*mut c_void, FrameCallback64, *mut c_void, u32);

#[derive(Clone, Copy)]
struct GuestFrameCallback {
    function: u32,
    data: u32,
    wide_timestamp: bool,
}

#[derive(Default)]
struct FrameCallbacks {
    next: usize,
    pending: HashMap<usize, GuestFrameCallback>,
}

/// One-shot `AChoreographer` callbacks keyed by unique tokens so firing removes the entry safely.
static FRAME_CALLBACKS: Mutex<Option<FrameCallbacks>> = Mutex::new(None);
/// Active guest references per host `ASurfaceTexture*` so release forgets handles safely.
static SURFACE_TEXTURE_REFS: Mutex<Option<HashMap<usize, usize>>> = Mutex::new(None);

#[link(name = "android")]
extern "C" {
    fn AChoreographer_getInstance() -> *mut c_void;
    fn AChoreographer_postFrameCallback(
        choreographer: *mut c_void,
        callback: extern "C" fn(libc::c_long, *mut c_void),
        data: *mut c_void,
    );
    fn AChoreographer_postFrameCallbackDelayed(
        choreographer: *mut c_void,
        callback: extern "C" fn(libc::c_long, *mut c_void),
        data: *mut c_void,
        delay_millis: libc::c_long,
    );
    fn ASharedMemory_create(name: *const libc::c_char, size: usize) -> i32;
    fn ASharedMemory_getSize(descriptor: i32) -> usize;
    fn ASharedMemory_setProt(descriptor: i32, protection: i32) -> i32;
    fn ASharedMemory_dupFromJava(env: *mut jni_sys::JNIEnv, shared_memory: jni_sys::jobject) -> i32;
    fn ASurfaceTexture_fromSurfaceTexture(env: *mut jni_sys::JNIEnv, surface_texture: jni_sys::jobject) -> *mut c_void;
    fn ASurfaceTexture_release(surface_texture: *mut c_void);
    fn ASurfaceTexture_acquireANativeWindow(surface_texture: *mut c_void) -> *mut c_void;
    fn ASurfaceTexture_attachToGLContext(surface_texture: *mut c_void, texture_name: u32) -> i32;
    fn ASurfaceTexture_detachFromGLContext(surface_texture: *mut c_void) -> i32;
    fn ASurfaceTexture_updateTexImage(surface_texture: *mut c_void) -> i32;
    fn ASurfaceTexture_getTransformMatrix(surface_texture: *mut c_void, matrix: *mut f32);
    fn ASurfaceTexture_getTimestamp(surface_texture: *mut c_void) -> i64;
    fn ATrace_beginSection(section_name: *const libc::c_char);
    fn ATrace_endSection();
    fn ATrace_isEnabled() -> bool;
    fn android_setprocnetwork(network: u64) -> i32;
    fn android_setsocknetwork(network: u64, socket_descriptor: i32) -> i32;
    fn android_getaddrinfofornetwork(
        network: u64,
        node: *const libc::c_char,
        service: *const libc::c_char,
        hints: *const libc::addrinfo,
        result: *mut *mut libc::addrinfo,
    ) -> i32;
}

/// Dispatches API 23–28 Choreographer, shared memory, SurfaceTexture, tracing, and multinetwork calls.
pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "AChoreographer_getInstance" => {
            handler!(|uc, args| Ret::U32(handle_for(unsafe { AChoreographer_getInstance() })))
        }
        "AChoreographer_postFrameCallback" => handler!(|uc, args| {
            let (choreographer, callback, data) = (object_for(args.u32()), args.u32(), args.u32());
            if !choreographer.is_null() && callback != 0 {
                let token = register_frame_callback(callback, data, false);
                unsafe {
                    AChoreographer_postFrameCallback(choreographer, frame_callback_trampoline, token as *mut c_void)
                };
            }
            Ret::Void
        }),
        "AChoreographer_postFrameCallbackDelayed" => handler!(|uc, args| {
            let (choreographer, callback, data, delay_millis) =
                (object_for(args.u32()), args.u32(), args.u32(), args.i32());
            if !choreographer.is_null() && callback != 0 {
                let token = register_frame_callback(callback, data, false);
                unsafe {
                    AChoreographer_postFrameCallbackDelayed(
                        choreographer,
                        frame_callback_trampoline,
                        token as *mut c_void,
                        delay_millis as libc::c_long,
                    )
                };
            }
            Ret::Void
        }),
        "AChoreographer_postFrameCallback64" => handler!(|uc, args| {
            let (choreographer, callback, data) = (object_for(args.u32()), args.u32(), args.u32());
            if !choreographer.is_null() && callback != 0 {
                let token = register_frame_callback(callback, data, true);
                if let Some(post_wide) = resolve_post_frame_callback64() {
                    unsafe { post_wide(choreographer, frame_callback64_trampoline, token as *mut c_void) };
                } else {
                    unsafe {
                        AChoreographer_postFrameCallback(choreographer, frame_callback_trampoline, token as *mut c_void)
                    };
                }
            }
            Ret::Void
        }),
        "AChoreographer_postFrameCallbackDelayed64" => handler!(|uc, args| {
            let (choreographer, callback, data, delay_millis) =
                (object_for(args.u32()), args.u32(), args.u32(), args.u32());
            if !choreographer.is_null() && callback != 0 {
                let token = register_frame_callback(callback, data, true);
                if let Some(post_wide_delayed) = resolve_post_frame_callback_delayed64() {
                    unsafe {
                        post_wide_delayed(
                            choreographer,
                            frame_callback64_trampoline,
                            token as *mut c_void,
                            delay_millis,
                        )
                    };
                } else {
                    unsafe {
                        AChoreographer_postFrameCallbackDelayed(
                            choreographer,
                            frame_callback_trampoline,
                            token as *mut c_void,
                            delay_millis as libc::c_long,
                        )
                    };
                }
            }
            Ret::Void
        }),
        "ASharedMemory_create" => handler!(|uc, args| {
            let (name, size) = (
                mem().host_or_null(args.u32()) as *const libc::c_char,
                args.u32() as usize,
            );
            clear_host_errno();
            finish_errno(uc, unsafe { ASharedMemory_create(name, size) })
        }),
        "ASharedMemory_getSize" => {
            handler!(|uc, args| { Ret::U32(unsafe { ASharedMemory_getSize(args.i32()) } as u32) })
        }
        "ASharedMemory_setProt" => handler!(|uc, args| {
            let (descriptor, protection) = (args.i32(), args.i32());
            clear_host_errno();
            finish_errno(uc, unsafe { ASharedMemory_setProt(descriptor, protection) })
        }),
        "ASharedMemory_dupFromJava" => handler!(|uc, args| {
            let (guest_env, shared_memory) = (args.u32(), args.u32());
            if guest_env == 0 || shared_memory == 0 {
                return Ret::U32(u32::MAX);
            }
            clear_host_errno();
            let descriptor = unsafe { ASharedMemory_dupFromJava(jni_host::env(), jni_host::to_host(shared_memory)) };
            finish_errno(uc, descriptor)
        }),
        "ASurfaceTexture_fromSurfaceTexture" => handler!(|uc, args| {
            let (guest_env, surface_texture) = (args.u32(), args.u32());
            if guest_env == 0 || surface_texture == 0 {
                return Ret::U32(0);
            }
            let host_texture =
                unsafe { ASurfaceTexture_fromSurfaceTexture(jni_host::env(), jni_host::to_host(surface_texture)) };
            track_surface_texture_acquire(host_texture);
            Ret::U32(handle_for(host_texture))
        }),
        "ASurfaceTexture_release" => handler!(|uc, args| {
            let guest_handle = args.u32();
            let surface_texture = object_for(guest_handle);
            if !surface_texture.is_null() {
                let last_ref = track_surface_texture_release(surface_texture);
                unsafe { ASurfaceTexture_release(surface_texture) };
                if last_ref {
                    forget_handle(guest_handle);
                }
            }
            Ret::Void
        }),
        "ASurfaceTexture_acquireANativeWindow" => handler!(|uc, args| {
            let surface_texture = object_for(args.u32());
            Ret::U32(handle_for(unsafe {
                ASurfaceTexture_acquireANativeWindow(surface_texture)
            }))
        }),
        "ASurfaceTexture_attachToGLContext" => handler!(|uc, args| {
            let (surface_texture, texture_name) = (object_for(args.u32()), args.u32());
            Ret::U32(unsafe { ASurfaceTexture_attachToGLContext(surface_texture, texture_name) } as u32)
        }),
        "ASurfaceTexture_detachFromGLContext" => handler!(|uc, args| {
            let surface_texture = object_for(args.u32());
            Ret::U32(unsafe { ASurfaceTexture_detachFromGLContext(surface_texture) } as u32)
        }),
        "ASurfaceTexture_updateTexImage" => handler!(|uc, args| {
            let surface_texture = object_for(args.u32());
            Ret::U32(unsafe { ASurfaceTexture_updateTexImage(surface_texture) } as u32)
        }),
        "ASurfaceTexture_getTransformMatrix" => handler!(|uc, args| {
            let (surface_texture, matrix) = (object_for(args.u32()), mem().host_or_null(args.u32()) as *mut f32);
            if !surface_texture.is_null() && !matrix.is_null() {
                unsafe { ASurfaceTexture_getTransformMatrix(surface_texture, matrix) };
            }
            Ret::Void
        }),
        "ASurfaceTexture_getTimestamp" => handler!(|uc, args| {
            let surface_texture = object_for(args.u32());
            Ret::U64(unsafe { ASurfaceTexture_getTimestamp(surface_texture) } as u64)
        }),
        "ATrace_beginSection" => handler!(|uc, args| {
            let section_name = mem().host_or_null(args.u32()) as *const libc::c_char;
            if !section_name.is_null() {
                unsafe { ATrace_beginSection(section_name) };
            }
            Ret::Void
        }),
        "ATrace_endSection" => handler!(|uc, args| {
            unsafe { ATrace_endSection() };
            Ret::Void
        }),
        "ATrace_isEnabled" => handler!(|uc, args| Ret::U32(u32::from(unsafe { ATrace_isEnabled() }))),
        "android_setprocnetwork" => handler!(|uc, args| {
            let network = args.u64();
            clear_host_errno();
            finish_errno(uc, unsafe { android_setprocnetwork(network) })
        }),
        "android_setsocknetwork" => handler!(|uc, args| {
            let (network, socket_descriptor) = (args.u64(), args.i32());
            clear_host_errno();
            finish_errno(uc, unsafe { android_setsocknetwork(network, socket_descriptor) })
        }),
        "android_getaddrinfofornetwork" => handler!(|uc, args| {
            let (network, node, service, hints, output) = (args.u64(), args.u32(), args.u32(), args.u32(), args.u32());
            Ret::U32(get_address_info_for_network(uc, network, node, service, hints, output) as u32)
        }),
        _ => None,
    }
}

fn track_surface_texture_acquire(surface_texture: *mut c_void) {
    if surface_texture.is_null() {
        return;
    }
    let mut guard = SURFACE_TEXTURE_REFS.lock().unwrap_or_else(|poison| poison.into_inner());
    *guard
        .get_or_insert_with(HashMap::new)
        .entry(surface_texture as usize)
        .or_insert(0) += 1;
}

fn track_surface_texture_release(surface_texture: *mut c_void) -> bool {
    let mut guard = SURFACE_TEXTURE_REFS.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(table) = guard.as_mut() else {
        return false;
    };
    let key = surface_texture as usize;
    let Some(count) = table.get_mut(&key) else {
        return false;
    };
    *count = count.saturating_sub(1);
    if *count == 0 {
        table.remove(&key);
        return true;
    }
    false
}

fn register_frame_callback(function: u32, data: u32, wide_timestamp: bool) -> usize {
    let mut guard = FRAME_CALLBACKS.lock().unwrap_or_else(|poison| poison.into_inner());
    let callbacks = guard.get_or_insert_with(FrameCallbacks::default);
    callbacks.next = callbacks.next.wrapping_add(1).max(1);
    let token = callbacks.next;
    callbacks.pending.insert(
        token,
        GuestFrameCallback {
            function,
            data,
            wide_timestamp,
        },
    );
    token
}

fn dispatch_frame_callback(frame_time_nanos: i64, data: *mut c_void) {
    let token = data as usize;
    let Some(callback) = FRAME_CALLBACKS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .as_mut()
        .and_then(|table| table.pending.remove(&token))
    else {
        return;
    };
    let _lock = hold_gil();
    let uc = engine();
    let result = if callback.wide_timestamp {
        // ARM32 AAPCS passes `(int64_t frameTimeNanos, void* data)` in `(r0 = low, r1 = high, r2 = data)`.
        let bits = frame_time_nanos as u64;
        call_guest(
            uc,
            callback.function,
            &[bits as u32, (bits >> 32) as u32, callback.data],
        )
    } else {
        call_guest(uc, callback.function, &[frame_time_nanos as i32 as u32, callback.data])
    };
    if let Err(error) = result {
        log::line(&format!("[bridge] AChoreographer frame callback failed: {error}"));
    }
}

extern "C" fn frame_callback_trampoline(frame_time_nanos: libc::c_long, data: *mut c_void) {
    dispatch_frame_callback(frame_time_nanos as i64, data);
}

extern "C" fn frame_callback64_trampoline(frame_time_nanos: i64, data: *mut c_void) {
    dispatch_frame_callback(frame_time_nanos, data);
}

fn resolve_post_frame_callback64() -> Option<PostFrameCallback64Function> {
    static FUNCTION: OnceLock<Option<PostFrameCallback64Function>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"AChoreographer_postFrameCallback64".as_ptr()) };
        if symbol.is_null() {
            let _ = unsafe { libc::dlerror() };
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut c_void, PostFrameCallback64Function>(symbol) })
    })
}

fn resolve_post_frame_callback_delayed64() -> Option<PostFrameCallbackDelayed64Function> {
    static FUNCTION: OnceLock<Option<PostFrameCallbackDelayed64Function>> = OnceLock::new();
    *FUNCTION.get_or_init(|| {
        let symbol = unsafe {
            libc::dlsym(
                libc::RTLD_DEFAULT,
                c"AChoreographer_postFrameCallbackDelayed64".as_ptr(),
            )
        };
        if symbol.is_null() {
            let _ = unsafe { libc::dlerror() };
            return None;
        }
        Some(unsafe { std::mem::transmute::<*mut c_void, PostFrameCallbackDelayed64Function>(symbol) })
    })
}

fn clear_host_errno() {
    unsafe { *libc::__errno() = 0 };
}

fn finish_errno(uc: &Uc, result: i32) -> Ret {
    if result == -1 {
        let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        if error != 0 {
            mem().write_u32(uc.get_data().errno_slot, runtime::guest_errno(error) as u32);
        }
    }
    Ret::U32(result as u32)
}

fn get_address_info_for_network(uc: &Uc, network: u64, node: u32, service: u32, hints: u32, output: u32) -> i32 {
    if output == 0 {
        return libc::EAI_FAIL;
    }
    let mut host_hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    if hints != 0 {
        let memory = mem();
        host_hints.ai_flags = memory.read_u32(hints) as i32;
        host_hints.ai_family = memory.read_u32(hints + 4) as i32;
        host_hints.ai_socktype = memory.read_u32(hints + 8) as i32;
        host_hints.ai_protocol = memory.read_u32(hints + 12) as i32;
    }
    let node_pointer = mem().host_or_null(node) as usize;
    let service_pointer = mem().host_or_null(service) as usize;
    let hints_pointer = if hints == 0 {
        0
    } else {
        &host_hints as *const libc::addrinfo as usize
    };
    let (result, error, list) = runtime::without_gil(move || {
        clear_host_errno();
        let mut list: *mut libc::addrinfo = std::ptr::null_mut();
        let result = unsafe {
            android_getaddrinfofornetwork(
                network,
                node_pointer as *const libc::c_char,
                service_pointer as *const libc::c_char,
                hints_pointer as *const libc::addrinfo,
                &mut list,
            )
        };
        let error = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
        (result, error, list as usize)
    });
    if result == 0 {
        let list = list as *mut libc::addrinfo;
        mem().write_u32(output, sockets::guest_addrinfo_chain(list));
        unsafe { libc::freeaddrinfo(list) };
    } else if result == libc::EAI_SYSTEM && error != 0 {
        mem().write_u32(uc.get_data().errno_slot, runtime::guest_errno(error) as u32);
    }
    result
}
