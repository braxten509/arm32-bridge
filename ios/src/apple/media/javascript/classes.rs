//! `JSClassRef`, `JSClassDefinition`, custom class instantiation, and object private data.
//!
//! Used by `super::{class_callbacks, objects, runtime, values}` and registered through
//! `super::register` so games and Cocos2d-JS bindings can define custom JavaScript classes with
//! inheritance, static members, property interceptors, and private pointers.
//!
//! Uses `rquickjs_sys`, `super::{class_callbacks, class_exotic, group_lock, runtime, strings}`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: attribute constants, Apple C ABI structs, internal class/object records,
//! `register`, public sibling helpers for instantiation and private data, and `JSClass*` C exports.

use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, CString};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use rquickjs_sys as quickjs;

use super::class_callbacks;
use super::class_exotic;
use super::group_lock::{self, Deferred};
use super::runtime::{self, ContextGroup, ContextHandle, ObjectHandle, ValueHandle};
use super::strings::{self, JavaScriptStringHandle, PropertyNameAccumulatorHandle};
use crate::loader::symbols::{leak, Registry};

pub type JavaScriptClassHandle = usize;

pub(super) const PROPERTY_ATTRIBUTE_READ_ONLY: u32 = 1 << 1;
pub(super) const PROPERTY_ATTRIBUTE_DONT_ENUM: u32 = 1 << 2;
pub(super) const PROPERTY_ATTRIBUTE_DONT_DELETE: u32 = 1 << 3;
pub(super) const CLASS_ATTRIBUTE_NO_AUTOMATIC_PROTOTYPE: u32 = 1 << 1;

pub(super) type InitializeCallback = extern "C" fn(ContextHandle, ObjectHandle);
pub(super) type FinalizeCallback = extern "C" fn(ObjectHandle);
pub(super) type HasPropertyCallback = extern "C" fn(ContextHandle, ObjectHandle, JavaScriptStringHandle) -> bool;
pub(super) type GetPropertyCallback =
    extern "C" fn(ContextHandle, ObjectHandle, JavaScriptStringHandle, *mut ValueHandle) -> ValueHandle;
pub(super) type SetPropertyCallback =
    extern "C" fn(ContextHandle, ObjectHandle, JavaScriptStringHandle, ValueHandle, *mut ValueHandle) -> bool;
pub(super) type DeletePropertyCallback =
    extern "C" fn(ContextHandle, ObjectHandle, JavaScriptStringHandle, *mut ValueHandle) -> bool;
pub(super) type GetPropertyNamesCallback = extern "C" fn(ContextHandle, ObjectHandle, PropertyNameAccumulatorHandle);
pub(super) type CallAsFunctionCallback = extern "C" fn(
    ContextHandle,
    ObjectHandle,
    ObjectHandle,
    usize,
    *const ValueHandle,
    *mut ValueHandle,
) -> ValueHandle;
pub(super) type CallAsConstructorCallback =
    extern "C" fn(ContextHandle, ObjectHandle, usize, *const ValueHandle, *mut ValueHandle) -> ObjectHandle;
pub(super) type HasInstanceCallback = extern "C" fn(ContextHandle, ObjectHandle, ValueHandle, *mut ValueHandle) -> bool;
pub(super) type ConvertToTypeCallback =
    extern "C" fn(ContextHandle, ObjectHandle, u32, *mut ValueHandle) -> ValueHandle;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StaticValueDefinition {
    pub name: *const c_char,
    pub get_property: Option<GetPropertyCallback>,
    pub set_property: Option<SetPropertyCallback>,
    pub attributes: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StaticFunctionDefinition {
    pub name: *const c_char,
    pub call_as_function: Option<CallAsFunctionCallback>,
    pub attributes: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ClassDefinition {
    pub version: i32,
    pub attributes: u32,
    pub class_name: *const c_char,
    pub parent_class: JavaScriptClassHandle,
    pub static_values: *const StaticValueDefinition,
    pub static_functions: *const StaticFunctionDefinition,
    pub initialize: Option<InitializeCallback>,
    pub finalize: Option<FinalizeCallback>,
    pub has_property: Option<HasPropertyCallback>,
    pub get_property: Option<GetPropertyCallback>,
    pub set_property: Option<SetPropertyCallback>,
    pub delete_property: Option<DeletePropertyCallback>,
    pub get_property_names: Option<GetPropertyNamesCallback>,
    pub call_as_function: Option<CallAsFunctionCallback>,
    pub call_as_constructor: Option<CallAsConstructorCallback>,
    pub has_instance: Option<HasInstanceCallback>,
    pub convert_to_type: Option<ConvertToTypeCallback>,
}

pub(super) struct OwnedStaticValue {
    pub(super) name: String,
    pub(super) get_property: Option<GetPropertyCallback>,
    pub(super) set_property: Option<SetPropertyCallback>,
    pub(super) attributes: u32,
}

pub(super) struct OwnedStaticFunction {
    pub(super) name: String,
    pub(super) call_as_function: Option<CallAsFunctionCallback>,
    pub(super) attributes: u32,
}

pub(super) struct ClassRecord {
    retain_count: AtomicUsize,
    /// Never reused, unlike the record's address.
    serial: usize,
    pub(super) name_cstring: CString,
    pub(super) attributes: u32,
    pub(super) parent_class: JavaScriptClassHandle,
    pub(super) static_values: Vec<OwnedStaticValue>,
    pub(super) static_functions: Vec<OwnedStaticFunction>,
    pub(super) initialize: Option<InitializeCallback>,
    pub(super) finalize: Option<FinalizeCallback>,
    pub(super) has_property: Option<HasPropertyCallback>,
    pub(super) get_property: Option<GetPropertyCallback>,
    pub(super) set_property: Option<SetPropertyCallback>,
    pub(super) delete_property: Option<DeletePropertyCallback>,
    pub(super) get_property_names: Option<GetPropertyNamesCallback>,
    pub(super) call_as_function: Option<CallAsFunctionCallback>,
    pub(super) call_as_constructor: Option<CallAsConstructorCallback>,
    pub(super) has_instance: Option<HasInstanceCallback>,
    pub(super) convert_to_type: Option<ConvertToTypeCallback>,
    exotic_table: Option<&'static quickjs::JSClassExoticMethods>,
}

pub(super) struct ObjectMetadata {
    pub(super) class_handle: JavaScriptClassHandle,
    pub(super) private_data: usize,
}

/// The collected object whose `finalize` callbacks this thread is running.
#[derive(Clone, Copy)]
struct Finalizing {
    object: ObjectHandle,
    private_data: usize,
}

thread_local! {
    /// Kept apart from `object_table`, where a new object may already have the same address.
    static FINALIZING: Cell<Option<Finalizing>> = const { Cell::new(None) };
}

/// Registers `JSClassCreate`, `JSClassRetain`, `JSClassRelease`, and `kJSClassDefinitionEmpty`.
pub(super) fn register(registry: &mut Registry) {
    registry.function("JSClassCreate", class_create as usize);
    registry.function("JSClassRetain", class_retain as usize);
    registry.function("JSClassRelease", class_release as usize);
    registry.data("kJSClassDefinitionEmpty", leak(empty_class_definition()));
}

/// Retains a `JSClassRef`.
pub(super) fn retain_class(class_handle: JavaScriptClassHandle) -> JavaScriptClassHandle {
    class_retain(class_handle)
}

/// Releases a `JSClassRef`.
pub(super) fn release_class(class_handle: JavaScriptClassHandle) {
    class_release(class_handle);
}

/// Converts `JSPropertyAttributes` into QuickJS `JS_DefineProperty` flag bits.
pub(super) fn quickjs_property_flags(attributes: u32) -> c_int {
    let mut flags = 0u32;
    if attributes & PROPERTY_ATTRIBUTE_READ_ONLY == 0 {
        flags |= quickjs::JS_PROP_WRITABLE;
    }
    if attributes & PROPERTY_ATTRIBUTE_DONT_ENUM == 0 {
        flags |= quickjs::JS_PROP_ENUMERABLE;
    }
    if attributes & PROPERTY_ATTRIBUTE_DONT_DELETE == 0 {
        flags |= quickjs::JS_PROP_CONFIGURABLE;
    }
    flags as c_int
}

/// Returns the shared object metadata table mapping `ObjectHandle` to class and private pointer.
pub(super) fn object_table() -> &'static Mutex<HashMap<ObjectHandle, ObjectMetadata>> {
    static TABLE: OnceLock<Mutex<HashMap<ObjectHandle, ObjectMetadata>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Lists `class_handle` and its ancestor chain from child to root parent without cycles.
pub(super) fn class_chain_child_to_parent(mut class_handle: JavaScriptClassHandle) -> Vec<JavaScriptClassHandle> {
    let mut chain = Vec::new();
    while class_handle != 0 && !chain.contains(&class_handle) {
        chain.push(class_handle);
        class_handle = unsafe { (*(class_handle as *const ClassRecord)).parent_class };
    }
    chain
}

/// Collects all `finalize` callbacks along `class_handle`'s inheritance chain (child to parent).
pub(super) fn collect_finalizers(class_handle: JavaScriptClassHandle) -> Vec<FinalizeCallback> {
    class_chain_child_to_parent(class_handle)
        .into_iter()
        .filter_map(|entry| unsafe { (*(entry as *const ClassRecord)).finalize })
        .collect()
}

/// Creates a new QuickJS object backed by `class_handle` (or an ordinary object when 0).
///
/// As on Apple, an ordinary object stores no private data.
pub(super) fn make_object_of_class(
    context: ContextHandle,
    class_handle: JavaScriptClassHandle,
    private_data: usize,
) -> ObjectHandle {
    if class_handle == 0 {
        return runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
            let created = quickjs::JS_NewObject(raw_context);
            if quickjs::JS_IsException(created) {
                let discarded = quickjs::JS_GetException(raw_context);
                quickjs::JS_FreeValue(raw_context, discarded);
                return 0;
            }
            runtime::expose_owned_value(raw_runtime, group, created)
        })
        .unwrap_or(0);
    }

    let (object_handle, initializers) = runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let class_id = ensure_class_registered(raw_runtime, group, class_handle);
        let prototype = class_callbacks::class_prototype(raw_context, raw_runtime, group, class_handle);
        let created = quickjs::JS_NewObjectProtoClass(raw_context, prototype, class_id);
        quickjs::JS_FreeValue(raw_context, prototype);
        if quickjs::JS_IsException(created) {
            let discarded = quickjs::JS_GetException(raw_context);
            quickjs::JS_FreeValue(raw_context, discarded);
            return (0, Vec::new());
        }
        let chain = class_chain_child_to_parent(class_handle);
        if chain
            .iter()
            .any(|&entry| (*(entry as *const ClassRecord)).call_as_constructor.is_some())
        {
            quickjs::JS_SetConstructorBit(raw_context, created, true);
        }
        let no_auto_proto =
            (*(class_handle as *const ClassRecord)).attributes & CLASS_ATTRIBUTE_NO_AUTOMATIC_PROTOTYPE != 0;
        if no_auto_proto {
            class_callbacks::install_chain_static_members(raw_context, raw_runtime, group, created, &chain);
        }
        retain_class(class_handle);
        object_table().lock().unwrap().insert(
            quickjs::JS_VALUE_GET_PTR(created) as ObjectHandle,
            ObjectMetadata {
                class_handle,
                private_data,
            },
        );
        let handle = runtime::expose_owned_value(raw_runtime, group, created);
        let initializers: Vec<InitializeCallback> = chain
            .iter()
            .rev()
            .filter_map(|&entry| (*(entry as *const ClassRecord)).initialize)
            .collect();
        (handle, initializers)
    })
    .unwrap_or((0, Vec::new()));

    if object_handle != 0 {
        for initializer in initializers {
            initializer(context, object_handle);
        }
    }
    object_handle
}

/// Installs static members and metadata of `global_class` onto a newly created global object.
pub(super) fn configure_global_object(context: ContextHandle, global_class: JavaScriptClassHandle) {
    let (global_handle, initializers) = runtime::with_context(context, |raw_context, raw_runtime, group| unsafe {
        let global = quickjs::JS_GetGlobalObject(raw_context);
        let handle = quickjs::JS_VALUE_GET_PTR(global) as ObjectHandle;
        let chain = class_chain_child_to_parent(global_class);
        class_callbacks::install_chain_static_members(raw_context, raw_runtime, group, global, &chain);
        retain_class(global_class);
        object_table().lock().unwrap().insert(
            handle,
            ObjectMetadata {
                class_handle: global_class,
                private_data: 0,
            },
        );
        let mut initializers = Vec::new();
        for &entry in chain.iter().rev() {
            if let Some(initializer) = (*(entry as *const ClassRecord)).initialize {
                initializers.push(initializer);
            }
        }
        quickjs::JS_FreeValue(raw_context, global);
        (handle, initializers)
    })
    .unwrap_or((0, Vec::new()));

    if global_handle != 0 {
        for initializer in initializers {
            initializer(context, global_handle);
        }
    }
}

/// Removes tracked metadata of a context's global object and queues its finalizers.
pub(super) fn remove_global_object_data(global_handle: ObjectHandle) {
    queue_finalizers(global_handle);
}

/// Called for a collected object: forgets its metadata and queues its `finalize` callbacks.
pub(super) fn queue_finalizers(object: ObjectHandle) {
    let removed = object_table().lock().unwrap().remove(&object);
    if let Some(metadata) = removed {
        if metadata.class_handle != 0 {
            group_lock::defer(Deferred::Finalize {
                object,
                class_handle: metadata.class_handle,
                private_data: metadata.private_data,
            });
        }
    }
}

/// Runs a collected object's `finalize` chain, child first; `JSObjectGetPrivate` still answers.
pub(super) fn finalize_object(object: ObjectHandle, class_handle: JavaScriptClassHandle, private_data: usize) {
    let previous = FINALIZING.with(|cell| cell.replace(Some(Finalizing { object, private_data })));
    for finalizer in collect_finalizers(class_handle) {
        finalizer(object);
    }
    FINALIZING.with(|cell| cell.set(previous));
    release_class(class_handle);
}

/// Reads the private pointer attached to `object`, or 0 when none is stored.
pub(super) fn get_private_data(object: ObjectHandle) -> usize {
    if object == 0 || (object & 1) != 0 {
        return 0;
    }
    if let Some(finalizing) = FINALIZING
        .with(Cell::get)
        .filter(|finalizing| finalizing.object == object)
    {
        return finalizing.private_data;
    }
    object_table()
        .lock()
        .unwrap()
        .get(&object)
        .map(|metadata| metadata.private_data)
        .unwrap_or(0)
}

/// Sets the private pointer on `object`; returns `true` when `object` can store private data.
///
/// Only instances of a `JSClassRef` can, as on Apple.
pub(super) fn set_private_data(object: ObjectHandle, private_data: usize) -> bool {
    if object == 0 || (object & 1) != 0 {
        return false;
    }
    if let Some(finalizing) = FINALIZING
        .with(Cell::get)
        .filter(|finalizing| finalizing.object == object)
    {
        FINALIZING.with(|cell| {
            cell.set(Some(Finalizing {
                private_data,
                ..finalizing
            }))
        });
        return true;
    }
    match object_table().lock().unwrap().get_mut(&object) {
        Some(metadata) => {
            metadata.private_data = private_data;
            true
        }
        None => false,
    }
}

/// Reports whether `object` was created from `target_class` or any subclass of `target_class`.
pub(super) fn object_is_instance_of_class(object: ObjectHandle, target_class: JavaScriptClassHandle) -> bool {
    let class_handle = object_table()
        .lock()
        .unwrap()
        .get(&object)
        .map(|metadata| metadata.class_handle)
        .unwrap_or(0);
    if class_handle == 0 {
        return false;
    }
    class_chain_child_to_parent(class_handle).contains(&target_class)
}

/// Runs a custom class `hasInstance` callback if `constructor` defines one in its class chain.
pub(super) fn try_custom_has_instance(
    context: ContextHandle,
    constructor: ObjectHandle,
    candidate: ValueHandle,
    exception_out: *mut ValueHandle,
) -> Option<bool> {
    let class_handle = object_table()
        .lock()
        .unwrap()
        .get(&constructor)
        .map(|metadata| metadata.class_handle)
        .unwrap_or(0);
    if class_handle == 0 {
        return None;
    }
    let callback = class_chain_child_to_parent(class_handle)
        .into_iter()
        .find_map(|entry| unsafe { (*(entry as *const ClassRecord)).has_instance })?;
    let mut exception: ValueHandle = 0;
    let outcome = callback(context, constructor, candidate, &mut exception);
    if exception != 0 && !exception_out.is_null() {
        unsafe { *exception_out = exception };
    }
    Some(outcome)
}

fn empty_class_definition() -> ClassDefinition {
    ClassDefinition {
        version: 0,
        attributes: 0,
        class_name: std::ptr::null(),
        parent_class: 0,
        static_values: std::ptr::null(),
        static_functions: std::ptr::null(),
        initialize: None,
        finalize: None,
        has_property: None,
        get_property: None,
        set_property: None,
        delete_property: None,
        get_property_names: None,
        call_as_function: None,
        call_as_constructor: None,
        has_instance: None,
        convert_to_type: None,
    }
}

/// Registers `class_handle` with the group's QuickJS runtime once and returns its class id.
pub(super) unsafe fn ensure_class_registered(
    raw_runtime: *mut quickjs::JSRuntime,
    group: &ContextGroup,
    class_handle: JavaScriptClassHandle,
) -> quickjs::JSClassID {
    let record = &*(class_handle as *const ClassRecord);
    if let Some(existing) = runtime::cached_class_id(group, record.serial) {
        return existing;
    }
    let mut class_id: quickjs::JSClassID = 0;
    quickjs::JS_NewClassID(raw_runtime, &mut class_id);
    let chain = class_chain_child_to_parent(class_handle);
    let callable = chain.iter().any(|&entry| {
        let current = &*(entry as *const ClassRecord);
        current.call_as_function.is_some() || current.call_as_constructor.is_some()
    });
    let exotic_pointer = record
        .exotic_table
        .map(|table| table as *const quickjs::JSClassExoticMethods as *mut quickjs::JSClassExoticMethods)
        .unwrap_or(std::ptr::null_mut());
    let definition = quickjs::JSClassDef {
        class_name: record.name_cstring.as_ptr(),
        finalizer: Some(class_exotic::trampoline_class_finalizer),
        gc_mark: None,
        call: callable.then_some(class_exotic::trampoline_class_call),
        exotic: exotic_pointer,
    };
    quickjs::JS_NewClass(raw_runtime, class_id, &definition);
    runtime::store_class_id(group, record.serial, class_id);
    class_id
}

extern "C" fn class_create(definition_pointer: *const ClassDefinition) -> JavaScriptClassHandle {
    let definition = if definition_pointer.is_null() {
        empty_class_definition()
    } else {
        unsafe { *definition_pointer }
    };
    let name_text = unsafe { strings::read_cstring(definition.class_name) };
    let clean_name = if name_text.is_empty() {
        "Object".to_string()
    } else {
        name_text
            .chars()
            .map(|character| if character.is_ascii() { character } else { '_' })
            .collect()
    };
    let name_cstring = CString::new(clean_name).unwrap_or_else(|_| CString::new("Object").unwrap());
    let mut static_values = Vec::new();
    if !definition.static_values.is_null() {
        let mut cursor = definition.static_values;
        loop {
            let entry = unsafe { *cursor };
            if entry.name.is_null() {
                break;
            }
            static_values.push(OwnedStaticValue {
                name: unsafe { strings::read_cstring(entry.name) },
                get_property: entry.get_property,
                set_property: entry.set_property,
                attributes: entry.attributes,
            });
            cursor = unsafe { cursor.add(1) };
        }
    }
    let mut static_functions = Vec::new();
    if !definition.static_functions.is_null() {
        let mut cursor = definition.static_functions;
        loop {
            let entry = unsafe { *cursor };
            if entry.name.is_null() {
                break;
            }
            static_functions.push(OwnedStaticFunction {
                name: unsafe { strings::read_cstring(entry.name) },
                call_as_function: entry.call_as_function,
                attributes: entry.attributes,
            });
            cursor = unsafe { cursor.add(1) };
        }
    }
    if definition.parent_class != 0 {
        class_retain(definition.parent_class);
    }
    let parent_chain = class_chain_child_to_parent(definition.parent_class);
    let needs_get = definition.has_property.is_some()
        || definition.get_property.is_some()
        || parent_chain.iter().any(|&entry| unsafe {
            let current = &*(entry as *const ClassRecord);
            current.has_property.is_some() || current.get_property.is_some()
        });
    let needs_set = definition.set_property.is_some()
        || parent_chain
            .iter()
            .any(|&entry| unsafe { (*(entry as *const ClassRecord)).set_property.is_some() });
    let needs_delete = definition.delete_property.is_some()
        || parent_chain
            .iter()
            .any(|&entry| unsafe { (*(entry as *const ClassRecord)).delete_property.is_some() });
    let needs_names = definition.get_property_names.is_some()
        || parent_chain
            .iter()
            .any(|&entry| unsafe { (*(entry as *const ClassRecord)).get_property_names.is_some() });
    // With `getProperty` the assignment interceptor is needed too: left to itself, QuickJS stores
    // an assigned property that `getProperty` reports as a read-only one.
    let exotic_table = class_exotic::method_table(needs_get, needs_get || needs_set, needs_delete, needs_names);
    static NEXT_SERIAL: AtomicUsize = AtomicUsize::new(1);
    let record = Box::new(ClassRecord {
        retain_count: AtomicUsize::new(1),
        serial: NEXT_SERIAL.fetch_add(1, Ordering::Relaxed),
        name_cstring,
        attributes: definition.attributes,
        parent_class: definition.parent_class,
        static_values,
        static_functions,
        initialize: definition.initialize,
        finalize: definition.finalize,
        has_property: definition.has_property,
        get_property: definition.get_property,
        set_property: definition.set_property,
        delete_property: definition.delete_property,
        get_property_names: definition.get_property_names,
        call_as_function: definition.call_as_function,
        call_as_constructor: definition.call_as_constructor,
        has_instance: definition.has_instance,
        convert_to_type: definition.convert_to_type,
        exotic_table,
    });
    Box::into_raw(record) as JavaScriptClassHandle
}

extern "C" fn class_retain(class_handle: JavaScriptClassHandle) -> JavaScriptClassHandle {
    if class_handle != 0 {
        let record = unsafe { &*(class_handle as *const ClassRecord) };
        record.retain_count.fetch_add(1, Ordering::Relaxed);
    }
    class_handle
}

extern "C" fn class_release(class_handle: JavaScriptClassHandle) {
    if class_handle == 0 {
        return;
    }
    let record = unsafe { &*(class_handle as *const ClassRecord) };
    if record.retain_count.fetch_sub(1, Ordering::Release) == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        let boxed = unsafe { Box::from_raw(class_handle as *mut ClassRecord) };
        if boxed.parent_class != 0 {
            class_release(boxed.parent_class);
        }
    }
}
