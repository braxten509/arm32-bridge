//! `MCSession` with a phone: who is connected, what is sent and received, and joining the other players.
//!
//! Used by `super::register` and the other parts of this folder. Uses `super::net` for the wire,
//! `super::transfer` for files, `super::admission` for who is let in and `super::referrals` for the other
//! players a fellow tells of. Everything that changes a link runs on the delegates' queue.
//!
//! Main parts, in order: the links, the session's methods, what the wire tells, joining, and telling.

use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};

use super::net::{self, Connection, Frame, FIELD, RECORD};
use super::{admission, identifier, identifier_of, invitations, listener, on_delegate_queue, referrals};
use super::{tell, text_of, transfer};
use crate::apple::core_data::{collections, data};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `MCSessionState`.
const NOT_CONNECTED: usize = 0;
const CONNECTING: usize = 1;
const CONNECTED: usize = 2;
/// `MCErrorCode`.
const NOT_CONNECTED_ERROR: isize = 1;
const INVALID_PARAMETER: isize = 2;
const UNSUPPORTED: isize = 3;
/// The other players a session holds (`kMCSessionMaximumNumberOfPeers` is 8, with our own).
pub(super) const MOST_OTHERS: usize = 7;
/// What a player may send while the delegate has not yet taken them in.
const MOST_HELD: usize = 16 * 1024 * 1024;

/// One connection of a session to another player.
pub(super) struct Link {
    pub session: Id,
    pub peer: Id,
    pub connection: Arc<Connection>,
    pub connected: bool,
    /// Whether this one came of an invitation: only then do we tell of our other players.
    pub invited: bool,
    /// Where the other listens, and what lets a third one join its session.
    pub port: u16,
    pub secret: String,
    /// What the player sent while the delegate decides about them.
    pub held: Option<Vec<Frame>>,
}

static LINKS: Mutex<Vec<Link>> = Mutex::new(Vec::new());
/// Each session's secret.
static SECRETS: Mutex<Vec<(Id, String)>> = Mutex::new(Vec::new());

pub(super) fn links() -> MutexGuard<'static, Vec<Link>> {
    LINKS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn secrets() -> MutexGuard<'static, Vec<(Id, String)>> {
    SECRETS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn secret(session: Id) -> String {
    let known = secrets()
        .iter()
        .find(|(known, _)| *known == session)
        .map(|(_, secret)| secret.clone());
    known.unwrap_or_else(|| {
        // Made before the lock is taken: it sends messages.
        let fresh = identifier();
        secrets().push((session, fresh.clone()));
        fresh
    })
}

fn session_of(secret: &str) -> Option<Id> {
    secrets()
        .iter()
        .find(|(_, known)| known == secret)
        .map(|&(session, _)| session)
}

/// The player a session belongs to.
pub(super) fn own_peer(session: Id) -> Id {
    property_get(session, "myPeerID").unwrap_or(0) as Id
}

pub(super) fn register() {
    let class = runtime::class_named("MCSession");
    methods(
        class,
        &[
            ("connectedPeers", connected_peers as usize),
            ("sendData:toPeers:withMode:error:", send_data as usize),
            ("disconnect", disconnect as usize),
            ("cancelConnectPeer:", cancel as usize),
            ("startStreamWithName:toPeer:error:", stream as usize),
            (
                "sendResourceAtURL:withName:toPeer:withCompletionHandler:",
                transfer::send_resource as usize,
            ),
        ],
    );
    sweeper::sweep_releasing_class(class, gone);
}

fn gone(session: Id) {
    let ended: Vec<Arc<Connection>> = {
        let mut links = links();
        let ended = links
            .iter()
            .filter(|link| link.session == session)
            .map(|link| link.connection.clone())
            .collect();
        links.retain(|link| link.session != session);
        ended
    };
    ended.iter().for_each(|connection| connection.close());
    secrets().retain(|(known, _)| *known != session);
    referrals::forget(session);
    super::close_if_idle();
}

// ----- The session's methods -----

fn connected_of(session: Id) -> Vec<(Id, Arc<Connection>)> {
    links()
        .iter()
        .filter(|link| link.session == session && link.connected)
        .map(|link| (link.peer, link.connection.clone()))
        .collect()
}

pub(super) fn connection_to(session: Id, peer: Id) -> Option<Arc<Connection>> {
    let identifier = identifier_of(peer);
    let connected = connected_of(session);
    connected
        .into_iter()
        .find(|&(other, _)| identifier_of(other) == identifier)
        .map(|(_, connection)| connection)
}

extern "C" fn connected_peers(this: Id, _: Sel) -> Id {
    let peers: Vec<Id> = connected_of(this).iter().map(|&(peer, _)| peer).collect();
    collections::array_autoreleased(&peers)
}

pub(super) fn failure(code: isize, why: &str) -> Id {
    counted::autorelease(extras::error(super::ERROR_DOMAIN, code, why))
}

fn fail(error: *mut Id, code: isize, why: &str) -> bool {
    if !error.is_null() {
        unsafe { *error = failure(code, why) };
    }
    false
}

extern "C" fn send_data(this: Id, _: Sel, message: Id, peers: Id, _mode: isize, error: *mut Id) -> bool {
    let peers = collections::array_items(peers);
    if message == 0 || peers.is_empty() {
        return fail(error, INVALID_PARAMETER, "Invalid parameter passed to sendData");
    }
    let mut connections = Vec::new();
    for peer in peers {
        let Some(connection) = connection_to(this, peer) else {
            return fail(error, NOT_CONNECTED_ERROR, "Peer is not connected");
        };
        connections.push(connection);
    }
    // TCP delivers both of the modes, reliably and in order.
    let bytes = data::bytes(message);
    let sent = connections
        .iter()
        .fold(true, |sent, connection| connection.send(net::DATA, &bytes) && sent);
    sent || fail(error, NOT_CONNECTED_ERROR, "Peer is not connected")
}

extern "C" fn disconnect(this: Id, _: Sel) {
    let all: Vec<Arc<Connection>> = links()
        .iter()
        .filter(|link| link.session == this)
        .map(|link| link.connection.clone())
        .collect();
    all.iter().for_each(|connection| connection.close());
}

extern "C" fn cancel(this: Id, _: Sel, peer: Id) {
    let identifier = identifier_of(peer);
    let all: Vec<(Id, Arc<Connection>)> = links()
        .iter()
        .filter(|link| link.session == this)
        .map(|link| (link.peer, link.connection.clone()))
        .collect();
    all.iter()
        .filter(|(other, _)| identifier_of(*other) == identifier)
        .for_each(|(_, connection)| connection.close());
}

extern "C" fn stream(_this: Id, _: Sel, _name: Id, _peer: Id, error: *mut Id) -> Id {
    fail(error, UNSUPPORTED, "Streams are not supported");
    0
}

// ----- What the wire tells -----

/// Heard from every connection; `None` when it ended.
pub(super) fn arrived(connection: &Arc<Connection>, frame: Option<Frame>) {
    let connection = connection.clone();
    on_delegate_queue(move || match frame {
        Some(frame) => heard(&connection, frame),
        None => ended(&connection),
    });
}

fn link_of(connection: &Connection) -> Option<(Id, Id, bool, bool)> {
    links()
        .iter()
        .find(|link| link.connection.number == connection.number)
        .map(|link| (link.session, link.peer, link.connected, link.invited))
}

pub(super) fn fields(body: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(body).split(FIELD).map(str::to_string).collect()
}

/// Keeps the frame for later when its player waits for the delegate's word; false when nobody does.
fn hold_back(connection: &Arc<Connection>, frame: Frame) -> Option<Frame> {
    let mut links = links();
    let held = links
        .iter_mut()
        .find(|link| link.connection.number == connection.number)
        .and_then(|link| link.held.as_mut());
    let Some(held) = held else {
        return Some(frame);
    };
    let bytes: usize = held.iter().map(|frame| frame.body.len()).sum();
    if bytes + frame.body.len() > MOST_HELD {
        connection.close();
    } else {
        held.push(frame);
    }
    None
}

fn heard(connection: &Arc<Connection>, frame: Frame) {
    if connection.is_over() {
        return;
    }
    // Only what the answer needs passes before the delegate has said yes.
    let is_answer = matches!(frame.kind, net::ACCEPT | net::DECLINE);
    let frame = if is_answer {
        frame
    } else {
        let Some(frame) = hold_back(connection, frame) else {
            return;
        };
        frame
    };
    let body = &frame.body[..];
    match (frame.kind, link_of(connection)) {
        (net::INVITE, None) => invitations::arrived(connection, body),
        (net::HELLO, None) => hello(connection, &fields(body)),
        (net::ACCEPT, Some((session, peer, false, _))) => accepted(connection, session, peer, &fields(body)),
        (net::DECLINE, Some(_)) => connection.close(),
        (net::PEERS, Some((session, _, true, true))) => referrals::told(session, body),
        (net::DATA, Some((session, peer, true, _))) => {
            let message = data::make(body);
            tell(session, "session:didReceiveData:fromPeer:", &[session, message, peer]);
            counted::release(message);
        }
        (net::RESOURCE, Some((session, peer, true, _))) => {
            transfer::began(connection, session, peer, &fields(body));
        }
        (net::CHUNK, Some(_)) => transfer::chunk(connection, body),
        (net::DONE, Some(_)) => transfer::done(connection, &fields(body)),
        // A stranger who says anything else is not served.
        (_, None) => connection.close(),
        _ => {}
    }
}

fn ended(connection: &Arc<Connection>) {
    transfer::lost(connection);
    invitations::lost(connection);
    let link = {
        let mut links = links();
        let place = links
            .iter()
            .position(|link| link.connection.number == connection.number);
        place.map(|place| links.remove(place))
    };
    if let Some(link) = link {
        changed(link.session, link.peer, NOT_CONNECTED);
    }
    super::close_if_idle();
}

fn changed(session: Id, peer: Id, state: usize) {
    tell(session, "session:peer:didChangeState:", &[session, peer, state]);
    super::screens::session_changed(session);
}

/// An invited player could not be reached at all.
pub(super) fn never_connected(session: Id, peer: Id) {
    changed(session, peer, CONNECTING);
    changed(session, peer, NOT_CONNECTED);
}

// ----- Joining -----

/// Whether the session has, or is making, a connection to this player.
pub(super) fn has(session: Id, identifier: &str) -> bool {
    let mut peers: Vec<Id> = links()
        .iter()
        .filter(|link| link.session == session)
        .map(|link| link.peer)
        .collect();
    peers.push(own_peer(session));
    peers.into_iter().any(|peer| identifier_of(peer) == identifier)
}

/// The other players a session has or is making a connection to.
pub(super) fn count(session: Id) -> usize {
    links().iter().filter(|link| link.session == session).count()
}

pub(super) fn is_full(session: Id) -> bool {
    count(session) >= MOST_OTHERS
}

/// Each connected player's identifier, address and port.
pub(super) fn whereabouts() -> Vec<(String, IpAddr, u16)> {
    let known: Vec<(Id, IpAddr, u16)> = links()
        .iter()
        .filter(|link| link.connected)
        .map(|link| (link.peer, link.connection.address, link.port))
        .collect();
    known
        .into_iter()
        .map(|(peer, address, port)| (identifier_of(peer), address, port))
        .collect()
}

/// Takes a new link into the session, still connecting, and tells the delegate.
pub(super) fn add(link: Link) {
    let (session, peer) = (link.session, link.peer);
    links().push(link);
    changed(session, peer, CONNECTING);
}

/// Holds back what this connection sends until `decided`.
pub(super) fn hold(connection: &Connection) {
    if let Some(link) = links()
        .iter_mut()
        .find(|link| link.connection.number == connection.number)
    {
        link.held = Some(Vec::new());
    }
}

/// The delegate's word on a player's certificate; only the first counts.
pub(super) fn decided(number: u64, accept: bool) {
    let found = links()
        .iter_mut()
        .find(|link| link.connection.number == number)
        .and_then(|link| link.held.take().map(|held| (link.connection.clone(), held)));
    let Some((connection, held)) = found else {
        return;
    };
    if !accept {
        return connection.close();
    }
    connected(&connection);
    held.into_iter().for_each(|frame| heard(&connection, frame));
}

/// Marks the link as connected, tells, and tells the new one of the others.
pub(super) fn connected(connection: &Arc<Connection>) {
    let found = links()
        .iter_mut()
        .find(|link| link.connection.number == connection.number)
        .map(|link| {
            link.connected = true;
            (link.session, link.peer, link.invited)
        });
    let Some((session, peer, invited)) = found else {
        return;
    };
    changed(session, peer, CONNECTED);
    if invited {
        tell_of_others(connection, session);
    }
}

/// What the other needs to reach us: our identifier, name, port and the session's secret.
pub(super) fn who_we_are(session: Id) -> [String; 4] {
    let peer = own_peer(session);
    [
        identifier_of(peer),
        text_of(peer, "displayName"),
        listener::port(arrived).to_string(),
        secret(session),
    ]
}

fn accepted(connection: &Arc<Connection>, session: Id, peer: Id, words: &[String]) {
    let [_, _, port, secret, wish] = words else {
        return connection.close();
    };
    // Already being decided: an answer counts once.
    if links()
        .iter()
        .any(|link| link.connection.number == connection.number && link.held.is_some())
    {
        return;
    }
    if !admission::agrees(session, wish, connection) {
        return connection.close();
    }
    if let Some(link) = links()
        .iter_mut()
        .find(|link| link.connection.number == connection.number)
    {
        link.port = port.parse().unwrap_or(0);
        link.secret = secret.clone();
    }
    admission::admit(connection, session, peer);
}

fn tell_of_others(connection: &Arc<Connection>, session: Id) {
    let others: Vec<(Id, IpAddr, u16, String)> = links()
        .iter()
        .filter(|link| link.session == session && link.connected && link.connection.number != connection.number)
        .map(|link| (link.peer, link.connection.address, link.port, link.secret.clone()))
        .collect();
    let records: Vec<String> = others
        .into_iter()
        .map(|(peer, address, port, secret)| {
            let words = [
                identifier_of(peer),
                text_of(peer, "displayName").replace([FIELD, RECORD], " "),
                address.to_string(),
                port.to_string(),
                secret,
            ];
            words.join(&FIELD.to_string())
        })
        .collect();
    if !records.is_empty() {
        connection.send(net::PEERS, records.join(&RECORD.to_string()).as_bytes());
    }
}

fn hello(connection: &Arc<Connection>, words: &[String]) {
    let [wanted, identifier, name, port, theirs, wish] = words else {
        return connection.close();
    };
    let session = session_of(wanted).filter(|&session| !has(session, identifier) && !is_full(session));
    let Some(session) = session.filter(|&session| admission::agrees(session, wish, connection)) else {
        return connection.close();
    };
    connection.trust();
    let peer = super::other(identifier, name);
    add(Link {
        session,
        peer,
        connection: connection.clone(),
        connected: false,
        invited: false,
        port: port.parse().unwrap_or(0),
        secret: theirs.clone(),
        held: None,
    });
    let [mine, my_name, my_port, my_secret] = who_we_are(session);
    let my_wish = admission::preference(session).to_string();
    connection.send_fields(net::ACCEPT, &[&mine, &my_name, &my_port, &my_secret, &my_wish]);
    admission::admit(connection, session, peer);
}
