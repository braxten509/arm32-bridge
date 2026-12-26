//! Functions whose answer a game waits for in a block, or finds in an error it is handed: all say no here.
//!
//! Saved website passwords, single-app mode, paying later, and keys kept in Apple's security chip.
//!
//! Used by `crate::apple::register`. Uses `crate::apple::shared::{counted, done_blocks}`, `super::extras`
//! (errors) and `crate::loader::symbols`.
//!
//! Main parts, in order: `register`, passwords, single-app mode and the like, and security keys.

use super::extras;
use crate::apple::shared::done_blocks;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::call_block;
use crate::loader::symbols::Registry;

const STATUS_DOMAIN: &str = "NSOSStatusErrorDomain";
/// `errSecItemNotFound` and `errSecMissingEntitlement`.
const NO_PASSWORD: isize = -25300;
const NOT_ENTITLED: isize = -34018;
/// `errSecUnimplemented`.
const NOT_POSSIBLE: isize = -4;

pub fn register(registry: &mut Registry) {
    macro_rules! functions {
        ($($name:literal: $function:expr),* $(,)?) => { $(registry.function($name, $function as usize);)* };
    }
    functions!(
        "SecRequestSharedWebCredential": no_saved_password, "SecAddSharedWebCredential": password_not_saved,
        "UIAccessibilityRequestGuidedAccessSession": no_single_app_mode,
        "UIGuidedAccessConfigureAccessibilityFeatures": no_feature_change, "PKPayLaterValidateAmount": no_paying_later,
        "MACaptionAppearanceExecuteBlockForProfileID": run_with_profile, "AXOpenSettingsFeature": no_settings_page,
        "SecKeyCreateRandomKey": refuse_second, "SecKeyCopyExternalRepresentation": refuse_second,
        "SecCertificateCopySerialNumberData": refuse_second, "SecKeyCreateSignature": refuse_fourth,
        "SecKeyCreateEncryptedData": refuse_fourth, "SecKeyCreateDecryptedData": refuse_fourth,
        "SecKeyCopyKeyExchangeResult": refuse_fifth,
    );
}

extern "C" fn no_saved_password(_domain: Id, _account: Id, block: usize) {
    let error = extras::error(STATUS_DOMAIN, NO_PASSWORD, "no matching items found");
    done_blocks::tell_words(block, [0, error, 0], vec![error]);
}

extern "C" fn password_not_saved(_domain: Id, _account: Id, _password: Id, block: usize) {
    let error = extras::error(STATUS_DOMAIN, NOT_ENTITLED, "The domain is not one of this app's own.");
    done_blocks::tell_words(block, [error, 0, 0], vec![error]);
}

// ----- Single-app mode, paying later, subtitle looks, settings pages -----

extern "C" fn no_single_app_mode(_on: bool, block: usize) {
    done_blocks::tell_words(block, [0; 3], Vec::new());
}

extern "C" fn no_feature_change(_features: usize, _on: bool, block: usize) {
    let error = extras::error(
        "UIAccessibilityGuidedAccessErrorDomain",
        0,
        "Single-app mode is not available.",
    );
    done_blocks::tell_words(block, [0, error, 0], vec![error]);
}

extern "C" fn no_paying_later(_amount: Id, _currency: Id, block: usize) {
    done_blocks::tell_words(block, [0; 3], Vec::new());
}

unsafe extern "C" fn run_with_profile(_profile: Id, block: usize) {
    if block != 0 {
        call_block(block);
    }
}

extern "C" fn no_settings_page(_feature: isize, block: usize) {
    let error = extras::error(STATUS_DOMAIN, NOT_POSSIBLE, "This settings page can't be opened.");
    done_blocks::tell_words(block, [error, 0, 0], vec![error]);
}

// ----- Security keys: nothing comes back, and the error the game reads next is there -----

unsafe fn refuse(error: *mut Id) -> usize {
    if !error.is_null() {
        *error = extras::error(STATUS_DOMAIN, NOT_POSSIBLE, "Function or operation not implemented.");
    }
    0
}

unsafe extern "C" fn refuse_second(_: usize, error: *mut Id) -> usize {
    refuse(error)
}

unsafe extern "C" fn refuse_fourth(_: usize, _: usize, _: usize, error: *mut Id) -> usize {
    refuse(error)
}

unsafe extern "C" fn refuse_fifth(_: usize, _: usize, _: usize, _: usize, error: *mut Id) -> usize {
    refuse(error)
}
