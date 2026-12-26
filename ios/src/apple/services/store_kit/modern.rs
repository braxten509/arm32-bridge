//! Modern StoreKit classes and constants: SKAdNetwork, reviews, discounts, and App Store overlays.
//!
//! Used by `super::register`. Implements `SKAdNetwork`, `SKAdImpression`, `SKProductDiscount`,
//! `SKProductSubscriptionPeriod`, `SKStoreReviewController`, `SKOverlay`,
//! `SKOverlayAppConfiguration`, and the SKAdNetwork string constants so games get offline
//! iPhone responses (asynchronous errors on store/ad callbacks, quiet no-op review prompts).
//!
//! Uses `super::{post, store_unavailable_error}`, `crate::apple::core_data::{collections,
//! run_loop, string}`, `crate::apple::screens::controls::{call_block_later_releasing, tell}`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::loader::symbols`.
//!
//! Main parts, in order: StoreKit ad-network string constants, `register`, property accessors,
//! `SKAdNetwork` and `SKAdImpression` handlers, `SKProductDiscount` and subscription period
//! getters, `SKStoreReviewController` handlers, and `SKOverlay` / configuration methods.

use super::{post, store_unavailable_error};
use crate::apple::core_data::collections;
use crate::apple::core_data::run_loop::Work;
use crate::apple::core_data::string;
use crate::apple::screens::controls::{call_block_later_releasing, tell};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::loader::symbols::{leak, Registry};

const OBJECT_INSTANCE_SIZE: usize = 8;

const AD_NETWORK_CONSTANTS: &[(&str, &str)] = &[
    (
        "SKStoreProductParameterAdNetworkAttributionSignature",
        "adNetworkAttributionSignature",
    ),
    ("SKStoreProductParameterAdNetworkNonce", "adNetworkNonce"),
    (
        "SKStoreProductParameterAdNetworkTimestamp",
        "adNetworkImpressionTimestamp",
    ),
    ("SKStoreProductParameterAdNetworkVersion", "adNetworkPayloadVersion"),
    ("SKAdNetworkCoarseConversionValueHigh", "high"),
    ("SKAdNetworkCoarseConversionValueMedium", "medium"),
    ("SKAdNetworkCoarseConversionValueLow", "low"),
];

/// Registers SKAdNetwork constants and modern StoreKit classes.
pub(super) fn register(registry: &mut Registry) {
    for (name, value) in AD_NETWORK_CONSTANTS {
        registry.data(name, leak(string::make(value)));
    }
    register_product_models();
    register_review_controller();
    register_ad_network();
    register_overlay();
}

fn register_product_models() {
    let period = define_class("SKProductSubscriptionPeriod", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        period,
        &[
            ("numberOfUnits", period_number_of_units as usize),
            ("unit", period_unit as usize),
        ],
    );

    let discount = define_class("SKProductDiscount", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        discount,
        &[
            ("price", discount_price as usize),
            ("priceLocale", discount_price_locale as usize),
            ("identifier", discount_identifier as usize),
            ("subscriptionPeriod", discount_subscription_period as usize),
            ("numberOfPeriods", discount_number_of_periods as usize),
            ("paymentMode", discount_payment_mode as usize),
            ("type", discount_type as usize),
        ],
    );
}

fn register_review_controller() {
    let controller = define_class("SKStoreReviewController", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        controller,
        &[
            ("requestReview", review_request as usize),
            ("requestReviewInScene:", review_request_in_scene as usize),
        ],
    );
}

fn register_ad_network() {
    let impression = define_class("SKAdImpression", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        impression,
        &[
            (
                "initWithSourceAppStoreItemIdentifier:advertisedAppStoreItemIdentifier:adNetworkIdentifier:adCampaignIdentifier:adImpressionIdentifier:timestamp:signature:version:",
                impression_init_full as usize,
            ),
            ("sourceAppStoreItemIdentifier", impression_source_app as usize),
            ("setSourceAppStoreItemIdentifier:", impression_set_source_app as usize),
            ("advertisedAppStoreItemIdentifier", impression_advertised_app as usize),
            (
                "setAdvertisedAppStoreItemIdentifier:",
                impression_set_advertised_app as usize,
            ),
            ("adNetworkIdentifier", impression_network_id as usize),
            ("setAdNetworkIdentifier:", impression_set_network_id as usize),
            ("adCampaignIdentifier", impression_campaign_id as usize),
            ("setAdCampaignIdentifier:", impression_set_campaign_id as usize),
            ("sourceIdentifier", impression_source_id as usize),
            ("setSourceIdentifier:", impression_set_source_id as usize),
            ("adImpressionIdentifier", impression_id as usize),
            ("setAdImpressionIdentifier:", impression_set_id as usize),
            ("adType", impression_ad_type as usize),
            ("setAdType:", impression_set_ad_type as usize),
            ("adDescription", impression_description as usize),
            ("setAdDescription:", impression_set_description as usize),
            ("adPurchaserName", impression_purchaser as usize),
            ("setAdPurchaserName:", impression_set_purchaser as usize),
            ("timestamp", impression_timestamp as usize),
            ("setTimestamp:", impression_set_timestamp as usize),
            ("signature", impression_signature as usize),
            ("setSignature:", impression_set_signature as usize),
            ("version", impression_version as usize),
            ("setVersion:", impression_set_version as usize),
            ("fidelityType", impression_fidelity as usize),
            ("setFidelityType:", impression_set_fidelity as usize),
        ],
    );

    let network = define_class("SKAdNetwork", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        network,
        &[
            ("registerAppForAdNetworkAttribution", ad_network_register as usize),
            ("updateConversionValue:", ad_network_update_value as usize),
            (
                "updatePostbackConversionValue:completionHandler:",
                ad_network_update_postback as usize,
            ),
            (
                "updatePostbackConversionValue:coarseValue:completionHandler:",
                ad_network_update_coarse as usize,
            ),
            (
                "updatePostbackConversionValue:coarseValue:lockWindow:completionHandler:",
                ad_network_update_coarse_locked as usize,
            ),
            ("startImpression:completionHandler:", ad_network_impression as usize),
            ("endImpression:completionHandler:", ad_network_impression as usize),
        ],
    );
}

fn register_overlay() {
    let _base = define_class("SKOverlayConfiguration", "NSObject", OBJECT_INSTANCE_SIZE);

    let configuration = define_class(
        "SKOverlayAppConfiguration",
        "SKOverlayConfiguration",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        configuration,
        &[
            ("initWithAppIdentifier:position:", config_init as usize),
            ("appIdentifier", config_app_id as usize),
            ("setAppIdentifier:", config_set_app_id as usize),
            ("campaignToken", config_campaign as usize),
            ("setCampaignToken:", config_set_campaign as usize),
            ("providerToken", config_provider as usize),
            ("setProviderToken:", config_set_provider as usize),
            ("customProductPageIdentifier", config_product_page as usize),
            ("setCustomProductPageIdentifier:", config_set_product_page as usize),
            ("latestReleaseID", config_release_id as usize),
            ("setLatestReleaseID:", config_set_release_id as usize),
            ("position", config_position as usize),
            ("setPosition:", config_set_position as usize),
            ("userDismissible", config_dismissible as usize),
            ("setUserDismissible:", config_set_dismissible as usize),
            ("setAdditionalValue:forKey:", config_set_additional_value as usize),
            ("additionalValueForKey:", config_additional_value as usize),
            ("setAdImpression:", config_set_ad_impression as usize),
        ],
    );

    let overlay = define_class("SKOverlay", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        overlay,
        &[("dismissOverlayInScene:", overlay_dismiss_in_scene as usize)],
    );
    methods(
        overlay,
        &[
            ("initWithConfiguration:", overlay_init as usize),
            ("configuration", overlay_configuration as usize),
            ("delegate", overlay_delegate as usize),
            ("setDelegate:", overlay_set_delegate as usize),
            ("presentInScene:", overlay_present as usize),
        ],
    );
}

define_property!(impression_source_app, impression_set_source_app, "sourceApp", id, 0);
define_property!(
    impression_advertised_app,
    impression_set_advertised_app,
    "advertisedApp",
    id,
    0
);
define_property!(impression_network_id, impression_set_network_id, "adNetworkId", copy, 0);
define_property!(
    impression_campaign_id,
    impression_set_campaign_id,
    "adCampaignId",
    id,
    0
);
define_property!(impression_source_id, impression_set_source_id, "sourceId", id, 0);
define_property!(impression_id, impression_set_id, "adImpressionId", copy, 0);
define_property!(impression_ad_type, impression_set_ad_type, "adType", copy, 0);
define_property!(
    impression_description,
    impression_set_description,
    "adDescription",
    copy,
    0
);
define_property!(
    impression_purchaser,
    impression_set_purchaser,
    "adPurchaserName",
    copy,
    0
);
define_property!(impression_timestamp, impression_set_timestamp, "timestamp", id, 0);
define_property!(impression_signature, impression_set_signature, "signature", copy, 0);
define_property!(impression_version, impression_set_version, "version", copy, 0);
define_property!(impression_fidelity, impression_set_fidelity, "fidelityType", id, 0);

define_property!(config_app_id, config_set_app_id, "appIdentifier", copy, 0);
define_property!(config_campaign, config_set_campaign, "campaignToken", copy, 0);
define_property!(config_provider, config_set_provider, "providerToken", copy, 0);
define_property!(
    config_product_page,
    config_set_product_page,
    "customProductPageIdentifier",
    copy,
    0
);
define_property!(config_release_id, config_set_release_id, "latestReleaseID", copy, 0);
define_property!(config_position, config_set_position, "position", isize, 0);
define_property!(
    config_dismissible,
    config_set_dismissible,
    "userDismissible",
    bool,
    true
);

define_property!(overlay_delegate, overlay_set_delegate, "delegate", assign, 0);

extern "C" fn period_number_of_units(this: Id, _: Sel) -> usize {
    property_get(this, "numberOfUnits").unwrap_or(0) as usize
}

extern "C" fn period_unit(this: Id, _: Sel) -> usize {
    property_get(this, "unit").unwrap_or(0) as usize
}

extern "C" fn discount_price(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "price").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let zero = collections::decimal_number(0);
    property_set_object(this, "price", zero);
    counted::release(zero);
    zero
}

extern "C" fn discount_price_locale(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "priceLocale").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    runtime::send(runtime::class_named("NSLocale"), "currentLocale", &[])
}

extern "C" fn discount_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "identifier").unwrap_or(0) as Id
}

extern "C" fn discount_subscription_period(this: Id, _: Sel) -> Id {
    property_get(this, "subscriptionPeriod").unwrap_or(0) as Id
}

extern "C" fn discount_number_of_periods(this: Id, _: Sel) -> usize {
    property_get(this, "numberOfPeriods").unwrap_or(0) as usize
}

extern "C" fn discount_payment_mode(this: Id, _: Sel) -> usize {
    property_get(this, "paymentMode").unwrap_or(0) as usize
}

extern "C" fn discount_type(this: Id, _: Sel) -> usize {
    property_get(this, "type").unwrap_or(0) as usize
}

extern "C" fn review_request(_: Class, _: Sel) {
    crate::log!("store: review prompt requested (ignored offline)");
}

extern "C" fn review_request_in_scene(_: Class, _: Sel, _scene: Id) {
    crate::log!("store: review prompt in scene requested (ignored offline)");
}

#[allow(clippy::too_many_arguments)]
extern "C" fn impression_init_full(
    this: Id,
    _: Sel,
    source_app: Id,
    advertised_app: Id,
    network_id: Id,
    campaign_id: Id,
    impression_id: Id,
    timestamp: Id,
    signature: Id,
    version: Id,
) -> Id {
    property_set_object(this, "sourceApp", source_app);
    property_set_object(this, "advertisedApp", advertised_app);
    impression_set_network_id(this, 0, network_id);
    property_set_object(this, "adCampaignId", campaign_id);
    impression_set_id(this, 0, impression_id);
    property_set_object(this, "timestamp", timestamp);
    impression_set_signature(this, 0, signature);
    impression_set_version(this, 0, version);
    this
}

extern "C" fn ad_network_register(_: Class, _: Sel) {
    crate::log!("store: SKAdNetwork registerAppForAdNetworkAttribution (no ad network here)");
}

extern "C" fn ad_network_update_value(_: Class, _: Sel, _value: isize) {}

fn answer_store_unavailable(handler: usize) {
    if handler == 0 {
        return;
    }
    let error = store_unavailable_error();
    call_block_later_releasing(handler, [error, 0, 0], vec![error]);
}

extern "C" fn ad_network_update_postback(_: Class, _: Sel, _fine_value: isize, handler: usize) {
    answer_store_unavailable(handler);
}

extern "C" fn ad_network_update_coarse(_: Class, _: Sel, _fine_value: isize, _coarse: Id, handler: usize) {
    answer_store_unavailable(handler);
}

extern "C" fn ad_network_update_coarse_locked(
    _: Class,
    _: Sel,
    _fine_value: isize,
    _coarse: Id,
    _lock_window: u8,
    handler: usize,
) {
    answer_store_unavailable(handler);
}

extern "C" fn ad_network_impression(_: Class, _: Sel, _impression: Id, handler: usize) {
    answer_store_unavailable(handler);
}

extern "C" fn config_init(this: Id, _: Sel, app_identifier: Id, position: isize) -> Id {
    config_set_app_id(this, 0, app_identifier);
    property_set(this, "position", position as u64);
    property_set(this, "userDismissible", 1);
    this
}

extern "C" fn config_set_additional_value(this: Id, _: Sel, value: Id, key: Id) {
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

extern "C" fn config_additional_value(this: Id, _: Sel, key: Id) -> Id {
    let existing = property_get(this, "additionalValues").unwrap_or(0) as Id;
    if existing == 0 || key == 0 {
        return 0;
    }
    collections::dictionary_get(existing, key)
}

extern "C" fn config_set_ad_impression(this: Id, _: Sel, impression: Id) {
    property_set_object(this, "adImpression", impression);
}

extern "C" fn overlay_init(this: Id, _: Sel, configuration: Id) -> Id {
    property_set_object(this, "configuration", configuration);
    this
}

extern "C" fn overlay_configuration(this: Id, _: Sel) -> Id {
    property_get(this, "configuration").unwrap_or(0) as Id
}

extern "C" fn overlay_dismiss_in_scene(_: Class, _: Sel, _scene: Id) {}

extern "C" fn overlay_present(this: Id, _: Sel, _scene: Id) {
    crate::log!("store: SKOverlay presentInScene requested; answering 'not available'");
    let overlay = counted::retain(this);
    post(Work::Native(Box::new(move || {
        let delegate = property_get(overlay, "delegate").unwrap_or(0) as Id;
        let error = store_unavailable_error();
        tell(delegate, "storeOverlay:didFailToLoadWithError:", &[overlay, error]);
        counted::release(error);
        counted::release(overlay);
    })));
}
