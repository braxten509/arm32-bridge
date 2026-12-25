//! Builds 64-bit host `protocol_t` records for every protocol declared in a 32-bit game.
//!
//! Used by `bridge::lifecycle::install` so game classes and categories adopt real host
//! protocols and `-conformsToProtocol:` / `protocol_*` queries work across the bridge.
//! Uses `crate::apple_objects::runtime`, `crate::loader::symbols`, and `guest32_image`.
//!
//! Any protocol the host runtime already knows by name is reused directly; unknown game
//! protocols are leaked in the host runtime's `protocol_t` layout with their parent, method,
//! and property lists.
//!
//! Main parts, in order: layout constants, `host_protocols`, and private protocol, method,
//! and property list builders.

use std::collections::HashMap;

use guest32_image::{Method32, ObjcMetadata32, Property32};

use crate::apple_objects::runtime;
use crate::loader::symbols::{leak, leak_cstr};

const MAX_PROTOCOL_DEPTH: u32 = 32;
const HOST_PROTOCOL_SIZE: usize = 96;
const HOST_METHOD_ENTRY_SIZE: usize = 24;
const HOST_PROPERTY_ENTRY_SIZE: usize = 16;

/// The host protocol of every game protocol, by its guest address.
pub fn host_protocols(metadata: &ObjcMetadata32) -> HashMap<u32, usize> {
    let mut made = HashMap::new();
    for &address in metadata.protocols_by_address.keys() {
        host_protocol(metadata, address, &mut made, 0);
    }
    made
}

fn host_protocol(metadata: &ObjcMetadata32, address: u32, made: &mut HashMap<u32, usize>, depth: u32) -> usize {
    if let Some(&host) = made.get(&address) {
        return host;
    }
    // Protocols including each other in a loop end here.
    let Some(protocol) = metadata
        .protocols_by_address
        .get(&address)
        .filter(|_| depth < MAX_PROTOCOL_DEPTH)
    else {
        return 0;
    };
    let known = runtime::protocol_named(&protocol.name);
    if known != 0 {
        made.insert(address, known);
        return known;
    }
    let parents: Vec<usize> = protocol
        .protocols
        .iter()
        .map(|&parent| host_protocol(metadata, parent, made, depth + 1))
        .filter(|&parent| parent != 0)
        .collect();
    let host = leak([
        0,
        leak_cstr(&protocol.name),
        protocol_list(&parents),
        method_list(&protocol.instance_methods),
        method_list(&protocol.class_methods),
        method_list(&protocol.optional_instance_methods),
        method_list(&protocol.optional_class_methods),
        property_list(&protocol.properties),
        HOST_PROTOCOL_SIZE, // size, then flags 0
        0,                  // extended method types
        0,                  // demangled name
        0,                  // class properties
    ]);
    let host = runtime::register_protocol(&protocol.name, host);
    made.insert(address, host);
    host
}

/// `protocol_list_t`: count (64-bit), then the protocols; 0 when empty.
fn protocol_list(protocols: &[usize]) -> usize {
    if protocols.is_empty() {
        return 0;
    }
    let words: Vec<usize> = std::iter::once(protocols.len())
        .chain(protocols.iter().copied())
        .collect();
    Box::leak(words.into_boxed_slice()).as_ptr() as usize
}

/// `method_list_t`: entry size 24 and count, then `{ name, types, imp 0 }`.
fn method_list(methods: &[Method32]) -> usize {
    if methods.is_empty() {
        return 0;
    }
    let mut words = vec![HOST_METHOD_ENTRY_SIZE | (methods.len() << 32)];
    for method in methods {
        words.extend([leak_cstr(&method.name), leak_cstr(&method.types), 0]);
    }
    Box::leak(words.into_boxed_slice()).as_ptr() as usize
}

/// `property_list_t`: entry size 16 and count, then `{ name, attributes }`.
pub(super) fn property_list(properties: &[Property32]) -> usize {
    if properties.is_empty() {
        return 0;
    }
    let mut words = vec![HOST_PROPERTY_ENTRY_SIZE | (properties.len() << 32)];
    for property in properties {
        words.extend([leak_cstr(&property.name), leak_cstr(&property.attributes)]);
    }
    Box::leak(words.into_boxed_slice()).as_ptr() as usize
}
