//! Wallet: passes, the pass library, adding passes and cards, and transit balances.
//!
//! Used by `super::register`. Uses `crate::apple::shared` and `screens::controls`. No Wallet is here:
//! the library is empty and cannot take passes, and reading a pass file fails.
//!
//! Main parts, in order: the classes' tables, `register`, and the library's answers.

use crate::apple::screens::controls::call_block_later;
use crate::apple::shared::described::{add_coding, describe, Answer, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const NO: isize = 0;
/// `PKPassLibraryDidCancelAddPasses`.
const DID_CANCEL: usize = 2;
/// `PKAutomaticPassPresentationSuppressionResultNotSupported`.
const NOT_SUPPORTED: usize = 0;
/// The message a screen on show answers for itself.
const SHOWN: &str = "gamebridgeAnswerShown";

const PASSES: &[Described] = &[
    Described {
        name: "PKObject",
        ..BARE
    },
    Described {
        name: "PKPass",
        parent: "PKObject",
        properties: &[
            ("passType", Kind::Whole(-1)),
            ("serialNumber", Kind::Copied),
            ("passTypeIdentifier", Kind::Copied),
            ("localizedName", Kind::Copied),
            ("localizedDescription", Kind::Copied),
            ("organizationName", Kind::Copied),
            ("relevantDate", Kind::Copied),
            ("relevantDates", Kind::Copied),
            ("userInfo", Kind::Copied),
            ("passURL", Kind::Copied),
            ("webServiceURL", Kind::Copied),
            ("authenticationToken", Kind::Copied),
            ("icon", Kind::Strong),
            ("deviceName", Kind::Copied),
            ("paymentPass", Kind::Strong),
            ("secureElementPass", Kind::Strong),
            ("remotePass", Kind::Flag(false)),
        ],
        of_object: &[
            (
                "initWithData:error:",
                Answer::Fails(1, "PKPassKitErrorDomain", 1, "The pass cannot be read."),
            ),
            ("localizedValueForFieldKey:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PKSecureElementPass",
        parent: "PKPass",
        properties: &[
            ("primaryAccountIdentifier", Kind::Copied),
            ("primaryAccountNumberSuffix", Kind::Copied),
            ("deviceAccountIdentifier", Kind::Copied),
            ("deviceAccountNumberSuffix", Kind::Copied),
            ("passActivationState", Kind::Whole(4)),
            ("devicePrimaryAccountIdentifier", Kind::Copied),
            ("pairedTerminalIdentifier", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PKPaymentPass",
        parent: "PKSecureElementPass",
        properties: &[("activationState", Kind::Whole(4))],
        ..BARE
    },
    Described {
        name: "PKTransitPassProperties",
        properties: &[
            ("transitBalance", Kind::Strong),
            ("transitBalanceCurrencyCode", Kind::Copied),
            ("inStation", Kind::Flag(false)),
            ("blocked", Kind::Flag(false)),
            ("expirationDate", Kind::Copied),
        ],
        of_class: &[("passPropertiesForPass:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "PKSuicaPassProperties",
        parent: "PKTransitPassProperties",
        properties: &[
            ("balanceAllowedForCommute", Kind::Flag(false)),
            ("lowBalanceGateNotificationEnabled", Kind::Flag(false)),
            ("greenCarTicketUsed", Kind::Flag(false)),
            ("blacklisted", Kind::Flag(false)),
        ],
        of_class: &[("passPropertiesForPass:", Answer::Nothing)],
        ..BARE
    },
    Described {
        name: "PKStoredValuePassBalance",
        properties: &[
            ("amount", Kind::Strong),
            ("currencyCode", Kind::Copied),
            ("balanceType", Kind::Copied),
            ("expiryDate", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PKStoredValuePassProperties",
        properties: &[
            ("balances", Kind::Copied),
            ("blacklisted", Kind::Flag(false)),
            ("blocked", Kind::Flag(false)),
            ("expirationDate", Kind::Copied),
        ],
        of_class: &[("passPropertiesForPass:", Answer::Nothing)],
        ..BARE
    },
];

const LIBRARY: &[Described] = &[
    Described {
        name: "PKPassLibrary",
        of_class: &[
            ("isPassLibraryAvailable", Answer::Whole(NO)),
            ("isPaymentPassActivationAvailable", Answer::Whole(NO)),
            ("isSuppressingAutomaticPassPresentation", Answer::Whole(NO)),
            (
                "endAutomaticPassPresentationSuppressionWithRequestToken:",
                Answer::Nothing,
            ),
        ],
        of_object: &[
            ("passes", Answer::EmptyList),
            ("passesOfType:", Answer::EmptyList),
            ("remotePaymentPasses", Answer::EmptyList),
            ("remoteSecureElementPasses", Answer::EmptyList),
            ("passWithPassTypeIdentifier:serialNumber:", Answer::Nothing),
            ("containsPass:", Answer::Whole(NO)),
            ("removePass:", Answer::Nothing),
            ("replacePassWithPass:", Answer::Whole(NO)),
            ("canAddPaymentPassWithPrimaryAccountIdentifier:", Answer::Whole(NO)),
            (
                "canAddSecureElementPassWithPrimaryAccountIdentifier:",
                Answer::Whole(NO),
            ),
            ("canAddFelicaPass", Answer::Whole(NO)),
            ("openPaymentSetup", Answer::Nothing),
            ("presentPaymentPass:", Answer::Nothing),
            ("presentSecureElementPass:", Answer::Nothing),
        ],
        ..BARE
    },
    Described {
        name: "PKAddPassesViewController",
        parent: "UIViewController",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[("canAddPasses", Answer::Whole(NO))],
        of_object: &[
            ("initWithPass:", Answer::Itself),
            ("initWithPasses:", Answer::Itself),
            (
                SHOWN,
                Answer::Close(
                    "delegate",
                    "addPassesViewControllerDidFinish:",
                    crate::apple::shared::described::Told::Whole(0),
                ),
            ),
        ],
    },
    Described {
        name: "PKAddPaymentPassRequestConfiguration",
        properties: &[
            ("encryptionScheme", Kind::Copied),
            ("cardholderName", Kind::Copied),
            ("primaryAccountSuffix", Kind::Copied),
            ("cardDetails", Kind::Copied),
            ("localizedDescription", Kind::Copied),
            ("primaryAccountIdentifier", Kind::Copied),
            ("paymentNetwork", Kind::Copied),
            ("productIdentifiers", Kind::Copied),
            ("requiresFelicaSecureElement", Kind::Flag(false)),
            ("style", Kind::Whole(0)),
        ],
        of_object: &[("initWithEncryptionScheme:", Answer::Fill(&["encryptionScheme"]))],
        ..BARE
    },
    Described {
        name: "PKAddPaymentPassRequest",
        properties: &[
            ("encryptedPassData", Kind::Copied),
            ("activationData", Kind::Copied),
            ("ephemeralPublicKey", Kind::Copied),
            ("wrappedKey", Kind::Copied),
        ],
        ..BARE
    },
    Described {
        name: "PKLabeledValue",
        properties: &[("label", Kind::Copied), ("value", Kind::Copied)],
        of_object: &[("initWithLabel:value:", Answer::Fill(&["label", "value"]))],
        ..BARE
    },
    // Apple gives nothing where cards cannot be added.
    Described {
        name: "PKAddPaymentPassViewController",
        parent: "UIViewController",
        properties: &[("delegate", Kind::Weak)],
        of_class: &[("canAddPaymentPass", Answer::Whole(NO))],
        of_object: &[("initWithRequestConfiguration:delegate:", Answer::Nothing)],
    },
];

pub(super) fn register() {
    describe(PASSES);
    describe(LIBRARY);
    for pass in PASSES {
        add_coding(pass.name);
    }
    let library = runtime::class_named("PKPassLibrary");
    methods(library, &[("addPasses:withCompletionHandler:", add as usize)]);
    class_methods(
        library,
        &[(
            "requestAutomaticPassPresentationSuppressionWithResponseHandler:",
            suppress as usize,
        )],
    );
}

extern "C" fn add(_this: Id, _: Sel, _passes: Id, completion: usize) {
    call_block_later(completion, [DID_CANCEL, 0, 0]);
}

/// Answers the handler with "not supported" and gives no token back.
extern "C" fn suppress(_this: Class, _: Sel, handler: usize) -> usize {
    call_block_later(handler, [NOT_SUPPORTED, 0, 0]);
    0
}
