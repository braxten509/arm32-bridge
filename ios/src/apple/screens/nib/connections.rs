//! Nib runtime connections, user-defined attributes, and accessibility settings.
//!
//! Used by `super::register` to define `UIRuntimeConnection` (and its outlet and event subclasses),
//! `UINibKeyValuePair`, and `UIRuntimeAccessibilityConfiguration`, and by `super::outlet_collection`
//! for shared base connection fields and outlet assignment.
//!
//! Uses `super::log_once`, `crate::apple::core_data::{collections, exception, string}`,
//! `crate::apple::shared::object`, and `crate::apple_objects::{reflect, runtime}`.
//!
//! Main parts, in order: instance-layout constants, `register`, shared connection helpers, outlet
//! and event connections, key-value pairs, and accessibility configurations.

use std::ffi::CString;

use super::log_once;
use crate::apple::core_data::{collections, exception, string};
use crate::apple::shared::object::{self, define_class, methods};
use crate::apple_objects::reflect;
use crate::apple_objects::runtime::{self, Id, Sel};

const FIELDS_OFFSET: usize = 8;
pub(super) const CONNECTION_INSTANCE_SIZE: usize = 40;
const PAIR_INSTANCE_SIZE: usize = 32;
const ACCESS_INSTANCE_SIZE: usize = 48;

/// Registers nib connection, user-defined attribute, and accessibility configuration classes.
pub(super) fn register() {
    let connection = define_class("UIRuntimeConnection", "NSObject", CONNECTION_INSTANCE_SIZE);
    methods(
        connection,
        &[
            ("initWithCoder:", connection_init_with_coder as usize),
            ("label", connection_label as usize),
            ("source", connection_source as usize),
            ("destination", connection_destination as usize),
        ],
    );
    let outlet = define_class(
        "UIRuntimeOutletConnection",
        "UIRuntimeConnection",
        CONNECTION_INSTANCE_SIZE,
    );
    methods(outlet, &[("connect", outlet_connect as usize)]);
    let event = define_class(
        "UIRuntimeEventConnection",
        "UIRuntimeConnection",
        CONNECTION_INSTANCE_SIZE,
    );
    methods(
        event,
        &[
            ("connect", event_connect as usize),
            ("target", connection_destination as usize),
            ("action", event_action as usize),
            ("eventMask", connection_event_mask as usize),
        ],
    );
    let pair = define_class("UINibKeyValuePair", "NSObject", PAIR_INSTANCE_SIZE);
    methods(
        pair,
        &[
            ("initWithCoder:", pair_init_with_coder as usize),
            ("apply", pair_apply as usize),
        ],
    );
    let access = define_class("UIRuntimeAccessibilityConfiguration", "NSObject", ACCESS_INSTANCE_SIZE);
    methods(
        access,
        &[
            ("initWithCoder:", access_init_with_coder as usize),
            ("applyConfiguration", access_apply as usize),
        ],
    );
}

// ----- connections: UIRuntimeConnection { isa, label, source, destination, event mask } -----

pub(super) fn connection_fields(this: Id) -> &'static mut [usize; 4] {
    unsafe { &mut *((this + FIELDS_OFFSET) as *mut [usize; 4]) }
}

pub(super) extern "C" fn connection_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let label = runtime::send(coder, "decodeObjectForKey:", &[string::make("UILabel")]);
    let source = runtime::send(coder, "decodeObjectForKey:", &[string::make("UISource")]);
    let destination = runtime::send(coder, "decodeObjectForKey:", &[string::make("UIDestination")]);
    let mask = runtime::send(coder, "decodeIntegerForKey:", &[string::make("UIEventMask")]);
    *connection_fields(this) = [label, source, destination, mask];
    this
}

pub(super) fn class_name_of(object: Id) -> String {
    let runtime_lock = runtime::lock();
    runtime_lock.class_name(runtime_lock.class_of(object))
}

/// Sets an outlet using key-value coding (supporting key paths), a setter, or `_name`/`name` ivar.
pub(super) fn set_outlet(object: Id, key: &str, value: Id) {
    if object == 0 || key.is_empty() {
        return;
    }
    if key.contains('.') {
        if runtime::responds(object, "setValue:forKeyPath:") {
            let (_, raised) =
                exception::catching(|| runtime::send(object, "setValue:forKeyPath:", &[value, string::make(key)]));
            if raised.is_some() {
                let class_name = class_name_of(object);
                log_once(format!(
                    "UINib: outlet {key} of {class_name} has no setter or field; not set"
                ));
            }
        } else {
            let class_name = class_name_of(object);
            log_once(format!(
                "UINib: outlet {key} of {class_name} has no setter or field; not set"
            ));
        }
        return;
    }
    if runtime::responds(object, "setValue:forKey:") {
        // Apple raises for an outlet the object doesn't have; it is skipped here.
        let (_, raised) =
            exception::catching(|| runtime::send(object, "setValue:forKey:", &[value, string::make(key)]));
        if raised.is_some() {
            let class_name = class_name_of(object);
            log_once(format!(
                "UINib: outlet {key} of {class_name} has no setter or field; not set"
            ));
        }
        return;
    }
    let setter = format!("set{}:", object::capitalized(key));
    if runtime::responds(object, &setter) {
        runtime::send(object, &setter, &[value]);
        return;
    }
    let class = runtime::lock().class_of(object);
    for field in [format!("_{key}"), key.to_string()] {
        let Ok(name) = CString::new(field) else {
            return;
        };
        let ivar = reflect::get_instance_variable(class, name.as_ptr());
        if ivar != 0 {
            unsafe {
                let offset_cell = *(ivar as *const usize);
                let offset = if offset_cell == 0 {
                    0
                } else {
                    *(offset_cell as *const i32) as isize
                };
                *((object as isize + offset) as *mut Id) = if value == 0 {
                    0
                } else {
                    runtime::send(value, "retain", &[])
                };
            }
            return;
        }
    }
    let class_name = runtime::lock().class_name(class);
    log_once(format!(
        "UINib: outlet {key} of {class_name} has no setter or field; not set"
    ));
}

extern "C" fn connection_label(this: Id, _: Sel) -> Id {
    connection_fields(this)[0]
}

extern "C" fn connection_source(this: Id, _: Sel) -> Id {
    connection_fields(this)[1]
}

extern "C" fn connection_destination(this: Id, _: Sel) -> Id {
    connection_fields(this)[2]
}

extern "C" fn connection_event_mask(this: Id, _: Sel) -> usize {
    connection_fields(this)[3]
}

extern "C" fn event_action(this: Id, _: Sel) -> Sel {
    let action_name = string::get(connection_fields(this)[0]);
    if action_name.is_empty() {
        0
    } else {
        runtime::sel(&action_name)
    }
}

extern "C" fn outlet_connect(this: Id, _: Sel) {
    let [label, source, destination, _] = *connection_fields(this);
    set_outlet(source, &string::get(label), destination);
}

extern "C" fn event_connect(this: Id, _: Sel) {
    let [label, source, destination, mask] = *connection_fields(this);
    if source == 0 {
        return;
    }
    if runtime::responds(source, "_connectInterfaceBuilderEventConnection:") {
        runtime::send(source, "_connectInterfaceBuilderEventConnection:", &[this]);
        return;
    }
    let action_name = string::get(label);
    if action_name.is_empty() {
        return;
    }
    let selector = runtime::sel(&action_name);
    if runtime::responds(source, "addTarget:action:forControlEvents:") {
        runtime::send(
            source,
            "addTarget:action:forControlEvents:",
            &[destination, selector, mask],
        );
    } else if runtime::responds(source, "addTarget:action:") {
        runtime::send(source, "addTarget:action:", &[destination, selector]);
    } else if runtime::responds(source, "setTarget:") && runtime::responds(source, "setAction:") {
        runtime::send(source, "setTarget:", &[destination]);
        runtime::send(source, "setAction:", &[selector]);
    } else {
        let class_name = class_name_of(source);
        log_once(format!(
            "UINib: action {action_name} on {class_name}, which takes no targets; not connected"
        ));
    }
}

// ----- user-defined attributes: UINibKeyValuePair { isa, object, key path, value } -----

fn pair_fields(this: Id) -> &'static mut [usize; 3] {
    unsafe { &mut *((this + FIELDS_OFFSET) as *mut [usize; 3]) }
}

extern "C" fn pair_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let fields = ["UIObject", "UIKeyPath", "UIValue"]
        .map(|key| runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]));
    *pair_fields(this) = fields;
    this
}

/// Applies `[object setValue:value forKeyPath:keyPath]`, logging unknown key paths instead of raising.
extern "C" fn pair_apply(this: Id, _: Sel) {
    let [object, key_path, value] = *pair_fields(this);
    if object == 0 || key_path == 0 {
        return;
    }
    let (_, raised) = exception::catching(|| runtime::send(object, "setValue:forKeyPath:", &[value, key_path]));
    if raised.is_some() {
        log_once(format!(
            "UINib: attribute {} of {} can't be set",
            string::get(key_path),
            string::describe_class_of(object)
        ));
    }
}

// ----- accessibility settings: UIRuntimeAccessibilityConfiguration -----
// { isa, object, label, hint, traits (an NSNumber), element (an NSNumber) }

fn access_fields(this: Id) -> &'static mut [usize; 5] {
    unsafe { &mut *((this + FIELDS_OFFSET) as *mut [usize; 5]) }
}

extern "C" fn access_init_with_coder(this: Id, _: Sel, coder: Id) -> Id {
    let keys = [
        "UIAccessibileObject",
        "UIAccessibilityLabel",
        "UIAccessibilityHint",
        "UIAccessibilityTraits",
        "UIAccessibilityElement",
    ];
    *access_fields(this) = keys.map(|key| runtime::send(coder, "decodeObjectForKey:", &[string::make(key)]));
    this
}

extern "C" fn access_apply(this: Id, _: Sel) {
    let [object, label, hint, traits, element] = *access_fields(this);
    if object == 0 {
        return;
    }
    for (value, setter) in [(label, "setAccessibilityLabel:"), (hint, "setAccessibilityHint:")] {
        if value != 0 && runtime::responds(object, setter) {
            runtime::send(object, setter, &[value]);
        }
    }
    for (value, setter) in [
        (traits, "setAccessibilityTraits:"),
        (element, "setIsAccessibilityElement:"),
    ] {
        if value != 0 && runtime::responds(object, setter) {
            runtime::send(object, setter, &[collections::number_as_i64(value) as usize]);
        }
    }
}
