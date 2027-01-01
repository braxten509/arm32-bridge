//! Swift 5 protocol conformance lookup, witness-table instantiation, and section registration.
//!
//! Used by `super::register`, `super::casting` (for existential conformance checks), and
//! `super::metadata_layout` (for registered nominal type lookup).
//!
//! Uses `super` ABI helpers, `super::{casting, composite_metadata, type_names}`,
//! `crate::apple_objects::runtime`, `crate::loader::{report, symbols}`, and `rustc_hash`.
//!
//! Main parts, in order: descriptor constants and types, global registries, registration,
//! conformance and witness-table entry points, section registration hooks, and private helpers.

use std::ffi::CStr;
use std::sync::{Mutex, OnceLock, RwLock};

use rustc_hash::FxHashMap as HashMap;

use crate::apple_objects::runtime;
use crate::loader::report;
use crate::loader::symbols::{leak, Registry};

use super::casting::is_subclass_metadata;
use super::composite_metadata::get_objc_class_from_metadata;
use super::type_names::resolve_mangled_type_name;
use super::{
    is_plausible_pointer, resolve_indirectable_pointer, resolve_relative_pointer, Metadata, MetadataResponse,
    CLASS_DESCRIPTOR_OFFSET, MAXIMUM_NON_CLASS_METADATA_KIND, METADATA_KIND_ENUM, METADATA_KIND_OPTIONAL,
    METADATA_KIND_STRUCT, VALUE_DESCRIPTOR_OFFSET,
};

/// A protocol requirement record is two 32-bit words; witnesses are indexed by requirement.
const REQUIREMENT_SIZE: usize = 8;
/// Low bit of a witness table entry that still holds a mangled name to resolve.
const UNRESOLVED_WITNESS_BIT: usize = 1;
/// Marks the start of an associated conformance's mangled name.
const CONFORMANCE_NAME_PREFIX: u8 = 0xFF;
/// Symbolic reference kinds that name a witness table accessor function.
const WITNESS_ACCESSOR_REFERENCE: u8 = 0x07;
const WITNESS_ACCESSOR_INDIRECT_REFERENCE: u8 = 0x08;
/// Offset of the metadata access function in a type descriptor.
const DESCRIPTOR_ACCESSOR_OFFSET: usize = 12;
/// Bit 7 in `ContextDescriptorFlags`: the type is generic.
const DESCRIPTOR_FLAG_GENERIC: u32 = 1 << 7;
const RELATIVE_RECORD_STRIDE: usize = 4;
const CONFORMANCE_FLAGS_OFFSET: usize = 12;
const CONFORMANCE_TYPE_REF_SHIFT: u32 = 3;
const CONFORMANCE_TYPE_REF_MASK: u32 = 0x7;
const TYPE_REF_DIRECT_DESCRIPTOR: u32 = 0;
const TYPE_REF_INDIRECT_DESCRIPTOR: u32 = 1;
const TYPE_REF_DIRECT_OBJC_NAME: u32 = 2;
const TYPE_REF_INDIRECT_OBJC_CLASS: u32 = 3;

/// Stored conformance entry registered via `swift_registerProtocolConformances`.
#[derive(Clone, Copy)]
struct RegisteredConformance {
    descriptor_address: usize,
    protocol_address: usize,
    type_key: usize,
    type_reference_kind: u32,
}

static REGISTERED_PROTOCOLS: OnceLock<RwLock<Vec<usize>>> = OnceLock::new();
static REGISTERED_CONFORMANCES: OnceLock<RwLock<Vec<RegisteredConformance>>> = OnceLock::new();
static REGISTERED_TYPES: OnceLock<RwLock<HashMap<String, usize>>> = OnceLock::new();
static WITNESS_TABLE_CACHE: OnceLock<Mutex<HashMap<(usize, usize), usize>>> = OnceLock::new();

/// Registers protocol conformance, witness-table, associated-type, and section-record symbols.
pub(super) fn register(registry: &mut Registry) {
    registry.function("swift_conformsToProtocol", conforms_to_protocol as usize);
    registry.function("swift_conformsToProtocol2", conforms_to_protocol as usize);
    registry.function("swift_conformsToProtocolCommon", conforms_to_protocol as usize);
    registry.function("swift_getWitnessTable", get_witness_table as usize);
    registry.function("swift_getAssociatedTypeWitness", get_associated_type_witness as usize);
    registry.function(
        "swift_getAssociatedConformanceWitness",
        get_associated_conformance_witness as usize,
    );
    registry.function("swift_registerProtocols", register_protocols as usize);
    registry.function(
        "swift_registerProtocolConformances",
        register_protocol_conformances as usize,
    );
    registry.function(
        "swift_registerTypeMetadataRecords",
        register_type_metadata_records as usize,
    );
}

/// Asks a registered type's access function for its metadata, or returns null.
pub(super) fn find_registered_type_by_name(name: &str) -> *const Metadata {
    let types = REGISTERED_TYPES.get_or_init(|| RwLock::new(HashMap::default()));
    let descriptor = types
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(name)
        .copied();
    let Some(descriptor) = descriptor else {
        return std::ptr::null();
    };
    // A generic type's accessor wants type arguments, which a bare name does not carry.
    if unsafe { *(descriptor as *const u32) } & DESCRIPTOR_FLAG_GENERIC != 0 {
        return std::ptr::null();
    }
    let accessor = unsafe { resolve_relative_pointer(descriptor + DESCRIPTOR_ACCESSOR_OFFSET) };
    if accessor == 0 {
        return std::ptr::null();
    }
    let access: extern "C" fn(usize) -> MetadataResponse = unsafe { std::mem::transmute(accessor) };
    access(0).value
}

/// Looks up a protocol witness table proving `type_metadata` conforms to `protocol`.
pub(super) extern "C" fn conforms_to_protocol(type_metadata: *const Metadata, protocol: *const u8) -> *const usize {
    if type_metadata.is_null() || protocol.is_null() {
        return std::ptr::null();
    }
    let protocol_address = protocol as usize;
    let descriptor_address = metadata_type_descriptor(type_metadata);
    let class_address = get_objc_class_from_metadata(type_metadata);

    let conformances = REGISTERED_CONFORMANCES.get_or_init(|| RwLock::new(Vec::new()));
    let matched_descriptor = {
        let guard = conformances.read().unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.iter().find_map(|entry| {
            if entry.protocol_address != protocol_address {
                return None;
            }
            let matches = match entry.type_reference_kind {
                TYPE_REF_DIRECT_DESCRIPTOR | TYPE_REF_INDIRECT_DESCRIPTOR => {
                    descriptor_address != 0 && entry.type_key == descriptor_address
                }
                TYPE_REF_DIRECT_OBJC_NAME | TYPE_REF_INDIRECT_OBJC_CLASS => {
                    class_address != 0 && is_subclass_metadata(class_address, entry.type_key)
                }
                _ => false,
            };
            matches.then_some(entry.descriptor_address)
        })
    };

    if let Some(conformance_descriptor) = matched_descriptor {
        return get_witness_table(conformance_descriptor as *const u8, type_metadata, std::ptr::null());
    }
    std::ptr::null()
}

// ----- Private C-ABI entry points -----

extern "C" fn get_witness_table(
    conformance: *const u8,
    type_metadata: *const Metadata,
    _instantiation_arguments: *const *const u8,
) -> *const usize {
    if conformance.is_null() {
        return std::ptr::null();
    }
    let cache = WITNESS_TABLE_CACHE.get_or_init(|| Mutex::new(HashMap::default()));
    let key = (conformance as usize, type_metadata as usize);
    if let Some(&existing) = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(&key) {
        return existing as *const usize;
    }
    let pattern_address = unsafe { resolve_relative_pointer(conformance as usize + 8) };
    let witness_table = if pattern_address != 0 {
        pattern_address
    } else {
        leak([conformance as usize, type_metadata as usize, 0, 0])
    };
    let mut guard = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard.entry(key).or_insert(witness_table) as *const usize
}

/// The witness table entry of the requirement `associated`, counted from `requirement_base`.
fn witness_slot(witness_table: *const usize, requirement_base: usize, associated: usize) -> *mut usize {
    let index = associated.wrapping_sub(requirement_base) / REQUIREMENT_SIZE;
    unsafe { witness_table.add(index) as *mut usize }
}

extern "C" fn get_associated_type_witness(
    _request: usize,
    witness_table: *const usize,
    _conforming_type: *const Metadata,
    requirement_base: usize,
    associated_type: usize,
) -> MetadataResponse {
    let slot = witness_slot(witness_table, requirement_base, associated_type);
    let witness = unsafe { *slot };
    if witness & UNRESOLVED_WITNESS_BIT == 0 {
        return MetadataResponse::complete(witness as *const Metadata);
    }
    let name = (witness & !UNRESOLVED_WITNESS_BIT) as *const libc::c_char;
    let length = unsafe { CStr::from_ptr(name) }.to_bytes().len();
    let found = resolve_mangled_type_name(name as *const u8, length);
    if found.is_null() {
        crate::log!("STOP: a Swift associated type could not be resolved (no demangler yet)");
        report::finish(1);
    }
    unsafe { *slot = found as usize };
    MetadataResponse::complete(found)
}

extern "C" fn get_associated_conformance_witness(
    witness_table: *const usize,
    conforming_type: *const Metadata,
    associated_type: *const Metadata,
    requirement_base: usize,
    associated_conformance: usize,
) -> *const usize {
    let slot = witness_slot(witness_table, requirement_base, associated_conformance);
    let witness = unsafe { *slot };
    if witness & UNRESOLVED_WITNESS_BIT == 0 {
        return witness as *const usize;
    }
    let mut name = witness & !UNRESOLVED_WITNESS_BIT;
    if unsafe { *(name as *const u8) } == CONFORMANCE_NAME_PREFIX {
        name += 1;
    }
    let kind = unsafe { *(name as *const u8) };
    if kind != WITNESS_ACCESSOR_REFERENCE && kind != WITNESS_ACCESSOR_INDIRECT_REFERENCE {
        crate::log!("STOP: unknown Swift associated conformance record (kind {kind:#x})");
        report::finish(1);
    }
    // The relative pointer after the kind byte is not aligned.
    let offset = unsafe { std::ptr::read_unaligned((name + 1) as *const i32) };
    let accessor = (name + 1).wrapping_add(offset as isize as usize);
    let access: extern "C" fn(*const Metadata, *const Metadata, *const usize) -> *const usize =
        unsafe { std::mem::transmute(accessor) };
    let found = access(associated_type, conforming_type, witness_table);
    unsafe { *slot = found as usize };
    found
}

extern "C" fn register_protocols(begin: *const u8, end: *const u8) {
    if begin.is_null() || end.is_null() || begin >= end {
        return;
    }
    let list = REGISTERED_PROTOCOLS.get_or_init(|| RwLock::new(Vec::new()));
    let mut guard = list.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut cursor = begin as usize;
    let limit = end as usize;
    while cursor + RELATIVE_RECORD_STRIDE <= limit {
        let protocol = unsafe { resolve_indirectable_pointer(cursor) };
        if protocol != 0 {
            guard.push(protocol);
        }
        cursor += RELATIVE_RECORD_STRIDE;
    }
}

extern "C" fn register_protocol_conformances(begin: *const u8, end: *const u8) {
    if begin.is_null() || end.is_null() || begin >= end {
        return;
    }
    let list = REGISTERED_CONFORMANCES.get_or_init(|| RwLock::new(Vec::new()));
    let mut guard = list.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut cursor = begin as usize;
    let limit = end as usize;
    while cursor + RELATIVE_RECORD_STRIDE <= limit {
        let descriptor_address = unsafe { resolve_relative_pointer(cursor) };
        if is_plausible_pointer(descriptor_address) {
            if let Some(entry) = parse_conformance_descriptor(descriptor_address) {
                guard.push(entry);
            }
        }
        cursor += RELATIVE_RECORD_STRIDE;
    }
}

extern "C" fn register_type_metadata_records(begin: *const u8, end: *const u8) {
    if begin.is_null() || end.is_null() || begin >= end {
        return;
    }
    let map = REGISTERED_TYPES.get_or_init(|| RwLock::new(HashMap::default()));
    let mut guard = map.write().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut cursor = begin as usize;
    let limit = end as usize;
    while cursor + RELATIVE_RECORD_STRIDE <= limit {
        // The low bits say whether the record points at the descriptor or at a pointer to it.
        let descriptor = unsafe { resolve_indirectable_pointer(cursor) };
        if is_plausible_pointer(descriptor) {
            let name_address = unsafe { resolve_relative_pointer(descriptor + 8) };
            if is_plausible_pointer(name_address) {
                let name = unsafe { CStr::from_ptr(name_address as *const libc::c_char) }
                    .to_string_lossy()
                    .into_owned();
                if !name.is_empty() {
                    guard.insert(name, descriptor);
                }
            }
        }
        cursor += RELATIVE_RECORD_STRIDE;
    }
}

// ----- Private helpers -----

fn metadata_type_descriptor(type_metadata: *const Metadata) -> usize {
    if type_metadata.is_null() {
        return 0;
    }
    let kind = unsafe { (*type_metadata).kind };
    if kind > MAXIMUM_NON_CLASS_METADATA_KIND {
        unsafe { *((type_metadata as usize + CLASS_DESCRIPTOR_OFFSET) as *const usize) }
    } else if kind == METADATA_KIND_STRUCT || kind == METADATA_KIND_ENUM || kind == METADATA_KIND_OPTIONAL {
        unsafe { *((type_metadata as usize + VALUE_DESCRIPTOR_OFFSET) as *const usize) }
    } else {
        0
    }
}

fn parse_conformance_descriptor(descriptor_address: usize) -> Option<RegisteredConformance> {
    // A protocol from another library is reached through a pointer.
    let protocol_address = unsafe { resolve_indirectable_pointer(descriptor_address) };
    let type_reference_address = unsafe { resolve_relative_pointer(descriptor_address + 4) };
    if protocol_address == 0 || type_reference_address == 0 {
        return None;
    }
    let flags = unsafe { *((descriptor_address + CONFORMANCE_FLAGS_OFFSET) as *const u32) };
    let kind = (flags >> CONFORMANCE_TYPE_REF_SHIFT) & CONFORMANCE_TYPE_REF_MASK;
    let type_key = match kind {
        TYPE_REF_DIRECT_DESCRIPTOR => type_reference_address,
        TYPE_REF_INDIRECT_DESCRIPTOR | TYPE_REF_INDIRECT_OBJC_CLASS => {
            if is_plausible_pointer(type_reference_address) {
                unsafe { *(type_reference_address as *const usize) }
            } else {
                0
            }
        }
        TYPE_REF_DIRECT_OBJC_NAME => {
            if is_plausible_pointer(type_reference_address) {
                let name = unsafe { CStr::from_ptr(type_reference_address as *const libc::c_char) }
                    .to_string_lossy()
                    .into_owned();
                runtime::class_named(&name)
            } else {
                0
            }
        }
        _ => type_reference_address,
    };
    if type_key == 0 {
        return None;
    }
    Some(RegisteredConformance {
        descriptor_address,
        protocol_address,
        type_key,
        type_reference_kind: kind,
    })
}
