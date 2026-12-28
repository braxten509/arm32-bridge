//! LocalAuthentication modern classes: `LAEnvironment`, `LADomainState`, `LARight`, and keys.
//!
//! Used by `super::register`. Implements Apple's LocalAuthentication rules for a device with no
//! biometric hardware or passcode enrolled: mechanisms report unavailable/not enrolled, and
//! authorization requests fail with `LAErrorDomain` code `-6` (`LAErrorBiometryNotAvailable`).
//!
//! Uses `crate::apple::core_data::{collections, data, string}`, `crate::apple::services::extras`,
//! `crate::apple::shared`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `Described` tables, `register`, `LARight` / `LARightStore` / `LASecret`
//! methods, and `LAPrivateKey` / `LAPublicKey` helpers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, data, string};
use crate::apple::services::{extras, local_authentication};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{EmptyList, Make, Nothing, Part, Shared, SharedOf, Whole as WholeAnswer};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::done_blocks::{self, DoneBlock};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::user_check::{self, Method};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{call_block, BlockHeader};

/// `LAErrorBiometryNotAvailable`.
const BIOMETRY_NOT_AVAILABLE: isize = -6;
/// `LAErrorPasscodeNotSet`.
const PASSCODE_NOT_SET: isize = -5;
// The classes of the requirements that demand something else than the usual.
const PASSCODE_FALLBACK: &str = "LAPasscodeFallbackRequirement";
const BIOMETRY_ONLY: &str = "LABiometryOnlyRequirement";
const BIOMETRY_SET: &str = "LABiometrySetRequirement";

fn persisted_rights() -> &'static Mutex<HashMap<String, (Id, Id)>> {
    static TABLE: OnceLock<Mutex<HashMap<String, (Id, Id)>>> = OnceLock::new();
    TABLE.get_or_init(|| Mutex::new(HashMap::new()))
}

const CLASSES: &[Described] = &[
    Described {
        name: "LABiometryFallbackRequirement",
        of_class: &[
            ("defaultRequirement", Shared),
            ("devicePasscodeRequirement", SharedOf(PASSCODE_FALLBACK)),
        ],
        ..BARE
    },
    // Ours, so that each requirement is an object of its own and says what it demands.
    Described {
        name: PASSCODE_FALLBACK,
        parent: "LABiometryFallbackRequirement",
        ..BARE
    },
    Described {
        name: "LAAuthenticationRequirement",
        properties: &[("fallback", Strong)],
        of_class: &[
            ("defaultRequirement", Shared),
            ("biometryRequirement", SharedOf(BIOMETRY_ONLY)),
            ("biometryCurrentSetRequirement", SharedOf(BIOMETRY_SET)),
            ("biometryRequirementWithFallback:", Make(&["fallback"])),
        ],
        ..BARE
    },
    Described {
        name: BIOMETRY_ONLY,
        parent: "LAAuthenticationRequirement",
        ..BARE
    },
    Described {
        name: BIOMETRY_SET,
        parent: "LAAuthenticationRequirement",
        ..BARE
    },
    Described {
        name: "LADomainStateBiometry",
        properties: &[("biometryType", Whole(0)), ("stateHash", Copied)],
        ..BARE
    },
    Described {
        name: "LADomainStateCompanion",
        properties: &[("stateHash", Copied)],
        of_object: &[
            ("availableCompanionTypes", EmptyList),
            ("stateHashForCompanionType:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "LADomainState",
        properties: &[("stateHash", Copied)],
        of_object: &[
            ("biometry", Part("LADomainStateBiometry")),
            ("companion", Part("LADomainStateCompanion")),
        ],
        ..BARE
    },
    Described {
        name: "LAEnvironmentMechanism",
        properties: &[
            ("usable", Flag(false)),
            ("localizedName", Copied),
            ("iconSystemName", Copied),
        ],
        ..BARE
    },
    Described {
        name: "LAEnvironmentMechanismBiometry",
        parent: "LAEnvironmentMechanism",
        properties: &[
            ("biometryType", Whole(0)),
            ("enrolled", Flag(false)),
            ("lockedOut", Flag(false)),
            ("stateHash", Copied),
            ("builtInSensorInaccessible", Flag(true)),
        ],
        ..BARE
    },
    Described {
        name: "LAEnvironmentMechanismCompanion",
        parent: "LAEnvironmentMechanism",
        properties: &[("type", Whole(0)), ("stateHash", Copied)],
        ..BARE
    },
    Described {
        name: "LAEnvironmentMechanismUserPassword",
        parent: "LAEnvironmentMechanism",
        properties: &[("set", Flag(false))],
        ..BARE
    },
    Described {
        name: "LAEnvironment",
        of_class: &[("currentUser", Shared)],
        of_object: &[
            ("state", Part("LAEnvironmentState")),
            ("addObserver:", Nothing),
            ("removeObserver:", Nothing),
        ],
        ..BARE
    },
    Described {
        name: "LAPublicKey",
        ..BARE
    },
    Described {
        name: "LAPrivateKey",
        properties: &[("identifier", Copied)],
        of_object: &[("publicKey", Part("LAPublicKey"))],
        ..BARE
    },
    Described {
        name: "LASecret",
        properties: &[("rawData", Copied)],
        ..BARE
    },
    Described {
        name: "LARight",
        properties: &[("state", Whole(0)), ("tag", Whole(0))],
        ..BARE
    },
    Described {
        name: "LAPersistedRight",
        parent: "LARight",
        properties: &[("key", Strong), ("secret", Strong)],
        ..BARE
    },
    Described {
        name: "LARightStore",
        of_class: &[("sharedStore", Shared)],
        ..BARE
    },
    Described {
        name: "LAEnvironmentState",
        of_object: &[
            ("biometry", Part("LAEnvironmentMechanismBiometry")),
            ("userPassword", Part("LAEnvironmentMechanismUserPassword")),
            ("companions", EmptyList),
            ("allMechanisms", EmptyList),
            ("biometryType", WholeAnswer(0)),
        ],
        ..BARE
    },
];

const EXTENSIONS: &[Described] = &[Described {
    name: "LAContext",
    properties: &[("maxBiometryFailures", Strong)],
    of_object: &[("domainState", Part("LADomainState"))],
    ..BARE
}];

/// Registers modern LocalAuthentication classes and methods.
pub(super) fn register() {
    describe(CLASSES);
    extend(EXTENSIONS);
    register_custom_methods();
}

fn unavailable_error(code: isize, message: &str) -> Id {
    counted::autorelease(extras::error("com.apple.LocalAuthentication", code, message))
}

fn register_custom_methods() {
    let right = runtime::class_named("LARight");
    if right != 0 {
        methods(
            right,
            &[
                ("initWithRequirement:", right_init_requirement as usize),
                ("authorizeWithLocalizedReason:completion:", right_authorize as usize),
                ("checkCanAuthorizeWithCompletion:", right_check_can_authorize as usize),
                ("deauthorizeWithCompletion:", right_deauthorize as usize),
            ],
        );
    }

    let store = runtime::class_named("LARightStore");
    if store != 0 {
        methods(
            store,
            &[
                ("rightForIdentifier:completion:", store_right_for_identifier as usize),
                ("saveRight:identifier:completion:", store_save_right as usize),
                (
                    "saveRight:identifier:secret:completion:",
                    store_save_right_secret as usize,
                ),
                ("removeRight:completion:", store_remove_right as usize),
                (
                    "removeRightForIdentifier:completion:",
                    store_remove_right_identifier as usize,
                ),
                ("removeAllRightsWithCompletion:", store_remove_all as usize),
            ],
        );
    }

    let secret = runtime::class_named("LASecret");
    if secret != 0 {
        methods(secret, &[("loadDataWithCompletion:", secret_load_data as usize)]);
    }

    let private_key = runtime::class_named("LAPrivateKey");
    if private_key != 0 {
        methods(
            private_key,
            &[
                ("canSignUsingSecKeyAlgorithm:", return_false as usize),
                ("canDecryptUsingSecKeyAlgorithm:", return_false as usize),
                ("canExchangeKeysUsingSecKeyAlgorithm:", return_false as usize),
                ("signData:secKeyAlgorithm:completion:", key_fail_data as usize),
                ("decryptData:secKeyAlgorithm:completion:", key_fail_data as usize),
                (
                    "exchangeKeysWithPublicKey:secKeyAlgorithm:secKeyParameters:completion:",
                    key_fail_exchange as usize,
                ),
            ],
        );
    }

    let public_key = runtime::class_named("LAPublicKey");
    if public_key != 0 {
        methods(
            public_key,
            &[
                ("canEncryptUsingSecKeyAlgorithm:", return_false as usize),
                ("canVerifyUsingSecKeyAlgorithm:", return_false as usize),
                ("exportBytesWithCompletion:", public_key_export_fail as usize),
                ("encryptData:secKeyAlgorithm:completion:", key_fail_data as usize),
                (
                    "verifyData:signature:secKeyAlgorithm:completion:",
                    public_key_verify_fail as usize,
                ),
            ],
        );
    }
}

extern "C" fn return_false(_this: Id, _: Sel) -> bool {
    false
}

extern "C" fn right_init_requirement(this: Id, _: Sel, requirement: Id) -> Id {
    property_set_object(this, "laRightRequirement", requirement);
    this
}

/// `LARightStateAuthorized` and `LARightStateNotAuthorized`.
const AUTHORIZED: u64 = 2;
const NOT_AUTHORIZED: u64 = 3;

fn class_name(object: Id) -> String {
    if object == 0 {
        return String::new();
    }
    let runtime_state = runtime::lock();
    let class = runtime_state.class_of(object);
    runtime_state.class_name(class).to_string()
}

/// What a right's requirement demands: a finger, face or the lock, unless it says otherwise.
fn method_of(right: Id) -> Method {
    let requirement = property_get(right, "laRightRequirement").unwrap_or(0) as Id;
    match class_name(requirement).as_str() {
        BIOMETRY_ONLY => Method::Biometry,
        BIOMETRY_SET => Method::EnrolledBiometry,
        _ => {
            let fallback = property_get(requirement, "fallback").unwrap_or(0) as Id;
            if fallback != 0 && class_name(fallback) != PASSCODE_FALLBACK {
                Method::Biometry
            } else {
                Method::Any
            }
        }
    }
}

extern "C" fn right_authorize(this: Id, _: Sel, reason: Id, completion: usize) {
    let method = method_of(this);
    if user_check::could_check(method.policy()).is_some() {
        let why = if reason == 0 {
            String::new()
        } else {
            string::get(reason)
        };
        let done = DoneBlock::new(completion, &[]);
        counted::keep(this);
        return local_authentication::check(why, method, move |code| {
            property_set(this, "state", if code == 0 { AUTHORIZED } else { NOT_AUTHORIZED });
            counted::release(this);
            if let Some(done) = done {
                done_blocks::run(0, move || {
                    let error = if code == 0 {
                        0
                    } else {
                        local_authentication::error(code)
                    };
                    done.give(&[error]);
                });
            }
        });
    }
    property_set(this, "state", NOT_AUTHORIZED);
    if completion != 0 {
        let error = unavailable_error(BIOMETRY_NOT_AVAILABLE, "Biometry is not available on this device.");
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, error);
    }
}

extern "C" fn right_check_can_authorize(_this: Id, _: Sel, completion: usize) {
    if completion != 0 {
        let error = unavailable_error(PASSCODE_NOT_SET, "Passcode and biometry are not set on this device.");
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, error);
    }
}

extern "C" fn right_deauthorize(this: Id, _: Sel, completion: usize) {
    property_set(this, "state", 0);
    if completion != 0 {
        unsafe { call_block(completion) };
    }
}

extern "C" fn store_right_for_identifier(_this: Id, _: Sel, identifier: Id, completion: usize) {
    let key = string::get(identifier);
    let found = persisted_rights()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&key)
        .map(|&(right, _)| right);
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        match found {
            Some(right) => invoke(completion, right, 0),
            None => invoke(
                completion,
                0,
                unavailable_error(-1000, "No persisted right for identifier."),
            ),
        }
    }
}

extern "C" fn store_save_right(this: Id, _: Sel, right: Id, identifier: Id, completion: usize) {
    store_save_right_secret(this, 0, right, identifier, data::make(&[]), completion);
}

extern "C" fn store_save_right_secret(
    _this: Id,
    _: Sel,
    _right: Id,
    identifier: Id,
    secret_bytes: Id,
    completion: usize,
) {
    let key = string::get(identifier);
    let persisted = runtime::send(
        runtime::alloc_instance(runtime::class_named("LAPersistedRight")),
        "init",
        &[],
    );
    let secret = runtime::send(runtime::alloc_instance(runtime::class_named("LASecret")), "init", &[]);
    property_set_object(secret, "rawData", secret_bytes);
    let private_key = runtime::send(
        runtime::alloc_instance(runtime::class_named("LAPrivateKey")),
        "init",
        &[],
    );
    property_set_object(persisted, "secret", secret);
    property_set_object(persisted, "key", private_key);
    counted::release(secret);
    counted::release(private_key);
    persisted_rights()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, (persisted, secret_bytes));
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, persisted, 0);
    }
}

extern "C" fn store_remove_right(_this: Id, _: Sel, right: Id, completion: usize) {
    persisted_rights()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .retain(|_, &mut (stored, _)| stored != right);
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0);
    }
}

extern "C" fn store_remove_right_identifier(_this: Id, _: Sel, identifier: Id, completion: usize) {
    persisted_rights()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(&string::get(identifier));
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0);
    }
}

extern "C" fn store_remove_all(_this: Id, _: Sel, completion: usize) {
    let _ = collections::array_from;
    persisted_rights()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clear();
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0);
    }
}

extern "C" fn secret_load_data(this: Id, _: Sel, completion: usize) {
    if completion != 0 {
        let stored = property_get(this, "rawData").unwrap_or(0) as Id;
        let payload = if stored != 0 {
            stored
        } else {
            counted::autorelease(data::make(&[]))
        };
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, payload, 0);
    }
}

extern "C" fn key_fail_data(_this: Id, _: Sel, _input: Id, _algorithm: Id, completion: usize) {
    if completion != 0 {
        let error = unavailable_error(BIOMETRY_NOT_AVAILABLE, "Hardware key operation unavailable.");
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, error);
    }
}

extern "C" fn key_fail_exchange(
    _this: Id,
    _: Sel,
    _public_key: Id,
    _algorithm: Id,
    _parameters: Id,
    completion: usize,
) {
    if completion != 0 {
        let error = unavailable_error(BIOMETRY_NOT_AVAILABLE, "Hardware key exchange unavailable.");
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, error);
    }
}

extern "C" fn public_key_export_fail(_this: Id, _: Sel, completion: usize) {
    if completion != 0 {
        let error = unavailable_error(BIOMETRY_NOT_AVAILABLE, "No key bytes available.");
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0, error);
    }
}

extern "C" fn public_key_verify_fail(
    _this: Id,
    _: Sel,
    _signed_data: Id,
    _signature: Id,
    _algorithm: Id,
    completion: usize,
) {
    if completion != 0 {
        let error = unavailable_error(BIOMETRY_NOT_AVAILABLE, "Verification unavailable.");
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, error);
    }
}
