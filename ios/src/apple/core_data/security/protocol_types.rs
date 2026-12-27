//! Reference-counted `sec_trust_t`, `sec_identity_t`, and `sec_certificate_t` ARC-style wrappers.
//!
//! Used by `super::register`, `super::protocol_options`, `super::protocol_metadata`, and
//! `crate::apple::services::network` to bridge CoreFoundation `SecTrustRef`, `SecIdentityRef`,
//! and `SecCertificateRef` objects into Apple's `sec_*` C API family.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::shared::{counted, object,
//! type_ids}`, `crate::apple_objects::runtime`, `crate::apple_system::mach::BlockHeader`,
//! `crate::apple_system::secure_channel::LocalIdentity`, `crate::loader::symbols`, and
//! `super::{key_management, pkcs12, trust}`.
//!
//! Main parts, in order: object tables and `SecIdentityWrapper`, `register`, Rust bridge
//! constructors and extractors, and all `sec_retain`/`sec_release`/`sec_trust_*`/`sec_identity_*`/
//! `sec_certificate_*` C entry points.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::collections;
use crate::apple::shared::{counted, object, type_ids};
use crate::apple_objects::runtime::{self, Class, Id};
use crate::apple_system::mach::BlockHeader;
use crate::apple_system::secure_channel::LocalIdentity;
use crate::loader::symbols::Registry;

use super::{key_management, pkcs12, trust};

const WRAPPER_INSTANCE_SIZE: usize = 8;

struct IdentityWrapper {
    identity: Id,
    certificates: Vec<Id>,
}

static SEC_TRUST_CLASS: OnceLock<Class> = OnceLock::new();
static SEC_IDENTITY_CLASS: OnceLock<Class> = OnceLock::new();
static SEC_CERTIFICATE_CLASS: OnceLock<Class> = OnceLock::new();

fn trust_wrappers() -> &'static Mutex<HashMap<Id, Id>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Id>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn identity_wrappers() -> &'static Mutex<HashMap<Id, IdentityWrapper>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, IdentityWrapper>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn certificate_wrappers() -> &'static Mutex<HashMap<Id, Id>> {
    static TABLE: OnceLock<Mutex<HashMap<Id, Id>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Registers `sec_retain`, `sec_release`, `sec_trust_*`, `sec_identity_*`, and `sec_certificate_*`.
pub(super) fn register(registry: &mut Registry) {
    let trust_class = define_sec_class("OS_sec_trust");
    let identity_class = define_sec_class("OS_sec_identity");
    let certificate_class = define_sec_class("OS_sec_certificate");
    let _ = SEC_TRUST_CLASS.set(trust_class);
    let _ = SEC_IDENTITY_CLASS.set(identity_class);
    let _ = SEC_CERTIFICATE_CLASS.set(certificate_class);

    registry.function("sec_retain", sec_retain as usize);
    registry.function("sec_release", sec_release as usize);

    registry.function("sec_trust_create", sec_trust_create as usize);
    registry.function("sec_trust_copy_ref", sec_trust_copy_ref as usize);

    registry.function("sec_identity_create", sec_identity_create as usize);
    registry.function(
        "sec_identity_create_with_certificates",
        sec_identity_create_with_certificates as usize,
    );
    registry.function("sec_identity_copy_ref", sec_identity_copy_ref as usize);
    registry.function(
        "sec_identity_copy_certificates_ref",
        sec_identity_copy_certificates_ref as usize,
    );
    registry.function(
        "sec_identity_access_certificates",
        sec_identity_access_certificates as usize,
    );

    registry.function("sec_certificate_create", sec_certificate_create as usize);
    registry.function("sec_certificate_copy_ref", sec_certificate_copy_ref as usize);
}

/// Allocates a `+1` retained `sec_trust_t` wrapping `trust_ref`.
pub fn wrap_sec_trust(trust_ref: Id) -> Id {
    sec_trust_create(trust_ref)
}

/// Allocates a `+1` retained `sec_certificate_t` wrapping `certificate_ref`.
pub fn wrap_sec_certificate(certificate_ref: Id) -> Id {
    sec_certificate_create(certificate_ref)
}

/// Extracts a `LocalIdentity` from a `sec_identity_t` wrapper for `SecureChannel`.
pub fn local_identity_from_sec_wrapper(sec_identity: Id) -> Option<LocalIdentity> {
    let (identity_ref, extra_certs) = {
        let table = identity_wrappers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let wrapper = table.get(&sec_identity)?;
        let retained_identity = counted::retain(wrapper.identity);
        let retained_certs: Vec<Id> = wrapper.certificates.iter().map(|&item| counted::retain(item)).collect();
        (retained_identity, retained_certs)
    };
    let result = key_management::local_identity_from_sec_identity(identity_ref, &extra_certs);
    counted::release(identity_ref);
    for certificate in extra_certs {
        counted::release(certificate);
    }
    result
}

/// Reports whether two `sec_identity_t` wrappers reference the same identity handle.
pub fn sec_identities_equal(first: Id, second: Id) -> bool {
    if first == second {
        return true;
    }
    if first == 0 || second == 0 {
        return false;
    }
    let table = identity_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match (table.get(&first), table.get(&second)) {
        (Some(left), Some(right)) => left.identity == right.identity && left.certificates == right.certificates,
        _ => false,
    }
}

pub(super) fn define_sec_class(name: &str) -> Class {
    let class = object::define_class(name, "NSObject", WRAPPER_INSTANCE_SIZE);
    type_ids::bind_counted_class(class);
    class
}

extern "C" fn sec_retain(object_id: Id) -> Id {
    if object_id != 0 {
        counted::retain(object_id)
    } else {
        0
    }
}

extern "C" fn sec_release(object_id: Id) {
    if object_id != 0 {
        counted::release(object_id);
    }
}

extern "C" fn sec_trust_create(trust_ref: Id) -> Id {
    if trust_ref == 0 {
        return 0;
    }
    let Some(&class) = SEC_TRUST_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    counted::retain(trust_ref);
    trust_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, trust_ref);
    counted::track(object_id, clean_up_trust_wrapper);
    object_id
}

extern "C" fn sec_trust_copy_ref(sec_trust: Id) -> Id {
    let inner = trust_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&sec_trust)
        .copied()
        .unwrap_or(0);
    if inner != 0 {
        counted::retain(inner);
    }
    inner
}

extern "C" fn sec_identity_create(identity_ref: Id) -> Id {
    sec_identity_create_with_certificates(identity_ref, 0)
}

extern "C" fn sec_identity_create_with_certificates(identity_ref: Id, certificates_array: Id) -> Id {
    if identity_ref == 0 || !pkcs12::is_identity(identity_ref) {
        return 0;
    }
    let Some(&class) = SEC_IDENTITY_CLASS.get() else {
        return 0;
    };
    let mut certificates = Vec::new();
    if certificates_array != 0 && collections::is_array(certificates_array) {
        for item in collections::array_items(certificates_array) {
            if trust::certificate_of(item).is_some() {
                counted::retain(item);
                certificates.push(item);
            }
        }
    }
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        for item in certificates {
            counted::release(item);
        }
        return 0;
    }
    counted::retain(identity_ref);
    identity_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(
            object_id,
            IdentityWrapper {
                identity: identity_ref,
                certificates,
            },
        );
    counted::track(object_id, clean_up_identity_wrapper);
    object_id
}

extern "C" fn sec_identity_copy_ref(sec_identity: Id) -> Id {
    let inner = identity_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&sec_identity)
        .map_or(0, |wrapper| wrapper.identity);
    if inner != 0 {
        counted::retain(inner);
    }
    inner
}

extern "C" fn sec_identity_copy_certificates_ref(sec_identity: Id) -> Id {
    let certificates = {
        let table = identity_wrappers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(wrapper) = table.get(&sec_identity) else {
            return 0;
        };
        if wrapper.certificates.is_empty() {
            return 0;
        }
        wrapper.certificates.clone()
    };
    collections::array_from(&certificates)
}

extern "C" fn sec_identity_access_certificates(sec_identity: Id, handler: usize) -> bool {
    if sec_identity == 0 || handler == 0 {
        return false;
    }
    let snapshot: Vec<Id> = {
        let table = identity_wrappers()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(wrapper) = table.get(&sec_identity) else {
            return false;
        };
        if wrapper.certificates.is_empty() {
            return false;
        }
        wrapper
            .certificates
            .iter()
            .map(|&certificate| counted::retain(certificate))
            .collect()
    };
    let invoke: extern "C" fn(usize, Id) = unsafe { std::mem::transmute((*(handler as *const BlockHeader)).invoke) };
    for certificate_ref in snapshot {
        let wrapped = sec_certificate_create(certificate_ref);
        counted::release(certificate_ref);
        if wrapped != 0 {
            invoke(handler, wrapped);
            counted::release(wrapped);
        }
    }
    true
}

extern "C" fn sec_certificate_create(certificate_ref: Id) -> Id {
    if certificate_ref == 0 || trust::certificate_of(certificate_ref).is_none() {
        return 0;
    }
    let Some(&class) = SEC_CERTIFICATE_CLASS.get() else {
        return 0;
    };
    let object_id = runtime::alloc_instance(class);
    if object_id == 0 {
        return 0;
    }
    counted::retain(certificate_ref);
    certificate_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(object_id, certificate_ref);
    counted::track(object_id, clean_up_certificate_wrapper);
    object_id
}

extern "C" fn sec_certificate_copy_ref(sec_certificate: Id) -> Id {
    let inner = certificate_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&sec_certificate)
        .copied()
        .unwrap_or(0);
    if inner != 0 {
        counted::retain(inner);
    }
    inner
}

fn clean_up_trust_wrapper(object_id: Id) {
    if let Some(inner) = trust_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id)
    {
        if inner != 0 {
            counted::release(inner);
        }
    }
    runtime::object_finished(object_id);
}

fn clean_up_identity_wrapper(object_id: Id) {
    if let Some(wrapper) = identity_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id)
    {
        if wrapper.identity != 0 {
            counted::release(wrapper.identity);
        }
        for certificate in wrapper.certificates {
            if certificate != 0 {
                counted::release(certificate);
            }
        }
    }
    runtime::object_finished(object_id);
}

fn clean_up_certificate_wrapper(object_id: Id) {
    if let Some(inner) = certificate_wrappers()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&object_id)
    {
        if inner != 0 {
            counted::release(inner);
        }
    }
    runtime::object_finished(object_id);
}
