//! In-app purchases (StoreKit) backed by a per-game owned-purchases file.
//!
//! Used by `crate::apple::register`. Reads `<game home>/owned-purchases.txt` (one product
//! identifier per line, `#` comments) so owned DLC answers product requests, restores cleanly,
//! and re-downloads for free while unowned items fail like an offline iPhone.
//!
//! Uses `super::extras`, `crate::fw::{runloop, string}`, and `crate::loader::symbols`.
//!
//! Main parts, in order: submodule declarations, StoreKit error and transaction-state constants,
//! `register`, shared `post` run-loop dispatcher, and offline error helper.

mod modern;
mod payments;
mod requests;
mod storage;

#[cfg(test)]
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
pub(super) const PURCHASED: isize = 1;
pub(super) const FAILED: isize = 2;
pub(super) const RESTORED: isize = 3;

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
}

/// Posts StoreKit callbacks to the main run loop, or to the active test loop under `cfg(test)`.
///
/// Running test callbacks on the test thread's own loop prevents parallel tests
/// running the main loop from interleaving delivery order.
pub(super) fn post(work: Work) {
    #[cfg(test)]
    if let Some(run_loop) = store_kit_tests::OWN_LOOP.with(|loop_cell| loop_cell.get()) {
        return run_loop::post_to(run_loop, work);
    }
    run_loop::post(work)
}

/// Builds the standard `SKErrorDomain` offline failure error.
pub(super) fn store_unavailable_error() -> Id {
    extras::error("SKErrorDomain", SK_ERROR_UNKNOWN, "Cannot connect to iTunes Store")
}
