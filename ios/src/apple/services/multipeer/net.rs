//! The wire between two players: frames over one connection, encrypted or not, and reading them.
//!
//! Used by the other parts of this folder; `super::listener` makes the connections. Uses `super::secure`.
//!
//! What a stranger may make us hold is limited: the size of a frame before the player is taken in, the bytes
//! waiting for the delegates, and the time a connection may stay silent.
//!
//! Main parts, in order: the frames, the connection and writing, the room for waiting frames, and reading.

use std::io::{Error, ErrorKind, Read, Write};
use std::net::{IpAddr, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::secure;
use crate::apple_system::secure_channel::{ReadOutcome, SecureChannel};

/// Who asks to join, and answers to that.
pub(super) const INVITE: u8 = 1;
pub(super) const ACCEPT: u8 = 2;
pub(super) const DECLINE: u8 = 3;
/// Joins a session a connected player told of.
pub(super) const HELLO: u8 = 4;
/// The other players of a session.
pub(super) const PEERS: u8 = 5;
pub(super) const DATA: u8 = 6;
/// A file: its name, then its bytes in pieces, then the end.
pub(super) const RESOURCE: u8 = 7;
pub(super) const CHUNK: u8 = 8;
pub(super) const DONE: u8 = 9;
/// Between the fields of a frame, and between the players of a list.
pub(super) const FIELD: char = '\u{1f}';
pub(super) const RECORD: char = '\u{1e}';
/// No honest frame is longer, and none of one not yet taken in is longer than the second.
const LONGEST: usize = 16 * 1024 * 1024;
const LONGEST_STRANGER: usize = 1024 * 1024;
/// The bytes of all connections that may wait for the delegates before reading stops for a while.
const MOST_WAITING: usize = 32 * 1024 * 1024;
/// How long a player not yet taken in may stay silent: an invitation waits no longer.
const INVITATION_LIFE: Duration = Duration::from_secs(600);
/// A player who takes nothing for this long is gone.
const WRITE_PATIENCE: Duration = Duration::from_secs(30);

/// One connection to another phone. Both ends write whole frames.
pub(super) struct Connection {
    pub number: u64,
    pub address: IpAddr,
    /// The other side's certificate, empty on a connection in the open.
    pub certificate: Vec<u8>,
    stream: TcpStream,
    secure: Option<Mutex<SecureChannel>>,
    writing: Mutex<()>,
    /// Set before the end is told.
    over: AtomicBool,
    /// A player of ours: one we called, or one taken in.
    trusted: AtomicBool,
    invited: AtomicBool,
}

fn lock<Kept>(kept: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    kept.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Connection {
    /// A connection over `stream`, with the TLS set up on it, if any.
    pub(super) fn new(stream: TcpStream, secure: Option<(SecureChannel, Vec<u8>)>, is_ours: bool) -> Option<Arc<Self>> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let address = stream.peer_addr().ok()?.ip();
        // Small messages of a game go at once; without this they only go later.
        let _ = stream.set_nodelay(true);
        stream.set_write_timeout(Some(WRITE_PATIENCE)).ok()?;
        if is_ours {
            stream.set_read_timeout(None).ok()?;
        }
        let (channel, certificate) = secure.map_or((None, Vec::new()), |(channel, theirs)| (Some(channel), theirs));
        Some(Arc::new(Connection {
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            address,
            certificate,
            stream,
            secure: channel.map(Mutex::new),
            writing: Mutex::new(()),
            over: AtomicBool::new(false),
            trusted: AtomicBool::new(is_ours),
            invited: AtomicBool::new(false),
        }))
    }

    pub(super) fn is_encrypted(&self) -> bool {
        self.secure.is_some()
    }

    pub(super) fn send(&self, kind: u8, body: &[u8]) -> bool {
        let _turn = lock(&self.writing);
        let mut head = [0u8; 5];
        head[..4].copy_from_slice(&(body.len() as u32).to_be_bytes());
        head[4] = kind;
        self.write(&head) && self.write(body)
    }

    /// Called in turn (`writing`), so that the encrypted pieces leave in the order they were made.
    fn write(&self, bytes: &[u8]) -> bool {
        let mut stream = &self.stream;
        let Some(channel) = &self.secure else {
            return stream.write_all(bytes).is_ok();
        };
        bytes.chunks(secure::WIRE_PIECE).all(|piece| {
            // The engine is free again while the network takes the bytes, so that reading goes on.
            let wire = secure::encrypt(&mut lock(channel), piece);
            wire.is_some_and(|wire| stream.write_all(&wire).is_ok())
        })
    }

    pub(super) fn send_fields(&self, kind: u8, fields: &[&str]) -> bool {
        let fields: Vec<String> = fields.iter().map(|field| field.replace([FIELD, RECORD], " ")).collect();
        self.send(kind, fields.join(&FIELD.to_string()).as_bytes())
    }

    /// The player was taken in: longer frames pass, and silence is no longer the end.
    pub(super) fn trust(&self) {
        self.trusted.store(true, Ordering::Release);
        let _ = self.stream.set_read_timeout(None);
    }

    /// Whether this is the first invitation on the connection: there is only ever one.
    pub(super) fn first_invitation(&self) -> bool {
        !self.invited.swap(true, Ordering::AcqRel)
    }

    /// Whether the end was told already, or is about to be.
    pub(super) fn is_over(&self) -> bool {
        self.over.load(Ordering::Acquire)
    }

    pub(super) fn close(&self) {
        self.over.store(true, Ordering::Release);
        // Already closed is as good.
        let _ = self.stream.shutdown(std::net::Shutdown::Both);
        room().1.notify_all();
    }
}

// ----- Room for waiting frames -----

fn room() -> &'static (Mutex<usize>, Condvar) {
    static ROOM: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
    &ROOM
}

/// The room a frame takes until the delegates are through with it.
pub(super) struct Place(usize);

impl Drop for Place {
    fn drop(&mut self) {
        *lock(&room().0) -= self.0;
        room().1.notify_all();
    }
}

/// Waits until the frames before have been taken; the other side is held back meanwhile.
fn wait_for_room(connection: &Connection, bytes: usize) -> Place {
    let (waiting, changed) = room();
    let mut waiting = lock(waiting);
    while *waiting > MOST_WAITING && !connection.is_over() {
        waiting = changed.wait(waiting).unwrap_or_else(|poisoned| poisoned.into_inner());
    }
    *waiting += bytes;
    Place(bytes)
}

// ----- Reading -----

/// One frame of a connection.
pub(super) struct Frame {
    pub kind: u8,
    pub body: Vec<u8>,
    /// Given back when the frame is done with.
    _place: Place,
}

/// Hears each frame of a connection, then its end as `None`.
pub(super) type Heard = fn(&Arc<Connection>, Option<Frame>);

/// The connection's bytes as they were before encryption.
struct Plain<'connection> {
    connection: &'connection Connection,
    /// By when a stranger must have said what they want.
    deadline: Option<Instant>,
    wire: Vec<u8>,
}

impl Plain<'_> {
    /// Reads from the network into `into`, or (without one) into `wire`.
    fn read_network(&mut self, mut into: Option<&mut [u8]>) -> std::io::Result<usize> {
        let mut stream = &self.connection.stream;
        loop {
            if let Some(deadline) = self.deadline {
                if !secure::wait_no_longer_than(stream, deadline) {
                    return Err(ErrorKind::TimedOut.into());
                }
            }
            let read = match into.as_deref_mut() {
                Some(into) => stream.read(into),
                None => stream.read(&mut self.wire),
            };
            match read {
                // A wait begun before the player was taken in ran out: it goes on without one.
                Err(error)
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
                        && self.connection.trusted.load(Ordering::Acquire) =>
                {
                    self.deadline = None;
                    stream.set_read_timeout(None)?;
                }
                other => return other,
            }
        }
    }
}

impl Read for Plain<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let connection = self.connection;
        let Some(channel) = &connection.secure else {
            return self.read_network(Some(into));
        };
        let broken = || Error::from(ErrorKind::InvalidData);
        loop {
            // The engine is let go again before the network is waited for, so that writing goes on.
            let outcome = lock(channel).read_plain(into).map_err(|_| broken())?;
            match outcome {
                ReadOutcome::Data(count) => return Ok(count),
                ReadOutcome::EndOfStream => return Ok(0),
                ReadOutcome::WouldBlock => {}
            }
            let read = self.read_network(None)?;
            if read == 0 {
                return Ok(0);
            }
            if !secure::feed(&mut lock(channel), &self.wire[..read]) {
                return Err(broken());
            }
        }
    }
}

/// Reads frames until the connection ends; this runs on the connection's own thread.
pub(super) fn read(connection: &Arc<Connection>, deadline: Option<Instant>, heard: Heard) {
    let mut plain = Plain {
        connection,
        deadline,
        wire: vec![0; secure::WIRE_PIECE],
    };
    loop {
        let mut head = [0u8; 5];
        if plain.read_exact(&mut head).is_err() {
            break;
        }
        let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let is_trusted = connection.trusted.load(Ordering::Acquire);
        if length > if is_trusted { LONGEST } else { LONGEST_STRANGER } {
            break;
        }
        let mut body = vec![0; length];
        if plain.read_exact(&mut body).is_err() {
            break;
        }
        if plain.deadline.take().is_some() && !connection.trusted.load(Ordering::Acquire) {
            let _ = connection.stream.set_read_timeout(Some(INVITATION_LIFE));
        }
        let place = wait_for_room(connection, length);
        if connection.is_over() {
            break;
        }
        let frame = Frame {
            kind: head[4],
            body,
            _place: place,
        };
        heard(connection, Some(frame));
    }
    connection.close();
    heard(connection, None);
}
