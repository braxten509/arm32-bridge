//! `NSURLCredential`: a name and password, a trusted server, or a certificate to sign in with.
//!
//! Used by `super::small_classes`. Uses `crate::apple::shared::{object, properties}`,
//! `crate::apple::core_data::collections` and `crate::apple_objects::runtime`.
//!
//! An object is { isa, user, password, persistence, trust }.
//!
//! Main parts, in order: constants, `register`, filling one in, and its methods.

use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PAYLOAD_OFFSET: usize = 8;
const CREDENTIAL_FIELD_COUNT: usize = 4;
const CREDENTIAL_SESSION_PERSISTENCE: usize = 1;
/// Under what a credential keeps a certificate it was made from.
const IDENTITY: &str = "credentialIdentity";
const CERTIFICATES: &str = "credentialCertificates";

pub(super) fn register() {
    let credential_class = define_class("NSURLCredential", "NSObject", 40);
    class_methods(
        credential_class,
        &[
            (
                "credentialWithUser:password:persistence:",
                credential_with_user as usize,
            ),
            ("credentialForTrust:", credential_for_trust as usize),
            (
                "credentialWithIdentity:certificates:persistence:",
                credential_with_identity as usize,
            ),
        ],
    );
    methods(
        credential_class,
        &[
            ("initWithUser:password:persistence:", credential_init_user as usize),
            ("initWithTrust:", credential_init_trust as usize),
            (
                "initWithIdentity:certificates:persistence:",
                credential_init_identity as usize,
            ),
            ("user", credential_user as usize),
            ("password", credential_password as usize),
            ("hasPassword", credential_has_password as usize),
            ("persistence", credential_persistence as usize),
            ("certificates", credential_certificates as usize),
            ("identity", credential_identity as usize),
        ],
    );
}

fn credential(class: Class, user: Id, password: Id, persistence: usize, trust: usize) -> Id {
    let object = runtime::alloc_instance(class);
    credential_fill(object, user, password, persistence, trust);
    object
}

fn credential_fill(object: Id, user: Id, password: Id, persistence: usize, trust: usize) {
    let copy = |value: Id| {
        if value == 0 {
            0
        } else {
            runtime::send(value, "copy", &[])
        }
    };
    unsafe {
        let fields = (object + PAYLOAD_OFFSET) as *mut [usize; CREDENTIAL_FIELD_COUNT];
        *fields = [copy(user), copy(password), persistence, trust];
    }
}

fn field(object: Id, index: usize) -> usize {
    unsafe { (*((object + PAYLOAD_OFFSET) as *const [usize; CREDENTIAL_FIELD_COUNT]))[index] }
}

extern "C" fn credential_with_user(class: Class, _: Sel, user: Id, password: Id, persistence: usize) -> Id {
    credential(class, user, password, persistence, 0)
}

extern "C" fn credential_init_user(this: Id, _: Sel, user: Id, password: Id, persistence: usize) -> Id {
    credential_fill(this, user, password, persistence, 0);
    this
}

/// A server-trust credential: kept with the trust it was made from
/// (persistence "for session", as Apple sets it).
extern "C" fn credential_for_trust(class: Class, _: Sel, trust: usize) -> Id {
    credential(class, 0, 0, CREDENTIAL_SESSION_PERSISTENCE, trust)
}

extern "C" fn credential_init_trust(this: Id, _: Sel, trust: usize) -> Id {
    credential_fill(this, 0, 0, CREDENTIAL_SESSION_PERSISTENCE, trust);
    this
}

/// The web here signs in with no certificate of the game's own, but a game can read back what it gave.
extern "C" fn credential_with_identity(
    class: Class,
    selector: Sel,
    identity: Id,
    certificates: Id,
    persistence: usize,
) -> Id {
    credential_init_identity(
        runtime::alloc_instance(class),
        selector,
        identity,
        certificates,
        persistence,
    )
}

extern "C" fn credential_init_identity(this: Id, _: Sel, identity: Id, certificates: Id, persistence: usize) -> Id {
    credential_fill(this, 0, 0, persistence, 0);
    property_set_object(this, IDENTITY, identity);
    property_set_object(this, CERTIFICATES, certificates);
    this
}

extern "C" fn credential_user(this: Id, _: Sel) -> Id {
    field(this, 0)
}

extern "C" fn credential_password(this: Id, _: Sel) -> Id {
    field(this, 1)
}

extern "C" fn credential_has_password(this: Id, _: Sel) -> bool {
    field(this, 1) != 0
}

extern "C" fn credential_persistence(this: Id, _: Sel) -> usize {
    field(this, 2)
}

extern "C" fn credential_certificates(this: Id, _: Sel) -> Id {
    match property_get(this, CERTIFICATES) {
        Some(kept) if kept != 0 => kept as Id,
        _ => collections::array_autoreleased(&[]),
    }
}

extern "C" fn credential_identity(this: Id, _: Sel) -> usize {
    property_get(this, IDENTITY).unwrap_or(0) as usize
}
