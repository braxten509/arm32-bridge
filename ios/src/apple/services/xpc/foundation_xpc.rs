//! Foundation XPC classes: `NSXPCInterface`, `NSXPCListener`, and `NSXPCCoder`.
//!
//! Defines `NSXPCInterface`, `NSXPCListener`, `NSXPCListenerEndpoint`, and `NSXPCCoder`,
//! pairing with `super::foundation_connection` for `NSXPCConnection` and proxy forwarding.
//!
//! Used by `super::register`. Provides real in-process listener-to-connection pairing over
//! anonymous endpoints, proxy message forwarding via `NSInvocation`, and XPC value coding.
//!
//! Uses `super::xpc_get_type`, `crate::apple::core_data::{collections, invocation, string}`,
//! `crate::apple::services::extras`, `crate::apple::shared::{counted, object, properties}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: constants and global connection/listener state, `register`,
//! `NSXPCInterface`, `NSXPCListener` and `NSXPCListenerEndpoint`, `NSXPCConnection` and proxy
//! forwarding, and `NSXPCCoder`.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

pub(super) const INSTANCE_SIZE: usize = 8;

const INTERFACE_PROTOCOL_KEY: &str = "xpcInterfaceProtocol";
pub(super) const LISTENER_DELEGATE_KEY: &str = "xpcListenerDelegate";
const LISTENER_ENDPOINT_KEY: &str = "xpcListenerEndpoint";
pub(super) const LISTENER_ACTIVE_KEY: &str = "xpcListenerActive";
const LISTENER_SERVICE_KEY: &str = "xpcListenerServiceName";
pub(super) const ENDPOINT_OWNER_KEY: &str = "xpcEndpointOwner";

const CODER_USER_INFO_KEY: &str = "xpcCoderUserInfo";
const CODER_CONNECTION_KEY: &str = "xpcCoderConnection";

pub(super) const STATE_SUSPENDED: u64 = 0;
pub(super) const STATE_ACTIVE: u64 = 1;
pub(super) const STATE_INVALIDATED: u64 = 2;

#[derive(Default)]
struct InterfaceTables {
    classes: HashMap<(String, usize, bool), Id>,
    interfaces: HashMap<(String, usize, bool), Id>,
    xpc_types: HashMap<(String, usize, bool), usize>,
}

thread_local! {
    pub(super) static CURRENT_CONNECTION: Cell<Id> = const { Cell::new(0) };
}

static SERVICE_LISTENER: OnceLock<Id> = OnceLock::new();

fn interface_tables() -> &'static Mutex<HashMap<Id, InterfaceTables>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, InterfaceTables>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn coder_xpc_values() -> &'static Mutex<HashMap<Id, HashMap<String, Id>>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, HashMap<String, Id>>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn forget_xpc_tables(object: Id) {
    let removed_interface = interface_tables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(tables) = removed_interface {
        for value in tables.classes.into_values() {
            counted::release(value);
        }
        for value in tables.interfaces.into_values() {
            counted::release(value);
        }
    }
    let removed_coder = coder_xpc_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object);
    if let Some(values) = removed_coder {
        for value in values.into_values() {
            counted::release(value);
        }
    }
}

/// Registers `NSXPCInterface`, `NSXPCListener`, `NSXPCListenerEndpoint`, `NSXPCConnection`,
/// `NSXPCCoder`, and the internal forwarding proxy class.
pub(super) fn register() {
    runtime::on_object_finished(forget_xpc_tables);
    register_interface();
    register_listener();
    super::foundation_connection::register();
    register_coder();
}

fn register_interface() {
    let class = define_class("NSXPCInterface", "NSObject", INSTANCE_SIZE);
    class_methods(class, &[("interfaceWithProtocol:", interface_with_protocol as usize)]);
    methods(
        class,
        &[
            ("protocol", interface_protocol as usize),
            ("setProtocol:", interface_set_protocol as usize),
            (
                "classesForSelector:argumentIndex:ofReply:",
                interface_get_classes as usize,
            ),
            (
                "setClasses:forSelector:argumentIndex:ofReply:",
                interface_set_classes as usize,
            ),
            (
                "interfaceForSelector:argumentIndex:ofReply:",
                interface_get_nested as usize,
            ),
            (
                "setInterface:forSelector:argumentIndex:ofReply:",
                interface_set_nested as usize,
            ),
            (
                "XPCTypeForSelector:argumentIndex:ofReply:",
                interface_get_xpc_type as usize,
            ),
            (
                "setXPCType:forSelector:argumentIndex:ofReply:",
                interface_set_xpc_type as usize,
            ),
        ],
    );
}

fn register_listener() {
    let endpoint = define_class("NSXPCListenerEndpoint", "NSObject", INSTANCE_SIZE);
    class_methods(endpoint, &[("supportsSecureCoding", return_true as usize)]);
    methods(
        endpoint,
        &[
            ("encodeWithCoder:", endpoint_encode as usize),
            ("initWithCoder:", endpoint_init_coder as usize),
        ],
    );

    let listener = define_class("NSXPCListener", "NSObject", INSTANCE_SIZE);
    class_methods(
        listener,
        &[
            ("serviceListener", listener_service as usize),
            ("anonymousListener", listener_anonymous as usize),
        ],
    );
    methods(
        listener,
        &[
            ("initWithMachServiceName:", listener_init_service as usize),
            ("delegate", listener_delegate as usize),
            ("setDelegate:", listener_set_delegate as usize),
            ("endpoint", listener_endpoint as usize),
            ("resume", listener_resume as usize),
            ("activate", listener_resume as usize),
            ("suspend", listener_suspend as usize),
            ("invalidate", listener_invalidate as usize),
        ],
    );
}

fn register_coder() {
    let parent = if runtime::class_named("NSCoder") != 0 {
        "NSCoder"
    } else {
        "NSObject"
    };
    let coder = define_class("NSXPCCoder", parent, INSTANCE_SIZE);
    methods(
        coder,
        &[
            ("userInfo", coder_user_info as usize),
            ("setUserInfo:", coder_set_user_info as usize),
            ("connection", coder_connection as usize),
            ("encodeXPCObject:forKey:", coder_encode_xpc as usize),
            ("decodeXPCObjectOfType:forKey:", coder_decode_xpc_typed as usize),
            ("decodeXPCObjectForKey:", coder_decode_xpc as usize),
        ],
    );
}

extern "C" fn return_true(_: Class, _: Sel) -> bool {
    true
}

// ----- NSXPCInterface -----

fn selector_key(selector: Sel, argument_index: usize, of_reply: bool) -> (String, usize, bool) {
    (runtime::lock().sel_name(selector), argument_index, of_reply)
}

extern "C" fn interface_with_protocol(class: Class, _: Sel, protocol: usize) -> Id {
    let instance = runtime::send(runtime::alloc_instance(class), "init", &[]);
    property_set(instance, INTERFACE_PROTOCOL_KEY, protocol as u64);
    counted::autorelease(instance)
}

extern "C" fn interface_protocol(this: Id, _: Sel) -> usize {
    property_get(this, INTERFACE_PROTOCOL_KEY).unwrap_or(0) as usize
}

extern "C" fn interface_set_protocol(this: Id, _: Sel, protocol: usize) {
    property_set(this, INTERFACE_PROTOCOL_KEY, protocol as u64);
}

extern "C" fn interface_get_classes(this: Id, _: Sel, selector: Sel, argument_index: usize, of_reply: bool) -> Id {
    let key = selector_key(selector, argument_index, of_reply);
    interface_tables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|tables| tables.classes.get(&key).copied())
        .unwrap_or(0)
}

extern "C" fn interface_set_classes(
    this: Id,
    _: Sel,
    classes: Id,
    selector: Sel,
    argument_index: usize,
    of_reply: bool,
) {
    let key = selector_key(selector, argument_index, of_reply);
    let copied = if classes == 0 {
        0
    } else {
        runtime::send(classes, "copy", &[])
    };
    let mut all = interface_tables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = all.entry(this).or_default().classes.insert(key, copied);
    if let Some(previous) = old {
        counted::release(previous);
    }
}

extern "C" fn interface_get_nested(this: Id, _: Sel, selector: Sel, argument_index: usize, of_reply: bool) -> Id {
    let key = selector_key(selector, argument_index, of_reply);
    interface_tables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|tables| tables.interfaces.get(&key).copied())
        .unwrap_or(0)
}

extern "C" fn interface_set_nested(this: Id, _: Sel, nested: Id, selector: Sel, argument_index: usize, of_reply: bool) {
    let key = selector_key(selector, argument_index, of_reply);
    counted::keep(nested);
    let mut all = interface_tables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = all.entry(this).or_default().interfaces.insert(key, nested);
    if let Some(previous) = old {
        counted::release(previous);
    }
}

extern "C" fn interface_get_xpc_type(this: Id, _: Sel, selector: Sel, argument_index: usize, of_reply: bool) -> usize {
    let key = selector_key(selector, argument_index, of_reply);
    interface_tables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|tables| tables.xpc_types.get(&key).copied())
        .unwrap_or(0)
}

extern "C" fn interface_set_xpc_type(
    this: Id,
    _: Sel,
    xpc_type: usize,
    selector: Sel,
    argument_index: usize,
    of_reply: bool,
) {
    let key = selector_key(selector, argument_index, of_reply);
    let mut all = interface_tables()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    all.entry(this).or_default().xpc_types.insert(key, xpc_type);
}

// ----- NSXPCListener & NSXPCListenerEndpoint -----

extern "C" fn endpoint_encode(this: Id, _: Sel, coder: Id) {
    let owner = property_get(this, ENDPOINT_OWNER_KEY).unwrap_or(0);
    runtime::send(
        coder,
        "encodeInt64:forKey:",
        &[owner as usize, string::hand_out("NSXPCListenerEndpointOwner")],
    );
}

extern "C" fn endpoint_init_coder(this: Id, _: Sel, coder: Id) -> Id {
    let owner = runtime::send(
        coder,
        "decodeInt64ForKey:",
        &[string::hand_out("NSXPCListenerEndpointOwner")],
    ) as u64;
    property_set(this, ENDPOINT_OWNER_KEY, owner);
    this
}

extern "C" fn listener_service(class: Class, _: Sel) -> Id {
    *SERVICE_LISTENER.get_or_init(|| runtime::send(runtime::alloc_instance(class), "init", &[]))
}

extern "C" fn listener_anonymous(class: Class, _: Sel) -> Id {
    let listener = runtime::send(runtime::alloc_instance(class), "init", &[]);
    let endpoint = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSXPCListenerEndpoint")),
        "init",
        &[],
    );
    property_set(endpoint, ENDPOINT_OWNER_KEY, listener as u64);
    property_set_object(listener, LISTENER_ENDPOINT_KEY, endpoint);
    counted::release(endpoint);
    counted::autorelease(listener)
}

extern "C" fn listener_init_service(this: Id, _: Sel, name: Id) -> Id {
    let copied = if name == 0 { 0 } else { runtime::send(name, "copy", &[]) };
    property_set_object(this, LISTENER_SERVICE_KEY, copied);
    if copied != 0 {
        counted::release(copied);
    }
    let endpoint = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSXPCListenerEndpoint")),
        "init",
        &[],
    );
    property_set(endpoint, ENDPOINT_OWNER_KEY, this as u64);
    property_set_object(this, LISTENER_ENDPOINT_KEY, endpoint);
    counted::release(endpoint);
    this
}

extern "C" fn listener_delegate(this: Id, _: Sel) -> Id {
    property_get(this, LISTENER_DELEGATE_KEY).unwrap_or(0) as Id
}

extern "C" fn listener_set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, LISTENER_DELEGATE_KEY, delegate as u64);
}

extern "C" fn listener_endpoint(this: Id, _: Sel) -> Id {
    let stored = property_get(this, LISTENER_ENDPOINT_KEY).unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let endpoint = runtime::send(
        runtime::alloc_instance(runtime::class_named("NSXPCListenerEndpoint")),
        "init",
        &[],
    );
    property_set(endpoint, ENDPOINT_OWNER_KEY, this as u64);
    property_set_object(this, LISTENER_ENDPOINT_KEY, endpoint);
    counted::release(endpoint);
    property_get(this, LISTENER_ENDPOINT_KEY).unwrap_or(0) as Id
}

extern "C" fn listener_resume(this: Id, _: Sel) {
    property_set(this, LISTENER_ACTIVE_KEY, STATE_ACTIVE);
}

extern "C" fn listener_suspend(this: Id, _: Sel) {
    if property_get(this, LISTENER_ACTIVE_KEY).unwrap_or(0) == STATE_ACTIVE {
        property_set(this, LISTENER_ACTIVE_KEY, STATE_SUSPENDED);
    }
}

extern "C" fn listener_invalidate(this: Id, _: Sel) {
    property_set(this, LISTENER_ACTIVE_KEY, STATE_INVALIDATED);
}

// ----- NSXPCCoder -----

extern "C" fn coder_user_info(this: Id, _: Sel) -> Id {
    property_get(this, CODER_USER_INFO_KEY).unwrap_or(0) as Id
}

extern "C" fn coder_set_user_info(this: Id, _: Sel, info: Id) {
    property_set_object(this, CODER_USER_INFO_KEY, info);
}

extern "C" fn coder_connection(this: Id, _: Sel) -> Id {
    let stored = property_get(this, CODER_CONNECTION_KEY).unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        CURRENT_CONNECTION.with(Cell::get)
    }
}

extern "C" fn coder_encode_xpc(this: Id, _: Sel, object: Id, key: Id) {
    if key == 0 {
        return;
    }
    let name = string::get(key);
    counted::keep(object);
    let mut all = coder_xpc_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let old = all.entry(this).or_default().insert(name, object);
    if let Some(previous) = old {
        counted::release(previous);
    }
}

extern "C" fn coder_decode_xpc(this: Id, _: Sel, key: Id) -> Id {
    if key == 0 {
        return 0;
    }
    let name = string::get(key);
    coder_xpc_values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&this)
        .and_then(|map| map.get(&name).copied())
        .unwrap_or(0)
}

extern "C" fn coder_decode_xpc_typed(this: Id, _: Sel, expected_type: usize, key: Id) -> Id {
    let object = coder_decode_xpc(this, 0, key);
    if object == 0 || expected_type == 0 {
        return object;
    }
    if super::xpc_get_type(object) == expected_type {
        object
    } else {
        0
    }
}
