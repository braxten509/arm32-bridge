//! JSON and property lists straight from and to streams, and web sockets that say they can't connect.
//!
//! Used by `super::register`. Uses `core_data::data`, `shared::{described, object, counted}`,
//! `services::extras` and `apple_objects::runtime`.
//!
//! Main parts, in order: the web socket classes, `register`, reading and writing streams, and web sockets.

use crate::apple::core_data::data;
use crate::apple::core_data::run_loop::later::call_block_later_releasing;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::Fill;
use crate::apple::shared::described::Kind::{Copied, Weak, Whole};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const PIECE: usize = 64 * 1024;
/// `NSURLErrorNotConnectedToInternet`.
const NOT_CONNECTED: isize = -1009;
/// `NSURLSessionTaskStateSuspended`, running, canceling and completed.
const SUSPENDED: isize = 1;
const COMPLETED: u64 = 3;

const SOCKETS: &[Described] = &[
    Described {
        name: "NSURLSessionWebSocketTask",
        parent: "NSURLSessionTask",
        properties: &[
            ("maximumMessageSize", Whole(1 << 20)),
            ("closeCode", Whole(0)),
            ("closeReason", Copied),
            ("originalRequest", Copied),
            ("socketState", Whole(SUSPENDED)),
            ("socketSession", Weak),
        ],
        ..BARE
    },
    Described {
        name: "NSURLSessionWebSocketMessage",
        properties: &[("type", Whole(0)), ("data", Copied), ("string", Copied)],
        of_object: &[("initWithData:", Fill(&["data"]))],
        ..BARE
    },
];

pub(super) fn register() {
    describe(SOCKETS);
    class_methods(
        runtime::class_named("NSJSONSerialization"),
        &[
            ("writeJSONObject:toStream:options:error:", write_json as usize),
            ("JSONObjectWithStream:options:error:", read_json as usize),
        ],
    );
    class_methods(
        runtime::class_named("NSPropertyListSerialization"),
        &[
            (
                "writePropertyList:toStream:format:options:error:",
                write_property_list as usize,
            ),
            (
                "propertyListWithStream:options:format:error:",
                read_property_list as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("NSURLSession"),
        &[
            ("webSocketTaskWithURL:", socket_to_address as usize),
            ("webSocketTaskWithURL:protocols:", socket_with_protocols as usize),
            ("webSocketTaskWithRequest:", socket_for_request as usize),
        ],
    );
    methods(
        runtime::class_named("NSURLSessionWebSocketTask"),
        &[
            ("resume", start_socket as usize),
            ("currentRequest", socket_request as usize),
            ("state", socket_state as usize),
            ("cancel", close_socket as usize),
            ("cancelWithCloseCode:reason:", close_with_code as usize),
            ("sendMessage:completionHandler:", send_message as usize),
            ("receiveMessageWithCompletionHandler:", receive_message as usize),
            ("sendPingWithPongReceiveHandler:", ping as usize),
        ],
    );
    methods(
        runtime::class_named("NSURLSessionWebSocketMessage"),
        &[("initWithString:", message_with_text as usize)],
    );
}

// ----- Streams -----

/// Everything a stream still has.
fn read_all(stream: Id) -> Id {
    let mut all = Vec::new();
    let mut piece = vec![0u8; PIECE];
    loop {
        let got = runtime::send(stream, "read:maxLength:", &[piece.as_mut_ptr() as usize, PIECE]) as isize;
        if got <= 0 {
            break;
        }
        all.extend_from_slice(&piece[..(got as usize).min(PIECE)]);
    }
    counted::autorelease(data::make(&all))
}

/// Writes all of `data`; how many bytes went through, 0 when the stream refuses.
fn write_all(stream: Id, data: Id) -> isize {
    if data == 0 {
        return 0;
    }
    let bytes = data::bytes(data);
    let mut done = 0;
    while done < bytes.len() {
        let rest = &bytes[done..];
        let wrote = runtime::send(stream, "write:maxLength:", &[rest.as_ptr() as usize, rest.len()]) as isize;
        if wrote <= 0 {
            return 0;
        }
        done += wrote as usize;
    }
    done as isize
}

extern "C" fn write_json(class: Class, _: Sel, object: Id, stream: Id, options: usize, error: *mut Id) -> isize {
    let data = runtime::send(
        class,
        "dataWithJSONObject:options:error:",
        &[object, options, error as usize],
    );
    write_all(stream, data)
}

extern "C" fn read_json(class: Class, _: Sel, stream: Id, options: usize, error: *mut Id) -> Id {
    runtime::send(
        class,
        "JSONObjectWithData:options:error:",
        &[read_all(stream), options, error as usize],
    )
}

extern "C" fn write_property_list(
    class: Class,
    _: Sel,
    list: Id,
    stream: Id,
    format: usize,
    options: usize,
    error: *mut Id,
) -> isize {
    let data = runtime::send(
        class,
        "dataWithPropertyList:format:options:error:",
        &[list, format, options, error as usize],
    );
    write_all(stream, data)
}

extern "C" fn read_property_list(
    class: Class,
    _: Sel,
    stream: Id,
    options: usize,
    format: *mut usize,
    error: *mut Id,
) -> Id {
    runtime::send(
        class,
        "propertyListWithData:options:format:error:",
        &[read_all(stream), options, format as usize, error as usize],
    )
}

// ----- Web sockets: a game hears that there is no connection, as on a phone without one -----

fn no_connection() -> Id {
    extras::error(
        "NSURLErrorDomain",
        NOT_CONNECTED,
        "The Internet connection appears to be offline.",
    )
}

extern "C" fn socket_for_request(this: Id, _: Sel, request: Id) -> Id {
    let made = runtime::send(runtime::class_named("NSURLSessionWebSocketTask"), "alloc", &[]);
    let made = runtime::send(made, "init", &[]);
    property_set_object(made, "originalRequest", request);
    property_set(made, "socketSession", this as u64);
    counted::autorelease(made)
}

extern "C" fn socket_to_address(this: Id, selector: Sel, address: Id) -> Id {
    let request = runtime::send(runtime::class_named("NSURLRequest"), "requestWithURL:", &[address]);
    socket_for_request(this, selector, request)
}

extern "C" fn socket_with_protocols(this: Id, selector: Sel, address: Id, _protocols: Id) -> Id {
    socket_to_address(this, selector, address)
}

extern "C" fn socket_request(this: Id, _: Sel) -> Id {
    property_get(this, "originalRequest").unwrap_or(0) as Id
}

extern "C" fn socket_state(this: Id, _: Sel) -> isize {
    property_get(this, "socketState").map_or(SUSPENDED, |state| state as isize)
}

extern "C" fn start_socket(this: Id, _: Sel) {
    if property_get(this, "socketState") == Some(COMPLETED) {
        return;
    }
    property_set(this, "socketState", COMPLETED);
    crate::log!("a web socket was asked for; there are none here yet, so the game is told it is offline");
    let session = property_get(this, "socketSession").unwrap_or(0) as Id;
    let delegate = match session {
        0 => 0,
        session => runtime::send(session, "delegate", &[]),
    };
    let message = "URLSession:task:didCompleteWithError:";
    if delegate == 0 || !runtime::responds(delegate, message) {
        return;
    }
    counted::retain(this);
    counted::retain(delegate);
    crate::apple::core_data::run_loop::later::later(move || {
        let error = no_connection();
        runtime::send(delegate, message, &[session, this, error]);
        for object in [error, this, delegate] {
            counted::release(object);
        }
    });
}

extern "C" fn close_socket(this: Id, _: Sel) {
    property_set(this, "socketState", COMPLETED);
}

extern "C" fn close_with_code(this: Id, _: Sel, code: isize, reason: Id) {
    property_set(this, "closeCode", code as u64);
    property_set_object(this, "closeReason", reason);
    property_set(this, "socketState", COMPLETED);
}

extern "C" fn send_message(_: Id, _: Sel, _message: Id, completion: usize) {
    let error = no_connection();
    call_block_later_releasing(completion, [error, 0, 0], vec![error]);
}

extern "C" fn receive_message(_: Id, _: Sel, completion: usize) {
    let error = no_connection();
    call_block_later_releasing(completion, [0, error, 0], vec![error]);
}

extern "C" fn ping(_: Id, _: Sel, completion: usize) {
    let error = no_connection();
    call_block_later_releasing(completion, [error, 0, 0], vec![error]);
}

extern "C" fn message_with_text(this: Id, _: Sel, text: Id) -> Id {
    /// `NSURLSessionWebSocketMessageTypeString`.
    const TEXT: u64 = 1;
    let copy = match text {
        0 => 0,
        text => runtime::send(text, "copy", &[]),
    };
    property_set_object(this, "string", copy);
    counted::release(copy);
    property_set(this, "type", TEXT);
    this
}
