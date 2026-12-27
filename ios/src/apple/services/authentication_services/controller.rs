//! `ASAuthorizationController`: asked to sign in, it answers that there is nothing to sign in with.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `screens::controls`, `services::extras`
//! and `super`'s error values.
//!
//! Main parts, in order: `register`, the controller's values, performing, and the web browser's
//! passkey manager.
//!
//! An Apple account request fails; a password or passkey request ends as if the player dismissed the
//! sheet; an AutoFill request waits silently, as it does on an iPhone with nothing to offer.

use super::{AUTHORIZATION_ERROR_DOMAIN, CANCELED, FAILED};
use crate::apple::core_data::collections;
use crate::apple::screens::controls::{call_block_later, call_block_later_releasing, later, tell};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// `ASAuthorizationWebBrowserPublicKeyCredentialManager.AuthorizationState.denied`.
const DENIED: usize = 1;

pub(super) fn register() {
    let controller = define_class("ASAuthorizationController", "NSObject", 8);
    methods(
        controller,
        &[
            ("initWithAuthorizationRequests:", init as usize),
            ("authorizationRequests", requests as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("presentationContextProvider", presentation as usize),
            ("setPresentationContextProvider:", set_presentation as usize),
            ("performRequests", perform as usize),
            ("performRequestsWithOptions:", perform_with_options as usize),
            ("performAutoFillAssistedRequests", perform_assisted as usize),
            ("cancel", cancel as usize),
        ],
    );
    let manager = define_class("ASAuthorizationWebBrowserPublicKeyCredentialManager", "NSObject", 8);
    methods(
        manager,
        &[
            ("authorizationStateForPlatformCredentials", browser_state as usize),
            ("requestAuthorizationForPublicKeyCredentials:", browser_ask as usize),
            (
                "platformCredentialsForRelyingParty:completionHandler:",
                browser_credentials as usize,
            ),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel, requests: Id) -> Id {
    let items = match requests {
        0 => Vec::new(),
        requests => collections::array_items(requests),
    };
    let copy = collections::array_from(&items);
    property_set_object(this, "authorizationRequests", copy);
    counted::release(copy);
    this
}

extern "C" fn requests(this: Id, _: Sel) -> Id {
    property_get(this, "authorizationRequests").unwrap_or(0) as Id
}

// The delegate and the presentation provider are weak on an iPhone, so they are not held.
extern "C" fn delegate(this: Id, _: Sel) -> Id {
    property_get(this, "delegate").unwrap_or(0) as Id
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

extern "C" fn presentation(this: Id, _: Sel) -> Id {
    property_get(this, "presentationContextProvider").unwrap_or(0) as Id
}

extern "C" fn set_presentation(this: Id, _: Sel, value: Id) {
    property_set(this, "presentationContextProvider", value as u64);
}

fn is_kind(object: Id, class: &str) -> bool {
    let class = runtime::class_named(class);
    runtime::send(object, "isKindOfClass:", &[class]) & 0xFF != 0
}

/// Whether any request needs an Apple account or a company's sign-in.
fn needs_account(controller: Id) -> bool {
    let list = property_get(controller, "authorizationRequests").unwrap_or(0) as Id;
    collections::array_items(list)
        .into_iter()
        .any(|request| is_kind(request, "ASAuthorizationOpenIDRequest"))
}

/// Tells the delegate, on the main run loop, that the sign-in ended with this error.
fn fail(this: Id, code: isize, why: &'static str) {
    let controller = counted::retain(this);
    later(move || {
        let delegate = property_get(controller, "delegate").unwrap_or(0) as Id;
        let error = extras::error(AUTHORIZATION_ERROR_DOMAIN, code, why);
        tell(
            delegate,
            "authorizationController:didCompleteWithError:",
            &[controller, error],
        );
        counted::release(error);
        counted::release(controller);
    });
}

extern "C" fn perform(this: Id, _: Sel) {
    crate::log!("authentication: a sign-in was asked for; no account is on this phone");
    if needs_account(this) {
        fail(this, FAILED, "No Apple account is signed in on this device.");
    } else {
        fail(this, CANCELED, "The sign-in was canceled.");
    }
}

extern "C" fn perform_with_options(this: Id, selector: Sel, _options: usize) {
    perform(this, selector);
}

extern "C" fn perform_assisted(this: Id, _: Sel) {
    property_set(this, "waiting", 1);
}

extern "C" fn cancel(this: Id, _: Sel) {
    if property_get(this, "waiting").unwrap_or(0) != 0 {
        property_set(this, "waiting", 0);
        fail(this, CANCELED, "The sign-in was canceled.");
    }
}

extern "C" fn browser_state(_this: Id, _: Sel) -> usize {
    DENIED
}

extern "C" fn browser_ask(_this: Id, _: Sel, completion: usize) {
    call_block_later(completion, [DENIED, 0, 0]);
}

extern "C" fn browser_credentials(_this: Id, _: Sel, _party: Id, completion: usize) {
    let none = collections::array_from(&[]);
    call_block_later_releasing(completion, [none as usize, 0, 0], vec![none]);
}
