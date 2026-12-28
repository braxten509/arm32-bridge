//! TLS between two players, over the layer's own TLS engine (`SecureChannel`).
//!
//! Used by `super::net`. Uses `crate::apple_system::secure_channel` and `security`'s throwaway certificate.
//!
//! Each side makes a certificate for the connection and shows it to the other. Neither can check who the
//! other is, as between two iPhones without a `securityIdentity`: the certificate is handed to the game,
//! which may refuse it.
//!
//! Main parts, in order: the settings, the handshake, then feeding and taking bytes.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Instant;

use crate::apple::core_data::security::throwaway_identity::throwaway_identity;
use crate::apple_system::secure_channel::{ChannelSettings, HandshakeOutcome, SecureChannel};

/// The bytes read from the network in one go.
pub(super) const WIRE_PIECE: usize = 16 * 1024;
/// No handshake takes more turns than this.
const MOST_TURNS: usize = 64;

/// Sets the read timeout to what is left until `deadline`; false when nothing is.
pub(super) fn wait_no_longer_than(stream: &TcpStream, deadline: Instant) -> bool {
    let left = deadline.saturating_duration_since(Instant::now());
    !left.is_zero() && stream.set_read_timeout(Some(left)).is_ok()
}

/// Hands the engine all of `bytes`, which came from the network.
pub(super) fn feed(channel: &mut SecureChannel, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        match channel.feed_encrypted(bytes) {
            Ok(taken) if taken > 0 => bytes = &bytes[taken.min(bytes.len())..],
            _ => return false,
        }
    }
    true
}

/// Encrypts `bytes` and gives what has to go on the wire, with anything the engine had waiting.
pub(super) fn encrypt(channel: &mut SecureChannel, mut bytes: &[u8]) -> Option<Vec<u8>> {
    let mut wire = Vec::new();
    while !bytes.is_empty() {
        let taken = channel.write_plain(bytes).ok()?;
        let waiting = channel.take_encrypted();
        if taken == 0 && waiting.is_empty() {
            return None;
        }
        wire.extend(waiting);
        bytes = &bytes[taken.min(bytes.len())..];
    }
    wire.extend(channel.take_encrypted());
    Some(wire)
}

/// Sets up TLS on a fresh connection by `deadline`; the channel and the other's certificate.
pub(super) fn handshake(stream: &TcpStream, is_server: bool, deadline: Instant) -> Option<(SecureChannel, Vec<u8>)> {
    let settings = ChannelSettings {
        is_server,
        local_identity: Some(throwaway_identity()?),
        verify_peer: false,
        verify_hostname: false,
        allow_any_root: true,
        request_client_certificate: is_server,
        ..ChannelSettings::default()
    };
    let mut channel = SecureChannel::new(settings).ok()?;
    let mut piece = vec![0; WIRE_PIECE];
    let mut wire = stream;
    for _ in 0..MOST_TURNS {
        let outcome = channel.handshake().ok()?;
        let out = channel.take_encrypted();
        if !out.is_empty() {
            wire.write_all(&out).ok()?;
        }
        match outcome {
            HandshakeOutcome::Complete => {
                let theirs = channel.peer_certificates_der().into_iter().next().unwrap_or_default();
                return Some((channel, theirs));
            }
            HandshakeOutcome::NeedsOutput => {}
            HandshakeOutcome::NeedsInput => {
                if !wait_no_longer_than(stream, deadline) {
                    return None;
                }
                let read = wire.read(&mut piece).ok()?;
                if read == 0 || !feed(&mut channel, &piece[..read]) {
                    return None;
                }
            }
            HandshakeOutcome::VerifyPeer => return None,
        }
    }
    None
}
