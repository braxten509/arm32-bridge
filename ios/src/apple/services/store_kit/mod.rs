//! In-app purchases (StoreKit) as on an iPhone that can't reach the store.
//!
//! Used by `crate::apple::register`. Product requests and payments fail with Apple's
//! "cannot connect" error and restoring brings back nothing, so games carry on without the store.
//!
//! Uses `super::extras`, `crate::fw::{runloop, string}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, StoreKit error and transaction-state constants,
//! `register`, shared `post` run-loop dispatcher, and offline error helper.

mod missing_methods;
mod modern;
mod payments;
mod requests;
mod storage;
mod values;

#[cfg(feature = "own_tests")]
mod store_kit_tests;

use super::extras;
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::string;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{leak, Registry};

/// `SKErrorUnknown`: reported when StoreKit cannot reach the store.
pub(super) const SK_ERROR_UNKNOWN: isize = 0;

/// `SKPaymentTransactionState` values.
pub(super) const PURCHASING: isize = 0;
pub(super) const FAILED: isize = 2;

/// Registers StoreKit string constants, payment queue classes, and product/receipt requests.
pub fn register(registry: &mut Registry) {
    for (name, value) in [
        ("SKStoreProductParameterITunesItemIdentifier", "id"),
        ("SKStoreProductParameterAffiliateToken", "at"),
        ("SKStoreProductParameterCampaignToken", "ct"),
        ("SKStoreProductParameterProviderToken", "pt"),
        ("SKErrorDomain", "SKErrorDomain"),
    ] {
        registry.data(name, leak(string::make(value)));
    }
    requests::register();
    payments::register();
    modern::register(registry);
    values::register();
    missing_methods::register(registry);
}

/// Posts StoreKit callbacks to the main run loop, or to the active test loop while the own tests run.
///
/// Running test callbacks on the test thread's own loop prevents parallel tests
/// running the main loop from interleaving delivery order.
pub(super) fn post(work: Work) {
    #[cfg(feature = "own_tests")]
    if let Some(run_loop) = store_kit_tests::OWN_LOOP.with(|loop_cell| loop_cell.get()) {
        return run_loop::post_to(run_loop, work);
    }
    run_loop::post(work)
}

/// Builds the standard `SKErrorDomain` offline failure error.
pub(super) fn store_unavailable_error() -> Id {
    extras::error("SKErrorDomain", SK_ERROR_UNKNOWN, "Cannot connect to iTunes Store")
}
