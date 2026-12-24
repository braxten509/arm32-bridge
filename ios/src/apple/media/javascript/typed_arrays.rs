//! `JavaScriptCore` TypedArray and `ArrayBuffer` C API backed by QuickJS typed arrays.
//!
//! Used by `super::register` so games and native bridges (including Cocos2d-JS and WebGL/binary
//! loaders) can create, inspect, and share zero-copy `ArrayBuffer` and typed-array buffers.
//!
//! Uses `rquickjs_sys`, `super::{group_lock, runtime}`, and `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: `JSTypedArrayType` constants, external deallocator type, `register`,
//! type-mapping and view helpers, and C API exports.
//!
//! As on Apple, asking a value that is not a typed array or `ArrayBuffer` for its bytes or sizes
//! answers null or zero without raising.

use std::ffi::c_void;

use rquickjs_sys as quickjs;

use super::group_lock::{self, Deferred};
use super::runtime::{self, ContextHandle, ObjectHandle, ValueHandle};
use crate::loader::symbols::Registry;

const TYPED_ARRAY_INT8: u32 = 0;
const TYPED_ARRAY_INT16: u32 = 1;
const TYPED_ARRAY_INT32: u32 = 2;
const TYPED_ARRAY_UINT8: u32 = 3;
const TYPED_ARRAY_UINT8_CLAMPED: u32 = 4;
const TYPED_ARRAY_UINT16: u32 = 5;
const TYPED_ARRAY_UINT32: u32 = 6;
const TYPED_ARRAY_FLOAT32: u32 = 7;
const TYPED_ARRAY_FLOAT64: u32 = 8;
const TYPED_ARRAY_ARRAY_BUFFER: u32 = 9;
const TYPED_ARRAY_NONE: u32 = 10;
const TYPED_ARRAY_BIG_INT64: u32 = 11;
const TYPED_ARRAY_BIG_UINT64: u32 = 12;

type BytesDeallocator = extern "C" fn(*mut c_void, *mut c_void);

struct ExternalBufferDeallocator {
    deallocator: BytesDeallocator,
    context: *mut c_void,
}

/// Registers every `JSTypedArray` and `JSArrayBuffer` C entry point.
pub(super) fn register(registry: &mut Registry) {
    registry.function("JSValueGetTypedArrayType", value_get_typed_array_type as usize);
    registry.function("JSObjectMakeTypedArray", object_make_typed_array as usize);
    registry.function(
        "JSObjectMakeTypedArrayWithBytesNoCopy",
        object_make_typed_array_with_bytes_no_copy as usize,
    );
    registry.function(
        "JSObjectMakeTypedArrayWithArrayBuffer",
        object_make_typed_array_with_array_buffer as usize,
    );
    registry.function(
        "JSObjectMakeTypedArrayWithArrayBufferAndOffset",
        object_make_typed_array_with_array_buffer_and_offset as usize,
    );
    registry.function(
        "JSObjectGetTypedArrayBytesPtr",
        object_get_typed_array_bytes_pointer as usize,
    );
    registry.function("JSObjectGetTypedArrayLength", object_get_typed_array_length as usize);
    registry.function(
        "JSObjectGetTypedArrayByteLength",
        object_get_typed_array_byte_length as usize,
    );
    registry.function(
        "JSObjectGetTypedArrayByteOffset",
        object_get_typed_array_byte_offset as usize,
    );
    registry.function("JSObjectGetTypedArrayBuffer", object_get_typed_array_buffer as usize);
    registry.function(
        "JSObjectMakeArrayBufferWithBytesNoCopy",
        object_make_array_buffer_with_bytes_no_copy as usize,
    );
    registry.function(
        "JSObjectGetArrayBufferBytesPtr",
        object_get_array_buffer_bytes_pointer as usize,
    );
    registry.function(
        "JSObjectGetArrayBufferByteLength",
        object_get_array_buffer_byte_length as usize,
    );
}

fn quickjs_typed_array_enum(kind: u32) -> Option<(quickjs::JSTypedArrayEnum, usize)> {
    match kind {
        TYPED_ARRAY_INT8 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_INT8, 1)),
        TYPED_ARRAY_INT16 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_INT16, 2)),
        TYPED_ARRAY_INT32 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_INT32, 4)),
        TYPED_ARRAY_UINT8 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT8, 1)),
        TYPED_ARRAY_UINT8_CLAMPED => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT8C, 1)),
        TYPED_ARRAY_UINT16 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT16, 2)),
        TYPED_ARRAY_UINT32 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT32, 4)),
        TYPED_ARRAY_FLOAT32 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_FLOAT32, 4)),
        TYPED_ARRAY_FLOAT64 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_FLOAT64, 8)),
        TYPED_ARRAY_BIG_INT64 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_BIG_INT64, 8)),
        TYPED_ARRAY_BIG_UINT64 => Some((quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_BIG_UINT64, 8)),
        _ => None,
    }
}

fn jsc_typed_array_type(quickjs_type: i32) -> u32 {
    if quickjs_type < 0 {
        return TYPED_ARRAY_NONE;
    }
    match quickjs_type as u32 {
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_INT8 => TYPED_ARRAY_INT8,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_INT16 => TYPED_ARRAY_INT16,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_INT32 => TYPED_ARRAY_INT32,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT8 => TYPED_ARRAY_UINT8,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT8C => TYPED_ARRAY_UINT8_CLAMPED,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT16 => TYPED_ARRAY_UINT16,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_UINT32 => TYPED_ARRAY_UINT32,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_FLOAT32 => TYPED_ARRAY_FLOAT32,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_FLOAT64 => TYPED_ARRAY_FLOAT64,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_BIG_INT64 => TYPED_ARRAY_BIG_INT64,
        quickjs::JSTypedArrayEnum_JS_TYPED_ARRAY_BIG_UINT64 => TYPED_ARRAY_BIG_UINT64,
        _ => TYPED_ARRAY_NONE,
    }
}

unsafe extern "C" fn external_buffer_realloc(
    _raw_runtime: *mut quickjs::JSRuntime,
    opaque: *mut c_void,
    pointer: *mut c_void,
    new_size: quickjs::size_t,
) -> *mut c_void {
    // A request to grow is refused; a size of zero frees, and the guest is told once unlocked.
    if new_size == 0 && !opaque.is_null() {
        let holder = Box::from_raw(opaque as *mut ExternalBufferDeallocator);
        group_lock::defer(Deferred::FreeBytes {
            deallocator: holder.deallocator,
            bytes: pointer,
            context: holder.context,
        });
    }
    std::ptr::null_mut()
}

unsafe fn make_external_array_buffer(
    raw_context: *mut quickjs::JSContext,
    bytes: *mut c_void,
    byte_length: usize,
    bytes_deallocator: Option<BytesDeallocator>,
    deallocator_context: *mut c_void,
) -> quickjs::JSValue {
    // No memory to share: QuickJS would give its own byte to our deallocator, so hand back now.
    if bytes.is_null() {
        if let Some(deallocator) = bytes_deallocator {
            group_lock::defer(Deferred::FreeBytes {
                deallocator,
                bytes,
                context: deallocator_context,
            });
        }
        return quickjs::JS_NewArrayBufferCopy(raw_context, std::ptr::null(), 0);
    }
    let (realloc_callback, opaque) = match bytes_deallocator {
        Some(deallocator) => {
            let holder = Box::new(ExternalBufferDeallocator {
                deallocator,
                context: deallocator_context,
            });
            (
                Some(external_buffer_realloc as unsafe extern "C" fn(_, _, _, _) -> _),
                Box::into_raw(holder) as *mut c_void,
            )
        }
        None => (None, std::ptr::null_mut()),
    };
    let created = quickjs::JS_NewArrayBuffer(
        raw_context,
        bytes as *mut u8,
        byte_length as quickjs::size_t,
        0,
        realloc_callback,
        opaque,
        false,
    );
    if quickjs::JS_IsException(created) && !opaque.is_null() {
        drop(Box::from_raw(opaque as *mut ExternalBufferDeallocator));
    }
    created
}

extern "C" fn value_get_typed_array_type(
    context: ContextHandle,
    value: ValueHandle,
    _exception_out: *mut ValueHandle,
) -> u32 {
    if value == 0 || (value & 1) != 0 {
        return TYPED_ARRAY_NONE;
    }
    runtime::with_context(context, |_raw_context, _raw_runtime, group| unsafe {
        let resolved = runtime::resolve_value(group, value);
        if quickjs::JS_IsArrayBuffer(resolved) {
            return TYPED_ARRAY_ARRAY_BUFFER;
        }
        jsc_typed_array_type(quickjs::JS_GetTypedArrayType(resolved))
    })
    .unwrap_or(TYPED_ARRAY_NONE)
}

extern "C" fn object_make_typed_array(
    context: ContextHandle,
    array_type: u32,
    length: usize,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    let Some((quickjs_type, _element_size)) = quickjs_typed_array_enum(array_type) else {
        return 0;
    };
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let mut argument = quickjs::JS_NewFloat64(length as f64);
        let created = quickjs::JS_NewTypedArray(raw_context, 1, &mut argument, quickjs_type);
        if quickjs::JS_IsException(created) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(0)
}

extern "C" fn object_make_typed_array_with_bytes_no_copy(
    context: ContextHandle,
    array_type: u32,
    bytes: *mut c_void,
    byte_length: usize,
    bytes_deallocator: Option<BytesDeallocator>,
    deallocator_context: *mut c_void,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    let Some((quickjs_type, _element_size)) = quickjs_typed_array_enum(array_type) else {
        return 0;
    };
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let buffer =
            make_external_array_buffer(raw_context, bytes, byte_length, bytes_deallocator, deallocator_context);
        if quickjs::JS_IsException(buffer) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            return 0;
        }
        let mut arguments = [buffer];
        let created = quickjs::JS_NewTypedArray(raw_context, 1, arguments.as_mut_ptr(), quickjs_type);
        quickjs::JS_FreeValue(raw_context, buffer);
        if quickjs::JS_IsException(created) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(0)
}

extern "C" fn object_make_typed_array_with_array_buffer(
    context: ContextHandle,
    array_type: u32,
    buffer: ObjectHandle,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    let Some((quickjs_type, _element_size)) = quickjs_typed_array_enum(array_type) else {
        return 0;
    };
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let mut arguments = [runtime::resolve_value(group, buffer)];
        let created = quickjs::JS_NewTypedArray(raw_context, 1, arguments.as_mut_ptr(), quickjs_type);
        if quickjs::JS_IsException(created) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(0)
}

extern "C" fn object_make_typed_array_with_array_buffer_and_offset(
    context: ContextHandle,
    array_type: u32,
    buffer: ObjectHandle,
    byte_offset: usize,
    length: usize,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    let Some((quickjs_type, _element_size)) = quickjs_typed_array_enum(array_type) else {
        return 0;
    };
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let mut arguments = [
            runtime::resolve_value(group, buffer),
            quickjs::JS_NewFloat64(byte_offset as f64),
            quickjs::JS_NewFloat64(length as f64),
        ];
        let created = quickjs::JS_NewTypedArray(raw_context, 3, arguments.as_mut_ptr(), quickjs_type);
        if quickjs::JS_IsException(created) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, created)
        }
    })
    .unwrap_or(0)
}

/// Where a typed array looks into its buffer, in bytes.
struct View {
    buffer: quickjs::JSValue,
    byte_offset: usize,
    byte_length: usize,
    bytes_per_element: usize,
}

/// The view `target` is, with an owned buffer reference; `None` without raising for other values.
unsafe fn view_of(raw_context: *mut quickjs::JSContext, target: quickjs::JSValue) -> Option<View> {
    if quickjs::JS_GetTypedArrayType(target) < 0 {
        return None;
    }
    let mut byte_offset: quickjs::size_t = 0;
    let mut byte_length: quickjs::size_t = 0;
    let mut bytes_per_element: quickjs::size_t = 0;
    let buffer = quickjs::JS_GetTypedArrayBuffer(
        raw_context,
        target,
        &mut byte_offset,
        &mut byte_length,
        &mut bytes_per_element,
    );
    if quickjs::JS_IsException(buffer) {
        let discarded = quickjs::JS_GetException(raw_context);
        quickjs::JS_FreeValue(raw_context, discarded);
        return None;
    }
    Some(View {
        buffer,
        byte_offset: byte_offset as usize,
        byte_length: byte_length as usize,
        bytes_per_element: bytes_per_element as usize,
    })
}

fn measure(context: ContextHandle, object: ObjectHandle, read: impl FnOnce(&View) -> usize) -> usize {
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let Some(view) = view_of(raw_context, runtime::resolve_value(group, object)) else {
            return 0;
        };
        quickjs::JS_FreeValue(raw_context, view.buffer);
        read(&view)
    })
    .unwrap_or(0)
}

/// The bytes of an `ArrayBuffer`, or null without raising when `target` is not one or is detached.
unsafe fn buffer_bytes(raw_context: *mut quickjs::JSContext, target: quickjs::JSValue) -> (*mut c_void, usize) {
    if !quickjs::JS_IsArrayBuffer(target) {
        return (std::ptr::null_mut(), 0);
    }
    let mut size: quickjs::size_t = 0;
    let bytes = quickjs::JS_GetArrayBuffer(raw_context, &mut size, target);
    if bytes.is_null() && quickjs::JS_HasException(raw_context) {
        let discarded = quickjs::JS_GetException(raw_context);
        quickjs::JS_FreeValue(raw_context, discarded);
    }
    (bytes as *mut c_void, size as usize)
}

/// Returns the backing buffer's start: callers add `JSObjectGetTypedArrayByteOffset`, as on Apple.
extern "C" fn object_get_typed_array_bytes_pointer(
    context: ContextHandle,
    object: ObjectHandle,
    _exception_out: *mut ValueHandle,
) -> *mut c_void {
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        let Some(view) = view_of(raw_context, runtime::resolve_value(group, object)) else {
            return std::ptr::null_mut();
        };
        let (bytes, _size) = buffer_bytes(raw_context, view.buffer);
        quickjs::JS_FreeValue(raw_context, view.buffer);
        bytes
    })
    .unwrap_or(std::ptr::null_mut())
}

extern "C" fn object_get_typed_array_length(
    context: ContextHandle,
    object: ObjectHandle,
    _exception_out: *mut ValueHandle,
) -> usize {
    measure(context, object, |view| {
        view.byte_length.checked_div(view.bytes_per_element).unwrap_or(0)
    })
}

extern "C" fn object_get_typed_array_byte_length(
    context: ContextHandle,
    object: ObjectHandle,
    _exception_out: *mut ValueHandle,
) -> usize {
    measure(context, object, |view| view.byte_length)
}

extern "C" fn object_get_typed_array_byte_offset(
    context: ContextHandle,
    object: ObjectHandle,
    _exception_out: *mut ValueHandle,
) -> usize {
    measure(context, object, |view| view.byte_offset)
}

extern "C" fn object_get_typed_array_buffer(
    context: ContextHandle,
    object: ObjectHandle,
    _exception_out: *mut ValueHandle,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        match view_of(raw_context, runtime::resolve_value(group, object)) {
            Some(view) => runtime::expose_owned_value(raw_runtime, group, view.buffer),
            None => 0,
        }
    })
    .unwrap_or(0)
}

extern "C" fn object_make_array_buffer_with_bytes_no_copy(
    context: ContextHandle,
    bytes: *mut c_void,
    byte_length: usize,
    bytes_deallocator: Option<BytesDeallocator>,
    deallocator_context: *mut c_void,
    exception_out: *mut ValueHandle,
) -> ObjectHandle {
    runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let buffer =
            make_external_array_buffer(raw_context, bytes, byte_length, bytes_deallocator, deallocator_context);
        if quickjs::JS_IsException(buffer) {
            runtime::record_exception(raw_context, raw_runtime, group, exception_out);
            0
        } else {
            runtime::expose_owned_value(raw_runtime, group, buffer)
        }
    })
    .unwrap_or(0)
}

extern "C" fn object_get_array_buffer_bytes_pointer(
    context: ContextHandle,
    object: ObjectHandle,
    _exception_out: *mut ValueHandle,
) -> *mut c_void {
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        buffer_bytes(raw_context, runtime::resolve_value(group, object)).0
    })
    .unwrap_or(std::ptr::null_mut())
}

extern "C" fn object_get_array_buffer_byte_length(
    context: ContextHandle,
    object: ObjectHandle,
    _exception_out: *mut ValueHandle,
) -> usize {
    runtime::with_context(context, |raw_context, _raw_runtime, group| unsafe {
        buffer_bytes(raw_context, runtime::resolve_value(group, object)).1
    })
    .unwrap_or(0)
}
