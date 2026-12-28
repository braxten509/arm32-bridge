//! Whether a new player is taken into a session: encryption wishes and the delegate's word.
//!
//! The wishes are both sides' `MCEncryptionPreference`; the word is on the other's certificate.
//!
//! Used by `super::{session, invitations, referrals, discovery}`. Uses `super::handlers` and `security`'s
//! certificates.
//!
//! `MCEncryptionRequired`, Apple's default, never lets a player in on a connection in the open, nor one who
//! wants none; `MCEncryptionNone` lets in nobody who requires it. While the delegate has not answered, what
//! the new player sends is held back.
//!
//! Main parts, in order: the wishes, then the certificate.

use std::sync::Arc;

use super::net::Connection;
use super::{handlers, on_delegate_queue, session, tell};
use crate::apple::core_data::collections;
use crate::apple::core_data::security::{certificate_from_der, trust};
use crate::apple::shared::counted;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id};
use crate::apple_system::mach::{block_release, BlockHeader};

// `MCEncryptionPreference`.
const OPTIONAL: u64 = 0;
const REQUIRED: u64 = 1;
const NONE: u64 = 2;
const CERTIFICATE_MESSAGE: &str = "session:didReceiveCertificate:fromPeer:certificateHandler:";

/// The session's `MCEncryptionPreference`.
pub(super) fn preference(session: Id) -> u64 {
    property_get(session, "encryptionPreference").unwrap_or(REQUIRED)
}

/// Whether this session's own calls use TLS.
pub(super) fn wants_encryption(session: Id) -> bool {
    preference(session) != NONE
}

/// Whether the session may take a player with this wish, on this connection.
pub(super) fn agrees(session: Id, theirs: &str, connection: &Connection) -> bool {
    let theirs = theirs.parse().unwrap_or(OPTIONAL);
    match preference(session) {
        REQUIRED => theirs != NONE && connection.is_encrypted(),
        NONE => theirs != REQUIRED,
        _ => theirs != REQUIRED || connection.is_encrypted(),
    }
}

/// Takes the player of this connection in, once the delegate has no word against their certificate.
///
/// Runs on the delegates' queue, with the link already there.
pub(super) fn admit(connection: &Arc<Connection>, session: Id, peer: Id) {
    let delegate = property_get(session, "delegate").unwrap_or(0) as Id;
    if delegate == 0 || !runtime::responds(delegate, CERTIFICATE_MESSAGE) {
        return session::connected(connection);
    }
    session::hold(connection);
    let certificate = certificate_from_der(&connection.certificate)
        .and_then(|certificate| trust::make_certificate_object(Arc::new(certificate)));
    let list = certificate.map_or(0, |certificate| {
        let list = collections::array_from(&[certificate]);
        counted::release(certificate);
        counted::autorelease(list)
    });
    let block = handlers::make(certificate_answered as usize, connection.number);
    tell(session, CERTIFICATE_MESSAGE, &[session, list, peer, block]);
    block_release(block as *mut BlockHeader);
}

/// The handler `^(BOOL accept)`.
extern "C" fn certificate_answered(block: usize, accept: u8) {
    // SAFETY: the game calls a block of ours that it holds.
    let number = unsafe { handlers::number_of(block) };
    on_delegate_queue(move || session::decided(number, accept != 0));
}
