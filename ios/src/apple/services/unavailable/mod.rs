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
mod bluetooth_identifiers;
mod device_and_links;
mod location;
mod messaging;
mod metrics;
mod notification_items;
mod notification_triggers;
mod notifications;
mod owed_answers;
mod safari;
mod sign_in;
mod social_and_telephony;

#[cfg(test)]
mod social_and_telephony_tests;
#[cfg(test)]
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
    messaging::register(registry);
    location::register(registry);
    metrics::register();
    notifications::register();
    owed_answers::register();
    safari::register();
    sign_in::register(registry);
    social_and_telephony::register(registry);
}

pub(super) fn get_id(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

pub(super) extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}
