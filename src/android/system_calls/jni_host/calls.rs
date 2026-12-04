//! JNI host method calls, object construction, field access, and primitive array transfers.
//!
//! Used by `super::dispatch` for all `Call*Method*`, `NewObject*`, `Get*Field`, `Set*Field`,
//! and primitive array JNI functions. Uses `super` handle helpers, `super::super::java_cache`,
//! `crate::android::sound_preload`, and `crate::engine::{log, runtime}`.
//!
//! Main parts, in order: `HostResult`, method/constructor invocation (`call_method`, `new_object`),
//! field getters and setters (`get_field`, `set_field`), and primitive array operations.

use std::ffi::c_void;

use jni_sys::*;

use super::super::java_cache;
use super::{env, host_arguments, member, parse_signature, take_copy, to_guest, to_host, Member, Source, LAST_METHOD};
use crate::engine::log;
use crate::engine::runtime::{self, mem, shared, without_gil, ArgSource, Args, Ret, VaList};

const JNI_ABORT_MODE: u32 = 2;
const JNI_COMMIT_MODE: u32 = 1;

enum HostResult {
    Void,
    Word(u32),
    Wide(u64),
    Float(f32),
    Double(f64),
    Object(usize),
}

impl HostResult {
    fn into_ret(self) -> Ret {
        match self {
            HostResult::Void => Ret::Void,
            HostResult::Word(value) => Ret::U32(value),
            HostResult::Wide(value) => Ret::U64(value),
            HostResult::Float(value) => Ret::F32(value),
            HostResult::Double(value) => Ret::F64(value),
            HostResult::Object(object) => Ret::U32(to_guest(object as jobject)),
        }
    }
}

/// Calls a Java method with the guest's arguments and converts the result.
pub(super) fn call_method(name: &str, target: u32, class: u32, method: u32, args: &mut Args) -> Ret {
    LAST_METHOD.with(|cell| cell.set(method));
    let Some(entry) = member(method) else {
        log::line(&format!("[bridge] {name} with unknown method id {method:#x}"));
        return Ret::U32(0);
    };
    let (parameters, return_type) = parse_signature(&entry.signature);
    let source = if name.ends_with("MethodV") {
        Source::List(VaList { pointer: args.u32() })
    } else if name.ends_with("MethodA") {
        Source::Array(args.u32())
    } else {
        Source::Variadic(args)
    };
    let is_static = name.starts_with("CallStatic");
    let rememberable = java_cache::eligible(is_static, &parameters, return_type);
    if rememberable {
        if let Some(answer) = java_cache::answer(entry.host, return_type) {
            return answer;
        }
    }
    let values = host_arguments(&parameters, source);
    let env = env();
    #[cfg(target_os = "android")]
    crate::android::sound_preload::observe_java_call(env, &entry.name, &entry.signature, &values);
    let id = entry.host as jmethodID;
    let target_object = to_host(target);
    let class_object = to_host(class);
    let arguments = values.as_ptr();
    let is_nonvirtual = name.starts_with("CallNonvirtual");
    // Java can block or call back into the game, so let other guest threads run.
    let result = without_gil(|| unsafe {
        macro_rules! pick {
            ($virtual:ident, $nonvirtual:ident, $static_call:ident) => {
                if is_static {
                    ((**env).$static_call.unwrap())(env, target_object, id, arguments)
                } else if is_nonvirtual {
                    ((**env).$nonvirtual.unwrap())(env, target_object, class_object, id, arguments)
                } else {
                    ((**env).$virtual.unwrap())(env, target_object, id, arguments)
                }
            };
        }
        match return_type as char {
            'V' => {
                pick!(CallVoidMethodA, CallNonvirtualVoidMethodA, CallStaticVoidMethodA);
                HostResult::Void
            }
            'Z' => HostResult::Word(pick!(
                CallBooleanMethodA,
                CallNonvirtualBooleanMethodA,
                CallStaticBooleanMethodA
            ) as u32),
            'B' => HostResult::Word(pick!(CallByteMethodA, CallNonvirtualByteMethodA, CallStaticByteMethodA) as u32),
            'C' => HostResult::Word(pick!(CallCharMethodA, CallNonvirtualCharMethodA, CallStaticCharMethodA) as u32),
            'S' => HostResult::Word(pick!(CallShortMethodA, CallNonvirtualShortMethodA, CallStaticShortMethodA) as u32),
            'I' => HostResult::Word(pick!(CallIntMethodA, CallNonvirtualIntMethodA, CallStaticIntMethodA) as u32),
            'J' => HostResult::Wide(pick!(CallLongMethodA, CallNonvirtualLongMethodA, CallStaticLongMethodA) as u64),
            'F' => HostResult::Float(pick!(
                CallFloatMethodA,
                CallNonvirtualFloatMethodA,
                CallStaticFloatMethodA
            )),
            'D' => HostResult::Double(pick!(
                CallDoubleMethodA,
                CallNonvirtualDoubleMethodA,
                CallStaticDoubleMethodA
            )),
            _ => HostResult::Object(
                pick!(CallObjectMethodA, CallNonvirtualObjectMethodA, CallStaticObjectMethodA) as usize,
            ),
        }
    })
    .into_ret();
    if rememberable {
        let threw = jcall!(env, ExceptionCheck) != 0;
        let full_name = format!("{}{}", entry.name, entry.signature);
        java_cache::observe(env, entry.host, target_object, return_type, &result, threw, &full_name);
    }
    result
}

pub(super) fn new_object(env: *mut JNIEnv, name: &str, args: &mut Args) -> Ret {
    let (class, method) = (args.u32(), args.u32());
    let Some(entry) = member(method) else {
        return Ret::U32(0);
    };
    let (parameters, _) = parse_signature(&entry.signature);
    let source = match name {
        "NewObjectV" => Source::List(VaList { pointer: args.u32() }),
        "NewObjectA" => Source::Array(args.u32()),
        _ => Source::Variadic(args),
    };
    let values = host_arguments(&parameters, source);
    let class = to_host(class);
    let id = entry.host as jmethodID;
    let object = without_gil(|| jcall!(env, NewObjectA, class, id, values.as_ptr()) as usize);
    Ret::U32(to_guest(object as jobject))
}

pub(super) fn get_field(name: &str, target: u32, field: u32) -> Ret {
    let Some(entry) = member(field) else {
        return Ret::U32(0);
    };
    let env = env();
    let object = to_host(target);
    let id = entry.host as jfieldID;
    let is_static = name.starts_with("GetStatic");
    unsafe {
        macro_rules! get {
            ($instance:ident, $static_get:ident) => {
                if is_static {
                    ((**env).$static_get.unwrap())(env, object, id)
                } else {
                    ((**env).$instance.unwrap())(env, object, id)
                }
            };
        }
        match field_type(&entry) as char {
            'Z' => Ret::U32(get!(GetBooleanField, GetStaticBooleanField) as u32),
            'B' => Ret::U32(get!(GetByteField, GetStaticByteField) as u32),
            'C' => Ret::U32(get!(GetCharField, GetStaticCharField) as u32),
            'S' => Ret::U32(get!(GetShortField, GetStaticShortField) as u32),
            'I' => Ret::U32(get!(GetIntField, GetStaticIntField) as u32),
            'J' => Ret::U64(get!(GetLongField, GetStaticLongField) as u64),
            'F' => Ret::F32(get!(GetFloatField, GetStaticFloatField)),
            'D' => Ret::F64(get!(GetDoubleField, GetStaticDoubleField)),
            _ => Ret::U32(to_guest(get!(GetObjectField, GetStaticObjectField))),
        }
    }
}

pub(super) fn set_field(name: &str, target: u32, field: u32, args: &mut Args) -> Ret {
    let Some(entry) = member(field) else { return Ret::Void };
    let env = env();
    let object = to_host(target);
    let id = entry.host as jfieldID;
    let is_static = name.starts_with("SetStatic");
    unsafe {
        macro_rules! set {
            ($instance:ident, $static_set:ident, $value:expr) => {
                if is_static {
                    ((**env).$static_set.unwrap())(env, object, id, $value)
                } else {
                    ((**env).$instance.unwrap())(env, object, id, $value)
                }
            };
        }
        match field_type(&entry) as char {
            'Z' => set!(SetBooleanField, SetStaticBooleanField, args.u32() as u8),
            'B' => set!(SetByteField, SetStaticByteField, args.u32() as i8),
            'C' => set!(SetCharField, SetStaticCharField, args.u32() as u16),
            'S' => set!(SetShortField, SetStaticShortField, args.u32() as i16),
            'I' => set!(SetIntField, SetStaticIntField, args.i32()),
            'J' => set!(SetLongField, SetStaticLongField, args.i64()),
            'F' => set!(SetFloatField, SetStaticFloatField, args.f32()),
            'D' => set!(SetDoubleField, SetStaticDoubleField, args.f64()),
            _ => set!(SetObjectField, SetStaticObjectField, to_host(args.u32())),
        }
    }
    Ret::Void
}

pub(super) fn new_primitive_array(env: *mut JNIEnv, name: &str, args: &mut Args) -> Ret {
    let length = args.i32();
    let array = unsafe {
        match element_size_of(name) {
            _ if name.contains("Boolean") => ((**env).NewBooleanArray.unwrap())(env, length),
            _ if name.contains("Byte") => ((**env).NewByteArray.unwrap())(env, length),
            _ if name.contains("Char") => ((**env).NewCharArray.unwrap())(env, length),
            _ if name.contains("Short") => ((**env).NewShortArray.unwrap())(env, length),
            _ if name.contains("Int") => ((**env).NewIntArray.unwrap())(env, length),
            _ if name.contains("Long") => ((**env).NewLongArray.unwrap())(env, length),
            _ if name.contains("Float") => ((**env).NewFloatArray.unwrap())(env, length),
            _ => ((**env).NewDoubleArray.unwrap())(env, length),
        }
    };
    Ret::U32(to_guest(array))
}

pub(super) fn primitive_array_elements(env: *mut JNIEnv, name: &str, args: &mut Args) -> Ret {
    let size = element_size_of(name);
    if name.starts_with("Get") {
        let (array, is_copy) = (args.u32(), args.u32());
        let host_array = to_host(array);
        let size = if name.ends_with("Critical") {
            array_element_size(env, host_array)
        } else {
            size
        };
        let length = jcall!(env, GetArrayLength, host_array) as u32;
        // Every primitive Get*ArrayElements returns a void-compatible pointer.
        let host = jcall!(env, GetPrimitiveArrayCritical, host_array, std::ptr::null_mut()) as *const u8;
        if host.is_null() {
            return Ret::U32(0);
        }
        let bytes = size * length;
        let guest = runtime::heap().malloc(bytes.max(1));
        unsafe { std::ptr::copy_nonoverlapping(host, mem().host(guest), bytes as usize) };
        jcall!(
            env,
            ReleasePrimitiveArrayCritical,
            host_array,
            host as *mut c_void,
            JNI_ABORT
        );
        shared().state.jni_refs.copies.insert(guest, (0, size, length));
        if is_copy != 0 {
            mem().write_u8(is_copy, 1);
        }
        return Ret::U32(guest);
    }
    let (array, elements, mode) = (args.u32(), args.u32(), args.u32());
    let Some((_, size, length)) = take_copy(elements) else {
        return Ret::Void;
    };
    let host_array = to_host(array);
    if mode != JNI_ABORT_MODE {
        let host = jcall!(env, GetPrimitiveArrayCritical, host_array, std::ptr::null_mut()) as *mut u8;
        if !host.is_null() {
            unsafe { std::ptr::copy_nonoverlapping(mem().host(elements), host, (size * length) as usize) };
            jcall!(env, ReleasePrimitiveArrayCritical, host_array, host as *mut c_void, 0);
        }
    }
    if mode == JNI_COMMIT_MODE {
        shared().state.jni_refs.copies.insert(elements, (0, size, length));
    } else {
        runtime::heap().free(elements);
    }
    Ret::Void
}

pub(super) fn primitive_array_region(env: *mut JNIEnv, name: &str, args: &mut Args) -> Ret {
    let (array, start, length, buffer) = (args.u32(), args.i32(), args.i32(), args.u32());
    let host_array = to_host(array);
    let host_buffer = mem().host(buffer) as *mut c_void;
    let size = element_size_of(name) as usize;
    // Region copies go straight between the Java array and guest memory.
    let host = jcall!(env, GetPrimitiveArrayCritical, host_array, std::ptr::null_mut()) as *mut u8;
    if host.is_null() {
        return Ret::Void;
    }
    let offset = start as usize * size;
    let bytes = length as usize * size;
    unsafe {
        if name.starts_with("Get") {
            std::ptr::copy_nonoverlapping(host.add(offset), host_buffer as *mut u8, bytes);
        } else {
            std::ptr::copy_nonoverlapping(host_buffer as *const u8, host.add(offset), bytes);
        }
    }
    let mode = if name.starts_with("Get") { JNI_ABORT } else { 0 };
    jcall!(
        env,
        ReleasePrimitiveArrayCritical,
        host_array,
        host as *mut c_void,
        mode
    );
    Ret::Void
}

fn field_type(field: &Member) -> u8 {
    match field.signature.as_bytes().first() {
        Some(b'[') => b'L',
        Some(&byte) => byte,
        None => b'I',
    }
}

fn element_size_of(name: &str) -> u32 {
    if name.contains("Boolean") || name.contains("Byte") {
        1
    } else if name.contains("Char") || name.contains("Short") {
        2
    } else if name.contains("Long") || name.contains("Double") {
        8
    } else {
        4
    }
}

/// Element size of a primitive array, from its class name ("[B", "[I"...).
fn array_element_size(env: *mut JNIEnv, array: jobject) -> u32 {
    let class = jcall!(env, GetObjectClass, array);
    let class_class = jcall!(env, GetObjectClass, class);
    let get_name = jcall!(
        env,
        GetMethodID,
        class_class,
        c"getName".as_ptr(),
        c"()Ljava/lang/String;".as_ptr()
    );
    let name = jcall!(env, CallObjectMethodA, class, get_name, std::ptr::null());
    let chars = jcall!(env, GetStringUTFChars, name, std::ptr::null_mut());
    let size = match unsafe { *chars.add(1) } as u8 as char {
        'Z' | 'B' => 1,
        'C' | 'S' => 2,
        'J' | 'D' => 8,
        _ => 4,
    };
    jcall!(env, ReleaseStringUTFChars, name, chars);
    for local in [name, class_class, class] {
        jcall!(env, DeleteLocalRef, local);
    }
    size
}
