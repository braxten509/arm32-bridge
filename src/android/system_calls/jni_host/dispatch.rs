//! Top-level JNI `JavaVM` and `JNIEnv` dispatch against the real Android JVM.
//!
//! Used by `super::super::jni` (re-exported via `super::dispatch`). Uses `super` handle helpers,
//! `super::calls` (for methods, fields, and primitive arrays), `crate::android::natives`, and
//! `crate::engine::{log, runtime}`.
//!
//! Main parts, in order: `dispatch` (`JavaVM` entry points, delegation to `calls`, and the
//! `JNIEnv` match for classes, references, frames, exceptions, strings, arrays, natives, monitors,
//! direct buffers, and reflection).

use std::ffi::{c_void, CStr};
use std::sync::atomic::Ordering;

use jni_sys::*;

use super::calls;
use super::{
    detach_current_thread, env, forget_local, guest_copy, guest_string, host_text, member_handle, release_slot,
    take_copy, to_guest, to_guest_global, to_host, HOST_ENV, HOST_VM, LOCAL_FRAMES,
};
use crate::engine::log;
use crate::engine::runtime::{self, mem, shared, stop_with_fault, without_gil, ArgSource, Args, Ret, Uc};

/// Handles one guest JNIEnv / JavaVM function against the real JVM.
pub fn dispatch(uc: &mut Uc, name: &str, args: &mut Args) -> Ret {
    match name {
        "GetEnv" => {
            let (_vm, out, _version) = (args.u32(), args.u32(), args.u32());
            let vm = HOST_VM.load(Ordering::SeqCst);
            let mut host_env: *mut c_void = std::ptr::null_mut();
            let attached = HOST_ENV.with(|cell| !cell.get().is_null())
                || unsafe { ((**vm).GetEnv.unwrap())(vm, &mut host_env, JNI_VERSION_1_6) } == JNI_OK;
            if attached {
                if !host_env.is_null() {
                    HOST_ENV.with(|cell| cell.set(host_env as *mut JNIEnv));
                }
                mem().write_u32(out, shared().state.jni.env);
                return Ret::U32(0);
            }
            mem().write_u32(out, 0);
            return Ret::U32(JNI_EDETACHED as u32);
        }
        "AttachCurrentThread" | "AttachCurrentThreadAsDaemon" => {
            let (_vm, out) = (args.u32(), args.u32());
            env();
            mem().write_u32(out, shared().state.jni.env);
            return Ret::U32(0);
        }
        "DetachCurrentThread" => {
            detach_current_thread();
            return Ret::U32(0);
        }
        "DestroyJavaVM" => return Ret::U32(u32::MAX),
        _ => {}
    }
    let _guest_env = args.u32();
    let env = env();

    if name.starts_with("Call") {
        let target = args.u32();
        let class = if name.starts_with("CallNonvirtual") {
            args.u32()
        } else {
            0
        };
        let method = args.u32();
        return calls::call_method(name, target, class, method, args);
    }
    if name.starts_with("NewObject") && name != "NewObjectArray" {
        return calls::new_object(env, name, args);
    }
    if (name.starts_with("Get") || name.starts_with("Set")) && name.ends_with("Field") {
        let (target, field) = (args.u32(), args.u32());
        return if name.starts_with("Get") {
            calls::get_field(name, target, field)
        } else {
            calls::set_field(name, target, field, args)
        };
    }
    if name.starts_with("New") && name.ends_with("Array") && name != "NewObjectArray" {
        return calls::new_primitive_array(env, name, args);
    }
    if name.ends_with("ArrayElements") || name.ends_with("ArrayCritical") {
        return calls::primitive_array_elements(env, name, args);
    }
    if name.ends_with("ArrayRegion") {
        return calls::primitive_array_region(env, name, args);
    }

    match name {
        "GetVersion" => Ret::U32(jcall!(env, GetVersion) as u32),
        "FindClass" => {
            let class_name = args.u32();
            Ret::U32(to_guest(jcall!(env, FindClass, host_text(class_name))))
        }
        "GetSuperclass" => Ret::U32(to_guest(jcall!(env, GetSuperclass, to_host(args.u32())))),
        "GetObjectClass" => Ret::U32(to_guest(jcall!(env, GetObjectClass, to_host(args.u32())))),
        "IsInstanceOf" => {
            let (object, class) = (args.u32(), args.u32());
            Ret::U32(jcall!(env, IsInstanceOf, to_host(object), to_host(class)) as u32)
        }
        "IsAssignableFrom" => {
            let (x, y) = (args.u32(), args.u32());
            Ret::U32(jcall!(env, IsAssignableFrom, to_host(x), to_host(y)) as u32)
        }
        "IsSameObject" => {
            let (x, y) = (args.u32(), args.u32());
            Ret::U32(jcall!(env, IsSameObject, to_host(x), to_host(y)) as u32)
        }
        "NewGlobalRef" => Ret::U32(to_guest_global(jcall!(env, NewGlobalRef, to_host(args.u32())))),
        "NewWeakGlobalRef" => Ret::U32(to_guest_global(jcall!(env, NewWeakGlobalRef, to_host(args.u32())))),
        "NewLocalRef" => Ret::U32(to_guest(jcall!(env, NewLocalRef, to_host(args.u32())))),
        "DeleteGlobalRef" | "DeleteWeakGlobalRef" | "DeleteLocalRef" => {
            let handle = args.u32();
            let object = to_host(handle);
            if !object.is_null() {
                match name {
                    "DeleteGlobalRef" => jcall!(env, DeleteGlobalRef, object),
                    "DeleteWeakGlobalRef" => jcall!(env, DeleteWeakGlobalRef, object),
                    _ => jcall!(env, DeleteLocalRef, object),
                }
                forget_local(handle);
            }
            Ret::Void
        }
        "PushLocalFrame" => {
            let capacity = args.i32();
            let result = jcall!(env, PushLocalFrame, capacity);
            LOCAL_FRAMES.with(|frames| frames.borrow_mut().push(Vec::new()));
            Ret::U32(result as u32)
        }
        "PopLocalFrame" => {
            let result = to_host(args.u32());
            let kept = jcall!(env, PopLocalFrame, result);
            let frame = LOCAL_FRAMES
                .with(|frames| frames.borrow_mut().pop())
                .unwrap_or_default();
            for handle in frame {
                release_slot(&mut shared().state.jni_refs, handle);
            }
            Ret::U32(to_guest(kept))
        }
        "EnsureLocalCapacity" => Ret::U32(jcall!(env, EnsureLocalCapacity, args.i32()) as u32),
        "ExceptionCheck" => Ret::U32(jcall!(env, ExceptionCheck) as u32),
        "ExceptionOccurred" => Ret::U32(to_guest(jcall!(env, ExceptionOccurred))),
        "ExceptionClear" => {
            jcall!(env, ExceptionClear);
            Ret::Void
        }
        "ExceptionDescribe" => {
            jcall!(env, ExceptionDescribe);
            Ret::Void
        }
        "Throw" => Ret::U32(jcall!(env, Throw, to_host(args.u32())) as u32),
        "ThrowNew" => {
            let (class, message) = (args.u32(), args.u32());
            Ret::U32(jcall!(env, ThrowNew, to_host(class), host_text(message)) as u32)
        }
        "FatalError" => {
            let message = guest_string(args.u32());
            stop_with_fault(uc, format!("JNI FatalError: {message}"));
            Ret::Void
        }
        "GetMethodID" | "GetStaticMethodID" | "GetFieldID" | "GetStaticFieldID" => {
            let (class, member_name, signature) = (args.u32(), args.u32(), args.u32());
            let class = to_host(class);
            let host = match name {
                "GetMethodID" => jcall!(env, GetMethodID, class, host_text(member_name), host_text(signature)) as usize,
                "GetStaticMethodID" => jcall!(
                    env,
                    GetStaticMethodID,
                    class,
                    host_text(member_name),
                    host_text(signature)
                ) as usize,
                "GetFieldID" => jcall!(env, GetFieldID, class, host_text(member_name), host_text(signature)) as usize,
                _ => jcall!(
                    env,
                    GetStaticFieldID,
                    class,
                    host_text(member_name),
                    host_text(signature)
                ) as usize,
            };
            if host == 0 {
                log::line(&format!(
                    "[bridge] Java has no {} {} {}",
                    if name.contains("Field") { "field" } else { "method" },
                    guest_string(member_name),
                    guest_string(signature)
                ));
            }
            Ret::U32(member_handle(host, guest_string(member_name), guest_string(signature)))
        }
        "AllocObject" => Ret::U32(to_guest(jcall!(env, AllocObject, to_host(args.u32())))),
        "NewStringUTF" => {
            let text = args.u32();
            Ret::U32(to_guest(jcall!(env, NewStringUTF, host_text(text))))
        }
        "NewString" => {
            let (characters, length) = (args.u32(), args.i32());
            Ret::U32(to_guest(jcall!(
                env,
                NewString,
                mem().host(characters) as *const u16,
                length
            )))
        }
        "GetStringLength" => Ret::U32(jcall!(env, GetStringLength, to_host(args.u32())) as u32),
        "GetStringUTFLength" => Ret::U32(jcall!(env, GetStringUTFLength, to_host(args.u32())) as u32),
        "GetStringUTFChars" => {
            let (string, is_copy) = (args.u32(), args.u32());
            let host_string = to_host(string);
            let host = jcall!(env, GetStringUTFChars, host_string, std::ptr::null_mut());
            if host.is_null() {
                return Ret::U32(0);
            }
            let length = unsafe { CStr::from_ptr(host) }.to_bytes().len() as u32;
            let guest = guest_copy(host as *const u8, 1, length, 1);
            jcall!(env, ReleaseStringUTFChars, host_string, host);
            if is_copy != 0 {
                mem().write_u8(is_copy, 1);
            }
            Ret::U32(guest)
        }
        "GetStringChars" | "GetStringCritical" => {
            let (string, is_copy) = (args.u32(), args.u32());
            let host_string = to_host(string);
            let length = jcall!(env, GetStringLength, host_string) as u32;
            let host = jcall!(env, GetStringChars, host_string, std::ptr::null_mut());
            if host.is_null() {
                return Ret::U32(0);
            }
            let guest = guest_copy(host as *const u8, 2, length, 2);
            jcall!(env, ReleaseStringChars, host_string, host);
            if is_copy != 0 {
                mem().write_u8(is_copy, 1);
            }
            Ret::U32(guest)
        }
        "ReleaseStringUTFChars" | "ReleaseStringChars" | "ReleaseStringCritical" => {
            let (_string, characters) = (args.u32(), args.u32());
            if take_copy(characters).is_some() {
                runtime::heap().free(characters);
            }
            Ret::Void
        }
        "GetStringRegion" | "GetStringUTFRegion" => {
            let (string, start, length, buffer) = (args.u32(), args.i32(), args.i32(), args.u32());
            let host_string = to_host(string);
            if name == "GetStringRegion" {
                jcall!(
                    env,
                    GetStringRegion,
                    host_string,
                    start,
                    length,
                    mem().host(buffer) as *mut u16
                );
            } else {
                jcall!(
                    env,
                    GetStringUTFRegion,
                    host_string,
                    start,
                    length,
                    mem().host(buffer) as *mut std::ffi::c_char
                );
            }
            Ret::Void
        }
        "GetArrayLength" => Ret::U32(jcall!(env, GetArrayLength, to_host(args.u32())) as u32),
        "NewObjectArray" => {
            let (length, class, initial) = (args.i32(), args.u32(), args.u32());
            Ret::U32(to_guest(jcall!(
                env,
                NewObjectArray,
                length,
                to_host(class),
                to_host(initial)
            )))
        }
        "GetObjectArrayElement" => {
            let (array, index) = (args.u32(), args.i32());
            Ret::U32(to_guest(jcall!(env, GetObjectArrayElement, to_host(array), index)))
        }
        "SetObjectArrayElement" => {
            let (array, index, value) = (args.u32(), args.i32(), args.u32());
            jcall!(env, SetObjectArrayElement, to_host(array), index, to_host(value));
            Ret::Void
        }
        "RegisterNatives" => {
            // JNINativeMethod in 32-bit code: name, signature, function (3 words each).
            let (class, methods, count) = (args.u32(), args.u32(), args.u32());
            let methods: Vec<(String, String, u32)> = (0..count)
                .map(|i| {
                    let at = methods + i * 12;
                    let text = |pointer: u32| {
                        mem()
                            .null_terminated(mem().read_u32(pointer))
                            .to_string_lossy()
                            .into_owned()
                    };
                    (text(at), text(at + 4), mem().read_u32(at + 8))
                })
                .collect();
            #[cfg(target_os = "android")]
            let ok = crate::android::natives::register_from_guest(env, to_host(class), &methods);
            #[cfg(not(target_os = "android"))]
            let ok = {
                let _ = (class, &methods);
                false
            };
            Ret::U32(if ok { 0 } else { u32::MAX })
        }
        "UnregisterNatives" => Ret::U32(0),
        "MonitorEnter" => {
            let object = to_host(args.u32()) as usize;
            Ret::U32(without_gil(|| jcall!(env, MonitorEnter, object as jobject)) as u32)
        }
        "MonitorExit" => Ret::U32(jcall!(env, MonitorExit, to_host(args.u32())) as u32),
        "GetJavaVM" => {
            let out = args.u32();
            mem().write_u32(out, shared().state.jni.vm);
            Ret::U32(0)
        }
        "NewDirectByteBuffer" => {
            let (address, capacity) = (args.u32(), args.i64());
            Ret::U32(to_guest(jcall!(
                env,
                NewDirectByteBuffer,
                mem().host(address) as *mut c_void,
                capacity
            )))
        }
        "GetDirectBufferAddress" => {
            let host = jcall!(env, GetDirectBufferAddress, to_host(args.u32())) as *const u8;
            let memory = mem();
            let offset = (host as usize).wrapping_sub(memory.host(0) as usize);
            Ret::U32(if offset < (1usize << 32) { offset as u32 } else { 0 })
        }
        "GetDirectBufferCapacity" => Ret::U64(jcall!(env, GetDirectBufferCapacity, to_host(args.u32())) as u64),
        "GetObjectRefType" => Ret::U32(jcall!(env, GetObjectRefType, to_host(args.u32())) as u32),
        "FromReflectedMethod" | "FromReflectedField" => {
            let reflected = to_host(args.u32());
            if reflected.is_null() {
                return Ret::U32(0);
            }
            let host = if name == "FromReflectedMethod" {
                jcall!(env, FromReflectedMethod, reflected) as usize
            } else {
                jcall!(env, FromReflectedField, reflected) as usize
            };
            #[cfg(target_os = "android")]
            let described = crate::android::natives::reflected_member(env, reflected);
            #[cfg(not(target_os = "android"))]
            let described: Option<(String, String)> = None;
            match described {
                Some((member_name, signature)) => Ret::U32(member_handle(host, member_name, signature)),
                None => Ret::U32(0),
            }
        }
        other => {
            log::line(&format!("[bridge] JNI {other} is not bridged; returned 0"));
            Ret::U32(0)
        }
    }
}
