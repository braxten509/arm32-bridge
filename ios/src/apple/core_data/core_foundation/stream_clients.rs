//! Telling a game what happens to its `CFReadStream`s and `CFWriteStream`s, on the run loop or queue it chose.
//!
//! Used by `super::{read_streams, write_streams}` and `crate::apple::media::web`, which hold the streams.
//! Uses `crate::apple::core_data::run_loop`, `crate::apple::services::extras`, `crate::apple::shared::counted`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: what is known of each stream's client, `register`, the C functions,
//! `tell` and its helpers, and waiting for sockets.
//!
//! As on Apple's system, what happened before the stream was scheduled is told once it is, and each kind of
//! event waits only once, however often it happens before it is told.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::read_streams::CFStreamClientContext;
use crate::apple::core_data::run_loop;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::{self, Registry};

pub const EVENT_OPEN_COMPLETED: usize = 1;
pub const EVENT_HAS_BYTES: usize = 1 << 1;
pub const EVENT_CAN_ACCEPT: usize = 1 << 2;
pub const EVENT_ERROR_OCCURRED: usize = 1 << 3;
pub const EVENT_END_ENCOUNTERED: usize = 1 << 4;
/// In the order they are told when several wait.
const EVENTS: [usize; 5] = [
    EVENT_OPEN_COMPLETED,
    EVENT_HAS_BYTES,
    EVENT_CAN_ACCEPT,
    EVENT_ERROR_OCCURRED,
    EVENT_END_ENCOUNTERED,
];
/// How long a waiting thread sleeps at most before it looks whether its stream is still there.
const SOCKET_WAIT_MILLISECONDS: i32 = 1000;

pub type Callback = extern "C" fn(Id, usize, usize);

/// Where a client wants to hear of its stream.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Loop(Id),
    Queue(usize),
}

#[derive(Default)]
struct Client {
    events: usize,
    callback: Option<Callback>,
    context: CFStreamClientContext,
    places: Vec<Place>,
    /// Events nobody could be told of yet.
    waiting: usize,
    /// Events on their way.
    sent: usize,
    error: Option<(&'static str, isize)>,
    /// Events a thread waits for at the stream's socket.
    awaited: usize,
}

static CLIENTS: Mutex<Option<HashMap<Id, Client>>> = Mutex::new(None);

/// Registers what read and write streams share.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CFReadStreamSetClient", set_client as usize),
        ("CFWriteStreamSetClient", set_client as usize),
        ("CFReadStreamScheduleWithRunLoop", schedule as usize),
        ("CFWriteStreamScheduleWithRunLoop", schedule as usize),
        ("CFReadStreamUnscheduleFromRunLoop", unschedule as usize),
        ("CFWriteStreamUnscheduleFromRunLoop", unschedule as usize),
        ("CFReadStreamSetDispatchQueue", set_queue as usize),
        ("CFWriteStreamSetDispatchQueue", set_queue as usize),
        ("CFReadStreamCopyDispatchQueue", copy_queue as usize),
        ("CFWriteStreamCopyDispatchQueue", copy_queue as usize),
    ] {
        registry.function(name, function);
    }
}

fn clients() -> MutexGuard<'static, Option<HashMap<Id, Client>>> {
    CLIENTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with<Answer>(stream: Id, change: impl FnOnce(&mut Client) -> Answer) -> Answer {
    change(clients().get_or_insert_with(HashMap::new).entry(stream).or_default())
}

// ----- The C functions -----

pub unsafe extern "C" fn set_client(
    stream: Id,
    events: usize,
    callback: Option<Callback>,
    context: *const CFStreamClientContext,
) -> bool {
    if stream == 0 {
        return false;
    }
    let mut context = if context.is_null() || callback.is_none() {
        CFStreamClientContext::default()
    } else {
        unsafe { *context }
    };
    if let Some(retain) = context.retain {
        context.info = retain(context.info);
    }
    let old = with(stream, |client| {
        (client.events, client.callback) = (events, callback);
        std::mem::replace(&mut client.context, context)
    });
    let_go(old);
    send_waiting(stream);
    true
}

fn let_go(context: CFStreamClientContext) {
    if let Some(release) = context.release {
        release(context.info);
    }
}

fn add_place(stream: Id, place: Place) {
    with(stream, |client| {
        if !client.places.contains(&place) {
            client.places.push(place);
        }
    });
    send_waiting(stream);
}

pub extern "C" fn schedule(stream: Id, target: Id, _mode: Id) {
    if stream != 0 {
        add_place(stream, Place::Loop(target));
    }
}

pub extern "C" fn unschedule(stream: Id, target: Id, _mode: Id) {
    if stream != 0 {
        with(stream, |client| {
            client.places.retain(|&place| place != Place::Loop(target))
        });
    }
}

extern "C" fn set_queue(stream: Id, queue: usize) {
    if stream == 0 {
        return;
    }
    counted::retain(queue);
    let old = with(stream, |client| {
        let old = std::mem::take(&mut client.places);
        let (loops, queues) = old.into_iter().partition(|place| matches!(place, Place::Loop(_)));
        client.places = loops;
        queues
    });
    if queue != 0 {
        add_place(stream, Place::Queue(queue));
    }
    release_queues(old);
}

/// Gives up the queues among `places`, which were kept while a client had them.
fn release_queues(places: Vec<Place>) {
    for place in places {
        if let Place::Queue(queue) = place {
            counted::release(queue);
        }
    }
}

extern "C" fn copy_queue(stream: Id) -> usize {
    let places = with(stream, |client| client.places.clone());
    let queue = places.into_iter().find_map(|place| match place {
        Place::Queue(queue) => Some(queue),
        Place::Loop(_) => None,
    });
    queue.map_or(0, counted::retain)
}

// ----- Telling -----

/// Whether someone will hear of the stream, so that opening it need not wait for an answer.
pub fn is_heard(stream: Id) -> bool {
    clients()
        .as_ref()
        .and_then(|all| all.get(&stream))
        .is_some_and(|client| client.callback.is_some() && !client.places.is_empty())
}

/// Tells the client of `stream` that these events happened.
pub fn tell(stream: Id, events: usize) {
    with(stream, |client| {
        // Whoever starts to listen only later doesn't hear that the stream was opened before.
        let missed = if client.callback.is_none() {
            EVENT_OPEN_COMPLETED
        } else {
            0
        };
        client.waiting |= events & !missed;
    });
    send_waiting(stream);
}

/// Tells of an error, which the stream then gives when asked.
pub fn fail(stream: Id, domain: &'static str, code: isize) {
    with(stream, |client| client.error = Some((domain, code)));
    tell(stream, EVENT_ERROR_OCCURRED);
}

/// The error given to `fail`, as an object the caller owns; 0 without one.
pub fn error_of(stream: Id) -> Id {
    let error = clients().as_ref().and_then(|all| all.get(&stream)?.error);
    error.map_or(0, |(domain, code)| {
        extras::error(domain, code, "The stream could not go on.")
    })
}

/// To be called when the stream itself ends.
pub fn forget(stream: Id) {
    let gone = clients().as_mut().and_then(|all| all.remove(&stream));
    if let Some(client) = gone {
        let_go(client.context);
        release_queues(client.places);
    }
}

/// Sends what waits and is wanted, if there is somewhere to send it.
fn send_waiting(stream: Id) {
    let (place, events) = with(stream, |client| {
        let Some(&place) = client.places.first().filter(|_| client.callback.is_some()) else {
            return (None, 0);
        };
        let new = std::mem::take(&mut client.waiting) & client.events & !client.sent;
        client.sent |= new;
        (Some(place), new)
    });
    let Some(place) = place else { return };
    for event in EVENTS.into_iter().filter(|event| events & event != 0) {
        counted::keep(stream);
        match place {
            Place::Loop(target) => {
                let work = run_loop::Work::Native(Box::new(move || deliver(stream, event)));
                run_loop::post_to_object(target, work);
            }
            Place::Queue(queue) => send_to_queue(queue, stream, event),
        }
    }
}

fn send_to_queue(queue: usize, stream: Id, event: usize) {
    type Send = extern "C" fn(usize, usize, extern "C" fn(usize));
    let Some((address, _)) = symbols::lookup("dispatch_async_f") else {
        return;
    };
    let send: Send = unsafe { std::mem::transmute(address) };
    let news = Box::into_raw(Box::new((stream, event)));
    send(queue, news as usize, deliver_boxed);
}

extern "C" fn deliver_boxed(news: usize) {
    let news = unsafe { Box::from_raw(news as *mut (Id, usize)) };
    deliver(news.0, news.1);
}

/// Calls the client, unless it has lost interest by now. The stream was kept for this.
fn deliver(stream: Id, event: usize) {
    let wanted = with(stream, |client| {
        client.sent &= !event;
        let wants = client.events & event != 0 && !client.places.is_empty();
        client
            .callback
            .filter(|_| wants)
            .map(|callback| (callback, client.context.info))
    });
    if let Some((callback, info)) = wanted {
        callback(stream, event, info);
    }
    counted::release(stream);
}

// ----- Sockets -----

/// Waits on a thread of its own until `descriptor` has something to read (or room to write), then tells
/// `event`; `still_open` ends the wait when the stream closes. One thread per stream and event is enough.
pub(super) fn tell_when_ready(stream: Id, descriptor: i32, event: usize, still_open: fn(Id) -> bool) {
    if !is_heard(stream) {
        return;
    }
    let kind = if event == EVENT_HAS_BYTES {
        libc::POLLIN
    } else {
        libc::POLLOUT
    };
    let is_awaited = with(stream, |client| {
        let was = client.awaited & event != 0;
        client.awaited |= event;
        was
    });
    if is_awaited {
        return;
    }
    counted::keep(stream);
    let end = move || with(stream, |client| client.awaited &= !event);
    let waiter = std::thread::Builder::new().spawn(move || {
        let mut wanted = libc::pollfd {
            fd: descriptor,
            events: kind,
            revents: 0,
        };
        while still_open(stream) {
            if unsafe { libc::poll(&mut wanted, 1, SOCKET_WAIT_MILLISECONDS) } == 0 {
                continue;
            }
            let mut byte = 0u8;
            let peeked = (&raw mut byte).cast();
            let ended = kind == libc::POLLIN
                && unsafe { libc::recv(descriptor, peeked, 1, libc::MSG_PEEK | libc::MSG_DONTWAIT) } == 0;
            // Before telling: the client may read at once, and then waits anew.
            end();
            tell(stream, if ended { EVENT_END_ENCOUNTERED } else { event });
            return counted::release(stream);
        }
        end();
        counted::release(stream);
    });
    if waiter.is_err() {
        end();
        counted::release(stream);
    }
}
