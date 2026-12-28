//! XPC message objects (`OS_xpc_object`), exported type/error globals, and object inspection calls.
//!
//! Used by `crate::apple::register` and Swift's `XPC` framework overlay. Uses
//! `crate::apple::shared::{counted, object}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach::object_classes`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodules, `XpcTypes` and `XpcValue` definitions, global object store
//! and static singletons, `register`, and `xpc_{retain,release,get_type,equal,hash,copy_description}`.

mod collections;
mod connections;
mod foundation_connection;
mod foundation_xpc;
mod values;

use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
pub use crate::apple_system::mach::object_classes::{self, ObjectKind};
use crate::loader::symbols::{lasting_text, leak, Registry};
use connections::ConnectionState;
use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{Arc, Mutex, OnceLock};

const INSTANCE_SIZE: usize = 16;

struct XpcTypes {
    connection: usize,
    endpoint: usize,
    null: usize,
    boolean: usize,
    signed: usize,
    unsigned: usize,
    double: usize,
    date: usize,
    data: usize,
    string: usize,
    uuid: usize,
    descriptor: usize,
    shared_memory: usize,
    array: usize,
    dictionary: usize,
    error: usize,
    activity: usize,
    rich_error: usize,
}

struct XpcSingletons {
    bool_true: Id,
    bool_false: Id,
    error_interrupted: Id,
    error_invalid: Id,
    error_termination: Id,
    error_signing: Id,
}

enum XpcValue {
    Null,
    Bool(bool),
    Signed(i64),
    Unsigned(u64),
    Double(f64),
    Date(i64),
    String(CString),
    Uuid(Box<[u8; 16]>),
    Data(Box<[u8]>),
    Descriptor(i32),
    Array(Vec<Id>),
    Dictionary {
        entries: Vec<(CString, Id)>,
        remote_connection: Id,
        request_token: Option<u64>,
        reply_token: Option<u64>,
    },
    Error {
        description_object: Id,
    },
    Connection(Arc<Mutex<ConnectionState>>),
    Endpoint(Arc<Mutex<ConnectionState>>),
}

static TYPES: OnceLock<XpcTypes> = OnceLock::new();
static SINGLETONS: OnceLock<XpcSingletons> = OnceLock::new();
static DYNAMIC_CLASS: OnceLock<Class> = OnceLock::new();

fn xpc_types() -> &'static XpcTypes {
    TYPES.get_or_init(|| XpcTypes {
        connection: leak(*b"xpc_connection\0\0"),
        endpoint: leak(*b"xpc_endpoint\0\0\0\0"),
        null: leak(*b"xpc_null\0\0\0\0\0\0\0\0"),
        boolean: leak(*b"xpc_bool\0\0\0\0\0\0\0\0"),
        signed: leak(*b"xpc_int64\0\0\0\0\0\0\0"),
        unsigned: leak(*b"xpc_uint64\0\0\0\0\0\0"),
        double: leak(*b"xpc_double\0\0\0\0\0\0"),
        date: leak(*b"xpc_date\0\0\0\0\0\0\0\0"),
        data: leak(*b"xpc_data\0\0\0\0\0\0\0\0"),
        string: leak(*b"xpc_string\0\0\0\0\0\0"),
        uuid: leak(*b"xpc_uuid\0\0\0\0\0\0\0\0"),
        descriptor: leak(*b"xpc_fd\0\0\0\0\0\0\0\0\0\0"),
        shared_memory: leak(*b"xpc_shmem\0\0\0\0\0\0\0"),
        array: leak(*b"xpc_array\0\0\0\0\0\0\0"),
        dictionary: leak(*b"xpc_dictionary\0\0"),
        error: leak(*b"xpc_error\0\0\0\0\0\0\0"),
        activity: leak(*b"xpc_activity\0\0\0\0"),
        rich_error: leak(*b"xpc_rich_error\0\0"),
    })
}

fn xpc_store() -> &'static Mutex<HashMap<Id, XpcValue>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, XpcValue>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn singletons() -> &'static XpcSingletons {
    SINGLETONS
        .get()
        .expect("xpc::register must run before using XPC singletons")
}

/// Registers `OS_xpc_object`, all XPC type/error/key data globals, and all `xpc_*` functions.
pub fn register(registry: &mut Registry) {
    let _ = object_classes::class_of_kind(ObjectKind::WorkGroup);
    let superclass = if runtime::class_named("OS_object") != 0 {
        "OS_object"
    } else {
        "NSObject"
    };
    let object_class = define_class("OS_xpc_object", superclass, INSTANCE_SIZE);
    counted::count_class(object_class);
    let _ = DYNAMIC_CLASS.set(object_class);

    let static_class = define_class("OS_xpc_static", "OS_xpc_object", INSTANCE_SIZE);
    methods(
        static_class,
        &[
            ("retain", static_retain as usize),
            ("release", static_release as usize),
            ("autorelease", static_retain as usize),
            ("retainCount", static_retain_count as usize),
        ],
    );

    let types = xpc_types();
    let type_symbols = [
        ("_xpc_type_connection", types.connection),
        ("_xpc_type_endpoint", types.endpoint),
        ("_xpc_type_null", types.null),
        ("_xpc_type_bool", types.boolean),
        ("_xpc_type_int64", types.signed),
        ("_xpc_type_uint64", types.unsigned),
        ("_xpc_type_double", types.double),
        ("_xpc_type_date", types.date),
        ("_xpc_type_data", types.data),
        ("_xpc_type_string", types.string),
        ("_xpc_type_uuid", types.uuid),
        ("_xpc_type_fd", types.descriptor),
        ("_xpc_type_shmem", types.shared_memory),
        ("_xpc_type_array", types.array),
        ("_xpc_type_dictionary", types.dictionary),
        ("_xpc_type_error", types.error),
        ("_xpc_type_activity", types.activity),
        ("_xpc_type_rich_error", types.rich_error),
    ];
    for (name, address) in type_symbols {
        registry.data(name, address);
    }

    let make_static = |value: XpcValue| -> Id {
        let instance = runtime::alloc_instance(static_class);
        xpc_store().lock().unwrap().insert(instance, value);
        instance
    };
    let make_error = |message: &str| -> Id {
        let description_object = make_static(XpcValue::String(CString::new(message).unwrap_or_default()));
        make_static(XpcValue::Error { description_object })
    };
    let created = SINGLETONS.get_or_init(|| XpcSingletons {
        bool_true: make_static(XpcValue::Bool(true)),
        bool_false: make_static(XpcValue::Bool(false)),
        error_interrupted: make_error("Connection interrupted"),
        error_invalid: make_error("Connection invalid"),
        error_termination: make_error("Termination imminent"),
        error_signing: make_error("Peer code signing requirement failed"),
    });

    registry.data("_xpc_bool_true", created.bool_true);
    registry.data("_xpc_bool_false", created.bool_false);
    registry.data("_xpc_error_connection_interrupted", created.error_interrupted);
    registry.data("_xpc_error_connection_invalid", created.error_invalid);
    registry.data("_xpc_error_termination_imminent", created.error_termination);
    registry.data("_xpc_error_peer_code_signing_requirement", created.error_signing);
    registry.data("_xpc_error_key_description", leak(lasting_text("XPCErrorDescription")));
    registry.data("_xpc_event_key_name", leak(lasting_text("XPCEventName")));

    registry.function("xpc_retain", xpc_retain as usize);
    registry.function("xpc_release", xpc_release as usize);
    registry.function("xpc_get_type", xpc_get_type as usize);
    registry.function("xpc_equal", xpc_equal as usize);
    registry.function("xpc_hash", xpc_hash as usize);
    registry.function("xpc_copy_description", xpc_copy_description as usize);

    values::register(registry);
    collections::register(registry);
    connections::register(registry);
    foundation_xpc::register();
}

/// Allocates a reference-counted `OS_xpc_object` storing `value`.
fn allocate_object(value: XpcValue) -> Id {
    let class = *DYNAMIC_CLASS.get().expect("xpc::register must run first");
    let instance = runtime::alloc_instance(class);
    counted::track(instance, |gone| {
        let removed = xpc_store().lock().unwrap().remove(&gone);
        if let Some(dropped) = removed {
            release_children(dropped);
        }
    });
    xpc_store().lock().unwrap().insert(instance, value);
    instance
}

fn release_children(value: XpcValue) {
    match value {
        XpcValue::Descriptor(descriptor) if descriptor >= 0 => unsafe {
            libc::close(descriptor);
        },
        XpcValue::Array(items) => {
            for item in items {
                counted::release(item);
            }
        }
        XpcValue::Dictionary {
            entries,
            remote_connection,
            ..
        } => {
            for (_, item) in entries {
                counted::release(item);
            }
            if remote_connection != 0 {
                counted::release(remote_connection);
            }
        }
        _ => {}
    }
}

extern "C" fn static_retain(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn static_release(_: Id, _: Sel) {}

extern "C" fn static_retain_count(_: Id, _: Sel) -> usize {
    usize::MAX
}

fn is_static_singleton(object: Id) -> bool {
    let Some(group) = SINGLETONS.get() else {
        return false;
    };
    object == group.bool_true
        || object == group.bool_false
        || object == group.error_interrupted
        || object == group.error_invalid
        || object == group.error_termination
        || object == group.error_signing
}

pub(super) extern "C" fn xpc_retain(object: Id) -> Id {
    if object == 0 || is_static_singleton(object) {
        return object;
    }
    counted::retain(object)
}

pub(super) extern "C" fn xpc_release(object: Id) {
    if object == 0 || is_static_singleton(object) {
        return;
    }
    counted::release(object);
}

pub(super) extern "C" fn xpc_get_type(object: Id) -> usize {
    let types = xpc_types();
    let store = xpc_store().lock().unwrap();
    match store.get(&object) {
        Some(XpcValue::Null) => types.null,
        Some(XpcValue::Bool(_)) => types.boolean,
        Some(XpcValue::Signed(_)) => types.signed,
        Some(XpcValue::Unsigned(_)) => types.unsigned,
        Some(XpcValue::Double(_)) => types.double,
        Some(XpcValue::Date(_)) => types.date,
        Some(XpcValue::String(_)) => types.string,
        Some(XpcValue::Uuid(_)) => types.uuid,
        Some(XpcValue::Data(_)) => types.data,
        Some(XpcValue::Descriptor(_)) => types.descriptor,
        Some(XpcValue::Array(_)) => types.array,
        Some(XpcValue::Dictionary { .. }) => types.dictionary,
        Some(XpcValue::Error { .. }) => types.error,
        Some(XpcValue::Connection(_)) => types.connection,
        Some(XpcValue::Endpoint(_)) => types.endpoint,
        None => 0,
    }
}

extern "C" fn xpc_equal(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    let store = xpc_store().lock().unwrap();
    values_equal(&store, first, second)
}

fn values_equal(store: &HashMap<Id, XpcValue>, first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    match (store.get(&first), store.get(&second)) {
        (Some(XpcValue::Null), Some(XpcValue::Null)) => true,
        (Some(XpcValue::Bool(left)), Some(XpcValue::Bool(right))) => left == right,
        (Some(XpcValue::Signed(left)), Some(XpcValue::Signed(right))) => left == right,
        (Some(XpcValue::Unsigned(left)), Some(XpcValue::Unsigned(right))) => left == right,
        (Some(XpcValue::Double(left)), Some(XpcValue::Double(right))) => left.to_bits() == right.to_bits(),
        (Some(XpcValue::Date(left)), Some(XpcValue::Date(right))) => left == right,
        (Some(XpcValue::String(left)), Some(XpcValue::String(right))) => left == right,
        (Some(XpcValue::Uuid(left)), Some(XpcValue::Uuid(right))) => left == right,
        (Some(XpcValue::Data(left)), Some(XpcValue::Data(right))) => left == right,
        (Some(XpcValue::Array(left)), Some(XpcValue::Array(right))) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right.iter())
                    .all(|(&item_a, &item_b)| values_equal(store, item_a, item_b))
        }
        (Some(XpcValue::Dictionary { entries: left, .. }), Some(XpcValue::Dictionary { entries: right, .. })) => {
            left.len() == right.len()
                && left.iter().all(|(key, value_a)| {
                    right
                        .iter()
                        .find(|(other_key, _)| other_key == key)
                        .is_some_and(|(_, value_b)| values_equal(store, *value_a, *value_b))
                })
        }
        _ => false,
    }
}

extern "C" fn xpc_hash(object: Id) -> usize {
    let store = xpc_store().lock().unwrap();
    hash_value(&store, object) as usize
}

fn hash_bytes(seed: u64, bytes: &[u8]) -> u64 {
    let mut hash = seed ^ 0xCBF2_9CE4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
    }
    hash
}

fn hash_value(store: &HashMap<Id, XpcValue>, object: Id) -> u64 {
    match store.get(&object) {
        Some(XpcValue::Null) => 1,
        Some(XpcValue::Bool(flag)) => {
            if *flag {
                2
            } else {
                3
            }
        }
        Some(XpcValue::Signed(value)) => hash_bytes(4, &value.to_le_bytes()),
        Some(XpcValue::Unsigned(value)) => hash_bytes(5, &value.to_le_bytes()),
        Some(XpcValue::Double(value)) => hash_bytes(6, &value.to_bits().to_le_bytes()),
        Some(XpcValue::Date(value)) => hash_bytes(7, &value.to_le_bytes()),
        Some(XpcValue::String(text)) => hash_bytes(8, text.as_bytes()),
        Some(XpcValue::Uuid(bytes)) => hash_bytes(9, bytes.as_slice()),
        Some(XpcValue::Data(bytes)) => hash_bytes(10, bytes),
        Some(XpcValue::Array(items)) => {
            let mut combined = 11u64;
            for &item in items {
                combined = combined.wrapping_mul(31).wrapping_add(hash_value(store, item));
            }
            combined
        }
        Some(XpcValue::Dictionary { entries, .. }) => {
            let mut combined = 12u64;
            for (key, value) in entries {
                let entry_hash = hash_bytes(13, key.as_bytes()) ^ hash_value(store, *value);
                combined ^= entry_hash;
            }
            combined
        }
        _ => object as u64,
    }
}

extern "C" fn xpc_copy_description(object: Id) -> *mut libc::c_char {
    let description = {
        let store = xpc_store().lock().unwrap();
        describe_value(&store, object)
    };
    let bytes = description.as_bytes();
    unsafe {
        let buffer = libc::malloc(bytes.len() + 1) as *mut u8;
        if buffer.is_null() {
            return std::ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), buffer, bytes.len());
        *buffer.add(bytes.len()) = 0;
        buffer as *mut libc::c_char
    }
}

fn describe_value(store: &HashMap<Id, XpcValue>, object: Id) -> String {
    match store.get(&object) {
        Some(XpcValue::Null) => "<null>".to_string(),
        Some(XpcValue::Bool(flag)) => format!("<bool: {flag}>"),
        Some(XpcValue::Signed(value)) => format!("<int64: {value}>"),
        Some(XpcValue::Unsigned(value)) => format!("<uint64: {value}>"),
        Some(XpcValue::Double(value)) => format!("<double: {value}>"),
        Some(XpcValue::Date(value)) => format!("<date: {value}>"),
        Some(XpcValue::String(text)) => format!("<string: \"{}\">", text.to_string_lossy()),
        Some(XpcValue::Uuid(bytes)) => format!(
            "<uuid: {:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}>",
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            bytes[8], bytes[9], bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
        ),
        Some(XpcValue::Data(bytes)) => format!("<data: {} bytes>", bytes.len()),
        Some(XpcValue::Descriptor(descriptor)) => format!("<fd: {descriptor}>"),
        Some(XpcValue::Array(items)) => format!("<array: count = {}>", items.len()),
        Some(XpcValue::Dictionary { entries, .. }) => format!("<dictionary: count = {}>", entries.len()),
        Some(XpcValue::Error { description_object }) => {
            format!("<error: {}>", describe_value(store, *description_object))
        }
        Some(XpcValue::Connection(_)) => "<connection>".to_string(),
        Some(XpcValue::Endpoint(_)) => "<endpoint>".to_string(),
        None => "<invalid>".to_string(),
    }
}
