//! What a sign-in hands back: authorizations and the credentials inside them.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{described, object}` and `super`'s helpers.
//! No sign-in succeeds on this phone, so the system makes none of these; games and password parts may
//! still make, keep, copy and archive them.
//!
//! Main parts, in order: the classes' table and `register`.

use crate::apple::shared::described::{add_coding, describe, Answer, Described, Kind, BARE};

const PASSWORD: &[&str] = &["user", "password"];
const CODE: &[&str] = &["code"];
const ASSERTION: &[&str] = &[
    "userHandle",
    "relyingParty",
    "signature",
    "clientDataHash",
    "authenticatorData",
    "credentialID",
];
const REGISTRATION: &[&str] = &["relyingParty", "clientDataHash", "credentialID", "attestationObject"];

const CREDENTIALS: &[Described] = &[
    Described {
        name: "ASAuthorization",
        properties: &[("provider", Kind::Strong), ("credential", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "ASAuthorizationAppleIDCredential",
        properties: &[
            ("user", Kind::Copied),
            ("state", Kind::Copied),
            ("authorizedScopes", Kind::Copied),
            ("authorizationCode", Kind::Copied),
            ("identityToken", Kind::Copied),
            ("email", Kind::Copied),
            ("fullName", Kind::Copied),
            ("realUserStatus", Kind::Whole(0)),
            ("userAgeRange", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationSingleSignOnCredential",
        properties: &[
            ("state", Kind::Copied),
            ("accessToken", Kind::Copied),
            ("identityToken", Kind::Copied),
            ("authorizedScopes", Kind::Copied),
            ("authenticatedResponse", Kind::Strong),
        ],
        ..BARE
    },
    Described {
        name: "ASPasswordCredential",
        properties: &[("user", Kind::Copied), ("password", Kind::Copied)],
        of_class: &[("credentialWithUser:password:", Answer::Make(PASSWORD))],
        of_object: &[("initWithUser:password:", Answer::Fill(PASSWORD))],
        ..BARE
    },
    Described {
        name: "ASOneTimeCodeCredential",
        properties: &[("code", Kind::Copied)],
        of_class: &[("credentialWithCode:", Answer::Make(CODE))],
        of_object: &[("initWithCode:", Answer::Fill(CODE))],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPlatformPublicKeyCredentialRegistration",
        properties: &[
            ("credentialID", Kind::Copied),
            ("rawClientDataJSON", Kind::Copied),
            ("rawAttestationObject", Kind::Copied),
            ("attachment", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPlatformPublicKeyCredentialAssertion",
        properties: &[
            ("credentialID", Kind::Copied),
            ("rawClientDataJSON", Kind::Copied),
            ("rawAuthenticatorData", Kind::Copied),
            ("userID", Kind::Copied),
            ("signature", Kind::Copied),
            ("attachment", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationSecurityKeyPublicKeyCredentialRegistration",
        properties: &[
            ("credentialID", Kind::Copied),
            ("rawClientDataJSON", Kind::Copied),
            ("rawAttestationObject", Kind::Copied),
            ("transports", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationSecurityKeyPublicKeyCredentialAssertion",
        properties: &[
            ("credentialID", Kind::Copied),
            ("rawClientDataJSON", Kind::Copied),
            ("rawAuthenticatorData", Kind::Copied),
            ("userID", Kind::Copied),
            ("signature", Kind::Copied),
            ("appID", Kind::Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "ASPasskeyAssertionCredential",
        properties: &[
            ("userHandle", Kind::Copied),
            ("relyingParty", Kind::Copied),
            ("signature", Kind::Copied),
            ("clientDataHash", Kind::Copied),
            ("authenticatorData", Kind::Copied),
            ("credentialID", Kind::Copied),
        ],
        of_class: &[(
            "credentialWithUserHandle:relyingParty:signature:clientDataHash:authenticatorData:credentialID:",
            Answer::Make(ASSERTION),
        )],
        of_object: &[(
            "initWithUserHandle:relyingParty:signature:clientDataHash:authenticatorData:credentialID:",
            Answer::Fill(ASSERTION),
        )],
        ..BARE
    },
    Described {
        name: "ASPasskeyRegistrationCredential",
        properties: &[
            ("relyingParty", Kind::Copied),
            ("clientDataHash", Kind::Copied),
            ("credentialID", Kind::Copied),
            ("attestationObject", Kind::Copied),
        ],
        of_class: &[(
            "credentialWithRelyingParty:clientDataHash:credentialID:attestationObject:",
            Answer::Make(REGISTRATION),
        )],
        of_object: &[(
            "initWithRelyingParty:clientDataHash:credentialID:attestationObject:",
            Answer::Fill(REGISTRATION),
        )],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CREDENTIALS);
    for described in &CREDENTIALS[1..] {
        add_coding(described.name);
    }
}
