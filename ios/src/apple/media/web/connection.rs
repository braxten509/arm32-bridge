//! `NSURLConnection` and `NSHTTPCookieStorage` implementations wired to `gamebridge_offline`.
//!
//! Used by `super::register` and tested by `super::web_tests`. Uses `super::request::request_url`,
//! `super::transport`, `super::super::media::make_callback`, `crate::apple::core_data`,
//! `crate::apple::shared::{object, properties, stubs}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! In `OfflineMode::Off`, every request fails with `NSURLErrorNotConnectedToInternet` (`-1009`)
//! just as before. In `Record` and `Offline` modes, synchronous, asynchronous block, and delegate
//! requests execute through the shared offline engine with full cancellation and response delivery.
//!
//! Main parts, in order: `register`, delegate retain/disconnect helpers, async delivery helpers,
//! `NSURLConnection` methods, and `NSHTTPCookieStorage` methods.

use std::sync::OnceLock;

use gamebridge_offline::{global_mode, OfflineMode, Response};

use super::super::media::make_callback;
use super::request::request_url;
use super::transport::{
    build_ns_http_response, execute_http, extract_ns_url_request, fetch_request_object, offline_error,
};
use crate::apple::core_data::{collections, data, run_loop, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::stubs::ignore_object;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

struct DelegateOutcome {
    connection: Id,
    url_object: Id,
    response: Option<Response>,
}

struct AsyncHandlerOutcome {
    handler: usize,
    url_object: Id,
    response: Option<Response>,
}

/// Registers `NSURLConnection` and `NSHTTPCookieStorage` and their offline/record handlers.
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
            ("canHandleRequest:", class_can_handle_request as usize),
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

// As Apple's NSURLConnectionInternal: -initWithInfo: retains the delegate and the connection
// (CFRetain), so a delegate only its connection holds lives until the last callback; the block of
// -_withConnectionDisconnectFromConnection: lets go of both after it (or at -cancel, after which
// the delegate hears nothing more).
fn hold_delegate(connection: Id, delegate: Id) {
    property_set(connection, "delegate", delegate as u64);
    property_set(connection, "cancelled", 0);
    if delegate != 0 {
        runtime::send(delegate, "retain", &[]);
        runtime::send(connection, "retain", &[]);
    }
}

/// Lets go of the delegate once so a second failure, completion, or cancel finds none.
fn disconnect(connection: Id) {
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    if delegate != 0 {
        property_set(connection, "delegate", 0);
        runtime::send(delegate, "release", &[]);
        runtime::send(connection, "release", &[]);
    }
}

fn is_cancelled(connection: Id) -> bool {
    property_get(connection, "cancelled").unwrap_or(0) != 0 || property_get(connection, "delegate").unwrap_or(0) == 0
}

fn deliver_delegate_outcome(raw: usize) {
    let outcome = unsafe { Box::from_raw(raw as *mut DelegateOutcome) };
    let connection = outcome.connection;
    if is_cancelled(connection) {
        return;
    }
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    if delegate == 0 {
        return;
    }
    if let Some(response) = outcome.response {
        let (ns_response, body) = build_ns_http_response(outcome.url_object, &response);
        if runtime::responds(delegate, "connection:didReceiveResponse:") {
            runtime::send(delegate, "connection:didReceiveResponse:", &[connection, ns_response]);
        }
        if is_cancelled(connection) {
            return;
        }
        if !body.is_empty() && runtime::responds(delegate, "connection:didReceiveData:") {
            let chunk = data::make(&body);
            runtime::send(delegate, "connection:didReceiveData:", &[connection, chunk]);
        }
        if is_cancelled(connection) {
            return;
        }
        if runtime::responds(delegate, "connectionDidFinishLoading:") {
            runtime::send(delegate, "connectionDidFinishLoading:", &[connection]);
        }
    } else if runtime::responds(delegate, "connection:didFailWithError:") {
        runtime::send(delegate, "connection:didFailWithError:", &[connection, offline_error()]);
    }
    disconnect(connection);
}

fn start_connection(connection: Id) {
    let request_object = property_get(connection, "request").unwrap_or(0) as Id;
    if let Some(protocol) = super::url_protocol::try_start_protocol(
        request_object,
        Box::new(move |response_object, body, error_object| {
            if response_object != 0 {
                crate::apple::shared::counted::keep(response_object);
            }
            if error_object != 0 {
                crate::apple::shared::counted::keep(error_object);
            }
            run_loop::post(run_loop::Work::Native(Box::new(move || {
                deliver_protocol_outcome(connection, response_object, body, error_object);
                if response_object != 0 {
                    crate::apple::shared::counted::release(response_object);
                }
                if error_object != 0 {
                    crate::apple::shared::counted::release(error_object);
                }
            })));
        }),
    ) {
        property_set(connection, "protocol", protocol as u64);
        return;
    }
    if global_mode() == OfflineMode::Off {
        let url = property_get(request_object, "url").unwrap_or(0) as Id;
        crate::log!("web request {} refused: offline", string::describe(url));
        let payload = Box::into_raw(Box::new(DelegateOutcome {
            connection,
            url_object: url,
            response: None,
        })) as usize;
        run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_delegate_outcome)));
        return;
    }

    let extracted = extract_ns_url_request(request_object);
    let Some((url_object, request)) = extracted else {
        let payload = Box::into_raw(Box::new(DelegateOutcome {
            connection,
            url_object: 0,
            response: None,
        })) as usize;
        run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_delegate_outcome)));
        return;
    };

    if global_mode() == OfflineMode::Record {
        let _ = std::thread::Builder::new().name("ios-url-conn".into()).spawn(move || {
            let response = execute_http(&request);
            let payload = Box::into_raw(Box::new(DelegateOutcome {
                connection,
                url_object,
                response,
            })) as usize;
            run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_delegate_outcome)));
        });
    } else {
        let response = execute_http(&request);
        let payload = Box::into_raw(Box::new(DelegateOutcome {
            connection,
            url_object,
            response,
        })) as usize;
        run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_delegate_outcome)));
    }
}

fn deliver_async_handler(raw: usize) {
    let outcome = unsafe { Box::from_raw(raw as *mut AsyncHandlerOutcome) };
    let header = outcome.handler as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    if let Some(response) = outcome.response {
        let (ns_response, body) = build_ns_http_response(outcome.url_object, &response);
        let ns_data = data::make(&body);
        invoke(outcome.handler, ns_response, ns_data, 0);
    } else {
        invoke(outcome.handler, 0, 0, offline_error());
    }
    // NSURLConnection lets go of its copy once the handler has run.
    block_release(outcome.handler as *mut BlockHeader);
}

extern "C" fn connection_init(this: Id, _selector: Sel, request: Id, delegate: Id) -> Id {
    property_set(this, "request", request as u64);
    hold_delegate(this, delegate);
    start_connection(this);
    this
}

extern "C" fn connection_init_start(this: Id, _selector: Sel, request: Id, delegate: Id, start: u8) -> Id {
    property_set(this, "request", request as u64);
    hold_delegate(this, delegate);
    if start != 0 {
        start_connection(this);
    }
    this
}

fn deliver_protocol_outcome(connection: Id, response_object: Id, body: Vec<u8>, error_object: Id) {
    let protocol = property_get(connection, "protocol").unwrap_or(0) as Id;
    if protocol != 0 {
        property_set(connection, "protocol", 0);
        crate::apple::shared::counted::release(protocol);
    }
    if is_cancelled(connection) {
        return;
    }
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    if delegate == 0 {
        disconnect(connection);
        return;
    }
    if error_object != 0 {
        if runtime::responds(delegate, "connection:didFailWithError:") {
            runtime::send(delegate, "connection:didFailWithError:", &[connection, error_object]);
        }
        disconnect(connection);
        return;
    }
    if response_object != 0 && runtime::responds(delegate, "connection:didReceiveResponse:") {
        runtime::send(
            delegate,
            "connection:didReceiveResponse:",
            &[connection, response_object],
        );
    }
    if is_cancelled(connection) {
        return;
    }
    if !body.is_empty() && runtime::responds(delegate, "connection:didReceiveData:") {
        let chunk = data::make(&body);
        runtime::send(delegate, "connection:didReceiveData:", &[connection, chunk]);
    }
    if is_cancelled(connection) {
        return;
    }
    if runtime::responds(delegate, "connectionDidFinishLoading:") {
        runtime::send(delegate, "connectionDidFinishLoading:", &[connection]);
    }
    disconnect(connection);
}

extern "C" fn connection_cancel(this: Id, _selector: Sel) {
    property_set(this, "cancelled", 1);
    let protocol = property_get(this, "protocol").unwrap_or(0) as Id;
    if protocol != 0 {
        property_set(this, "protocol", 0);
        super::url_protocol::stop_protocol(protocol);
    }
    disconnect(this);
}

extern "C" fn connection_with_request(class: Class, selector: Sel, request: Id, delegate: Id) -> Id {
    let object = runtime::alloc_instance(class);
    connection_init(object, selector, request, delegate)
}

/// Returns the request the connection was made with.
extern "C" fn connection_request(this: Id, _selector: Sel) -> Id {
    property_get(this, "request").unwrap_or(0) as Id
}

extern "C" fn connection_start(this: Id, _selector: Sel) {
    // A cancelled (or finished) connection has let go of its delegate.
    if !is_cancelled(this) {
        start_connection(this);
    }
}

extern "C" fn connection_send_sync(
    _class: Class,
    _selector: Sel,
    request: Id,
    response_out: *mut Id,
    error_out: *mut Id,
) -> Id {
    if let Some((url_object, response)) = fetch_request_object(request) {
        let (ns_response, body) = build_ns_http_response(url_object, &response);
        unsafe {
            if !response_out.is_null() {
                *response_out = ns_response;
            }
            if !error_out.is_null() {
                *error_out = 0;
            }
        }
        return data::make(&body);
    }
    let url = request_url(request, 0);
    crate::log!("web request {} refused: offline", string::describe(url));
    unsafe {
        if !response_out.is_null() {
            *response_out = 0;
        }
        if !error_out.is_null() {
            *error_out = offline_error();
        }
    }
    0
}

extern "C" fn connection_send_async(_class: Class, _selector: Sel, request: Id, _queue: Id, handler: usize) {
    let copied_handler = block_copy(handler as *mut BlockHeader) as usize;
    if global_mode() == OfflineMode::Off {
        let url = request_url(request, 0);
        crate::log!("web request {} refused: offline", string::describe(url));
        let payload = Box::into_raw(Box::new(AsyncHandlerOutcome {
            handler: copied_handler,
            url_object: url,
            response: None,
        })) as usize;
        run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_async_handler)));
        return;
    }

    let Some((url_object, parsed_request)) = extract_ns_url_request(request) else {
        let payload = Box::into_raw(Box::new(AsyncHandlerOutcome {
            handler: copied_handler,
            url_object: 0,
            response: None,
        })) as usize;
        run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_async_handler)));
        return;
    };

    if global_mode() == OfflineMode::Record {
        let _ = std::thread::Builder::new().name("ios-url-async".into()).spawn(move || {
            let response = execute_http(&parsed_request);
            let payload = Box::into_raw(Box::new(AsyncHandlerOutcome {
                handler: copied_handler,
                url_object,
                response,
            })) as usize;
            run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_async_handler)));
        });
    } else {
        let response = execute_http(&parsed_request);
        let payload = Box::into_raw(Box::new(AsyncHandlerOutcome {
            handler: copied_handler,
            url_object,
            response,
        })) as usize;
        run_loop::post(run_loop::Work::Block(make_callback(payload, deliver_async_handler)));
    }
}

extern "C" fn class_can_handle_request(_class: Class, _selector: Sel, request: Id) -> bool {
    if !gamebridge_offline::is_global_active() {
        return false;
    }
    extract_ns_url_request(request).is_some()
}

extern "C" fn ignore_two_objects(_this: Id, _selector: Sel, _first: Id, _second: Id) {}

/// Ignores challenge credentials because TLS verification runs in Android's native stack.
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
