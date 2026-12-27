//! CoreMIDI Network MIDI classes: `MIDINetworkHost`, `MIDINetworkConnection`, `MIDINetworkSession`.
//!
//! Used by `super::register` so apps inspecting or configuring RTP-MIDI network sessions get real
//! session state backed by virtual CoreMIDI source and destination endpoints.
//!
//! Uses `super::state`, `crate::apple::core_data::string`, `crate::apple::shared::{counted,
//! object, properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: default port and singleton, `register`, host/connection methods, and
//! `MIDINetworkSession` methods.

use std::sync::OnceLock;

use super::state::{create_virtual_destination, create_virtual_source};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

static DEFAULT_NETWORK_SESSION: OnceLock<Id> = OnceLock::new();

/// Registers `MIDINetworkHost`, `MIDINetworkConnection`, and `MIDINetworkSession`.
pub(super) fn register() {
    register_network_midi();
}

fn register_network_midi() {
    let host = define_class("MIDINetworkHost", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        host,
        &[
            ("hostWithName:address:port:", host_with_address as usize),
            ("hostWithName:netService:", host_with_service as usize),
            (
                "hostWithName:netServiceName:netServiceDomain:",
                host_with_service_name as usize,
            ),
        ],
    );
    methods(
        host,
        &[
            ("name", host_name as usize),
            ("address", host_address as usize),
            ("port", host_port as usize),
            ("netServiceName", host_service_name as usize),
            ("netServiceDomain", host_service_domain as usize),
            ("hasSameAddressAs:", host_same_address as usize),
        ],
    );

    let connection = define_class("MIDINetworkConnection", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(connection, &[("connectionWithHost:", connection_with_host as usize)]);
    methods(connection, &[("host", connection_host as usize)]);

    let session = define_class("MIDINetworkSession", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(session, &[("defaultSession", default_network_session as usize)]);
    methods(
        session,
        &[
            ("isEnabled", network_session_enabled as usize),
            ("setEnabled:", network_session_set_enabled as usize),
            ("networkPort", network_session_port as usize),
            ("networkName", network_session_name as usize),
            ("localName", network_session_local_name as usize),
            ("connectionPolicy", network_session_policy as usize),
            ("setConnectionPolicy:", network_session_set_policy as usize),
            ("contacts", network_session_contacts as usize),
            ("addContact:", network_session_add_contact as usize),
            ("removeContact:", network_session_remove_contact as usize),
            ("connections", network_session_connections as usize),
            ("addConnection:", network_session_add_connection as usize),
            ("removeConnection:", network_session_remove_connection as usize),
            ("sourceEndpoint", network_session_source_endpoint as usize),
            ("destinationEndpoint", network_session_destination_endpoint as usize),
        ],
    );
}

define_property!(
    network_session_enabled,
    network_session_set_enabled,
    "isEnabled",
    bool,
    false
);
extern "C" fn network_session_policy(this: Id, _: Sel) -> usize {
    property_get(this, "connectionPolicy").unwrap_or(0) as usize
}

extern "C" fn network_session_set_policy(this: Id, _: Sel, value: usize) {
    property_set(this, "connectionPolicy", value as u64);
}

extern "C" fn prop_string_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "name").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn host_with_address(class: Class, _: Sel, name: Id, address: Id, port: usize) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "name", name);
    property_set_object(instance, "address", address);
    property_set(instance, "port", port as u64);
    counted::autorelease(instance)
}

extern "C" fn host_with_service(class: Class, _: Sel, name: Id, service: Id) -> Id {
    let service_name = if service != 0 && runtime::responds(service, "name") {
        runtime::send(service, "name", &[])
    } else {
        0
    };
    let domain = if service != 0 && runtime::responds(service, "domain") {
        runtime::send(service, "domain", &[])
    } else {
        0
    };
    host_with_service_name(class, 0, name, service_name, domain)
}

extern "C" fn host_with_service_name(class: Class, _: Sel, name: Id, service_name: Id, domain: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "name", name);
    property_set_object(instance, "netServiceName", service_name);
    property_set_object(instance, "netServiceDomain", domain);
    counted::autorelease(instance)
}

extern "C" fn host_name(this: Id, _: Sel) -> Id {
    prop_string_name(this, 0)
}

extern "C" fn host_address(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "address").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("")
    }
}

extern "C" fn host_port(this: Id, _: Sel) -> usize {
    property_get(this, "port").unwrap_or(0) as usize
}

extern "C" fn host_service_name(this: Id, _: Sel) -> Id {
    property_get(this, "netServiceName").unwrap_or(0) as Id
}

extern "C" fn host_service_domain(this: Id, _: Sel) -> Id {
    property_get(this, "netServiceDomain").unwrap_or(0) as Id
}

extern "C" fn host_same_address(this: Id, _: Sel, other: Id) -> bool {
    if other == 0 {
        return false;
    }
    string::get(host_address(this, 0)) == string::get(host_address(other, 0))
        && host_port(this, 0) == host_port(other, 0)
}

extern "C" fn connection_with_host(class: Class, _: Sel, host: Id) -> Id {
    let instance = runtime::alloc_instance(class);
    property_set_object(instance, "host", host);
    counted::autorelease(instance)
}

extern "C" fn connection_host(this: Id, _: Sel) -> Id {
    property_get(this, "host").unwrap_or(0) as Id
}

extern "C" fn default_network_session(_: Class, _: Sel) -> Id {
    *DEFAULT_NETWORK_SESSION.get_or_init(|| {
        let session = runtime::alloc_instance(runtime::class_named("MIDINetworkSession"));
        let source = create_virtual_source("Session 1", 1);
        let destination = create_virtual_destination("Session 1", 1, 0);
        property_set(session, "sourceEndpoint", u64::from(source));
        property_set(session, "destinationEndpoint", u64::from(destination));
        property_set_object(session, "networkName", string::make("Session 1"));
        property_set_object(session, "localName", string::make("Session 1"));
        session
    })
}

/// No network RTP-MIDI socket is opened here, so the reported port stays 0.
extern "C" fn network_session_port(_: Id, _: Sel) -> usize {
    0
}

extern "C" fn network_session_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "networkName").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("Session 1")
    }
}

extern "C" fn network_session_local_name(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "localName").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        string::make("Session 1")
    }
}

fn ensure_mutable_set(this: Id, key: &'static str) -> Id {
    let stored = property_get(this, key).unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    let created = runtime::send(runtime::class_named("NSMutableSet"), "new", &[]);
    property_set_object(this, key, created);
    counted::release(created);
    created
}

extern "C" fn network_session_contacts(this: Id, _: Sel) -> Id {
    ensure_mutable_set(this, "contacts")
}

extern "C" fn network_session_add_contact(this: Id, _: Sel, contact: Id) -> bool {
    if contact == 0 {
        return false;
    }
    runtime::send(ensure_mutable_set(this, "contacts"), "addObject:", &[contact]);
    true
}

extern "C" fn network_session_remove_contact(this: Id, _: Sel, contact: Id) -> bool {
    if contact == 0 {
        return false;
    }
    runtime::send(ensure_mutable_set(this, "contacts"), "removeObject:", &[contact]);
    true
}

extern "C" fn network_session_connections(this: Id, _: Sel) -> Id {
    ensure_mutable_set(this, "connections")
}

extern "C" fn network_session_add_connection(this: Id, _: Sel, connection: Id) -> bool {
    if connection == 0 {
        return false;
    }
    runtime::send(ensure_mutable_set(this, "connections"), "addObject:", &[connection]);
    true
}

extern "C" fn network_session_remove_connection(this: Id, _: Sel, connection: Id) -> bool {
    if connection == 0 {
        return false;
    }
    runtime::send(ensure_mutable_set(this, "connections"), "removeObject:", &[connection]);
    true
}

extern "C" fn network_session_source_endpoint(this: Id, _: Sel) -> u32 {
    property_get(this, "sourceEndpoint").unwrap_or(0) as u32
}

extern "C" fn network_session_destination_endpoint(this: Id, _: Sel) -> u32 {
    property_get(this, "destinationEndpoint").unwrap_or(0) as u32
}
