//! Invitations that came to our advertisers and are not answered yet.
//!
//! Used by `super::session` (an invitation arrived or its connection ended), `super::discovery` (an advertiser
//! stopped) and `super::screens`. Uses `super::{admission, handlers, session}`.
//!
//! One connection invites once. An invitation is over when it is answered, when its connection ends (the one
//! who asked gives up, and a silent connection runs out) or when its advertiser stops.
//!
//! Main parts, in order: what waits, asking the game, the answer, and ending.

use std::sync::{Arc, Mutex, MutexGuard};

use super::net::{self, Connection};
use super::session::{self, Link};
use super::{admission, handlers, later, on_delegate_queue, screens, tell};
use crate::apple::core_data::data;
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::Id;
use crate::apple_system::mach::{block_release, BlockHeader};

/// Between the words and the game's own bytes of an invitation.
pub(super) const END_OF_WORDS: u8 = 0;
/// Invitations that may wait for an answer at one time.
const MOST_WAITING: usize = 8;

/// Who waits for the answer to an invitation.
struct Guest {
    connection: Arc<Connection>,
    advertiser: Id,
    peer: Id,
    port: u16,
    secret: String,
    /// The inviter's `MCEncryptionPreference`.
    wish: String,
}

static WAITING: Mutex<Vec<Guest>> = Mutex::new(Vec::new());

fn waiting() -> MutexGuard<'static, Vec<Guest>> {
    WAITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// An invitation arrived; heard on the delegates' queue.
pub(super) fn arrived(connection: &Arc<Connection>, body: &[u8]) {
    if !connection.first_invitation() {
        return connection.close();
    }
    let split = body.iter().position(|&byte| byte == END_OF_WORDS);
    let (words, context) = match split {
        Some(place) => (&body[..place], &body[place + 1..]),
        None => (body, &body[..0]),
    };
    let words = session::fields(words);
    let context = context.to_vec();
    let connection = connection.clone();
    later(move || ask_the_game(connection, &words, &context));
}

fn ask_the_game(connection: Arc<Connection>, words: &[String], context: &[u8]) {
    let [identifier, name, port, secret, wanted, _, wish] = words else {
        return connection.close();
    };
    let advertiser = super::discovery::advertiser_of(wanted);
    let is_full = waiting().len() >= MOST_WAITING;
    let Some(advertiser) = advertiser.filter(|_| !is_full && !connection.is_over()) else {
        connection.send(net::DECLINE, &[]);
        return connection.close();
    };
    let peer = super::other(identifier, name);
    let number = connection.number;
    waiting().push(Guest {
        connection,
        advertiser,
        peer,
        port: port.parse().unwrap_or(0),
        secret: secret.clone(),
        wish: wish.clone(),
    });
    let block = handlers::make(answered as usize, number);
    let context = if context.is_empty() {
        0
    } else {
        counted::autorelease(data::make(context))
    };
    let message = "advertiser:didReceiveInvitationFromPeer:withContext:invitationHandler:";
    tell(advertiser, message, &[advertiser, peer, context, block]);
    // The assistant's advertiser has no delegate of the game's; it asks the player itself.
    screens::assist(advertiser, peer, block);
    block_release(block as *mut BlockHeader);
}

fn take(number: u64) -> Option<Guest> {
    let mut waiting = waiting();
    let place = waiting.iter().position(|guest| guest.connection.number == number)?;
    Some(waiting.remove(place))
}

/// The handler `^(BOOL accept, MCSession *session)`.
pub(super) extern "C" fn answered(block: usize, accept: u8, into: Id) {
    // SAFETY: the game calls a block of ours that it holds.
    let number = unsafe { handlers::number_of(block) };
    let Some(guest) = take(number) else {
        return;
    };
    if accept == 0 || into == 0 {
        guest.connection.send(net::DECLINE, &[]);
        return;
    }
    counted::retain(into);
    on_delegate_queue(move || {
        join(guest, into);
        counted::release(into);
    });
}

fn join(guest: Guest, into: Id) {
    let Guest {
        connection,
        peer,
        port,
        secret,
        wish,
        ..
    } = guest;
    // The one who asked may have stopped waiting.
    if connection.is_over() {
        return;
    }
    let identifier = super::identifier_of(peer);
    let fits = !session::is_full(into) && !session::has(into, &identifier);
    if !fits || !admission::agrees(into, &wish, &connection) {
        connection.send(net::DECLINE, &[]);
        return connection.close();
    }
    connection.trust();
    session::add(Link {
        session: into,
        peer,
        connection: connection.clone(),
        connected: false,
        invited: true,
        port,
        secret,
        held: None,
    });
    let [mine, name, my_port, my_secret] = session::who_we_are(into);
    let mine_wish = admission::preference(into).to_string();
    connection.send_fields(net::ACCEPT, &[&mine, &name, &my_port, &my_secret, &mine_wish]);
    admission::admit(&connection, into, peer);
}

/// The connection ended: nobody waits for its answer any more.
pub(super) fn lost(connection: &Connection) {
    drop(take(connection.number));
}

/// An advertiser stopped: whoever still waits for it is turned away.
pub(super) fn advertiser_gone(advertiser: Id) {
    let gone: Vec<Guest> = {
        let mut waiting = waiting();
        let (gone, kept) = std::mem::take(&mut *waiting)
            .into_iter()
            .partition(|guest| guest.advertiser == advertiser);
        *waiting = kept;
        gone
    };
    for guest in gone {
        guest.connection.send(net::DECLINE, &[]);
        guest.connection.close();
    }
}

/// The player an advertiser shows.
pub(super) fn peer_of(advertiser: Id) -> Id {
    property_get(advertiser, "myPeerID").unwrap_or(0) as Id
}
