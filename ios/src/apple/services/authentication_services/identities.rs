//! Password, passkey and code identities, the requests about them, and the system's identity store.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{described, object, properties}`,
//! `screens::controls` and `services::extras`. No app is a password provider here, so the store is
//! off: it holds nothing and saving to it fails with "store disabled".
//!
//! Main parts, in order: the classes' table, `register`, derived values, and the store's calls.

use super::made;
use crate::apple::core_data::collections;
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple::shared::described::{add_coding, describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

const STORE_ERROR_DOMAIN: &str = "ASCredentialIdentityStoreErrorDomain";
/// `ASCredentialIdentityStoreErrorCodeStoreDisabled`.
const STORE_DISABLED: isize = 1;

const SERVICE: &[&str] = &["identifier", "type"];
const PASSWORD_IDENTITY: &[&str] = &["serviceIdentifier", "user", "recordIdentifier"];
const PASSKEY_IDENTITY: &[&str] = &[
    "relyingPartyIdentifier",
    "userName",
    "credentialID",
    "userHandle",
    "recordIdentifier",
];
const CODE_IDENTITY: &[&str] = &["serviceIdentifier", "label", "recordIdentifier"];
const ABOUT_IDENTITY: &[&str] = &["credentialIdentity"];
const PASSKEY_REQUEST: &[&str] = &[
    "credentialIdentity",
    "clientDataHash",
    "userVerificationPreference",
    "supportedAlgorithms",
];

const IDENTITIES: &[Described] = &[
    Described {
        name: "ASCredentialServiceIdentifier",
        properties: &[("identifier", Kind::Copied), ("type", Kind::Whole(0))],
        of_object: &[("initWithIdentifier:type:", Answer::Fill(SERVICE))],
        ..BARE
    },
    Described {
        name: "ASPasswordCredentialIdentity",
        properties: &[
            ("serviceIdentifier", Kind::Strong),
            ("user", Kind::Copied),
            ("recordIdentifier", Kind::Copied),
            ("rank", Kind::Whole(0)),
        ],
        of_class: &[(
            "identityWithServiceIdentifier:user:recordIdentifier:",
            Answer::Make(PASSWORD_IDENTITY),
        )],
        of_object: &[(
            "initWithServiceIdentifier:user:recordIdentifier:",
            Answer::Fill(PASSWORD_IDENTITY),
        )],
        ..BARE
    },
    Described {
        name: "ASPasskeyCredentialIdentity",
        properties: &[
            ("relyingPartyIdentifier", Kind::Copied),
            ("userName", Kind::Copied),
            ("credentialID", Kind::Copied),
            ("userHandle", Kind::Copied),
            ("recordIdentifier", Kind::Copied),
            ("rank", Kind::Whole(0)),
        ],
        of_class: &[(
            "identityWithRelyingPartyIdentifier:userName:credentialID:userHandle:recordIdentifier:",
            Answer::Make(PASSKEY_IDENTITY),
        )],
        of_object: &[
            (
                "initWithRelyingPartyIdentifier:userName:credentialID:userHandle:recordIdentifier:",
                Answer::Fill(PASSKEY_IDENTITY),
            ),
            ("user", Answer::Same("userName")),
        ],
        ..BARE
    },
    Described {
        name: "ASOneTimeCodeCredentialIdentity",
        properties: &[
            ("serviceIdentifier", Kind::Strong),
            ("label", Kind::Copied),
            ("recordIdentifier", Kind::Copied),
            ("rank", Kind::Whole(0)),
        ],
        of_object: &[
            (
                "initWithServiceIdentifier:label:recordIdentifier:",
                Answer::Fill(CODE_IDENTITY),
            ),
            ("user", Answer::Same("label")),
        ],
        ..BARE
    },
    // `ASCredentialRequestType`: password 0, passkey assertion 1, registration 2, one-time code 3.
    Described {
        name: "ASPasswordCredentialRequest",
        properties: &[("credentialIdentity", Kind::Strong), ("type", Kind::Whole(0))],
        of_class: &[("requestWithCredentialIdentity:", Answer::Make(ABOUT_IDENTITY))],
        of_object: &[("initWithCredentialIdentity:", Answer::Fill(ABOUT_IDENTITY))],
        ..BARE
    },
    Described {
        name: "ASPasskeyCredentialRequest",
        properties: &[
            ("credentialIdentity", Kind::Strong),
            ("clientDataHash", Kind::Copied),
            ("userVerificationPreference", Kind::Text("preferred")),
            ("supportedAlgorithms", Kind::Copied),
            ("excludedCredentials", Kind::Copied),
            ("type", Kind::Whole(1)),
        ],
        of_class: &[(
            "requestWithCredentialIdentity:clientDataHash:userVerificationPreference:supportedAlgorithms:",
            Answer::Make(PASSKEY_REQUEST),
        )],
        of_object: &[(
            "initWithCredentialIdentity:clientDataHash:userVerificationPreference:supportedAlgorithms:",
            Answer::Fill(PASSKEY_REQUEST),
        )],
        ..BARE
    },
    Described {
        name: "ASOneTimeCodeCredentialRequest",
        properties: &[("credentialIdentity", Kind::Strong), ("type", Kind::Whole(3))],
        of_class: &[("requestWithCredentialIdentity:", Answer::Make(ABOUT_IDENTITY))],
        of_object: &[("initWithCredentialIdentity:", Answer::Fill(ABOUT_IDENTITY))],
        ..BARE
    },
    Described {
        name: "ASPasskeyCredentialRequestParameters",
        properties: &[
            ("relyingPartyIdentifier", Kind::Copied),
            ("clientDataHash", Kind::Copied),
            ("userVerificationPreference", Kind::Text("preferred")),
            ("allowedCredentials", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "ASCredentialIdentityStoreState",
        properties: &[
            ("enabled", Kind::Flag(false)),
            ("supportsIncrementalUpdates", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "ASCredentialIdentityStore",
        of_class: &[("sharedStore", Answer::Shared)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(IDENTITIES);
    for described in &IDENTITIES[..8] {
        add_coding(described.name);
    }
    methods(
        runtime::class_named("ASPasskeyCredentialIdentity"),
        &[("serviceIdentifier", passkey_service as usize)],
    );
    methods(
        runtime::class_named("ASCredentialIdentityStore"),
        &[
            ("getCredentialIdentityStoreStateWithCompletion:", state as usize),
            ("saveCredentialIdentities:completion:", change as usize),
            ("saveCredentialIdentityEntries:completion:", change as usize),
            ("removeCredentialIdentities:completion:", change as usize),
            ("removeCredentialIdentityEntries:completion:", change as usize),
            ("replaceCredentialIdentitiesWithIdentities:completion:", change as usize),
            ("replaceCredentialIdentityEntries:completion:", change as usize),
            ("removeAllCredentialIdentitiesWithCompletion:", remove_all as usize),
            (
                "getCredentialIdentitiesForService:credentialIdentityTypes:completionHandler:",
                identities as usize,
            ),
        ],
    );
}

/// A passkey belongs to a website, so its service is the relying party's domain.
extern "C" fn passkey_service(this: Id, _: Sel) -> Id {
    let party = runtime::send(this, "relyingPartyIdentifier", &[]) as Id;
    made("ASCredentialServiceIdentifier", &[("identifier", party)])
}

extern "C" fn state(_this: Id, _: Sel, completion: usize) {
    let state = runtime::alloc_instance(runtime::class_named("ASCredentialIdentityStoreState"));
    call_block_later_releasing(completion, [state as usize, 0, 0], vec![state]);
}

/// Answers a change with `(BOOL success, NSError *)`.
fn refuse(completion: usize) {
    let error = extras::error(STORE_ERROR_DOMAIN, STORE_DISABLED, "The identity store is turned off.");
    call_block_later_releasing(completion, [0, error, 0], vec![error]);
}

extern "C" fn change(_this: Id, _: Sel, _identities: Id, completion: usize) {
    refuse(completion);
}

extern "C" fn remove_all(_this: Id, _: Sel, completion: usize) {
    refuse(completion);
}

extern "C" fn identities(_this: Id, _: Sel, _service: Id, _types: usize, completion: usize) {
    let none = collections::array_from(&[]);
    call_block_later_releasing(completion, [none as usize, 0, 0], vec![none]);
}
