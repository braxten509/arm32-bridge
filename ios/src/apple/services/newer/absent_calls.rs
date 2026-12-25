//! Calls, passes, accessories, homes and spoken commands, as tables: what this phone's bridge doesn't reach.
//!
//! Used by `super::register`. Uses `crate::apple::shared::described`, which makes the classes.
//!
//! Main parts, in order: short names for the tables, `register`, and the tables.

use crate::apple::shared::described::Answer::{
    Close, EmptyList, Fails, Fill, Itself, Nothing, Part, Shared, Tell, Whole,
};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole as Number};
use crate::apple::shared::described::Told::{self, Failure};
use crate::apple::shared::described::{describe, Described, BARE};

const NO: isize = 0;
const NIL: Told = Told::Whole(0);
const SHOWN: &str = "gamebridgeAnswerShown";
const NO_CALLS: Told = Failure("com.apple.CallKit.error.requesttransaction", 1, "Not available");
const NO_VOICE: Told = Failure("INIntentErrorDomain", 1, "Not available");

pub(super) fn register() {
    describe(CALLS);
}

const CALLS: &[Described] = &[
    Described {
        name: "CXCallObserver",
        properties: &[("delegate", Weak)],
        of_object: &[("setDelegate:queue:", Fill(&["delegate"])), ("calls", EmptyList)],
        ..BARE
    },
    Described {
        name: "CXCallController",
        of_object: &[
            ("initWithQueue:", Itself),
            ("callObserver", Part("CXCallObserver")),
            ("requestTransaction:completion:", Tell(1, &[NO_CALLS])),
            ("requestTransactionWithAction:completion:", Tell(1, &[NO_CALLS])),
            ("requestTransactionWithActions:completion:", Tell(1, &[NO_CALLS])),
        ],
        ..BARE
    },
    Described {
        name: "CXProviderConfiguration",
        properties: &[
            ("localizedName", Copied),
            ("ringtoneSound", Copied),
            ("iconTemplateImageData", Copied),
            ("maximumCallGroups", Number(2)),
            ("maximumCallsPerCallGroup", Number(5)),
            ("includesCallsInRecents", Flag(true)),
            ("supportsVideo", Flag(false)),
            ("supportedHandleTypes", Copied),
        ],
        of_object: &[("initWithLocalizedName:", Fill(&["localizedName"]))],
        ..BARE
    },
    Described {
        name: "CXProvider",
        properties: &[("configuration", Copied), ("delegate", Weak)],
        of_object: &[
            ("initWithConfiguration:", Fill(&["configuration"])),
            ("setDelegate:queue:", Fill(&["delegate"])),
            ("reportNewIncomingCallWithUUID:update:completion:", Tell(2, &[NO_CALLS])),
            ("reportCallWithUUID:updated:", Nothing),
            ("reportCallWithUUID:endedAtDate:reason:", Nothing),
            ("invalidate", Nothing),
            ("pendingTransactions", EmptyList),
        ],
        ..BARE
    },
    Described {
        name: "CXHandle",
        properties: &[("type", Number(0)), ("value", Copied)],
        of_object: &[("initWithType:value:", Fill(&["type", "value"]))],
        ..BARE
    },
    Described {
        name: "CXCallUpdate",
        properties: &[
            ("remoteHandle", Copied),
            ("localizedCallerName", Copied),
            ("hasVideo", Flag(false)),
            ("supportsHolding", Flag(false)),
            ("supportsGrouping", Flag(false)),
            ("supportsUngrouping", Flag(false)),
            ("supportsDTMF", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "PKPushRegistry",
        properties: &[("delegate", Weak), ("desiredPushTypes", Copied)],
        of_object: &[("initWithQueue:", Itself), ("pushTokenForType:", Nothing)],
        ..BARE
    },
    Described {
        name: "PKPaymentRequest",
        properties: &[
            ("merchantIdentifier", Copied),
            ("countryCode", Copied),
            ("currencyCode", Copied),
            ("supportedNetworks", Copied),
            ("paymentSummaryItems", Copied),
            ("shippingMethods", Copied),
            ("merchantCapabilities", Number(0)),
            ("requiredBillingContactFields", Copied),
            ("requiredShippingContactFields", Copied),
            ("applicationData", Copied),
        ],
        of_class: &[("availableNetworks", EmptyList)],
        ..BARE
    },
    // Without a wallet no file is a pass.
    Described {
        name: "PKPass",
        of_object: &[(
            "initWithData:error:",
            Fails(1, "PKPassKitErrorDomain", 1, "The pass cannot be read."),
        )],
        ..BARE
    },
    Described {
        name: "PKAddPassesViewController",
        parent: "UIViewController",
        properties: &[("delegate", Weak)],
        of_class: &[("canAddPasses", Whole(NO))],
        of_object: &[
            ("initWithPass:", Itself),
            ("initWithPasses:", Itself),
            (SHOWN, Close("delegate", "addPassesViewControllerDidFinish:", NIL)),
        ],
    },
    Described {
        name: "EAAccessoryManager",
        of_class: &[("sharedAccessoryManager", Shared)],
        of_object: &[
            ("connectedAccessories", EmptyList),
            ("registerForLocalNotifications", Nothing),
            ("unregisterForLocalNotifications", Nothing),
            (
                "showBluetoothAccessoryPickerWithNameFilter:completion:",
                Tell(1, &[Failure("EABluetoothAccessoryPickerErrorDomain", 2, "Cancelled")]),
            ),
        ],
        ..BARE
    },
    Described {
        name: "EASession",
        of_object: &[("initWithAccessory:forProtocol:", Nothing)],
        ..BARE
    },
    Described {
        name: "HMHomeManager",
        properties: &[("delegate", Weak)],
        of_object: &[
            ("homes", EmptyList),
            ("primaryHome", Nothing),
            ("authorizationStatus", Whole(1)),
        ],
        ..BARE
    },
    Described {
        name: "NFCNDEFReaderSession",
        properties: &[("alertMessage", Copied), ("delegate", Weak)],
        of_class: &[("readingAvailable", Whole(NO))],
        of_object: &[
            ("initWithDelegate:queue:invalidateAfterFirstRead:", Fill(&["delegate"])),
            ("beginSession", Nothing),
            ("invalidateSession", Nothing),
            ("isReady", Whole(NO)),
        ],
        ..BARE
    },
    Described {
        name: "INPreferences",
        of_class: &[
            // Denied.
            ("siriAuthorizationStatus", Whole(2)),
            ("requestSiriAuthorization:", Tell(0, &[Told::Whole(2)])),
            ("siriLanguageCode", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "INIntent",
        properties: &[
            ("suggestedInvocationPhrase", Copied),
            ("intentDescription", Copied),
            ("identifier", Copied),
        ],
        ..BARE
    },
    Described {
        name: "INShortcut",
        properties: &[("intent", Copied), ("userActivity", Strong)],
        of_object: &[
            ("initWithIntent:", Fill(&["intent"])),
            ("initWithUserActivity:", Fill(&["userActivity"])),
        ],
        ..BARE
    },
    Described {
        name: "INVoiceShortcutCenter",
        of_class: &[("sharedCenter", Shared)],
        of_object: &[
            (
                "getAllVoiceShortcutsWithCompletion:",
                Tell(0, &[Told::EmptyList, NO_VOICE]),
            ),
            ("setShortcutSuggestions:", Nothing),
        ],
        ..BARE
    },
];
