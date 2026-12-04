//! Offline `NSURLConnection` and empty `NSHTTPCookieStorage` stand-ins.
//!
//! Used by `super::register` and tested by `super::web_tests`. Uses `super::request::request_url`,
//! `super::super::media::make_callback`, `crate::apple::services::extras`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`,
//! `crate::apple_system::mach`, and `crate::fw::{collections, runloop, string}`.
//!
//! Main parts, in order: offline error constant, `register`, delegate retain/disconnect helpers,
//! `NSURLConnection` methods, and `NSHTTPCookieStorage` methods.

use super::super::media::make_callback;
use super::request::request_url;
use crate::apple::core_data::collections;
use crate::apple::core_data::run_loop;
use crate::apple::core_data::string;
use crate::apple::services::extras;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs::ignore_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};
use std::sync::OnceLock;

const NOT_CONNECTED: isize = -1009;

/// Registers `NSURLConnection` and `NSHTTPCookieStorage` and their offline handlers.
pub(super) fn register() {
    let connection = define_class("NSURLConnection", "NSObject", 8);
    class_methods(
        connection,
        &[
            ("connectionWithRequest:delegate:", connection_with_request as usize),
            (
                "sendSynchronousRequest:returningResponse:error:",
                connection_send_sync as usize,
            ),
            (
                "sendAsynchronousRequest:queue:completionHandler:",
                connection_send_async as usize,
            ),
            ("canHandleRequest:", class_cannot_handle_request as usize),
        ],
    );
    methods(
        connection,
        &[
            ("initWithRequest:delegate:", connection_init as usize),
            (
                "initWithRequest:delegate:startImmediately:",
                connection_init_start as usize,
            ),
            ("start", connection_start as usize),
            ("currentRequest", connection_request as usize),
            ("originalRequest", connection_request as usize),
            ("cancel", connection_cancel as usize),
            ("scheduleInRunLoop:forMode:", ignore_two_objects as usize),
            ("unscheduleFromRunLoop:forMode:", ignore_two_objects as usize),
            (
                "useCredential:forAuthenticationChallenge:",
                connection_answer_challenge as usize,
            ),
            (
                "continueWithoutCredentialForAuthenticationChallenge:",
                ignore_object as usize,
            ),
            ("cancelAuthenticationChallenge:", ignore_object as usize),
            (
                "performDefaultHandlingForAuthenticationChallenge:",
                ignore_object as usize,
            ),
            ("rejectProtectionSpaceAndContinueWithChallenge:", ignore_object as usize),
        ],
    );

    let cookies = define_class("NSHTTPCookieStorage", "NSObject", 8);
    class_methods(cookies, &[("sharedHTTPCookieStorage", cookie_storage as usize)]);
    methods(
        cookies,
        &[
            ("cookies", no_cookies as usize),
            ("cookiesForURL:", no_cookies_for as usize),
            ("deleteCookie:", ignore_object as usize),
            ("setCookie:", ignore_object as usize),
        ],
    );
}

fn offline_error() -> Id {
    extras::error(
        "NSURLErrorDomain",
        NOT_CONNECTED,
        "The Internet connection appears to be offline.",
    )
}

// As Apple's NSURLConnectionInternal: -initWithInfo: retains the delegate and the connection
// (CFRetain), so a delegate only its connection holds lives until the last callback; the block of
// -_withConnectionDisconnectFromConnection: lets go of both after it (or at -cancel, after which
// the delegate hears nothing more).
fn hold_delegate(connection: Id, delegate: Id) {
    property_set(connection, "delegate", delegate as u64);
    if delegate != 0 {
        runtime::send(delegate, "retain", &[]);
        runtime::send(connection, "retain", &[]);
    }
}

/// Lets go of the delegate once so a second failure or cancel finds none.
fn disconnect(connection: Id) {
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    if delegate != 0 {
        property_set(connection, "delegate", 0);
        runtime::send(delegate, "release", &[]);
        runtime::send(connection, "release", &[]);
    }
}

fn report_failure(connection: Id) {
    let url = property_get(property_get(connection, "request").unwrap_or(0) as Id, "url").unwrap_or(0) as Id;
    crate::log!("web request {} refused: offline", string::describe(url));
    let block = make_callback(connection, |connection| {
        let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "connection:didFailWithError:") {
            runtime::send(delegate, "connection:didFailWithError:", &[connection, offline_error()]);
        }
        disconnect(connection);
    });
    run_loop::post(run_loop::Work::Block(block));
}

extern "C" fn connection_init(this: Id, _selector: Sel, request: Id, delegate: Id) -> Id {
    property_set(this, "request", request as u64);
    hold_delegate(this, delegate);
    report_failure(this);
    this
}

extern "C" fn connection_init_start(this: Id, _selector: Sel, request: Id, delegate: Id, start: u8) -> Id {
    property_set(this, "request", request as u64);
    hold_delegate(this, delegate);
    if start != 0 {
        report_failure(this);
    }
    this
}

extern "C" fn connection_cancel(this: Id, _selector: Sel) {
    disconnect(this);
}

extern "C" fn connection_with_request(class: Class, selector: Sel, request: Id, delegate: Id) -> Id {
    let object = runtime::alloc_instance(class);
    connection_init(object, selector, request, delegate)
}

/// Returns the request the connection was made with, since redirects are never followed.
extern "C" fn connection_request(this: Id, _selector: Sel) -> Id {
    property_get(this, "request").unwrap_or(0) as Id
}

extern "C" fn connection_start(this: Id, _selector: Sel) {
    // A cancelled (or finished) connection has let go of its delegate.
    if property_get(this, "delegate").unwrap_or(0) != 0 {
        report_failure(this);
    }
}

extern "C" fn connection_send_sync(
    _class: Class,
    _selector: Sel,
    request: Id,
    response: *mut Id,
    error: *mut Id,
) -> Id {
    let url = request_url(request, 0);
    crate::log!("web request {} refused: offline", string::describe(url));
    unsafe {
        if !response.is_null() {
            *response = 0;
        }
        if !error.is_null() {
            *error = offline_error();
        }
    }
    0
}

extern "C" fn connection_send_async(_class: Class, _selector: Sel, request: Id, _queue: Id, handler: usize) {
    let url = request_url(request, 0);
    crate::log!("web request {} refused: offline", string::describe(url));
    let handler = block_copy(handler as *mut BlockHeader) as usize;
    let block = make_callback(handler, |handler| {
        let header = handler as *const BlockHeader;
        let invoke: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
        invoke(handler, 0, 0, offline_error());
        // NSURLConnection lets go of its copy once the handler has run.
        block_release(handler as *mut BlockHeader);
    });
    run_loop::post(run_loop::Work::Block(block));
}

extern "C" fn class_cannot_handle_request(_class: Class, _selector: Sel, _request: Id) -> bool {
    false
}

extern "C" fn ignore_two_objects(_this: Id, _selector: Sel, _first: Id, _second: Id) {}

/// Ignores challenge credentials because the offline request has already failed.
extern "C" fn connection_answer_challenge(_this: Id, _selector: Sel, _credential: Id, _challenge: Id) {}

extern "C" fn cookie_storage(_class: Class, _selector: Sel) -> Id {
    static STORAGE: OnceLock<Id> = OnceLock::new();
    *STORAGE.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSHTTPCookieStorage")))
}

extern "C" fn no_cookies(_this: Id, _selector: Sel) -> Id {
    collections::array_from(&[])
}

extern "C" fn no_cookies_for(_this: Id, _selector: Sel, _url: Id) -> Id {
    collections::array_from(&[])
}
