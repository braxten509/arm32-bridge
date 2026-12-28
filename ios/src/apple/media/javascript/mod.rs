//! Apple `JavaScriptCore` C and Objective-C framework backed by embedded QuickJS (`rquickjs-sys`).
//!
//! Used by `crate::apple::register` to expose the `JavaScriptCore` C API (`JSContextGroupRef`,
//! `JSGlobalContextRef`, `JSStringRef`, `JSValueRef`, `JSObjectRef`, `JSClassRef`, typed arrays)
//! and Objective-C API (`JSVirtualMachine`, `JSContext`, `JSValue`, `JSManagedValue`).
//!
//! Uses `rquickjs_sys` for ES2023 JavaScript execution, `crate::apple::core_data`,
//! `crate::apple::shared`, `crate::apple_objects`, `crate::apple_system`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations for the C runtime, values, classes, objects,
//! typed arrays, and Objective-C wrappers, followed by `register`.

pub use gamebridge_base::apple::media::javascript::block_signature;

mod bigint_and_promises;
mod block_bridge;
mod class_callbacks;
mod class_exotic;
mod classes;
mod context_api;
mod first_objects;
mod group_lock;
mod handles;
mod object_properties;
mod object_wrapper;
mod objects;
mod runtime;
mod strings;
mod typed_arrays;
mod value_api;
mod value_bridge;
mod value_factories;
mod values;

use crate::loader::symbols::Registry;

/// Registers every `JavaScriptCore` C function, global data symbol, and Objective-C class.
pub fn register(registry: &mut Registry) {
    strings::register(registry);
    runtime::register(registry);
    classes::register(registry);
    values::register(registry);
    objects::register(registry);
    object_properties::register(registry);
    typed_arrays::register(registry);
    context_api::register(registry);
    bigint_and_promises::register(registry);
}
