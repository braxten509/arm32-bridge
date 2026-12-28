//! Joining the other players a new fellow told of, after checking each one.
//!
//! Used by `super::session` (a list arrived) and `super::discovery` (a player was found). Uses
//! `super::{admission, listener, session}`.
//!
//! What a fellow says is not taken at its word: only an address of the local network is called, only of a
//! player this phone found there itself or is connected to already at that very address, never twice at once,
//! and never more than a session holds. A player not found yet is kept a while for when they are.
//!
//! Main parts, in order: what is kept, players found, the list, and calling one.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use super::net::{self, FIELD, RECORD};
use super::session::{self, Link};
use super::{admission, listener, on_delegate_queue};
use crate::apple_objects::runtime::Id;

const PATIENCE: Duration = Duration::from_secs(15);
const MOST_SEEN: usize = 128;
const MOST_UNFOUND: usize = 16;

/// A player another told of.
#[derive(Clone, PartialEq)]
struct Referral {
    session: Id,
    identifier: String,
    name: String,
    address: IpAddr,
    port: u16,
    secret: String,
}

/// Players this phone found on the network itself: identifier, address and port.
static SEEN: Mutex<Vec<(String, IpAddr, u16)>> = Mutex::new(Vec::new());
/// Told of, but not found yet.
static UNFOUND: Mutex<Vec<Referral>> = Mutex::new(Vec::new());
/// Being called now.
static CALLING: Mutex<Vec<(Id, String)>> = Mutex::new(Vec::new());

fn lock<Kept>(kept: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// This phone's own search found a player.
pub(super) fn found(identifier: &str, address: IpAddr, port: u16) {
    {
        let mut seen = lock(&SEEN);
        seen.retain(|(known, ..)| known != identifier);
        if seen.len() >= MOST_SEEN {
            seen.remove(0);
        }
        seen.push((identifier.to_string(), address, port));
    }
    let waited: Vec<Referral> = {
        let mut unfound = lock(&UNFOUND);
        let (waited, others) = std::mem::take(&mut *unfound)
            .into_iter()
            .partition(|referral| referral.identifier == identifier);
        *unfound = others;
        waited
    };
    if !waited.is_empty() {
        on_delegate_queue(move || waited.into_iter().for_each(consider));
    }
}

/// Forgets what waits for a session that ended.
pub(super) fn forget(session: Id) {
    lock(&UNFOUND).retain(|referral| referral.session != session);
}

/// The list a fellow of `session` sent.
pub(super) fn told(session: Id, body: &[u8]) {
    let text = String::from_utf8_lossy(body);
    for record in text.split(RECORD).take(session::MOST_OTHERS) {
        let words: Vec<&str> = record.split(FIELD).collect();
        let &[identifier, name, address, port, secret] = words.as_slice() else {
            continue;
        };
        let address: IpAddr = address.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
        consider(Referral {
            session,
            identifier: identifier.to_string(),
            name: name.to_string(),
            address,
            port: port.parse().unwrap_or(0),
            secret: secret.to_string(),
        });
    }
}

fn is_local(address: IpAddr) -> bool {
    matches!(address, IpAddr::V4(address) if address.is_private() || address.is_link_local())
}

fn is_known(referral: &Referral) -> bool {
    let is_that = |identifier: &str, address: IpAddr, port: u16| {
        identifier == referral.identifier && address == referral.address && port == referral.port
    };
    lock(&SEEN)
        .iter()
        .any(|(identifier, address, port)| is_that(identifier, *address, *port))
        || session::whereabouts()
            .iter()
            .any(|(identifier, address, port)| is_that(identifier, *address, *port))
}

fn consider(referral: Referral) {
    if !is_local(referral.address) || referral.port == 0 {
        crate::log!("nearby players: told of an address that is not on the local network; left alone");
        return;
    }
    let calling = lock(&CALLING)
        .iter()
        .filter(|(session, _)| *session == referral.session)
        .map(|(_, identifier)| identifier.clone())
        .collect::<Vec<_>>();
    if calling.contains(&referral.identifier)
        || session::has(referral.session, &referral.identifier)
        || session::count(referral.session) + calling.len() >= session::MOST_OTHERS
    {
        return;
    }
    if is_known(&referral) {
        call(referral);
    } else {
        let mut unfound = lock(&UNFOUND);
        if unfound.len() < MOST_UNFOUND && !unfound.contains(&referral) {
            unfound.push(referral);
        }
    }
}

fn call(referral: Referral) {
    let session = referral.session;
    lock(&CALLING).push((session, referral.identifier.clone()));
    let peer = super::other(&referral.identifier, &referral.name);
    let [mine, my_name, my_port, my_secret] = session::who_we_are(session);
    let wish = admission::preference(session).to_string();
    let is_encrypted = admission::wants_encryption(session);
    let Referral {
        address,
        port,
        secret,
        identifier,
        ..
    } = referral;
    listener::connect(address, port, PATIENCE, is_encrypted, session::arrived, move |made| {
        let adding = made.clone();
        let theirs = secret.clone();
        // Queued before the answer is read, so the link is there when it comes.
        on_delegate_queue(move || {
            lock(&CALLING).retain(|(one, known)| *one != session || *known != identifier);
            if let Some(connection) = adding {
                session::add(Link {
                    session,
                    peer,
                    connection,
                    connected: false,
                    invited: false,
                    port,
                    secret: theirs,
                    held: None,
                });
            }
        });
        if let Some(connection) = made {
            connection.send_fields(net::HELLO, &[&secret, &mine, &my_name, &my_port, &my_secret, &wish]);
        }
    });
}
