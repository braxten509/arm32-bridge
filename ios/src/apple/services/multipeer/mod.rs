//! Multipeer Connectivity between phones on the same Wi-Fi network.
//!
//! Used by `apple::register`. Uses `services::phone_services`, whose "nearby" service is the phone app's
//! `IosNearby.kt` (Android's service discovery); the connections are our own, over TCP, with TLS unless the
//! session wants no encryption. Where there is no phone nobody is ever found. Streams are not there.
//!
//! Main parts, in order: the classes' table, `register`, `MCPeerID`, service types,
//! the delegates' queue, and helpers.

mod admission;
mod discovery;
mod handlers;
mod invitations;
mod listener;
mod net;
mod referrals;
mod screens;
mod secure;
mod session;
mod tables;
mod transfer;

use std::sync::{Mutex, MutexGuard, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_copy, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::dispatch_queue_create;

/// The phone app's service (`IosNearby.kt`).
const SERVICE: &str = "nearby";
/// The domain of the errors, as an iPhone names it.
const ERROR_DOMAIN: &str = "MCSession";
/// The longest display name, in bytes.
const LONGEST_NAME: usize = 63;

/// Players of other phones, by their identifier; each is kept for good.
static OTHERS: Mutex<Vec<(String, Id)>> = Mutex::new(Vec::new());

fn others() -> MutexGuard<'static, Vec<(String, Id)>> {
    OTHERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers the classes.
pub fn register() {
    tables::register();
    let peer = runtime::class_named("MCPeerID");
    methods(
        peer,
        &[
            ("initWithDisplayName:", init_peer as usize),
            ("isEqual:", equal as usize),
            ("hash", hash as usize),
            ("copyWithZone:", copy as usize),
        ],
    );
    methods(
        runtime::class_named("MCNearbyServiceAdvertiser"),
        &[("initWithPeer:discoveryInfo:serviceType:", init_advertiser as usize)],
    );
    methods(
        runtime::class_named("MCNearbyServiceBrowser"),
        &[("initWithPeer:serviceType:", init_browser as usize)],
    );
    session::register();
    discovery::register();
    screens::register();
    if has_phone() {
        phone_services::listen(SERVICE, heard);
    }
}

fn has_phone() -> bool {
    phone_services::offers(SERVICE)
}

fn heard(news: &News) {
    let words = news.words.clone();
    let event = news.event.clone();
    later(move || discovery::heard(&event, &words));
}

/// Closes the port once nobody advertises, browses or is connected.
fn close_if_idle() {
    if !discovery::is_active() && session::links().is_empty() {
        listener::stop();
    }
}

// ----- MCPeerID -----

extern "C" fn init_peer(this: Id, _: Sel, name: Id) -> Id {
    let text = if name == 0 { String::new() } else { string::get(name) };
    if text.is_empty() || text.len() > LONGEST_NAME {
        collections::raise_named(
            "NSInvalidArgumentException",
            "Invalid displayName passed to MCPeerID".to_string(),
        );
        return 0;
    }
    put_text(this, "displayName", &text);
    put_text(this, "peerIdentifier", &identifier());
    this
}

// ----- Service types -----

/// Apple's rule: 1 to 15 letters, digits and hyphens, a letter among them, and no hyphen at an end or
/// beside another.
fn is_service_type(text: &str) -> bool {
    (1..=15).contains(&text.len())
        && text.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        && text.bytes().any(|byte| byte.is_ascii_alphabetic())
        && !text.starts_with('-')
        && !text.ends_with('-')
        && !text.contains("--")
}

/// Fills an advertiser or browser, or raises for a service type an iPhone refuses.
fn named(this: Id, class: &str, peer: Id, info: Id, kind: Id) -> Id {
    let text = if kind == 0 { String::new() } else { string::get(kind) };
    if !is_service_type(&text) {
        collections::raise_named(
            "NSInvalidArgumentException",
            format!("Invalid serviceType passed to {class}"),
        );
        return 0;
    }
    property_set_object(this, "myPeerID", peer);
    for (key, value) in [("discoveryInfo", info), ("serviceType", kind)] {
        if value != 0 {
            property_set_copy(this, key, value, runtime::send(value, "copy", &[]));
        }
    }
    this
}

extern "C" fn init_advertiser(this: Id, _: Sel, peer: Id, info: Id, kind: Id) -> Id {
    named(this, "MCNearbyServiceAdvertiser", peer, info, kind)
}

extern "C" fn init_browser(this: Id, _: Sel, peer: Id, kind: Id) -> Id {
    named(this, "MCNearbyServiceBrowser", peer, 0, kind)
}

/// The identifier that travels with a player.
fn identifier_of(peer: Id) -> String {
    text_of(peer, "peerIdentifier")
}

extern "C" fn equal(this: Id, _: Sel, other: Id) -> bool {
    let class = runtime::class_named("MCPeerID");
    other != 0
        && (this == other
            || runtime::send(other, "isKindOfClass:", &[class]) & 0xFF != 0
                && identifier_of(this) == identifier_of(other))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    identifier_of(this)
        .bytes()
        .fold(5381, |hash, byte| hash.wrapping_mul(33).wrapping_add(usize::from(byte)))
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// The player object of another phone.
fn other(identifier: &str, name: &str) -> Id {
    let known = others()
        .iter()
        .find(|(known, _)| known == identifier)
        .map(|&(_, peer)| peer);
    known.unwrap_or_else(|| {
        let peer = runtime::send(runtime::class_named("MCPeerID"), "alloc", &[]);
        put_text(peer, "displayName", name);
        put_text(peer, "peerIdentifier", identifier);
        others().push((identifier.to_string(), peer));
        peer
    })
}

// ----- The delegates' queue -----

/// Runs `work` on the one serial queue the session delegates hear on, in order.
fn on_delegate_queue(work: impl FnOnce() + Send + 'static) {
    static QUEUE: OnceLock<usize> = OnceLock::new();
    let queue = *QUEUE.get_or_init(|| dispatch_queue_create(0, 0));
    done_blocks::run(queue, work);
}

/// Runs `work` on the main thread, where advertisers and browsers tell.
fn later(work: impl FnOnce() + Send + 'static) {
    crate::apple::core_data::run_loop::later::later(work);
}

// ----- Helpers -----

/// A random identifier.
fn identifier() -> String {
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    string::get(runtime::send(uuid, "UUIDString", &[]))
}

fn text_of(object: Id, key: &'static str) -> String {
    match property_get(object, key).unwrap_or(0) as Id {
        0 => String::new(),
        text => string::get(text),
    }
}

fn put_text(object: Id, key: &'static str, value: &str) {
    let text = string::make(value);
    property_set_object(object, key, text);
    counted::release(text);
}

/// Sends the object's delegate a message, if it takes it.
fn tell(object: Id, message: &str, arguments: &[usize]) {
    let delegate = property_get(object, "delegate").unwrap_or(0) as Id;
    if delegate != 0 && runtime::responds(delegate, message) {
        runtime::send(delegate, message, arguments);
    }
}
