//! Hand-written OpenGL ES extension handlers needing handle translation or bounds wrappers.
//!
//! Used by `super::handler` (and scanned by `super::names`). Uses `super` (`array_pointer`,
//! `guest_pointer`, `guest_pointer_or_offset`, `sync_host`), `super::super::egl::object_for`
//! (for `EGLImageKHR` handles), and `crate::engine::{log, runtime}`.
//!
//! Covers `OES_EGL_image`, `KHR_debug` sync/pointer/callback entry points (plus the GLES 3.2 core
//! `glObjectPtrLabel` / `glGetObjectPtrLabel` sync-handle wrappers), and Android's GLES 1.1
//! `*PointerBounds` wrappers.
//!
//! Main parts, in order: `handler` dispatch for EGL images, KHR/core debug labels and pointers,
//! and GLES 1.1 bounds-checked vertex array pointers.

use std::ffi::c_void;

use super::super::egl;
use super::{array_pointer, guest_pointer, guest_pointer_or_offset, sync_host};
use crate::engine::log;
use crate::engine::runtime::{mem, ArgSource, Handler, Ret};
use crate::handler;

pub(super) fn handler(name: &str) -> Option<Handler> {
    match name {
        "glEGLImageTargetTexture2DOES" => handler!(|uc, args| {
            let (target, image) = (args.u32(), egl::object_for(args.u32()));
            unsafe { host!("glEGLImageTargetTexture2DOES", fn(u32, *mut c_void))(target, image) };
            Ret::Void
        }),
        "glEGLImageTargetRenderbufferStorageOES" => handler!(|uc, args| {
            let (target, image) = (args.u32(), egl::object_for(args.u32()));
            unsafe { host!("glEGLImageTargetRenderbufferStorageOES", fn(u32, *mut c_void))(target, image) };
            Ret::Void
        }),
        "glEGLImageTargetTexStorageEXT" => handler!(|uc, args| {
            let (target, image, attributes) = (args.u32(), egl::object_for(args.u32()), guest_pointer(args.u32()));
            unsafe {
                host!("glEGLImageTargetTexStorageEXT", fn(u32, *mut c_void, *mut c_void))(target, image, attributes)
            };
            Ret::Void
        }),
        "glEGLImageTargetTextureStorageEXT" => handler!(|uc, args| {
            let (texture, image, attributes) = (args.u32(), egl::object_for(args.u32()), guest_pointer(args.u32()));
            unsafe {
                host!("glEGLImageTargetTextureStorageEXT", fn(u32, *mut c_void, *mut c_void))(
                    texture, image, attributes,
                )
            };
            Ret::Void
        }),
        "glBufferStorageExternalEXT" => handler!(|uc, args| {
            let (target, offset, size, client_buffer, flags) = (
                args.u32(),
                args.i32() as isize,
                args.i32() as isize,
                egl::object_for(args.u32()),
                args.u32(),
            );
            unsafe {
                host!("glBufferStorageExternalEXT", fn(u32, isize, isize, *mut c_void, u32))(
                    target,
                    offset,
                    size,
                    client_buffer,
                    flags,
                )
            };
            Ret::Void
        }),
        "glDebugMessageCallbackKHR" => handler!(|uc, args| {
            log::line("[bridge] the game set a GL debug callback; ignored");
            Ret::Void
        }),
        "glGetPointervKHR" => handler!(|uc, args| {
            let (which, out) = (args.u32(), args.u32());
            let mut pointer: *mut c_void = std::ptr::null_mut();
            unsafe { host!("glGetPointervKHR", fn(u32, *mut *mut c_void))(which, &mut pointer) };
            if out != 0 {
                mem().write_u32(out, guest_pointer_or_offset(pointer));
            }
            Ret::Void
        }),
        "glObjectPtrLabel" => handler!(|uc, args| {
            let (sync, length, label) = (sync_host(args.u32()), args.i32(), guest_pointer(args.u32()));
            unsafe { host!("glObjectPtrLabel", fn(*mut c_void, i32, *mut c_void))(sync, length, label) };
            Ret::Void
        }),
        "glObjectPtrLabelKHR" => handler!(|uc, args| {
            let (sync, length, label) = (sync_host(args.u32()), args.i32(), guest_pointer(args.u32()));
            unsafe { host!("glObjectPtrLabelKHR", fn(*mut c_void, i32, *mut c_void))(sync, length, label) };
            Ret::Void
        }),
        "glGetObjectPtrLabel" => handler!(|uc, args| {
            let (sync, size, length, label) = (
                sync_host(args.u32()),
                args.i32(),
                guest_pointer(args.u32()),
                guest_pointer(args.u32()),
            );
            unsafe {
                host!("glGetObjectPtrLabel", fn(*mut c_void, i32, *mut c_void, *mut c_void))(sync, size, length, label)
            };
            Ret::Void
        }),
        "glGetObjectPtrLabelKHR" => handler!(|uc, args| {
            let (sync, size, length, label) = (
                sync_host(args.u32()),
                args.i32(),
                guest_pointer(args.u32()),
                guest_pointer(args.u32()),
            );
            unsafe {
                host!("glGetObjectPtrLabelKHR", fn(*mut c_void, i32, *mut c_void, *mut c_void))(
                    sync, size, length, label,
                )
            };
            Ret::Void
        }),
        // Android GLES 1.1 bounds-checked vertex array wrappers: standard pointer args plus `count`.
        "glVertexPointerBounds" => handler!(|uc, args| {
            let (size, kind, stride, pointer, count) = (
                args.i32(),
                args.u32(),
                args.i32(),
                array_pointer(args.u32()),
                args.i32(),
            );
            unsafe {
                host!("glVertexPointerBounds", fn(i32, u32, i32, *mut c_void, i32))(size, kind, stride, pointer, count)
            };
            Ret::Void
        }),
        "glColorPointerBounds" => handler!(|uc, args| {
            let (size, kind, stride, pointer, count) = (
                args.i32(),
                args.u32(),
                args.i32(),
                array_pointer(args.u32()),
                args.i32(),
            );
            unsafe {
                host!("glColorPointerBounds", fn(i32, u32, i32, *mut c_void, i32))(size, kind, stride, pointer, count)
            };
            Ret::Void
        }),
        "glTexCoordPointerBounds" => handler!(|uc, args| {
            let (size, kind, stride, pointer, count) = (
                args.i32(),
                args.u32(),
                args.i32(),
                array_pointer(args.u32()),
                args.i32(),
            );
            unsafe {
                host!("glTexCoordPointerBounds", fn(i32, u32, i32, *mut c_void, i32))(
                    size, kind, stride, pointer, count,
                )
            };
            Ret::Void
        }),
        "glMatrixIndexPointerOESBounds" => handler!(|uc, args| {
            let (size, kind, stride, pointer, count) = (
                args.i32(),
                args.u32(),
                args.i32(),
                array_pointer(args.u32()),
                args.i32(),
            );
            unsafe {
                host!("glMatrixIndexPointerOESBounds", fn(i32, u32, i32, *mut c_void, i32))(
                    size, kind, stride, pointer, count,
                )
            };
            Ret::Void
        }),
        "glWeightPointerOESBounds" => handler!(|uc, args| {
            let (size, kind, stride, pointer, count) = (
                args.i32(),
                args.u32(),
                args.i32(),
                array_pointer(args.u32()),
                args.i32(),
            );
            unsafe {
                host!("glWeightPointerOESBounds", fn(i32, u32, i32, *mut c_void, i32))(
                    size, kind, stride, pointer, count,
                )
            };
            Ret::Void
        }),
        "glNormalPointerBounds" => handler!(|uc, args| {
            let (kind, stride, pointer, count) = (args.u32(), args.i32(), array_pointer(args.u32()), args.i32());
            unsafe { host!("glNormalPointerBounds", fn(u32, i32, *mut c_void, i32))(kind, stride, pointer, count) };
            Ret::Void
        }),
        "glPointSizePointerOESBounds" => handler!(|uc, args| {
            let (kind, stride, pointer, count) = (args.u32(), args.i32(), array_pointer(args.u32()), args.i32());
            unsafe {
                host!("glPointSizePointerOESBounds", fn(u32, i32, *mut c_void, i32))(kind, stride, pointer, count)
            };
            Ret::Void
        }),
        _ => None,
    }
}
