//! Asking a game whether to go on when a web server points elsewhere, as an iPhone does.
//!
//! Used by `super::connection` (`connection:willSendRequest:redirectResponse:`) and
//! `super::session_transfer` (`URLSession:task:willPerformHTTPRedirection:…`). The transfers wait on
//! threads of their own while the game answers on its own queue. Uses `super::{connection_schedule,
//! conversation, session_delivery, transport}` and the runtime.
//!
//! A game that says no gets the answer that pointed elsewhere, as if it were the last. Many say no and
//! stop the transfer, because they ask the next address themselves.
//!
//! Main parts, in order: the two objects a game is shown, asking a connection's delegate, and asking a
//! session's delegate with its block.

use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

use gamebridge_offline::{Request, Response};

use super::connection::is_cancelled;
use super::connection_schedule as schedule;
use super::conversation::{address_of, in_pool};
use super::session_control::TaskGate;
use super::session_delivery;
use super::transport::{extract_ns_url_request, response_object};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::network::support::allocate_answer_block;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

pub(super) const WILL_SEND: &str = "connection:willSendRequest:redirectResponse:";
/// The request that is being asked now, where it is no longer the first one.
pub(super) const CURRENT_REQUEST: &str = "currentRequest";
/// How often a transfer that waits for the game's answer looks whether it was stopped.
const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// An `NSURLRequest` for `next`, with everything else the game set on `previous`.
fn next_request_object(previous: Id, next: &Request) -> Id {
    let copy = counted::autorelease(runtime::send(previous, "mutableCopy", &[]));
    let class = runtime::class_named("NSURL");
    let url = runtime::send(class, "URLWithString:", &[text(&address_of(next))]);
    runtime::send(copy, "setURL:", &[url]);
    runtime::send(copy, "setHTTPMethod:", &[text(&next.method)]);
    // The bytes themselves, as a stream can be read only once.
    let body = match next.body.is_empty() {
        true => 0,
        false => counted::autorelease(data::make(&next.body)),
    };
    runtime::send(copy, "setHTTPBody:", &[body]);
    let old = runtime::send(previous, "allHTTPHeaderFields", &[]);
    let old = if old == 0 {
        Vec::new()
    } else {
        collections::dictionary_pairs(old)
    };
    for (name, _) in old {
        let known = string::get(name);
        if !next.headers.iter().any(|(own, _)| own.eq_ignore_ascii_case(&known)) {
            runtime::send(copy, "setValue:forHTTPHeaderField:", &[0, name]);
        }
    }
    for (name, value) in &next.headers {
        runtime::send(copy, "setValue:forHTTPHeaderField:", &[text(value), text(name)]);
    }
    copy
}

/// The request `object` (a connection or a task) is at now; `original` before any redirect.
fn current_request(object: Id, original: Id) -> Id {
    match property_get(object, CURRENT_REQUEST).unwrap_or(0) as Id {
        0 => original,
        current => current,
    }
}

/// Goes on to `next` without asking, and lets `object` answer it as its current request.
pub(super) fn go_on_unasked(object: Id, original: Id, next: Request) -> Option<Request> {
    in_pool(|| {
        let request = next_request_object(current_request(object, original), &next);
        property_set_object(object, CURRENT_REQUEST, request);
    });
    Some(next)
}

fn text(value: &str) -> Id {
    counted::autorelease(string::make(value))
}

/// The answer that pointed elsewhere, as the game sees it.
fn answer_object(address: &str, answer: &Response) -> Id {
    let class = runtime::class_named("NSURL");
    let url = runtime::send(class, "URLWithString:", &[text(address)]);
    counted::autorelease(response_object(url, answer, None))
}

// ----- NSURLConnection -----

/// Asks a connection's delegate what to send; `None` when it wants nothing sent.
///
/// `answer` is the response that pointed elsewhere, or 0 before the first question. A delegate that
/// stops the connection meanwhile wants nothing either, whatever it gives back.
pub(super) fn ask_connection_delegate(connection: Id, request: Id, answer: Id) -> Option<Id> {
    let delegate = property_get(connection, "delegate").unwrap_or(0) as Id;
    if delegate == 0 {
        return None;
    }
    let chosen = runtime::send(delegate, WILL_SEND, &[connection, request, answer]);
    if chosen == 0 || is_cancelled(connection) {
        return None;
    }
    property_set_object(connection, CURRENT_REQUEST, chosen);
    Some(chosen)
}

/// Asks a connection's delegate, on the run loop or queue it is told things on, and waits.
pub(super) fn connection_goes_on(
    connection: Id,
    original: Id,
    address: &str,
    answer: &Response,
    next: Request,
) -> Option<Request> {
    let (sender, receiver) = channel();
    let (address, answer) = (address.to_string(), answer.clone());
    schedule::deliver(connection, move || {
        let request = next_request_object(current_request(connection, original), &next);
        let chosen = ask_connection_delegate(connection, request, answer_object(&address, &answer));
        let _ = sender.send(chosen.and_then(extract_ns_url_request).map(|(_, request)| request));
    });
    // A connection that is stopped drops the question, which ends the wait.
    receiver.recv().ok().flatten()
}

// ----- NSURLSession -----

/// Asks a session's delegate whether `task` goes on to `next`, and waits for its block to be called.
pub(super) fn task_goes_on(
    task: Id,
    address: &str,
    answer: &Response,
    next: Request,
    gate: &TaskGate,
    started_mark: Duration,
    resource_limit: Duration,
) -> Option<Request> {
    let original = session_delivery::with_task(task, |record| record.request_object)?;
    let Some(session) = session_delivery::redirect_listener(task) else {
        return go_on_unasked(task, original, next);
    };
    let (sender, receiver) = channel();
    let (address, answer) = (address.to_string(), answer.clone());
    session_delivery::tell_later(task, move || {
        if session_delivery::cancelled(task) {
            return;
        }
        let request = next_request_object(current_request(task, original), &next);
        let block = choice_block(task, sender);
        session_delivery::tell_redirect(session, task, answer_object(&address, &answer), request, block);
        // The game made its own copy if it answers later.
        block_release(block as *mut BlockHeader);
    });
    loop {
        if gate.is_cancelled() || session_delivery::cancelled(task) {
            return None;
        }
        let remaining = gate.active_remaining_since(started_mark, resource_limit);
        if remaining.is_zero() {
            return None;
        }
        match receiver.recv_timeout(remaining.min(LOOK_AGAIN)) {
            Ok(chosen) => return chosen.filter(|_| !gate.is_cancelled() && !session_delivery::cancelled(task)),
            // The game let go of the block without calling it.
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// The block a game calls with the request to go on with, or with `nil` to stay.
fn choice_block(task: Id, sender: Sender<Option<Request>>) -> usize {
    allocate_answer_block(Box::new(move |request| {
        let chosen = extract_ns_url_request(request).filter(|_| !session_delivery::cancelled(task));
        if chosen.is_some() {
            property_set_object(task, CURRENT_REQUEST, request);
        }
        let _ = sender.send(chosen.map(|(_, request)| request));
    }))
}
