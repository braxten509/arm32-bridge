//! `ASWebAuthenticationSession`: a web sign-in that ends as if the player canceled it.
//!
//! Used by `super::register`. Uses `crate::apple::shared`, `crate::apple::core_data::string`,
//! `screens::controls`, `services::extras` and the block functions.
//!
//! Main parts, in order: `register`, the session, and the description of the address that ends it.
//!
//! The web view here cannot run a sign-in page, so starting answers with the canceled-login error.

use crate::apple::core_data::string;
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const ERROR_DOMAIN: &str = "com.apple.AuthenticationServices.WebAuthenticationSession";
/// `ASWebAuthenticationSessionErrorCodeCanceledLogin`.
const CANCELED_LOGIN: isize = 1;

pub(super) fn register() {
    let session = define_class("ASWebAuthenticationSession", "NSObject", 8);
    counted::count_class(session);
    methods(
        session,
        &[
            ("initWithURL:callbackURLScheme:completionHandler:", init as usize),
            ("initWithURL:callback:completionHandler:", init_with_callback as usize),
            ("presentationContextProvider", presentation as usize),
            ("setPresentationContextProvider:", set_presentation as usize),
            ("prefersEphemeralWebBrowserSession", ephemeral as usize),
            ("setPrefersEphemeralWebBrowserSession:", set_ephemeral as usize),
            ("additionalHeaderFields", headers as usize),
            ("setAdditionalHeaderFields:", set_headers as usize),
            ("canStart", can_start as usize),
            ("start", start as usize),
            ("cancel", cancel as usize),
        ],
    );
    let callback = define_class("ASWebAuthenticationSessionCallback", "NSObject", 8);
    class_methods(
        callback,
        &[
            ("callbackWithCustomScheme:", with_scheme as usize),
            ("callbackWithHTTPSHost:path:", with_host as usize),
        ],
    );
    methods(callback, &[("matchesURL:", matches_address as usize)]);
}

/// Swaps the kept copy of the completion handler, giving back the one before.
fn replace_handler(this: Id, handler: usize) -> usize {
    let previous = property_get(this, "completionHandler").unwrap_or(0) as usize;
    let copied = match handler {
        0 => 0,
        handler => block_copy(handler as *mut BlockHeader) as usize,
    };
    property_set(this, "completionHandler", copied as u64);
    previous
}

fn cleanup(this: Id) {
    let previous = replace_handler(this, 0);
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
    for key in ["url", "callbackURLScheme", "callback", "additionalHeaderFields"] {
        property_set_object(this, key, 0);
    }
}

fn keep(this: Id, url: Id, handler: usize) {
    counted::track(this, cleanup);
    property_set_object(this, "url", url);
    let previous = replace_handler(this, handler);
    if previous != 0 {
        block_release(previous as *mut BlockHeader);
    }
}

extern "C" fn init(this: Id, _: Sel, url: Id, scheme: Id, handler: usize) -> Id {
    keep(this, url, handler);
    property_set_object(this, "callbackURLScheme", scheme);
    this
}

extern "C" fn init_with_callback(this: Id, _: Sel, url: Id, callback: Id, handler: usize) -> Id {
    keep(this, url, handler);
    property_set_object(this, "callback", callback);
    this
}

extern "C" fn presentation(this: Id, _: Sel) -> Id {
    property_get(this, "presentationContextProvider").unwrap_or(0) as Id
}

extern "C" fn set_presentation(this: Id, _: Sel, value: Id) {
    property_set(this, "presentationContextProvider", value as u64);
}

extern "C" fn ephemeral(this: Id, _: Sel) -> bool {
    property_get(this, "prefersEphemeralWebBrowserSession").unwrap_or(0) != 0
}

extern "C" fn set_ephemeral(this: Id, _: Sel, value: bool) {
    property_set(this, "prefersEphemeralWebBrowserSession", u64::from(value));
}

extern "C" fn headers(this: Id, _: Sel) -> Id {
    property_get(this, "additionalHeaderFields").unwrap_or(0) as Id
}

extern "C" fn set_headers(this: Id, _: Sel, value: Id) {
    property_set_object(this, "additionalHeaderFields", value);
}

/// A session with a handler left has not been started or canceled yet.
extern "C" fn can_start(this: Id, _: Sel) -> bool {
    property_get(this, "completionHandler").unwrap_or(0) != 0
}

/// Ends the session: `void (^)(NSURL *, NSError *)`, later and on the main queue.
fn end(this: Id) -> bool {
    let handler = replace_handler(this, 0);
    if handler == 0 {
        return false;
    }
    let error = extras::error(ERROR_DOMAIN, CANCELED_LOGIN, "Authentication session was canceled.");
    call_block_later_releasing(handler, [0, error, 0], vec![error]);
    block_release(handler as *mut BlockHeader);
    true
}

extern "C" fn start(this: Id, _: Sel) -> bool {
    crate::log!("authentication: a web sign-in was started; its page cannot be shown, so it is canceled");
    end(this)
}

extern "C" fn cancel(this: Id, _: Sel) {
    end(this);
}

fn callback_with(class: Class, values: &[(&'static str, Id)]) -> Id {
    let callback = runtime::alloc_instance(class);
    for &(key, value) in values {
        property_set_object(callback, key, value);
    }
    counted::autorelease(callback)
}

extern "C" fn with_scheme(this: Class, _: Sel, scheme: Id) -> Id {
    callback_with(this, &[("scheme", scheme)])
}

extern "C" fn with_host(this: Class, _: Sel, host: Id, path: Id) -> Id {
    callback_with(this, &[("host", host), ("path", path)])
}

/// The text a method of an address answers, empty for none.
fn part(address: Id, name: &str) -> String {
    match runtime::send(address, name, &[]) {
        0 => String::new(),
        text => string::get(text),
    }
}

/// Schemes and hosts compare without case; an HTTPS callback also needs the same path.
extern "C" fn matches_address(this: Id, _: Sel, address: Id) -> bool {
    if address == 0 {
        return false;
    }
    let kept = |key: &'static str| match property_get(this, key).unwrap_or(0) as Id {
        0 => None,
        text => Some(string::get(text)),
    };
    let scheme = part(address, "scheme");
    if let Some(wanted) = kept("scheme") {
        return scheme.eq_ignore_ascii_case(&wanted);
    }
    scheme.eq_ignore_ascii_case("https")
        && kept("host").is_some_and(|host| part(address, "host").eq_ignore_ascii_case(&host))
        && kept("path").is_some_and(|path| part(address, "path") == path)
}
