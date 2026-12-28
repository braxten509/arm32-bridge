//! Stand-ins for iOS services unavailable on this device (ads, mail, location, Safari, accounts).
//!
//! Used by `crate::apple::register`. Each framework answers the same way an iPhone does when
//! the service is unavailable or the user cancels: ads fail to load, mail/message/tweet sheets
//! cancel, location services report denied, Safari sheets close, and no accounts exist.
//!
//! Uses `crate::apple::shared::properties`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols::Registry`.
//!
//! Main parts, in order: submodule declarations, `register`, and shared delegate/property helpers.

mod absent_networks;
mod absent_services;
mod accounts;
mod ads;
mod authentication;
mod bluetooth_and_credentials;
mod bluetooth_identifiers;
mod compose_phone;
mod device_and_links;
mod local_auth_modern;
mod location;
mod location_modern;
mod messaging;
mod metrics;
mod notification_coding;
mod notification_delivery;
mod notification_items;
mod notification_local;
mod notification_phone;
mod notification_store;
mod notification_triggers;
mod notifications;
mod owed_answers;
mod safari;
mod safari_modern;
mod safari_page;
mod sign_in;
mod social_and_telephony;
mod telephony_modern;

#[cfg(feature = "own_tests")]
mod social_and_telephony_tests;
#[cfg(feature = "own_tests")]
mod unavailable_tests;

use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{Id, Sel};
use crate::loader::symbols::Registry;

/// Registers Accounts, AdSupport, AppTrackingTransparency, AuthenticationServices,
/// LocalAuthentication, CoreLocation, iAd, MessageUI, MetricKit, SafariServices, Social, and
/// CoreTelephony classes and constants.
pub fn register(registry: &mut Registry) {
    absent_services::register();
    absent_networks::register();
    accounts::register(registry);
    ads::register(registry);
    authentication::register(registry);
    bluetooth_identifiers::register();
    device_and_links::register();
    local_auth_modern::register();
    bluetooth_and_credentials::register(registry);
    messaging::register(registry);
    compose_phone::register();
    location::register(registry);
    location_modern::register();
    metrics::register();
    notifications::register();
    owed_answers::register();
    safari::register();
    safari_modern::register();
    sign_in::register(registry);
    social_and_telephony::register(registry);
    telephony_modern::register();
}

pub(super) fn get_id(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

pub(super) extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}
