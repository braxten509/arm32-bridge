//! Sign-in providers and the requests they make, for Apple accounts, passwords and passkeys.
//!
//! Used by `super::register`. Uses `crate::apple::shared::{described, object, properties}` and `super`'s
//! helpers. Requests only carry what the game put into them; `super::controller` answers them.
//!
//! Main parts, in order: the classes' tables, `register`, and what each provider makes.

use super::{made, start_empty};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::{add_coding, describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::symbols::Registry;

const REQUESTS: &[Described] = &[
    Described {
        name: "ASAuthorizationRequest",
        properties: &[("provider", Kind::Strong)],
        ..BARE
    },
    Described {
        name: "ASAuthorizationOpenIDRequest",
        parent: "ASAuthorizationRequest",
        properties: &[
            ("requestedScopes", Kind::Copied),
            ("state", Kind::Copied),
            ("nonce", Kind::Copied),
            ("requestedOperation", Kind::Text("implicit")),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationAppleIDRequest",
        parent: "ASAuthorizationOpenIDRequest",
        properties: &[("user", Kind::Copied)],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPasswordRequest",
        parent: "ASAuthorizationRequest",
        ..BARE
    },
    Described {
        name: "ASAuthorizationSingleSignOnRequest",
        parent: "ASAuthorizationOpenIDRequest",
        properties: &[
            ("authorizationOptions", Kind::Copied),
            ("userInterfaceEnabled", Kind::Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest",
        parent: "ASAuthorizationRequest",
        properties: &[
            ("relyingPartyIdentifier", Kind::Copied),
            ("challenge", Kind::Copied),
            ("name", Kind::Copied),
            ("userID", Kind::Copied),
            ("displayName", Kind::Copied),
            ("userVerificationPreference", Kind::Text("preferred")),
            ("attestationPreference", Kind::Text("none")),
            ("excludedCredentials", Kind::Copied),
            ("requestStyle", Kind::Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPlatformPublicKeyCredentialAssertionRequest",
        parent: "ASAuthorizationRequest",
        properties: &[
            ("relyingPartyIdentifier", Kind::Copied),
            ("challenge", Kind::Copied),
            ("userVerificationPreference", Kind::Text("preferred")),
            ("allowedCredentials", Kind::Copied),
            ("shouldShowHybridTransport", Kind::Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationSecurityKeyPublicKeyCredentialRegistrationRequest",
        parent: "ASAuthorizationRequest",
        properties: &[
            ("relyingPartyIdentifier", Kind::Copied),
            ("challenge", Kind::Copied),
            ("displayName", Kind::Copied),
            ("name", Kind::Copied),
            ("userID", Kind::Copied),
            ("userVerificationPreference", Kind::Text("preferred")),
            ("attestationPreference", Kind::Text("none")),
            ("credentialParameters", Kind::Copied),
            ("residentKeyPreference", Kind::Text("discouraged")),
            ("excludedCredentials", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationSecurityKeyPublicKeyCredentialAssertionRequest",
        parent: "ASAuthorizationRequest",
        properties: &[
            ("relyingPartyIdentifier", Kind::Copied),
            ("challenge", Kind::Copied),
            ("userVerificationPreference", Kind::Text("preferred")),
            ("allowedCredentials", Kind::Copied),
            ("appID", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPlatformPublicKeyCredentialDescriptor",
        properties: &[("credentialID", Kind::Copied)],
        of_object: &[("initWithCredentialID:", Answer::Fill(&["credentialID"]))],
        ..BARE
    },
    Described {
        name: "ASAuthorizationSecurityKeyPublicKeyCredentialDescriptor",
        properties: &[("credentialID", Kind::Copied), ("transports", Kind::Copied)],
        of_object: &[(
            "initWithCredentialID:transports:",
            Answer::Fill(&["credentialID", "transports"]),
        )],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPublicKeyCredentialParameters",
        properties: &[("algorithm", Kind::Whole(-7))],
        of_object: &[("initWithAlgorithm:", Answer::Fill(&["algorithm"]))],
        ..BARE
    },
];

const PROVIDERS: &[Described] = &[
    Described {
        name: "ASAuthorizationAppleIDProvider",
        ..BARE
    },
    Described {
        name: "ASAuthorizationPasswordProvider",
        ..BARE
    },
    Described {
        name: "ASAuthorizationSingleSignOnProvider",
        properties: &[("url", Kind::Copied)],
        of_object: &[("canPerformAuthorization", Answer::Whole(0))],
        ..BARE
    },
    Described {
        name: "ASAuthorizationPlatformPublicKeyCredentialProvider",
        properties: &[("relyingPartyIdentifier", Kind::Copied)],
        of_object: &[(
            "initWithRelyingPartyIdentifier:",
            Answer::Fill(&["relyingPartyIdentifier"]),
        )],
        ..BARE
    },
    Described {
        name: "ASAuthorizationSecurityKeyPublicKeyCredentialProvider",
        properties: &[("relyingPartyIdentifier", Kind::Copied)],
        of_object: &[(
            "initWithRelyingPartyIdentifier:",
            Answer::Fill(&["relyingPartyIdentifier"]),
        )],
        ..BARE
    },
];

/// The transports a security key can be reached by: `usb`, `nfc` and `ble`.
extern "C" fn all_supported_transports() -> Id {
    let texts: Vec<Id> = ["usb", "nfc", "ble"].iter().map(|text| string::make(text)).collect();
    let list = collections::array_from(&texts);
    for text in texts {
        counted::release(text);
    }
    counted::autorelease(list)
}

pub(super) fn register(registry: &mut Registry) {
    describe(REQUESTS);
    describe(PROVIDERS);
    add_coding("ASAuthorizationRequest");
    add_coding("ASAuthorizationPlatformPublicKeyCredentialDescriptor");
    add_coding("ASAuthorizationSecurityKeyPublicKeyCredentialDescriptor");
    add_coding("ASAuthorizationPublicKeyCredentialParameters");
    registry.function(
        "ASAuthorizationAllSupportedPublicKeyCredentialDescriptorTransports",
        all_supported_transports as usize,
    );
    methods(
        runtime::class_named("ASAuthorizationAppleIDProvider"),
        &[
            ("createRequest", apple_id_request as usize),
            ("getCredentialStateForUserID:completion:", credential_state as usize),
        ],
    );
    methods(
        runtime::class_named("ASAuthorizationPasswordProvider"),
        &[("createRequest", password_request as usize)],
    );
    let single_sign_on = runtime::class_named("ASAuthorizationSingleSignOnProvider");
    methods(single_sign_on, &[("createRequest", single_sign_on_request as usize)]);
    class_methods(
        single_sign_on,
        &[("authorizationProviderWithIdentityProviderURL:", for_url as usize)],
    );
    methods(
        runtime::class_named("ASAuthorizationPlatformPublicKeyCredentialProvider"),
        &[
            (
                "createCredentialRegistrationRequestWithChallenge:name:userID:",
                platform_registration as usize,
            ),
            (
                "createCredentialRegistrationRequestWithChallenge:name:userID:requestStyle:",
                platform_registration_styled as usize,
            ),
            (
                "createCredentialAssertionRequestWithChallenge:",
                platform_assertion as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("ASAuthorizationSecurityKeyPublicKeyCredentialProvider"),
        &[
            (
                "createCredentialRegistrationRequestWithChallenge:displayName:name:userID:",
                key_registration as usize,
            ),
            ("createCredentialAssertionRequestWithChallenge:", key_assertion as usize),
        ],
    );
}

/// A request of a class from a provider, with these values.
fn request(provider: Id, class: &str, values: &[(&'static str, Id)]) -> Id {
    let request = made(class, values);
    property_set_object(request, "provider", provider);
    request
}

extern "C" fn apple_id_request(this: Id, _: Sel) -> Id {
    request(this, "ASAuthorizationAppleIDRequest", &[])
}

/// No Apple account is signed in, so no user is known: the state is "not found".
extern "C" fn credential_state(_this: Id, _: Sel, _user: Id, completion: usize) {
    const NOT_FOUND: usize = 2;
    crate::apple::screens::controls::call_block_later(completion, [NOT_FOUND, 0, 0]);
}

extern "C" fn password_request(this: Id, _: Sel) -> Id {
    request(this, "ASAuthorizationPasswordRequest", &[])
}

extern "C" fn for_url(_this: Id, _: Sel, url: Id) -> Id {
    made("ASAuthorizationSingleSignOnProvider", &[("url", url)])
}

extern "C" fn single_sign_on_request(this: Id, _: Sel) -> Id {
    let request = request(this, "ASAuthorizationSingleSignOnRequest", &[]);
    start_empty(request, "authorizationOptions");
    request
}

/// The relying party of a passkey provider, which every request of it repeats.
fn party(provider: Id) -> Id {
    runtime::send(provider, "relyingPartyIdentifier", &[]) as Id
}

extern "C" fn platform_registration(this: Id, _: Sel, challenge: Id, name: Id, user: Id) -> Id {
    let request = request(
        this,
        "ASAuthorizationPlatformPublicKeyCredentialRegistrationRequest",
        &[
            ("relyingPartyIdentifier", party(this)),
            ("challenge", challenge),
            ("name", name),
            ("userID", user),
        ],
    );
    start_empty(request, "excludedCredentials");
    request
}

extern "C" fn platform_registration_styled(
    this: Id,
    selector: Sel,
    challenge: Id,
    name: Id,
    user: Id,
    style: usize,
) -> Id {
    let request = platform_registration(this, selector, challenge, name, user);
    property_set(request, "requestStyle", style as u64);
    request
}

extern "C" fn platform_assertion(this: Id, _: Sel, challenge: Id) -> Id {
    let request = request(
        this,
        "ASAuthorizationPlatformPublicKeyCredentialAssertionRequest",
        &[("relyingPartyIdentifier", party(this)), ("challenge", challenge)],
    );
    start_empty(request, "allowedCredentials");
    request
}

extern "C" fn key_registration(this: Id, _: Sel, challenge: Id, display: Id, name: Id, user: Id) -> Id {
    let request = request(
        this,
        "ASAuthorizationSecurityKeyPublicKeyCredentialRegistrationRequest",
        &[
            ("relyingPartyIdentifier", party(this)),
            ("challenge", challenge),
            ("displayName", display),
            ("name", name),
            ("userID", user),
        ],
    );
    start_empty(request, "credentialParameters");
    start_empty(request, "excludedCredentials");
    request
}

extern "C" fn key_assertion(this: Id, _: Sel, challenge: Id) -> Id {
    let request = request(
        this,
        "ASAuthorizationSecurityKeyPublicKeyCredentialAssertionRequest",
        &[("relyingPartyIdentifier", party(this)), ("challenge", challenge)],
    );
    start_empty(request, "allowedCredentials");
    request
}
