//! The classes of password provider extensions, account upgrades and the passwords settings.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls` and `services::extras`.
//! The system runs no extension here: these objects work when a game or app makes them itself.
//!
//! Main parts, in order: the classes' tables, `register`, the request-ending calls, settings and
//! account upgrades.

use crate::apple::core_data::collections;
use crate::apple::screens::controls::{call_block_later, call_block_later_releasing, later, tell};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const EXTENSION_ERROR_DOMAIN: &str = "ASExtensionErrorDomain";
/// `ASExtensionErrorCodeFailed`.
const EXTENSION_FAILED: isize = 0;

/// What an extension's screen is asked to prepare; apps override these, and by default nothing shows.
const PROVIDER_SCREEN: &[(&str, Answer)] = &[
    ("prepareCredentialListForServiceIdentifiers:", Answer::Nothing),
    (
        "prepareCredentialListForServiceIdentifiers:requestParameters:",
        Answer::Nothing,
    ),
    (
        "prepareOneTimeCodeCredentialListForServiceIdentifiers:",
        Answer::Nothing,
    ),
    ("provideCredentialWithoutUserInteractionForIdentity:", Answer::Nothing),
    ("provideCredentialWithoutUserInteractionForRequest:", Answer::Nothing),
    ("prepareInterfaceToProvideCredentialForIdentity:", Answer::Nothing),
    ("prepareInterfaceToProvideCredentialForRequest:", Answer::Nothing),
    ("prepareInterfaceForExtensionConfiguration", Answer::Nothing),
    ("prepareInterfaceForPasskeyRegistration:", Answer::Nothing),
    ("prepareInterfaceForUserChoosingTextToInsert", Answer::Nothing),
    (
        "performPasskeyRegistrationWithoutUserInteractionIfPossible:",
        Answer::Nothing,
    ),
];

const CONTEXT: &[Described] = &[Described {
    name: "NSExtensionContext",
    properties: &[("inputItems", Kind::Copied)],
    ..BARE
}];

const UPGRADE: &[&str] = &["user", "serviceIdentifier", "userInfo"];

const CLASSES: &[Described] = &[
    Described {
        name: "ASCredentialProviderViewController",
        parent: "UIViewController",
        of_object: PROVIDER_SCREEN,
        ..BARE
    },
    Described {
        name: "ASCredentialProviderExtensionContext",
        parent: "NSExtensionContext",
        ..BARE
    },
    Described {
        name: "ASSettingsHelper",
        ..BARE
    },
    Described {
        name: "ASAccountAuthenticationModificationRequest",
        properties: &[
            ("user", Kind::Copied),
            ("serviceIdentifier", Kind::Strong),
            ("userInfo", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "ASAccountAuthenticationModificationReplacePasswordWithSignInWithAppleRequest",
        parent: "ASAccountAuthenticationModificationRequest",
        of_object: &[("initWithUser:serviceIdentifier:userInfo:", Answer::Fill(UPGRADE))],
        ..BARE
    },
    Described {
        name: "ASAccountAuthenticationModificationUpgradePasswordToStrongPasswordRequest",
        parent: "ASAccountAuthenticationModificationRequest",
        of_object: &[("initWithUser:serviceIdentifier:userInfo:", Answer::Fill(UPGRADE))],
        ..BARE
    },
    Described {
        name: "ASAccountAuthenticationModificationController",
        properties: &[("delegate", Kind::Weak)],
        ..BARE
    },
    Described {
        name: "ASAccountAuthenticationModificationViewController",
        parent: "UIViewController",
        of_object: &[
            (
                "changePasswordWithoutUserInteractionForServiceIdentifier:existingCredential:newPassword:userInfo:",
                Answer::Nothing,
            ),
            (
                "prepareInterfaceToChangePasswordForServiceIdentifier:existingCredential:newPassword:userInfo:",
                Answer::Nothing,
            ),
            (
                "convertAccountToSignInWithAppleWithoutUserInteractionForServiceIdentifier:existingCredential:userInfo:",
                Answer::Nothing,
            ),
            (
                "prepareInterfaceToConvertAccountToSignInWithAppleForServiceIdentifier:existingCredential:userInfo:",
                Answer::Nothing,
            ),
            ("cancelRequest", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "ASAccountAuthenticationModificationExtensionContext",
        parent: "NSExtensionContext",
        ..BARE
    },
];

extern "C" fn input_items(this: Id, _: Sel) -> Id {
    match property_get(this, "inputItems") {
        Some(items) if items != 0 => items as Id,
        _ => collections::array_autoreleased(&[]),
    }
}

pub(super) fn register() {
    if runtime::class_named("NSExtensionContext") == 0 {
        describe(CONTEXT);
        methods(
            runtime::class_named("NSExtensionContext"),
            &[
                ("completeRequestReturningItems:completionHandler:", finish as usize),
                ("cancelRequestWithError:", cancel as usize),
                ("openURL:completionHandler:", open as usize),
            ],
        );
    }
    // A context nothing was handed to has an empty list, not none (asked Apple's).
    methods(
        runtime::class_named("NSExtensionContext"),
        &[("inputItems", input_items as usize)],
    );
    describe(CLASSES);
    for screen in [
        "ASCredentialProviderViewController",
        "ASAccountAuthenticationModificationViewController",
    ] {
        methods(
            runtime::class_named(screen),
            &[("extensionContext", context_of as usize)],
        );
    }
    register_endings();
    class_methods(
        runtime::class_named("ASSettingsHelper"),
        &[
            (
                "openCredentialProviderAppSettingsWithCompletionHandler:",
                no_settings as usize,
            ),
            (
                "openVerificationCodeAppSettingsWithCompletionHandler:",
                no_settings as usize,
            ),
            (
                "requestToTurnOnCredentialProviderExtensionWithCompletionHandler:",
                turn_on as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("ASAccountAuthenticationModificationController"),
        &[("performRequest:", upgrade as usize)],
    );
}

fn register_endings() {
    methods(
        runtime::class_named("ASCredentialProviderExtensionContext"),
        &[
            (
                "completeRequestWithSelectedCredential:completionHandler:",
                complete as usize,
            ),
            (
                "completeAssertionRequestWithSelectedPasskeyCredential:completionHandler:",
                complete as usize,
            ),
            (
                "completeRegistrationRequestWithSelectedPasskeyCredential:completionHandler:",
                complete as usize,
            ),
            (
                "completeOneTimeCodeRequestWithSelectedCredential:completionHandler:",
                complete as usize,
            ),
            ("completeRequestWithTextToInsert:completionHandler:", complete as usize),
            ("completeExtensionConfigurationRequest", nothing as usize),
        ],
    );
    methods(
        runtime::class_named("ASAccountAuthenticationModificationExtensionContext"),
        &[
            (
                "getSignInWithAppleUpgradeAuthorizationWithState:nonce:completionHandler:",
                apple_upgrade as usize,
            ),
            ("completeUpgradeToSignInWithAppleWithUserInfo:", nothing_with as usize),
            (
                "completeChangePasswordRequestWithUpdatedCredential:userInfo:",
                nothing_with_two as usize,
            ),
        ],
    );
}

/// A screen's context is made when first asked for, as part of the screen.
extern "C" fn context_of(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "extensionContext").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let is_provider = runtime::class_named("ASCredentialProviderViewController");
    let class = if runtime::send(this, "isKindOfClass:", &[is_provider]) & 0xFF != 0 {
        "ASCredentialProviderExtensionContext"
    } else {
        "ASAccountAuthenticationModificationExtensionContext"
    };
    let context = runtime::alloc_instance(runtime::class_named(class));
    property_set_object(this, "extensionContext", context);
    counted::release(context);
    context
}

/// Calls a `void (^)(BOOL expired)`: the request is over once it has been answered.
extern "C" fn complete(_this: Id, _: Sel, _answer: Id, completion: usize) {
    call_block_later(completion, [1, 0, 0]);
}

extern "C" fn finish(_this: Id, _: Sel, _items: Id, completion: usize) {
    call_block_later(completion, [0, 0, 0]);
}

extern "C" fn open(_this: Id, _: Sel, _url: Id, completion: usize) {
    call_block_later(completion, [0, 0, 0]);
}

// With no host app waiting, ending a request has nobody to tell.
extern "C" fn cancel(_this: Id, _: Sel, _error: Id) {}

extern "C" fn nothing(_this: Id, _: Sel) {}

extern "C" fn nothing_with(_this: Id, _: Sel, _info: Id) {}

extern "C" fn nothing_with_two(_this: Id, _: Sel, _credential: Id, _info: Id) {}

fn extension_error(why: &'static str) -> Id {
    extras::error(EXTENSION_ERROR_DOMAIN, EXTENSION_FAILED, why)
}

extern "C" fn no_settings(_this: Id, _: Sel, completion: usize) {
    let error = extension_error("This phone has no password provider settings.");
    call_block_later_releasing(completion, [error, 0, 0], vec![error]);
}

/// The player cannot turn a password provider on, so the answer is no.
extern "C" fn turn_on(_this: Id, _: Sel, completion: usize) {
    call_block_later(completion, [0, 0, 0]);
}

extern "C" fn apple_upgrade(_this: Id, _: Sel, _state: Id, _nonce: Id, completion: usize) {
    let error = extension_error("No Apple account is signed in on this device.");
    call_block_later_releasing(completion, [0, error, 0], vec![error]);
}

/// There is no password app to upgrade, so the delegate hears the request failed.
extern "C" fn upgrade(this: Id, _: Sel, request: Id) {
    let controller = counted::retain(this);
    let request = counted::retain(request);
    later(move || {
        let delegate = property_get(controller, "delegate").unwrap_or(0) as Id;
        let error = extension_error("This phone has no password manager.");
        tell(
            delegate,
            "accountAuthenticationModificationController:didFailRequest:withError:",
            &[controller, request, error],
        );
        counted::release(error);
        counted::release(request);
        counted::release(controller);
    });
}
