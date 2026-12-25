//! Bridging Objective-C blocks (`NSBlock`) into callable QuickJS function objects.
//!
//! Used by `super::value_bridge` when an Objective-C block is assigned into a `JSContext` or
//! converted to a `JSValue`. Copies the block for as long as QuickJS holds the function, converts
//! arguments by the block's signature, and keeps `JSContext`'s current-call state.
//!
//! Uses `rquickjs_sys`, `super::{block_signature, class_exotic, context_api, group_lock, runtime,
//! value_api, value_bridge, values}`, `crate::apple::core_data`, `crate::apple::graphics::geometry`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: register counts, `wrap_block_as_js_function` and `block_of`, the argument
//! registers, the block invoker, and QuickJS wrapper class callbacks.

use std::ffi::{c_int, c_void};

use rquickjs_sys as quickjs;

use super::block_signature::{read_block_signature, BlockSignature, ObjectClass, ValueKind};
use super::class_exotic::throw_jsc_exception;
use super::context_api::{self, CallFrame};
use super::group_lock::{self, Deferred};
use super::runtime::{
    self, ContextGroup, ContextHandle, ObjectHandle, ValueHandle, HANDLE_FALSE, HANDLE_TRUE, HANDLE_UNDEFINED,
};
use super::value_api;
use super::value_bridge;
use super::values;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple_objects::runtime::{self as objc, Id};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `x1` to `x7`: `x0` carries the block itself.
const INTEGER_REGISTERS: usize = 7;
/// `d0` to `d7`.
const FLOAT_REGISTERS: usize = 8;

#[derive(Default)]
struct Registers {
    integers: [usize; INTEGER_REGISTERS],
    floats: [f64; FLOAT_REGISTERS],
    integer_count: usize,
    float_count: usize,
}

impl Registers {
    /// Takes the next integer registers for `words`, all of them or none.
    fn integer(&mut self, words: &[usize]) {
        let end = self.integer_count + words.len();
        if end <= INTEGER_REGISTERS {
            self.integers[self.integer_count..end].copy_from_slice(words);
        }
        self.integer_count = end.min(INTEGER_REGISTERS);
    }

    /// Takes the next floating-point registers for `members`, all of them or none.
    fn float(&mut self, members: &[f64]) {
        let end = self.float_count + members.len();
        if end <= FLOAT_REGISTERS {
            self.floats[self.float_count..end].copy_from_slice(members);
        }
        self.float_count = end.min(FLOAT_REGISTERS);
    }
}

struct BlockClosureData {
    block: usize,
}

/// Wraps an Objective-C block as a callable QuickJS function object owned by QuickJS GC.
pub(super) fn wrap_block_as_js_function(context_handle: ContextHandle, block: Id) -> ValueHandle {
    let copied = block_copy(block as *mut BlockHeader) as usize;
    if copied == 0 {
        return HANDLE_UNDEFINED;
    }
    runtime::with_context(context_handle, |raw_context, raw_runtime, group| unsafe {
        let class_id = ensure_block_wrapper_class(raw_runtime, group);
        let function_proto = quickjs::JS_GetFunctionProto(raw_context);
        let created = quickjs::JS_NewObjectProtoClass(raw_context, function_proto, class_id);
        quickjs::JS_FreeValue(raw_context, function_proto);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            block_release(copied as *mut BlockHeader);
            return HANDLE_UNDEFINED;
        }
        let opaque = Box::into_raw(Box::new(BlockClosureData { block: copied })) as *mut c_void;
        quickjs::JS_SetOpaque(created, opaque);
        runtime::expose_owned_value(raw_runtime, group, created)
    })
    .unwrap_or(HANDLE_UNDEFINED)
}

/// The block behind a function made by `wrap_block_as_js_function`, if `value` is one.
pub(super) fn block_of(context_handle: ContextHandle, value: ValueHandle) -> Option<Id> {
    runtime::with_context(context_handle, |_raw_context, _raw_runtime, group| unsafe {
        let class_id = runtime::block_wrapper_class_id(group);
        if class_id == 0 {
            return None;
        }
        let opaque = quickjs::JS_GetOpaque(runtime::resolve_value(group, value), class_id);
        (!opaque.is_null()).then(|| (*(opaque as *const BlockClosureData)).block as Id)
    })
    .flatten()
}

unsafe fn ensure_block_wrapper_class(raw_runtime: *mut quickjs::JSRuntime, group: &ContextGroup) -> quickjs::JSClassID {
    let existing = runtime::block_wrapper_class_id(group);
    if existing != 0 {
        return existing;
    }
    let mut class_id: quickjs::JSClassID = 0;
    quickjs::JS_NewClassID(raw_runtime, &mut class_id);
    let definition = quickjs::JSClassDef {
        class_name: c"JSCBlockFunction".as_ptr(),
        finalizer: Some(finalize_objc_block_wrapper),
        gc_mark: None,
        call: Some(trampoline_objc_block_call),
        exotic: std::ptr::null_mut(),
    };
    quickjs::JS_NewClass(raw_runtime, class_id, &definition);
    runtime::set_block_wrapper_class_id(group, class_id);
    class_id
}

/// Converts one JavaScript argument and places it where the block reads it.
fn pass_argument(
    registers: &mut Registers,
    kind: &ValueKind,
    context_object: Id,
    context_handle: ContextHandle,
    handle: ValueHandle,
) {
    let number = || values::to_double(context_handle, handle, std::ptr::null_mut());
    match kind {
        ValueKind::Void => {}
        ValueKind::Object(class) => {
            registers.integer(&[object_argument(class, context_object, context_handle, handle)]);
        }
        // Integers wrap as JavaScript's `ToInt32` does; 64-bit ones saturate.
        ValueKind::Signed(bits) | ValueKind::Unsigned(bits) => {
            let value = number();
            let word = if *bits > 32 {
                if value < 0.0 {
                    value as i64 as usize
                } else {
                    value as u64 as usize
                }
            } else if value.is_finite() {
                value.trunc().rem_euclid(4_294_967_296.0) as u32 as i32 as usize
            } else {
                0
            };
            registers.integer(&[word]);
        }
        ValueKind::Bool => registers.integer(&[usize::from(values::to_boolean(context_handle, handle))]),
        ValueKind::Double => registers.float(&[number()]),
        ValueKind::Float => registers.float(&[f64::from_bits(u64::from((number() as f32).to_bits()))]),
        ValueKind::Point => {
            let point = value_bridge::js_object_to_point(context_handle, handle);
            registers.float(&[point.x, point.y]);
        }
        ValueKind::Size => {
            let size = value_bridge::js_object_to_size(context_handle, handle);
            registers.float(&[size.width, size.height]);
        }
        ValueKind::Rect => {
            let rect = value_bridge::js_object_to_rect(context_handle, handle);
            registers.float(&[rect.origin.x, rect.origin.y, rect.size.width, rect.size.height]);
        }
        ValueKind::Range => {
            let range = value_bridge::js_object_to_range(context_handle, handle);
            registers.integer(&[range.location, range.length]);
        }
    }
}

fn object_argument(class: &ObjectClass, context_object: Id, context_handle: ContextHandle, handle: ValueHandle) -> Id {
    match class {
        ObjectClass::Any => value_bridge::js_value_to_objc(context_handle, handle),
        ObjectClass::JavaScriptValue => value_api::wrap_value(context_object, handle),
        ObjectClass::String => {
            let text = values::to_rust_string(context_handle, handle, std::ptr::null_mut()).unwrap_or_default();
            string::make(&text)
        }
        ObjectClass::Number => {
            collections::number_float(values::to_double(context_handle, handle, std::ptr::null_mut()))
        }
        ObjectClass::Date => value_bridge::js_value_to_date(context_handle, handle),
        ObjectClass::Array => value_bridge::js_value_to_array(context_handle, handle),
        ObjectClass::Dictionary => value_bridge::js_value_to_dictionary(context_handle, handle),
        // Only a block that came from Objective-C can go back as one.
        ObjectClass::Block => block_of(context_handle, handle).unwrap_or(0),
        ObjectClass::Named(name) => {
            value_bridge::js_value_to_objc_of_class(context_handle, handle, objc::class_named(name))
        }
    }
}

unsafe fn call<R>(block: usize, registers: &Registers) -> R {
    type Invoke<R> = extern "C" fn(
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        usize,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
        f64,
    ) -> R;
    let invoke: Invoke<R> = std::mem::transmute((*(block as *const BlockHeader)).invoke);
    let [a, b, c, d, e, f, g] = registers.integers;
    let [p, q, r, s, t, u, v, w] = registers.floats;
    invoke(block, a, b, c, d, e, f, g, p, q, r, s, t, u, v, w)
}

unsafe fn invoke_objc_block(
    block: usize,
    context_object: Id,
    context_handle: ContextHandle,
    argument_handles: &[ValueHandle],
) -> ValueHandle {
    // Every compiler for Apple writes a signature; without one, pass objects and expect nothing.
    let signature = read_block_signature(block).unwrap_or_else(|| BlockSignature {
        return_kind: ValueKind::Void,
        parameters: vec![ValueKind::Object(ObjectClass::Any); argument_handles.len()],
    });
    let mut registers = Registers::default();
    for (i, kind) in signature.parameters.iter().enumerate() {
        let handle = argument_handles.get(i).copied().unwrap_or(HANDLE_UNDEFINED);
        pass_argument(&mut registers, kind, context_object, context_handle, handle);
    }
    let number = |value: f64| values::make_number_value(context_handle, value);
    match signature.return_kind {
        ValueKind::Void => {
            call::<()>(block, &registers);
            HANDLE_UNDEFINED
        }
        ValueKind::Object(_) => {
            let returned = call::<usize>(block, &registers);
            value_bridge::objc_to_js_value(context_handle, returned)
        }
        // Only the declared width of an integer register is meaningful.
        ValueKind::Signed(bits) => {
            let shift = u64::BITS - bits;
            number(((call::<u64>(block, &registers) << shift) as i64 >> shift) as f64)
        }
        ValueKind::Unsigned(bits) => number((call::<u64>(block, &registers) & (u64::MAX >> (u64::BITS - bits))) as f64),
        ValueKind::Bool => {
            if call::<usize>(block, &registers) & 0xFF != 0 {
                HANDLE_TRUE
            } else {
                HANDLE_FALSE
            }
        }
        ValueKind::Double => number(call::<f64>(block, &registers)),
        ValueKind::Float => number(f64::from(call::<f32>(block, &registers))),
        ValueKind::Point => value_bridge::point_to_js_object(context_handle, call::<Point>(block, &registers)),
        ValueKind::Size => value_bridge::size_to_js_object(context_handle, call::<Size>(block, &registers)),
        ValueKind::Rect => value_bridge::rect_to_js_object(context_handle, call::<Rect>(block, &registers)),
        ValueKind::Range => value_bridge::range_to_js_object(context_handle, call::<string::Range>(block, &registers)),
    }
}

unsafe extern "C" fn trampoline_objc_block_call(
    raw_context: *mut quickjs::JSContext,
    function_object: quickjs::JSValue,
    this_value: quickjs::JSValue,
    argument_count: c_int,
    arguments: *mut quickjs::JSValue,
    _flags: c_int,
) -> quickjs::JSValue {
    let context_handle = runtime::context_from_raw(raw_context);
    let group_handle = runtime::group_of_context(context_handle);
    if context_handle == 0 || group_handle == 0 {
        return quickjs::JS_UNDEFINED;
    }
    let group = &*(group_handle as *const ContextGroup);
    let class_id = runtime::block_wrapper_class_id(group);
    let opaque = quickjs::JS_GetOpaque(function_object, class_id);
    if opaque.is_null() {
        return quickjs::JS_UNDEFINED;
    }
    let data = &*(opaque as *const BlockClosureData);
    let raw_runtime = quickjs::JS_GetRuntime(raw_context);
    let mut frame_handles = Vec::new();
    let count = argument_count.max(0) as usize;
    let mut argument_handles = Vec::with_capacity(count);
    for i in 0..count {
        argument_handles.push(runtime::expose_callback_argument(
            raw_context,
            group,
            *arguments.add(i),
            &mut frame_handles,
        ));
    }
    let callee_handle = quickjs::JS_VALUE_GET_PTR(function_object) as ObjectHandle;
    // A plain call has the global object as its `this`.
    let global = quickjs::JS_GetGlobalObject(raw_context);
    let this_value = if quickjs::JS_IsUndefined(this_value) {
        global
    } else {
        this_value
    };
    let this_handle = runtime::expose_callback_argument(raw_context, group, this_value, &mut frame_handles);
    quickjs::JS_FreeValue(raw_context, global);
    let (result_handle, thrown) = runtime::run_without_group_lock(group, raw_runtime, || {
        let context_object = context_api::context_object_for_handle(context_handle);
        let wrapped_callee = value_api::wrap_value(context_object, callee_handle);
        let wrapped_this = value_api::wrap_value(context_object, this_handle);
        let wrapped_arguments: Vec<Id> = argument_handles
            .iter()
            .map(|&handle| value_api::wrap_value(context_object, handle))
            .collect();
        let arguments_array = collections::array_from(&wrapped_arguments);
        context_api::push_call_frame(CallFrame {
            context_object,
            callee_value: wrapped_callee,
            this_value: wrapped_this,
            arguments_array,
        });
        // An exception the block leaves in `context.exception` is thrown to the script.
        let previous = context_api::begin_callback(context_object);
        let returned = invoke_objc_block(data.block, context_object, context_handle, &argument_handles);
        let thrown = context_api::end_callback(context_object, previous);
        context_api::pop_call_frame();
        (returned, thrown)
    });
    let output = if thrown != 0 {
        let raised = throw_jsc_exception(raw_context, group, thrown);
        values::unprotect(context_handle, thrown);
        raised
    } else {
        runtime::duplicate_value(raw_context, group, result_handle)
    };
    runtime::release_callback_arguments(raw_runtime, group, &frame_handles);
    output
}

unsafe extern "C" fn finalize_objc_block_wrapper(_raw_runtime: *mut quickjs::JSRuntime, value: quickjs::JSValue) {
    let mut class_id: quickjs::JSClassID = 0;
    let opaque = quickjs::JS_GetAnyOpaque(value, &mut class_id);
    if !opaque.is_null() {
        // Releasing a block runs guest disposers, which must wait for the lock to be free.
        let data = Box::from_raw(opaque as *mut BlockClosureData);
        group_lock::defer(Deferred::ReleaseBlock(data.block));
    }
}
