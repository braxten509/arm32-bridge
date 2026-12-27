//! CoreTelephony modern classes: eSIM provisioning, subscriber info, call, and quick switch.
//!
//! Used by `super::register`. Implements Apple's CoreTelephony rules for a device with no SIM or
//! cellular modem (`CTCall`, `CTCellularPlanProvisioning`, `CTCellularPlanStatus`,
//! `CTQuickSwitchManager`, `CTSubscriber`, `CTSubscriberInfo`, plus missing properties on
//! `CTCellularPlanProperties` and `CTCellularPlanProvisioningRequest`).
//!
//! Uses `crate::apple::services::extras`, `crate::apple::shared`, `crate::apple_objects::runtime`,
//! and `crate::apple_system::mach`.
//!
//! Main parts, in order: `Described` tables, `register`, and async completion handlers.

use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Nothing};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

const CLASSES: &[Described] = &[
    Described {
        name: "CTCall",
        properties: &[("callState", Copied), ("callID", Copied)],
        ..BARE
    },
    Described {
        name: "CTSubscriber",
        properties: &[
            ("identifier", Copied),
            ("carrierToken", Copied),
            ("SIMInserted", Flag(false)),
        ],
        of_object: &[("refreshCarrierToken", Nothing)],
        ..BARE
    },
    Described {
        name: "CTSubscriberInfo",
        of_class: &[("subscribers", EmptyList), ("subscriber", Nothing)],
        ..BARE
    },
    Described {
        name: "CTCellularPlanProvisioning",
        of_object: &[("supportsCellularPlan", Nothing), ("supportsEmbeddedSIM", Nothing)],
        ..BARE
    },
    Described {
        name: "CTCellularPlanStatus",
        ..BARE
    },
    Described {
        name: "CTQuickSwitchManager",
        ..BARE
    },
    Described {
        name: "CTCellularPlanProperties",
        properties: &[
            ("associatedIccid", Copied),
            ("lifecycleProperties", Strong),
            ("simCapability", Whole(0)),
            ("supportedRegionCodes", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CTCellularPlanProvisioningRequest",
        properties: &[
            ("EID", Copied),
            ("ICCID", Copied),
            ("confirmationCode", Copied),
            ("matchingID", Copied),
        ],
        ..BARE
    },
];

/// Registers missing CoreTelephony classes and methods.
pub(super) fn register() {
    describe(CLASSES);
    register_async_methods();
}

fn unavailable_error() -> Id {
    counted::autorelease(extras::error(
        "CTErrorDomain",
        1,
        "Cellular telephony is not available on this device.",
    ))
}

fn register_async_methods() {
    let provisioning = runtime::class_named("CTCellularPlanProvisioning");
    if provisioning != 0 {
        methods(
            provisioning,
            &[
                ("addPlanWith:completionHandler:", provisioning_add_fail as usize),
                (
                    "addPlanWithRequest:properties:completionHandler:",
                    provisioning_add_with_properties_fail as usize,
                ),
                (
                    "updateCellularPlanProperties:completionHandler:",
                    provisioning_update_fail as usize,
                ),
            ],
        );
    }

    let status = runtime::class_named("CTCellularPlanStatus");
    if status != 0 {
        class_methods(
            status,
            &[
                ("getTokenWithCompletion:", complete_nil_error as usize),
                ("checkValidityOfToken:completionHandler:", complete_false_error as usize),
                ("getStatusHintForPhoneNumber:completion:", complete_zero_error as usize),
                (
                    "getAuthorizationStatusForPhoneNumber:completion:",
                    complete_zero_error as usize,
                ),
                (
                    "requestAuthorizationForPhoneNumber:completion:",
                    complete_zero_error as usize,
                ),
            ],
        );
    }

    let quick_switch = runtime::class_named("CTQuickSwitchManager");
    if quick_switch != 0 {
        class_methods(
            quick_switch,
            &[
                ("getDeviceState:", complete_zero_error_arg1 as usize),
                ("getPhoneNumberStateForSuffix:completion:", complete_zero_error as usize),
                (
                    "registerForLaunchOnQuickSwitchStateEvents:",
                    complete_error_arg1 as usize,
                ),
                (
                    "unregisterForLaunchOnQuickSwitchStateEvents:",
                    complete_error_arg1 as usize,
                ),
            ],
        );
    }
}

extern "C" fn provisioning_add_fail(_this: Id, _: Sel, _request: Id, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, usize) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 1);
    }
}

extern "C" fn provisioning_add_with_properties_fail(
    _this: Id,
    _: Sel,
    _request: Id,
    _properties: Id,
    completion: usize,
) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 1, unavailable_error());
    }
}

extern "C" fn provisioning_update_fail(_this: Id, _: Sel, _properties: Id, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, unavailable_error());
    }
}

extern "C" fn complete_nil_error(_class: Class, _: Sel, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, unavailable_error());
    }
}

extern "C" fn complete_false_error(_class: Class, _: Sel, _token: Id, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, bool, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, false, unavailable_error());
    }
}

extern "C" fn complete_zero_error(_class: Class, _: Sel, _phone: Id, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, isize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, unavailable_error());
    }
}

extern "C" fn complete_zero_error_arg1(_class: Class, _: Sel, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, isize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, unavailable_error());
    }
}

extern "C" fn complete_error_arg1(_class: Class, _: Sel, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, unavailable_error());
    }
}
