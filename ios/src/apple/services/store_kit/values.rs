//! StoreKit value models and offline store services: storefronts, discounts, downloads, and Arcade.
//!
//! Used by `super::register`. Provides `SKStorefront`, `SKPaymentDiscount`, `SKDownload`,
//! `SKOverlayAppClipConfiguration`, `SKCloudServiceSetupViewController`, and `SKArcadeService`.
//!
//! Uses `super::store_unavailable_error`, `crate::apple::core_data::collections`,
//! `crate::apple::screens::controls`, `crate::apple::shared::{counted, described, object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `Described` tables, `register`, overlay app-clip configuration helpers,
//! cloud setup view controller methods, and Arcade service offline callbacks.

use super::store_unavailable_error;
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::{call_block_later_releasing, tell};
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Nothing, Whole};
use crate::apple::shared::described::Kind::{Copied, Real, Single, Strong, Text, Weak, Whole as WholeKind};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;
/// `SKDownloadStateFailed`.
const DOWNLOAD_FAILED: isize = 4;

const VALUE_CLASSES: &[Described] = &[
    Described {
        name: "SKStorefront",
        properties: &[("countryCode", Text("USA")), ("identifier", Text("143441"))],
        ..BARE
    },
    Described {
        name: "SKPaymentDiscount",
        properties: &[
            ("identifier", Copied),
            ("keyIdentifier", Copied),
            ("nonce", Copied),
            ("signature", Copied),
            ("timestamp", Strong),
        ],
        of_object: &[(
            "initWithIdentifier:keyIdentifier:nonce:signature:timestamp:",
            Fill(&["identifier", "keyIdentifier", "nonce", "signature", "timestamp"]),
        )],
        ..BARE
    },
    Described {
        name: "SKDownload",
        properties: &[
            ("contentIdentifier", Copied),
            ("contentURL", Copied),
            ("contentVersion", Copied),
            ("transaction", Strong),
            ("error", Strong),
            ("expectedContentLength", WholeKind(0)),
            ("contentLength", WholeKind(0)),
            ("progress", Single(0.0)),
            ("timeRemaining", Real(-1.0)),
        ],
        of_class: &[
            ("contentURLForProductID:", Nothing),
            ("deleteContentForProductID:", Nothing),
        ],
        of_object: &[
            ("downloadState", Whole(DOWNLOAD_FAILED)),
            ("state", Whole(DOWNLOAD_FAILED)),
        ],
        ..BARE
    },
    Described {
        name: "SKOverlayAppClipConfiguration",
        parent: "SKOverlayConfiguration",
        properties: &[
            ("campaignToken", Copied),
            ("providerToken", Copied),
            ("customProductPageIdentifier", Copied),
            ("latestReleaseID", Copied),
            ("position", WholeKind(0)),
        ],
        ..BARE
    },
];

/// Registers StoreKit value classes, cloud setup view controller, and Arcade service stubs.
pub(super) fn register() {
    describe(VALUE_CLASSES);

    let app_clip = crate::apple_objects::runtime::class_named("SKOverlayAppClipConfiguration");
    methods(
        app_clip,
        &[
            ("initWithPosition:", app_clip_init as usize),
            ("setAdditionalValue:forKey:", app_clip_set_additional_value as usize),
            ("additionalValueForKey:", app_clip_additional_value as usize),
        ],
    );

    let cloud_setup = define_class(
        "SKCloudServiceSetupViewController",
        "UIViewController",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        cloud_setup,
        &[
            ("delegate", cloud_setup_delegate as usize),
            ("setDelegate:", cloud_setup_set_delegate as usize),
            ("loadWithOptions:completionHandler:", cloud_setup_load as usize),
            ("gamebridgeAnswerShown", cloud_setup_answer_shown as usize),
        ],
    );

    let arcade = define_class("SKArcadeService", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        arcade,
        &[
            (
                "registerArcadeAppWithRandomFromLib:randomFromLibLength:resultHandler:",
                arcade_register as usize,
            ),
            (
                "arcadeSubscriptionStatusWithNonce:resultHandler:",
                arcade_subscription_status as usize,
            ),
            ("repairArcadeApp", arcade_repair as usize),
        ],
    );

    // Exported StoreKit error-related value class if referenced directly.
    let _ = Weak;
}

define_property!(
    cloud_setup_delegate,
    cloud_setup_set_delegate,
    "skCloudSetupDelegate",
    assign,
    0
);

extern "C" fn app_clip_init(this: Id, _: Sel, position: isize) -> Id {
    property_set(this, "position", position as u64);
    this
}

extern "C" fn app_clip_set_additional_value(this: Id, _: Sel, value: Id, key: Id) {
    if key == 0 {
        return;
    }
    let existing = property_get(this, "additionalValues").unwrap_or(0) as Id;
    let mut pairs = if existing != 0 {
        collections::dictionary_pairs(existing)
    } else {
        Vec::new()
    };
    let key_text = string::get(key);
    pairs.retain(|&(stored_key, _)| string::get(stored_key) != key_text);
    let new_key = if value != 0 {
        let made = string::make(&key_text);
        pairs.push((made, value));
        made
    } else {
        0
    };
    let updated = collections::dictionary_from(&pairs);
    if new_key != 0 {
        counted::release(new_key);
    }
    property_set_object(this, "additionalValues", updated);
    counted::release(updated);
}

extern "C" fn app_clip_additional_value(this: Id, _: Sel, key: Id) -> Id {
    let existing = property_get(this, "additionalValues").unwrap_or(0) as Id;
    if existing == 0 || key == 0 {
        return 0;
    }
    collections::dictionary_get(existing, key)
}

extern "C" fn cloud_setup_load(_this: Id, _: Sel, _options: Id, completion: usize) {
    let error = store_unavailable_error();
    call_block_later_releasing(completion, [0, error, 0], vec![error]);
}

extern "C" fn cloud_setup_answer_shown(this: Id, _: Sel) {
    let delegate = property_get(this, "skCloudSetupDelegate").unwrap_or(0) as Id;
    tell(delegate, "cloudServiceSetupViewControllerDidDismiss:", &[this]);
}

extern "C" fn arcade_register(
    _: crate::apple_objects::runtime::Class,
    _: Sel,
    _random: Id,
    _length: u32,
    handler: usize,
) {
    if handler == 0 {
        return;
    }
    let error = store_unavailable_error();
    let copied = crate::apple_system::mach::block_copy(handler as *mut _) as usize;
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        let header = copied as *const crate::apple_system::mach::BlockHeader;
        let invoke: extern "C" fn(usize, Id, u32, Id, u32, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(copied, 0, 0, 0, 0, error);
        counted::release(error);
        crate::apple_system::mach::block_release(copied as *mut _);
    })));
}

extern "C" fn arcade_subscription_status(_: crate::apple_objects::runtime::Class, _: Sel, _nonce: u64, handler: usize) {
    if handler == 0 {
        return;
    }
    let error = store_unavailable_error();
    let copied = crate::apple_system::mach::block_copy(handler as *mut _) as usize;
    crate::apple::core_data::run_loop::post(crate::apple::core_data::run_loop::Work::Native(Box::new(move || {
        let header = copied as *const crate::apple_system::mach::BlockHeader;
        let invoke: extern "C" fn(usize, Id, u32, Id, u32, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(copied, 0, 0, 0, 0, error);
        counted::release(error);
        crate::apple_system::mach::block_release(copied as *mut _);
    })));
}

extern "C" fn arcade_repair(_: crate::apple_objects::runtime::Class, _: Sel) {}
