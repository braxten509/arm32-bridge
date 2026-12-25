//! `JSVirtualMachine`, `JSContext`, `JSManagedValue`, call-frame state, and descriptor key constants.
//!
//! Used by `super::register` and sibling Objective-C modules (`block_bridge`, `value_api`,
//! `value_bridge`, `value_factories`) to expose Apple's Objective-C `JavaScriptCore` runtime
//! classes and manage virtual machine groups, exception handlers, and managed references.
//!
//! Uses `super::{object_properties, runtime, value_api, value_bridge, values}`,
//! `crate::apple::core_data::string`, `crate::apple::shared::{counted, object}`,
//! `crate::apple_objects::runtime`, `crate::apple_system::mach`, and `crate::loader::symbols`.
//!
//! Main parts, in order: constants and state structs, thread-local call-frame stack, `register`,
//! sibling context/exception/call-frame helpers, and Objective-C method implementations.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::object_properties;
use super::runtime::{self, ContextGroupHandle, ContextHandle, ValueHandle};
use super::value_api;
use super::value_bridge;
use super::values;
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self as objc, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use crate::loader::symbols::{leak, Registry};

const INSTANCE_SIZE: usize = 8;

const DESCRIPTOR_KEYS: &[(&str, &str)] = &[
    ("JSPropertyDescriptorWritableKey", "writable"),
    ("JSPropertyDescriptorEnumerableKey", "enumerable"),
    ("JSPropertyDescriptorConfigurableKey", "configurable"),
    ("JSPropertyDescriptorValueKey", "value"),
    ("JSPropertyDescriptorGetKey", "get"),
    ("JSPropertyDescriptorSetKey", "set"),
];

struct VirtualMachineState {
    group_handle: ContextGroupHandle,
    managed_references: HashMap<Id, Vec<Id>>,
}

struct ContextState {
    context_handle: ContextHandle,
    virtual_machine: Id,
    /// A protected value handle, or 0. A `JSValue` object here would retain its own context.
    exception: ValueHandle,
    exception_handler: usize,
    has_custom_handler: bool,
}

struct ManagedValueState {
    value: Id,
}

pub(super) struct CallFrame {
    pub(super) context_object: Id,
    pub(super) callee_value: Id,
    pub(super) this_value: Id,
    pub(super) arguments_array: Id,
}

thread_local! {
    static CALL_STACK: RefCell<Vec<CallFrame>> = const { RefCell::new(Vec::new()) };
}

/// Registers `JSVirtualMachine`, `JSContext`, `JSValue`, `JSManagedValue`, and descriptor keys.
pub(super) fn register(registry: &mut Registry) {
    let virtual_machine_class = define_class("JSVirtualMachine", "NSObject", INSTANCE_SIZE);
    counted::count_class(virtual_machine_class);
    methods(
        virtual_machine_class,
        &[
            ("init", virtual_machine_init as usize),
            ("addManagedReference:withOwner:", add_managed_reference as usize),
            ("removeManagedReference:withOwner:", remove_managed_reference as usize),
        ],
    );

    let context_class = define_class("JSContext", "NSObject", INSTANCE_SIZE);
    counted::count_class(context_class);
    class_methods(
        context_class,
        &[
            (
                "contextWithJSGlobalContextRef:",
                context_with_global_context_ref as usize,
            ),
            ("currentContext", context_current_context as usize),
            ("currentCallee", context_current_callee as usize),
            ("currentThis", context_current_this as usize),
            ("currentArguments", context_current_arguments as usize),
        ],
    );
    methods(
        context_class,
        &[
            ("init", context_init as usize),
            ("initWithVirtualMachine:", context_init_with_virtual_machine as usize),
            ("evaluateScript:", context_evaluate_script as usize),
            (
                "evaluateScript:withSourceURL:",
                context_evaluate_script_with_url as usize,
            ),
            ("globalObject", context_global_object as usize),
            ("virtualMachine", context_virtual_machine as usize),
            ("JSGlobalContextRef", context_global_context_ref as usize),
            ("exception", context_get_exception as usize),
            ("setException:", context_set_exception as usize),
            ("exceptionHandler", context_get_exception_handler as usize),
            ("setExceptionHandler:", context_set_exception_handler as usize),
            ("name", context_get_name as usize),
            ("setName:", context_set_name as usize),
            ("isInspectable", context_is_inspectable as usize),
            ("setInspectable:", context_set_inspectable as usize),
            ("objectForKeyedSubscript:", context_object_for_keyed_subscript as usize),
            (
                "setObject:forKeyedSubscript:",
                context_set_object_for_keyed_subscript as usize,
            ),
        ],
    );

    let managed_class = define_class("JSManagedValue", "NSObject", INSTANCE_SIZE);
    counted::count_class(managed_class);
    class_methods(
        managed_class,
        &[
            ("managedValueWithValue:", managed_value_with_value as usize),
            (
                "managedValueWithValue:andOwner:",
                managed_value_with_value_and_owner as usize,
            ),
        ],
    );
    methods(
        managed_class,
        &[
            ("initWithValue:", managed_value_init_with_value as usize),
            ("value", managed_value_get_value as usize),
        ],
    );

    value_api::register();

    for &(symbol_name, key_text) in DESCRIPTOR_KEYS {
        registry.data(symbol_name, leak(string::make(key_text)));
    }
}

/// Returns the `JSGlobalContextRef` backing an Objective-C `JSContext`, or 0 if invalid.
pub(super) fn context_handle_of(context_object: Id) -> ContextHandle {
    context_table()
        .lock()
        .unwrap()
        .get(&context_object)
        .map(|state| state.context_handle)
        .unwrap_or(0)
}

/// Looks up or creates the Objective-C `JSContext` wrapper for a raw `JSGlobalContextRef`.
pub(super) fn context_object_for_handle(context_handle: ContextHandle) -> Id {
    if context_handle == 0 {
        return 0;
    }
    if let Some(&existing) = handle_to_context_table().lock().unwrap().get(&context_handle) {
        if counted::is_tracked(existing) {
            return existing;
        }
    }
    context_with_global_context_ref(objc::class_named("JSContext"), 0, context_handle)
}

/// Delivers a JavaScript exception handle to `context_object`'s `exceptionHandler` (or default log).
pub(super) fn report_exception_handle(context_object: Id, exception_handle: ValueHandle) {
    if context_object == 0 || exception_handle == 0 {
        return;
    }
    deliver_exception(context_object, exception_handle);
}

/// Sets `context.exception` aside while a block runs; returns what to give `end_callback`.
pub(super) fn begin_callback(context_object: Id) -> ValueHandle {
    context_table()
        .lock()
        .unwrap()
        .get_mut(&context_object)
        .map_or(0, |state| std::mem::take(&mut state.exception))
}

/// Restores `context.exception` and returns the one the block left, still protected, or 0.
pub(super) fn end_callback(context_object: Id, previous: ValueHandle) -> ValueHandle {
    context_table()
        .lock()
        .unwrap()
        .get_mut(&context_object)
        .map_or(0, |state| std::mem::replace(&mut state.exception, previous))
}

/// Pushes a JS-to-Objective-C call frame so `+currentContext` and companions work inside blocks.
pub(super) fn push_call_frame(frame: CallFrame) {
    CALL_STACK.with(|stack| stack.borrow_mut().push(frame));
}

/// Pops the most recent JS-to-Objective-C call frame.
pub(super) fn pop_call_frame() {
    CALL_STACK.with(|stack| {
        stack.borrow_mut().pop();
    });
}

fn virtual_machine_table() -> &'static Mutex<HashMap<Id, VirtualMachineState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, VirtualMachineState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn context_table() -> &'static Mutex<HashMap<Id, ContextState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ContextState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn handle_to_context_table() -> &'static Mutex<HashMap<ContextHandle, Id>> {
    static TABLE: OnceLock<Mutex<HashMap<ContextHandle, Id>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn managed_table() -> &'static Mutex<HashMap<Id, ManagedValueState>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, ManagedValueState>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clean_up_virtual_machine(object: Id) {
    let removed = virtual_machine_table().lock().unwrap().remove(&object);
    if let Some(state) = removed {
        for (_, references) in state.managed_references {
            for reference in references {
                counted::release(reference);
            }
        }
        runtime::release_group(state.group_handle);
    }
}

fn clean_up_context(object: Id) {
    let removed = context_table().lock().unwrap().remove(&object);
    if let Some(state) = removed {
        let mut reverse = handle_to_context_table().lock().unwrap();
        if reverse.get(&state.context_handle) == Some(&object) {
            reverse.remove(&state.context_handle);
        }
        drop(reverse);
        if state.exception != 0 {
            values::unprotect(state.context_handle, state.exception);
        }
        if state.exception_handler != 0 {
            block_release(state.exception_handler as *mut BlockHeader);
        }
        if state.virtual_machine != 0 {
            counted::release(state.virtual_machine);
        }
        runtime::release_global_context(state.context_handle);
    }
}

fn clean_up_managed_value(object: Id) {
    let removed = managed_table().lock().unwrap().remove(&object);
    if let Some(state) = removed {
        if state.value != 0 {
            counted::release(state.value);
        }
    }
}

fn make_virtual_machine_for_group(group_handle: ContextGroupHandle) -> Id {
    let machine_object = objc::alloc_instance(objc::class_named("JSVirtualMachine"));
    runtime::retain_group(group_handle);
    virtual_machine_table().lock().unwrap().insert(
        machine_object,
        VirtualMachineState {
            group_handle,
            managed_references: HashMap::new(),
        },
    );
    counted::track(machine_object, clean_up_virtual_machine);
    machine_object
}

fn register_context_object(context_object: Id, context_handle: ContextHandle, virtual_machine: Id) -> Id {
    if virtual_machine != 0 {
        counted::retain(virtual_machine);
    }
    context_table().lock().unwrap().insert(
        context_object,
        ContextState {
            context_handle,
            virtual_machine,
            exception: 0,
            exception_handler: 0,
            has_custom_handler: false,
        },
    );
    handle_to_context_table()
        .lock()
        .unwrap()
        .insert(context_handle, context_object);
    counted::track(context_object, clean_up_context);
    context_object
}

fn deliver_exception(context_object: Id, exception_handle: ValueHandle) {
    let (handler_block, has_custom_handler, context_handle) = {
        let table = context_table().lock().unwrap();
        match table.get(&context_object) {
            Some(state) => {
                let retained_handler = if state.exception_handler != 0 {
                    block_copy(state.exception_handler as *mut BlockHeader) as usize
                } else {
                    0
                };
                (retained_handler, state.has_custom_handler, state.context_handle)
            }
            None => return,
        }
    };
    if has_custom_handler {
        if handler_block != 0 {
            let exception_value = value_api::wrap_value(context_object, exception_handle);
            unsafe {
                let header = handler_block as *const BlockHeader;
                let invoke: extern "C" fn(usize, Id, Id) = std::mem::transmute((*header).invoke);
                invoke(handler_block, context_object, exception_value);
            }
            block_release(handler_block as *mut BlockHeader);
        }
        return;
    }
    store_context_exception(context_object, exception_handle);
    let description = values::to_rust_string(context_handle, exception_handle, std::ptr::null_mut())
        .unwrap_or_else(|| "<exception>".to_string());
    crate::log!("JSContext exception: {description}");
}

/// Makes `exception_handle` (0 for none) the context's `exception`.
fn store_context_exception(context_object: Id, exception_handle: ValueHandle) {
    let context_handle = context_handle_of(context_object);
    if context_handle == 0 {
        return;
    }
    if exception_handle != 0 {
        values::protect(context_handle, exception_handle);
    }
    let previous = context_table()
        .lock()
        .unwrap()
        .get_mut(&context_object)
        .map_or(exception_handle, |state| {
            std::mem::replace(&mut state.exception, exception_handle)
        });
    if previous != 0 {
        values::unprotect(context_handle, previous);
    }
}

extern "C" fn virtual_machine_init(this: Id, _: Sel) -> Id {
    let group_handle = runtime::create_group();
    if group_handle == 0 {
        return 0;
    }
    virtual_machine_table().lock().unwrap().insert(
        this,
        VirtualMachineState {
            group_handle,
            managed_references: HashMap::new(),
        },
    );
    counted::track(this, clean_up_virtual_machine);
    this
}

extern "C" fn add_managed_reference(this: Id, _: Sel, reference: Id, owner: Id) {
    if this == 0 || reference == 0 || owner == 0 {
        return;
    }
    let mut table = virtual_machine_table().lock().unwrap();
    if let Some(state) = table.get_mut(&this) {
        counted::retain(reference);
        state.managed_references.entry(owner).or_default().push(reference);
    }
}

extern "C" fn remove_managed_reference(this: Id, _: Sel, reference: Id, owner: Id) {
    if this == 0 || reference == 0 || owner == 0 {
        return;
    }
    let removed = {
        let mut table = virtual_machine_table().lock().unwrap();
        table
            .get_mut(&this)
            .and_then(|state| state.managed_references.get_mut(&owner))
            .and_then(|list| {
                list.iter()
                    .position(|&entry| entry == reference)
                    .map(|index| list.remove(index))
            })
    };
    if let Some(dropped) = removed {
        counted::release(dropped);
    }
}

extern "C" fn context_init(this: Id, _: Sel) -> Id {
    let machine_object = objc::send(objc::class_named("JSVirtualMachine"), "new", &[]);
    let initialized = context_init_with_virtual_machine(this, 0, machine_object);
    counted::release(machine_object);
    initialized
}

extern "C" fn context_init_with_virtual_machine(this: Id, _: Sel, virtual_machine: Id) -> Id {
    let group_handle = virtual_machine_table()
        .lock()
        .unwrap()
        .get(&virtual_machine)
        .map(|state| state.group_handle)
        .unwrap_or(0);
    let context_handle = runtime::create_global_context_in_group(group_handle, 0);
    if context_handle == 0 {
        return 0;
    }
    let owner_machine = if virtual_machine != 0 {
        virtual_machine
    } else {
        make_virtual_machine_for_group(runtime::group_of_context(context_handle))
    };
    let result = register_context_object(this, context_handle, owner_machine);
    if virtual_machine == 0 {
        counted::release(owner_machine);
    }
    result
}

extern "C" fn context_with_global_context_ref(class: Class, _: Sel, context_handle: ContextHandle) -> Id {
    if context_handle == 0 {
        return 0;
    }
    let known = handle_to_context_table().lock().unwrap().get(&context_handle).copied();
    if let Some(existing) = known.filter(|&existing| counted::is_tracked(existing)) {
        counted::retain(existing);
        return counted::autorelease(existing);
    }
    runtime::retain_global_context(context_handle);
    let machine_object = make_virtual_machine_for_group(runtime::group_of_context(context_handle));
    let instance = objc::alloc_instance(class);
    let result = register_context_object(instance, context_handle, machine_object);
    counted::release(machine_object);
    counted::autorelease(result)
}

extern "C" fn context_current_context(_: Class, _: Sel) -> Id {
    CALL_STACK.with(|stack| stack.borrow().last().map(|frame| frame.context_object).unwrap_or(0))
}

extern "C" fn context_current_callee(_: Class, _: Sel) -> Id {
    CALL_STACK.with(|stack| stack.borrow().last().map(|frame| frame.callee_value).unwrap_or(0))
}

extern "C" fn context_current_this(_: Class, _: Sel) -> Id {
    CALL_STACK.with(|stack| stack.borrow().last().map(|frame| frame.this_value).unwrap_or(0))
}

extern "C" fn context_current_arguments(_: Class, _: Sel) -> Id {
    CALL_STACK.with(|stack| stack.borrow().last().map(|frame| frame.arguments_array).unwrap_or(0))
}

extern "C" fn context_evaluate_script(this: Id, _: Sel, script: Id) -> Id {
    context_evaluate_script_with_url(this, 0, script, 0)
}

extern "C" fn context_evaluate_script_with_url(this: Id, _: Sel, script: Id, source_url: Id) -> Id {
    let context_handle = context_handle_of(this);
    if context_handle == 0 {
        return 0;
    }
    store_context_exception(this, 0);
    let script_text = string::get(script);
    let url_text = if source_url == 0 {
        String::new()
    } else {
        let absolute = objc::send(source_url, "absoluteString", &[]);
        if absolute != 0 {
            string::get(absolute)
        } else {
            string::get(source_url)
        }
    };
    let mut exception: ValueHandle = 0;
    let outcome = runtime::evaluate_script_text(context_handle, &script_text, 0, &url_text, 1, &mut exception);
    if exception != 0 {
        report_exception_handle(this, exception);
        return value_api::wrap_value(this, runtime::HANDLE_UNDEFINED);
    }
    value_api::wrap_value(this, outcome)
}

extern "C" fn context_global_object(this: Id, _: Sel) -> Id {
    let context_handle = context_handle_of(this);
    if context_handle == 0 {
        return 0;
    }
    value_api::wrap_value(this, runtime::global_object_of(context_handle))
}

extern "C" fn context_virtual_machine(this: Id, _: Sel) -> Id {
    context_table()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.virtual_machine)
        .unwrap_or(0)
}

extern "C" fn context_global_context_ref(this: Id, _: Sel) -> ContextHandle {
    context_handle_of(this)
}

extern "C" fn context_get_exception(this: Id, _: Sel) -> Id {
    let handle = context_table()
        .lock()
        .unwrap()
        .get(&this)
        .map_or(0, |state| state.exception);
    if handle == 0 {
        0
    } else {
        value_api::wrap_value(this, handle)
    }
}

extern "C" fn context_set_exception(this: Id, _: Sel, exception_value: Id) {
    let handle = if exception_value == 0 {
        0
    } else {
        value_bridge::objc_to_js_value(context_handle_of(this), exception_value)
    };
    store_context_exception(this, handle);
}

/// Web Inspector is not available, so this stays off.
extern "C" fn context_is_inspectable(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn context_set_inspectable(_: Id, _: Sel, _inspectable: bool) {}

extern "C" fn context_get_exception_handler(this: Id, _: Sel) -> usize {
    context_table()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.exception_handler)
        .unwrap_or(0)
}

extern "C" fn context_set_exception_handler(this: Id, _: Sel, handler: usize) {
    let copied = if handler != 0 {
        block_copy(handler as *mut BlockHeader) as usize
    } else {
        0
    };
    let previous = {
        let mut table = context_table().lock().unwrap();
        if let Some(state) = table.get_mut(&this) {
            state.has_custom_handler = copied != 0;
            std::mem::replace(&mut state.exception_handler, copied)
        } else {
            0
        }
    };
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
}

extern "C" fn context_get_name(this: Id, _: Sel) -> Id {
    let context_handle = context_handle_of(this);
    match runtime::get_context_name(context_handle) {
        Some(text) => string::make(&text),
        None => 0,
    }
}

extern "C" fn context_set_name(this: Id, _: Sel, name: Id) {
    let context_handle = context_handle_of(this);
    if name == 0 {
        runtime::set_context_name(context_handle, None);
    } else {
        runtime::set_context_name(context_handle, Some(string::get(name)));
    }
}

extern "C" fn context_object_for_keyed_subscript(this: Id, _: Sel, key: Id) -> Id {
    let context_handle = context_handle_of(this);
    if context_handle == 0 || key == 0 {
        return 0;
    }
    let global = runtime::global_object_of(context_handle);
    let property_name = string::get(key);
    let mut exception: ValueHandle = 0;
    let value = object_properties::get_property_text(context_handle, global, &property_name, &mut exception);
    if exception != 0 {
        report_exception_handle(this, exception);
    }
    value_api::wrap_value(this, value)
}

extern "C" fn context_set_object_for_keyed_subscript(this: Id, _: Sel, object: Id, key: Id) {
    let context_handle = context_handle_of(this);
    if context_handle == 0 || key == 0 {
        return;
    }
    let global = runtime::global_object_of(context_handle);
    let property_name = string::get(key);
    let converted = value_bridge::objc_to_js_value(context_handle, object);
    let mut exception: ValueHandle = 0;
    object_properties::set_property_text(context_handle, global, &property_name, converted, &mut exception);
    if exception != 0 {
        report_exception_handle(this, exception);
    }
}

extern "C" fn managed_value_with_value(class: Class, _: Sel, value: Id) -> Id {
    let instance = objc::alloc_instance(class);
    let initialized = managed_value_init_with_value(instance, 0, value);
    counted::autorelease(initialized)
}

extern "C" fn managed_value_with_value_and_owner(class: Class, _: Sel, value: Id, owner: Id) -> Id {
    let managed = managed_value_with_value(class, 0, value);
    if owner != 0 && value != 0 {
        let context = value_api::context_object_of(value);
        let machine_object = context_virtual_machine(context, 0);
        if machine_object != 0 {
            add_managed_reference(machine_object, 0, managed, owner);
        }
    }
    managed
}

extern "C" fn managed_value_init_with_value(this: Id, _: Sel, value: Id) -> Id {
    if value != 0 {
        counted::retain(value);
    }
    managed_table()
        .lock()
        .unwrap()
        .insert(this, ManagedValueState { value });
    counted::track(this, clean_up_managed_value);
    this
}

extern "C" fn managed_value_get_value(this: Id, _: Sel) -> Id {
    managed_table()
        .lock()
        .unwrap()
        .get(&this)
        .map(|state| state.value)
        .unwrap_or(0)
}
