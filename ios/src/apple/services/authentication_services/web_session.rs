//! `ASWebAuthenticationSession`: a web sign-in in a page over the game, or, with no web viewer, canceled.
//!
//! Used by `super::register`. Uses `super::web_session_page`, `crate::apple::shared`,
//! `crate::apple::core_data::string`, `screens::controls`, `services::extras` and the block functions.
//!
//! Main parts, in order: `register`, the session, and the description of the address that ends it.
//!
//! Where the phone app shows web pages the sign-in runs there and its callback address comes back to the game.
//! Elsewhere, as on the PC, starting answers with the canceled-login error.
//!
//! A session without a presentation context provider, in an app built for iOS 13 or later, cannot start: as
//! on an iPhone, `start` calls the handler at once with the context error and answers no.

use super::web_session_page;
use crate::apple::core_data::string;
use crate::apple::core_data::system_version::sdk_of_app;
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::screens::web_pages;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const ERROR_DOMAIN: &str = "com.apple.AuthenticationServices.WebAuthenticationSession";
/// `ASWebAuthenticationSessionErrorCodeCanceledLogin`.
const CANCELED_LOGIN: isize = 1;
/// `ASWebAuthenticationSessionErrorCodePresentationContextNotProvided`.
const NO_CONTEXT: isize = 2;
/// The first SDK whose apps must say where the sign-in is shown.
const PROVIDING_SDK: u32 = 13;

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
            ("safariViewControllerDidFinish:", page_closed as usize),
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

/// A session starts once: not after `start` or `cancel`.
extern "C" fn can_start(this: Id, _: Sel) -> bool {
    is_waiting(this) && !has_started(this) && !lacks_context(this)
}

fn has_started(this: Id) -> bool {
    property_get(this, "started").unwrap_or(0) != 0
}

fn lacks_context(this: Id) -> bool {
    presentation(this, 0) == 0 && sdk_of_app().is_none_or(|major| major >= PROVIDING_SDK)
}

/// Calls the handler inside `start`, with the context error.
fn fail_without_context(this: Id) {
    let handler = replace_handler(this, 0);
    if handler == 0 {
        return;
    }
    let error = extras::error_with_debug_description(ERROR_DOMAIN, NO_CONTEXT, None);
    let header = handler as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    invoke(handler, 0, error);
    block_release(handler as *mut BlockHeader);
}

/// Whether the session still waits for its end.
pub(super) fn is_waiting(this: Id) -> bool {
    property_get(this, "completionHandler").unwrap_or(0) != 0
}

/// Whether this address is the one the sign-in ends at.
pub(super) fn is_callback(this: Id, address: Id) -> bool {
    if address == 0 {
        return false;
    }
    match property_get(this, "callback").unwrap_or(0) as Id {
        0 => {
            let scheme = property_get(this, "callbackURLScheme").unwrap_or(0) as Id;
            scheme != 0 && part(address, "scheme").eq_ignore_ascii_case(&string::get(scheme))
        }
        callback => matches_address(callback, 0, address),
    }
}

/// Ends the session: `void (^)(NSURL *, NSError *)`, later and on the main queue, with the address it came to,
/// or (0) as canceled.
pub(super) fn finish(this: Id, address: Id) -> bool {
    let handler = replace_handler(this, 0);
    if handler == 0 {
        return false;
    }
    let (address, error) = match address {
        0 => (
            0,
            extras::error(ERROR_DOMAIN, CANCELED_LOGIN, "Authentication session was canceled."),
        ),
        address => (counted::retain(address), 0),
    };
    let made = [address, error].into_iter().filter(|&object| object != 0).collect();
    call_block_later_releasing(handler, [address, error, 0], made);
    block_release(handler as *mut BlockHeader);
    web_session_page::close(this);
    true
}

extern "C" fn start(this: Id, _: Sel) -> bool {
    if lacks_context(this) {
        fail_without_context(this);
        return false;
    }
    if web_pages::is_available() {
        // A second start is refused, and the first one's question or page stays the only one.
        let starts = is_waiting(this) && !has_started(this);
        if starts {
            property_set(this, "started", 1);
            web_session_page::start(this);
        }
        return starts;
    }
    crate::log!("authentication: a web sign-in was started; its page cannot be shown, so it is canceled");
    finish(this, 0)
}

extern "C" fn cancel(this: Id, _: Sel) {
    if !lacks_context(this) {
        finish(this, 0);
    }
}

/// The player pressed "Done" on the sign-in page.
extern "C" fn page_closed(this: Id, _: Sel, _page: Id) {
    finish(this, 0);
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
