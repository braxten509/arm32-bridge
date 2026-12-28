//! AuthenticationServices: sign-in requests, passkeys, password identities and web sign-in.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `crate::apple::core_data`, `services::extras`,
//! `screens::controls` and the loader. No Apple account or password manager is here, so every sign-in
//! ends with the error Apple documents for that, never with a made-up account.
//!
//! Main parts, in order: error values, `register`, and helpers the parts share.

mod button;
mod controller;
mod credentials;
mod extension_classes;
mod identities;
mod requests;
mod web_session;
mod web_session_page;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::{leak, Registry};

/// `ASAuthorizationErrorDomain`.
const AUTHORIZATION_ERROR_DOMAIN: &str = "com.apple.AuthenticationServices.AuthorizationError";
/// `ASAuthorizationErrorCanceled`: what a sheet answers when it is dismissed.
const CANCELED: isize = 1001;
/// `ASAuthorizationErrorFailed`.
const FAILED: isize = 1004;

/// Registers every class, constant and function of the framework.
pub fn register(registry: &mut Registry) {
    registry.data("ASAuthorizationScopeEmail", leak(string::make("email")));
    requests::register(registry);
    credentials::register();
    identities::register();
    controller::register();
    web_session::register();
    extension_classes::register();
    button::register();
}

/// A new object of a class, autoreleased, with these object properties set.
fn made(class: &str, values: &[(&'static str, Id)]) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    for &(key, value) in values {
        property_set_object(object, key, value);
    }
    counted::autorelease(object)
}

/// Gives a list property the empty list it starts with on an iPhone.
fn start_empty(object: Id, key: &'static str) {
    let empty = collections::array_from(&[]);
    property_set_object(object, key, empty);
    counted::release(empty);
}
