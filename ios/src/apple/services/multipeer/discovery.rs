//! The advertiser and the browser with a phone: being found, finding, inviting and answering.
//!
//! Used by `super::register`, `super::screens` and `super::invitations`. Uses the phone's "nearby" service.
//! The delegates of these two hear on the main thread, as on an iPhone.
//!
//! An advertiser also searches for its own kind of service, of which the game hears nothing: the players
//! found so are the ones `super::referrals` may call.
//!
//! Main parts, in order: who advertises and browses, their methods, what the phone tells, and inviting.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::invitations::{self, END_OF_WORDS};
use super::net::{self, Connection};
use super::session::{self, Link};
use super::{admission, identifier_of, listener, on_delegate_queue, referrals, screens, tell, text_of, SERVICE};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::{extras, phone_services};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Id, Sel};

/// How long an invitation waits when the game names no time.
const PATIENCE: f64 = 30.0;

/// A player found on the network.
#[derive(Clone)]
pub(super) struct Found {
    pub name_on_network: String,
    pub peer: Id,
    address: IpAddr,
    port: u16,
}

pub(super) struct Browser {
    pub object: Id,
    number: String,
    pub found: Vec<Found>,
}

/// Who advertises now, by the number told to the phone.
static ADVERTISERS: Mutex<Vec<(Id, String)>> = Mutex::new(Vec::new());
static BROWSERS: Mutex<Vec<Browser>> = Mutex::new(Vec::new());

fn advertisers() -> MutexGuard<'static, Vec<(Id, String)>> {
    ADVERTISERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn browsers() -> MutexGuard<'static, Vec<Browser>> {
    BROWSERS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    if !super::has_phone() {
        return;
    }
    let advertiser = runtime::class_named("MCNearbyServiceAdvertiser");
    methods(
        advertiser,
        &[
            ("startAdvertisingPeer", start_advertising as usize),
            ("stopAdvertisingPeer", stop_advertising as usize),
        ],
    );
    sweeper::sweep_releasing_class(advertiser, forget_advertiser);
    let browser = runtime::class_named("MCNearbyServiceBrowser");
    methods(
        browser,
        &[
            ("startBrowsingForPeers", start_browsing as usize),
            ("stopBrowsingForPeers", stop_browsing as usize),
            ("invitePeer:toSession:withContext:timeout:", invite as usize),
        ],
    );
    sweeper::sweep_releasing_class(browser, forget_browser);
}

// ----- The advertiser -----

extern "C" fn start_advertising(this: Id, _: Sel) {
    forget_advertiser(this);
    let peer = property_get(this, "myPeerID").unwrap_or(0) as Id;
    let number = format!("a{this:x}");
    let mut words = vec![
        number.clone(),
        text_of(this, "serviceType"),
        listener::port(session::arrived).to_string(),
        identifier_of(peer),
        text_of(peer, "displayName"),
    ];
    let info = property_get(this, "discoveryInfo").unwrap_or(0) as Id;
    if info != 0 {
        let keys = runtime::send(info, "allKeys", &[]);
        for key in collections::array_items(keys) {
            let value = runtime::send(info, "objectForKey:", &[key]);
            words.push(string::get(key));
            words.push(string::get(value));
        }
    }
    advertisers().push((this, number));
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    phone_services::ask(SERVICE, "advertise", &words);
    let kind = text_of(this, "serviceType");
    phone_services::ask(SERVICE, "browse", &[&search_of(this), &kind]);
}

/// The number of an advertiser's own search.
fn search_of(advertiser: Id) -> String {
    format!("s{advertiser:x}")
}

/// The advertiser that shows the player of this identifier.
pub(super) fn advertiser_of(identifier: &str) -> Option<Id> {
    let all: Vec<Id> = advertisers().iter().map(|&(object, _)| object).collect();
    all.into_iter()
        .find(|&advertiser| identifier_of(invitations::peer_of(advertiser)) == identifier)
}

/// Whether anyone advertises or browses now.
pub(super) fn is_active() -> bool {
    !advertisers().is_empty() || !browsers().is_empty()
}

fn forget_advertiser(advertiser: Id) {
    let number = {
        let mut advertisers = advertisers();
        let place = advertisers.iter().position(|(object, _)| *object == advertiser);
        place.map(|place| advertisers.remove(place).1)
    };
    if let Some(number) = number {
        phone_services::ask(SERVICE, "unadvertise", &[&number]);
        phone_services::ask(SERVICE, "unbrowse", &[&search_of(advertiser)]);
        invitations::advertiser_gone(advertiser);
        super::close_if_idle();
    }
}

extern "C" fn stop_advertising(this: Id, _: Sel) {
    forget_advertiser(this);
}

// ----- The browser -----

extern "C" fn start_browsing(this: Id, _: Sel) {
    forget_browser(this);
    let number = format!("b{this:x}");
    let kind = text_of(this, "serviceType");
    browsers().push(Browser {
        object: this,
        number: number.clone(),
        found: Vec::new(),
    });
    phone_services::ask(SERVICE, "browse", &[&number, &kind]);
}

fn forget_browser(browser: Id) {
    let number = {
        let mut browsers = browsers();
        let place = browsers.iter().position(|one| one.object == browser);
        place.map(|place| browsers.remove(place).number)
    };
    if let Some(number) = number {
        phone_services::ask(SERVICE, "unbrowse", &[&number]);
        super::close_if_idle();
    }
}

extern "C" fn stop_browsing(this: Id, _: Sel) {
    forget_browser(this);
}

/// Where a player a browser found is.
fn whereabouts(browser: Id, peer: Id) -> Option<(IpAddr, u16)> {
    let identifier = identifier_of(peer);
    let found: Vec<Found> = browsers()
        .iter()
        .filter(|one| one.object == browser)
        .flat_map(|one| one.found.clone())
        .collect();
    found
        .into_iter()
        .find(|found| identifier_of(found.peer) == identifier)
        .map(|found| (found.address, found.port))
}

extern "C" fn invite(this: Id, _: Sel, peer: Id, to: Id, context: Id, seconds: f64) {
    invite_player(this, peer, to, context, seconds);
}

/// Connects to a player the browser found and asks them into the session.
pub(super) fn invite_player(browser: Id, peer: Id, to: Id, context: Id, seconds: f64) {
    let Some((address, port)) = whereabouts(browser, peer) else {
        return;
    };
    if to == 0 {
        return;
    }
    let seconds = if seconds > 0.0 { seconds.min(600.0) } else { PATIENCE };
    if session::is_full(to) {
        return;
    }
    let [mine, name, my_port, secret] = session::who_we_are(to);
    let words = [
        mine,
        name,
        my_port,
        secret,
        identifier_of(peer),
        text_of(browser, "serviceType"),
        admission::preference(to).to_string(),
    ];
    let mut body = words.join(&net::FIELD.to_string()).into_bytes();
    body.push(END_OF_WORDS);
    if context != 0 {
        body.extend_from_slice(&data::bytes(context));
    }
    // The session stays while the connection is being made.
    counted::retain(to);
    let patience = Duration::from_secs_f64(seconds);
    let is_encrypted = admission::wants_encryption(to);
    listener::connect(address, port, patience, is_encrypted, session::arrived, move |made| {
        let adding = made.clone();
        on_delegate_queue(move || {
            match adding {
                Some(connection) => session::add(Link {
                    session: to,
                    peer,
                    connection,
                    connected: false,
                    invited: true,
                    port,
                    secret: String::new(),
                    held: None,
                }),
                None => session::never_connected(to, peer),
            }
            counted::release(to);
        });
        if let Some(connection) = made {
            connection.send(net::INVITE, &body);
            give_up_later(connection, patience);
        }
    });
}

/// Closes an invitation nobody answered in time.
fn give_up_later(connection: Arc<Connection>, patience: Duration) {
    std::thread::spawn(move || {
        std::thread::sleep(patience);
        let waiting = session::links()
            .iter()
            .any(|link| link.connection.number == connection.number && !link.connected);
        if waiting {
            connection.close();
        }
    });
}

// ----- What the phone tells -----

pub(super) fn heard(event: &str, words: &[String]) {
    let Some(number) = words.first() else {
        return;
    };
    match event {
        "found" => found(number, words),
        "lost" => lost(number, words.get(1).map_or("", String::as_str)),
        "failed" => failed(number),
        _ => {}
    }
}

/// Words: number, identifier on the network, name, address, port, then key and value in turn.
fn found(number: &str, words: &[String]) {
    let [_, identifier, name, address, port, info @ ..] = words else {
        return;
    };
    let (Ok(address), Ok(port)) = (address.parse(), port.parse()) else {
        return;
    };
    referrals::found(identifier, address, port);
    let Some(browser) = browser_numbered(number) else {
        return;
    };
    let own = property_get(browser, "myPeerID").unwrap_or(0) as Id;
    // Our own advertiser is not news.
    if identifier_of(own) == *identifier {
        return;
    }
    let peer = super::other(identifier, name);
    let fresh = browsers().iter_mut().find(|one| one.object == browser).map(|one| {
        let known = one.found.len();
        one.found.retain(|found| found.name_on_network != *identifier);
        let fresh = known == one.found.len();
        one.found.push(Found {
            name_on_network: identifier.clone(),
            peer,
            address,
            port,
        });
        fresh
    });
    if fresh != Some(true) {
        return;
    }
    let pool = counted::pool_push();
    let pairs: Vec<(Id, Id)> = info
        .chunks_exact(2)
        .map(|pair| (string::hand_out(&pair[0]), string::hand_out(&pair[1])))
        .collect();
    let info = if pairs.is_empty() {
        0
    } else {
        counted::autorelease(collections::dictionary_from(&pairs))
    };
    tell(browser, "browser:foundPeer:withDiscoveryInfo:", &[browser, peer, info]);
    counted::pool_pop(pool);
    screens::refresh(browser);
}

fn browser_numbered(number: &str) -> Option<Id> {
    browsers().iter().find(|one| one.number == number).map(|one| one.object)
}

fn lost(number: &str, identifier: &str) {
    let gone = browsers().iter_mut().find(|one| one.number == number).and_then(|one| {
        let place = one.found.iter().position(|found| found.name_on_network == identifier)?;
        Some((one.object, one.found.remove(place).peer))
    });
    if let Some((browser, peer)) = gone {
        tell(browser, "browser:lostPeer:", &[browser, peer]);
        screens::refresh(browser);
    }
}

fn failed(number: &str) {
    let error = counted::autorelease(extras::error(
        "NSNetServicesErrorDomain",
        -72000,
        "The network service could not be started",
    ));
    if let Some(browser) = browser_numbered(number) {
        tell(browser, "browser:didNotStartBrowsingForPeers:", &[browser, error]);
        return;
    }
    let advertiser = advertisers()
        .iter()
        .find(|(_, known)| known == number)
        .map(|&(object, _)| object);
    if let Some(advertiser) = advertiser {
        let message = "advertiser:didNotStartAdvertisingPeer:";
        tell(advertiser, message, &[advertiser, error]);
    }
}
