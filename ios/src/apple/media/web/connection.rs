//! `NSURLConnection` and `NSHTTPCookieStorage` implementations wired to `gamebridge_offline`.
//!
//! Used by `super::register` and tested by `super::web_tests`. Uses `super::request::request_url`,
//! `super::transport`, `super::super::media::make_callback`, `crate::apple::core_data`,
//! `crate::apple::shared::{counted, object, properties, stubs}`, `crate::apple_objects::runtime`, and
//! `crate::apple_system::mach`.
//!
//! In `OfflineMode::Off`, every request fails with `NSURLErrorNotConnectedToInternet` (`-1009`)
//! just as before. In `Record` and `Offline` modes, synchronous, asynchronous block, and delegate
//! requests execute through the shared offline engine with full cancellation and response delivery.
//!
//! Main parts, in order: `register`, delegate retain/disconnect helpers, async delivery helpers,
//! `NSURLConnection` methods, and `NSHTTPCookieStorage` methods.

use std::sync::OnceLock;

use gamebridge_offline::{global_mode, OfflineMode, Request, Response};

use super::connection_schedule as schedule;
use super::conversation::{converse_asking, follow, Jar};
use super::redirects::{ask_connection_delegate, connection_goes_on, go_on_unasked, CURRENT_REQUEST, WILL_SEND};
use super::request::request_url;
use super::session_pieces::Download;
use super::session_transfer::{self, Failure, CHUNK_BYTES};
use super::transport::{
    build_ns_http_response, data_from_response, execute_http, extract_ns_url_request, extract_url_string,
    fetch_request_object, offline_error, response_object,
};
use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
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
            ("currentRequest", connection_current_request as usize),
            ("originalRequest", connection_request as usize),
            ("cancel", connection_cancel as usize),
            ("scheduleInRunLoop:forMode:", schedule::add as usize),
            ("unscheduleFromRunLoop:forMode:", schedule::remove as usize),
            ("setDelegateQueue:", schedule::set_queue as usize),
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
    schedule::finish(connection);
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    if delegate != 0 {
        property_set(connection, "delegate", 0);
        runtime::send(delegate, "release", &[]);
        runtime::send(connection, "release", &[]);
    }
}

pub(super) fn is_cancelled(connection: Id) -> bool {
    property_get(connection, "cancelled").unwrap_or(0) != 0 || property_get(connection, "delegate").unwrap_or(0) == 0
}

/// Delivers response headers for a streamed `NSURLConnection`, returning whether chunks are wanted.
pub(super) fn stream_headers_arrived(
    connection: Id,
    url_object: Id,
    answer: &Response,
    expected: Option<u64>,
) -> Option<bool> {
    if is_cancelled(connection) {
        return None;
    }
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    let wants_data = delegate != 0 && runtime::responds(delegate, "connection:didReceiveData:");
    let answer = answer.clone();
    schedule::deliver(connection, move || {
        if is_cancelled(connection) {
            return;
        }
        let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "connection:didReceiveResponse:") {
            let ns_response = counted::autorelease(response_object(url_object, &answer, expected));
            runtime::send(delegate, "connection:didReceiveResponse:", &[connection, ns_response]);
        }
    });
    (!is_cancelled(connection)).then_some(wants_data)
}

/// Delivers one streamed data chunk to `connection:didReceiveData:` with bounded backpressure.
pub(super) fn stream_chunk_arrived(connection: Id, chunk: Vec<u8>) -> bool {
    if is_cancelled(connection) {
        return false;
    }
    if chunk.is_empty() {
        return true;
    }
    schedule::deliver_bounded(connection, move || {
        if is_cancelled(connection) {
            return;
        }
        let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "connection:didReceiveData:") {
            let piece = counted::autorelease(data::make(&chunk));
            runtime::send(delegate, "connection:didReceiveData:", &[connection, piece]);
        }
    })
}

/// Completes a streamed `NSURLConnection` transfer.
fn stream_finished(connection: Id) {
    schedule::deliver(connection, move || {
        if is_cancelled(connection) {
            return;
        }
        let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
        if delegate != 0 && runtime::responds(delegate, "connectionDidFinishLoading:") {
            runtime::send(delegate, "connectionDidFinishLoading:", &[connection]);
        }
        disconnect(connection);
    });
}

fn deliver_delegate_outcome(outcome: DelegateOutcome) {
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
        let ns_response = counted::autorelease(ns_response);
        if runtime::responds(delegate, "connection:didReceiveResponse:") {
            runtime::send(delegate, "connection:didReceiveResponse:", &[connection, ns_response]);
        }
        if is_cancelled(connection) {
            return;
        }
        if !body.is_empty() && runtime::responds(delegate, "connection:didReceiveData:") {
            let chunk = counted::autorelease(data::make(&body));
            runtime::send(delegate, "connection:didReceiveData:", &[connection, chunk]);
        }
        if is_cancelled(connection) {
            return;
        }
        if runtime::responds(delegate, "connectionDidFinishLoading:") {
            runtime::send(delegate, "connectionDidFinishLoading:", &[connection]);
        }
    } else if runtime::responds(delegate, "connection:didFailWithError:") {
        runtime::send(
            delegate,
            "connection:didFailWithError:",
            &[connection, counted::autorelease(offline_error())],
        );
    }
    disconnect(connection);
}

fn deliver_offline_streamed(connection: Id, url_object: Id, response: Response) {
    let Ok((mut reader, known)) = gamebridge_offline::response_reader::response_reader(&response) else {
        schedule::deliver(connection, move || {
            deliver_delegate_outcome(DelegateOutcome {
                connection,
                url_object,
                response: None,
            });
        });
        return;
    };
    let gate = schedule::gate(connection);
    let started_mark = gate.active_now();
    let limit = std::time::Duration::from_secs(3600);
    let Ok((first, eof)) = session_transfer::read_up_to(&mut reader, CHUNK_BYTES, Some((&gate, started_mark)), limit)
    else {
        schedule::deliver(connection, move || {
            deliver_delegate_outcome(DelegateOutcome {
                connection,
                url_object,
                response: None,
            });
        });
        return;
    };
    let expected = if eof { Some(first.len() as u64) } else { known };
    let Some(wants_data) = stream_headers_arrived(connection, url_object, &response, expected) else {
        return;
    };
    if wants_data && !first.is_empty() && !stream_chunk_arrived(connection, first) {
        return;
    }
    if !eof && wants_data {
        loop {
            match session_transfer::read_up_to(&mut reader, CHUNK_BYTES, Some((&gate, started_mark)), limit) {
                Ok((piece, done)) => {
                    if !piece.is_empty() && !stream_chunk_arrived(connection, piece) {
                        return;
                    }
                    if done {
                        break;
                    }
                }
                Err(_) => {
                    schedule::deliver(connection, move || {
                        deliver_delegate_outcome(DelegateOutcome {
                            connection,
                            url_object,
                            response: None,
                        });
                    });
                    return;
                }
            }
        }
    }
    stream_finished(connection);
}

fn start_connection(connection: Id) {
    if !schedule::start(connection) {
        return;
    }
    let request_object = property_get(connection, "request").unwrap_or(0) as Id;
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    if delegate == 0 || !runtime::responds(delegate, WILL_SEND) {
        load(connection, request_object, false);
        return;
    }
    // Apple asks such a delegate before the first question too, with no response yet.
    schedule::deliver(connection, move || {
        match ask_connection_delegate(connection, request_object, 0) {
            Some(request) if !is_cancelled(connection) => load(connection, request, true),
            _ => disconnect(connection),
        }
    });
}

/// Sends a connection's request; one that `asks` has a delegate that decides about redirects.
fn load(connection: Id, request_object: Id, asks: bool) {
    if super::url_protocol::try_start_protocol(
        connection,
        request_object,
        Box::new(move |response_object, body, error_object| {
            if response_object != 0 {
                crate::apple::shared::counted::keep(response_object);
            }
            if error_object != 0 {
                crate::apple::shared::counted::keep(error_object);
            }
            schedule::deliver(connection, move || {
                deliver_protocol_outcome(connection, response_object, body, error_object);
                if response_object != 0 {
                    crate::apple::shared::counted::release(response_object);
                }
                if error_object != 0 {
                    crate::apple::shared::counted::release(error_object);
                }
            });
        }),
    ) {
        return;
    }
    let extracted = (global_mode() != OfflineMode::Off)
        .then(|| extract_ns_url_request(request_object))
        .flatten();
    // Kept until the answer is here: a new connection could otherwise get the place of a stopped one,
    // and its answer.
    let held = schedule::Held::new(connection);
    let worker = move || {
        let connection = held.0;
        let goes_on = |address: &str, answer: &Response, next: Request| match asks {
            true => connection_goes_on(connection, request_object, address, answer, next),
            false => go_on_unasked(connection, request_object, next),
        };
        let Some((url_object, request)) = extracted else {
            schedule::deliver(connection, move || {
                deliver_delegate_outcome(DelegateOutcome {
                    connection,
                    url_object: 0,
                    response: None,
                });
            });
            return;
        };
        match global_mode() {
            OfflineMode::Off => {
                schedule::deliver(connection, move || {
                    deliver_delegate_outcome(DelegateOutcome {
                        connection,
                        url_object,
                        response: None,
                    });
                });
            }
            OfflineMode::Offline => {
                let ask = |asked: &Request| gamebridge_offline::answer_global(asked).ok_or(Failure::Offline);
                match follow(&request, ask, goes_on) {
                    Ok(response) if response.blob_path.is_some() || response.body.len() > CHUNK_BYTES => {
                        deliver_offline_streamed(connection, url_object, response);
                    }
                    result => {
                        let response = result.ok();
                        schedule::deliver(connection, move || {
                            deliver_delegate_outcome(DelegateOutcome {
                                connection,
                                url_object,
                                response,
                            });
                        });
                    }
                }
            }
            OfflineMode::Record | OfflineMode::Online => {
                let gate = schedule::gate(connection);
                let streamed = std::cell::Cell::new(false);
                let ask = |asked: &Request| {
                    let (answer, did_stream) =
                        session_transfer::live_for_connection(asked, connection, url_object, gate.clone())?;
                    streamed.set(did_stream);
                    Ok(answer)
                };
                match converse_asking(&request, Jar::shared(), ask, goes_on) {
                    Ok(response) => {
                        let spool = response.blob_path.clone().map(Download::existing);
                        let _ = gamebridge_offline::record_global_exchange(&request, &response);
                        if streamed.get() {
                            drop(spool);
                            stream_finished(connection);
                        } else {
                            schedule::deliver(connection, move || {
                                deliver_delegate_outcome(DelegateOutcome {
                                    connection,
                                    url_object,
                                    response: Some(response),
                                });
                                drop(spool);
                            });
                        }
                    }
                    Err(_) => {
                        schedule::deliver(connection, move || {
                            deliver_delegate_outcome(DelegateOutcome {
                                connection,
                                url_object,
                                response: None,
                            });
                        });
                    }
                }
            }
        }
    };
    // One that asks waits for the game's answers, which come on this very thread.
    if asks || global_mode().reaches_internet() {
        std::thread::spawn(worker);
    } else {
        worker();
    }
}

fn deliver_async_handler(outcome: AsyncHandlerOutcome) {
    let header = outcome.handler as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id, Id, Id) = unsafe { std::mem::transmute((*header).invoke) };
    if let Some(response) = outcome.response {
        let spool = response.blob_path.clone().map(Download::existing);
        let built = data_from_response(&response);
        drop(spool);
        match built {
            Ok(ns_data) => {
                let length = data::bytes(ns_data).len() as u64;
                let ns_response = counted::autorelease(response_object(outcome.url_object, &response, Some(length)));
                invoke(outcome.handler, ns_response, counted::autorelease(ns_data), 0);
            }
            Err(_) => {
                invoke(outcome.handler, 0, 0, counted::autorelease(offline_error()));
            }
        }
    } else {
        invoke(outcome.handler, 0, 0, counted::autorelease(offline_error()));
    }
    // NSURLConnection lets go of its copy once the handler has run.
    block_release(outcome.handler as *mut BlockHeader);
}

extern "C" fn connection_init(this: Id, _selector: Sel, request: Id, delegate: Id) -> Id {
    property_set_object(this, "request", request);
    hold_delegate(this, delegate);
    start_connection(this);
    this
}

extern "C" fn connection_init_start(this: Id, _selector: Sel, request: Id, delegate: Id, start: u8) -> Id {
    property_set_object(this, "request", request);
    hold_delegate(this, delegate);
    if start != 0 {
        start_connection(this);
    }
    this
}

fn deliver_protocol_outcome(connection: Id, response_object: Id, body: Vec<u8>, error_object: Id) {
    super::url_protocol::finish_protocol(connection);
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
    #[cfg(target_os = "android")]
    crate::doors::media::cancel_live_http(this);
    super::url_protocol::cancel_protocol(this);
    disconnect(this);
}

extern "C" fn connection_with_request(class: Class, selector: Sel, request: Id, delegate: Id) -> Id {
    let object = runtime::alloc_instance(class);
    connection_init(object, selector, request, delegate)
}

/// The request the connection was made with, or the one its delegate chose since.
extern "C" fn connection_current_request(this: Id, selector: Sel) -> Id {
    match property_get(this, CURRENT_REQUEST).unwrap_or(0) as Id {
        0 => connection_request(this, selector),
        current => current,
    }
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
    if let Some((response, body, error)) = super::local_address::answer(request) {
        unsafe {
            if !response_out.is_null() {
                *response_out = response;
            }
            if !error_out.is_null() {
                *error_out = error;
            }
        }
        return if error == 0 {
            counted::autorelease(data::make(&body))
        } else {
            0
        };
    }
    if let Some((url_object, response)) = fetch_request_object(request) {
        let spool = response.blob_path.clone().map(Download::existing);
        let built = data_from_response(&response);
        drop(spool);
        if let Ok(ns_data) = built {
            let length = data::bytes(ns_data).len() as u64;
            let ns_response = response_object(url_object, &response, Some(length));
            unsafe {
                if !response_out.is_null() {
                    *response_out = counted::autorelease(ns_response);
                }
                if !error_out.is_null() {
                    *error_out = 0;
                }
            }
            return counted::autorelease(ns_data);
        }
    }
    let url = request_url(request, 0);
    crate::log!("web request {} refused: offline", string::describe(url));
    unsafe {
        if !response_out.is_null() {
            *response_out = 0;
        }
        if !error_out.is_null() {
            *error_out = counted::autorelease(offline_error());
        }
    }
    0
}

extern "C" fn connection_send_async(_class: Class, _selector: Sel, request: Id, queue: Id, handler: usize) {
    if handler == 0 {
        return;
    }
    let copied_handler = block_copy(handler as *mut BlockHeader) as usize;
    let queue = schedule::Held::new(queue);
    let request_object = schedule::Held::new(request);
    let extracted = (global_mode() != OfflineMode::Off)
        .then(|| extract_ns_url_request(request))
        .flatten();
    let worker = move || {
        let (url_object, response) = extracted.map_or((0, None), |(url, request)| (url, execute_http(&request)));
        schedule::on_queue(queue.0, move || {
            deliver_async_handler(AsyncHandlerOutcome {
                handler: copied_handler,
                url_object,
                response,
            });
            drop(request_object);
        });
    };
    if global_mode().reaches_internet() {
        std::thread::spawn(worker);
    } else {
        worker();
    }
}

extern "C" fn class_can_handle_request(_class: Class, _selector: Sel, request: Id) -> bool {
    let address = request_url(request, 0);
    if extract_url_string(address).is_some_and(|address| super::local_address::is_local(&address)) {
        return true;
    }
    if !gamebridge_offline::is_global_active() {
        return false;
    }
    extract_ns_url_request(request).is_some()
}

/// Ignores challenge credentials because TLS verification runs in Android's native stack.
extern "C" fn connection_answer_challenge(_this: Id, _selector: Sel, _credential: Id, _challenge: Id) {}

extern "C" fn cookie_storage(_class: Class, _selector: Sel) -> Id {
    static STORAGE: OnceLock<Id> = OnceLock::new();
    *STORAGE.get_or_init(|| runtime::alloc_instance(runtime::class_named("NSHTTPCookieStorage")))
}
