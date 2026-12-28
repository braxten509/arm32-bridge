//! Making connections between players: the port we listen on, and calling another.
//!
//! Used by `super::discovery`, `super::session` and `super::referrals`. Uses `super::{net, secure}`.
//!
//! A connection starts with a few bytes from the caller saying whether TLS follows. A caller has
//! `HANDSHAKE_PATIENCE` to get through that and say what they want; no more than `MOST_CALLERS` are served at
//! once, and the port is closed when nobody is advertising, browsing or connected.
//!
//! Main parts, in order: the first bytes, listening, and calling.

use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use super::net::{self, Connection, Heard};
use super::secure;

/// The first bytes of a call, before the one that says whether TLS follows.
const GREETING: &[u8; 4] = b"GBNP";
const HANDSHAKE_PATIENCE: Duration = Duration::from_secs(10);
/// Callers served at one time: a session holds 8 players, with room for a few who wait.
const MOST_CALLERS: usize = 24;

struct Listening {
    port: u16,
    socket: TcpListener,
    stopped: Arc<AtomicBool>,
}

static LISTENING: Mutex<Option<Listening>> = Mutex::new(None);
static CALLERS: AtomicUsize = AtomicUsize::new(0);

fn listening() -> MutexGuard<'static, Option<Listening>> {
    LISTENING.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The port others connect to; listening starts with the first who asks. 0 when it cannot.
pub(super) fn port(heard: Heard) -> u16 {
    let mut listening = listening();
    if let Some(listening) = listening.as_ref() {
        return listening.port;
    }
    match start(heard) {
        Ok(started) => {
            let port = started.port;
            *listening = Some(started);
            port
        }
        Err(problem) => {
            crate::log!("nearby players: cannot listen: {problem}");
            0
        }
    }
}

fn start(heard: Heard) -> std::io::Result<Listening> {
    let listener = TcpListener::bind("0.0.0.0:0")?;
    let port = listener.local_addr()?.port();
    let socket = listener.try_clone()?;
    let stopped = Arc::new(AtomicBool::new(false));
    let is_stopped = stopped.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            if is_stopped.load(Ordering::Acquire) {
                break;
            }
            let Ok(stream) = stream else {
                continue;
            };
            if CALLERS.fetch_add(1, Ordering::AcqRel) >= MOST_CALLERS {
                CALLERS.fetch_sub(1, Ordering::AcqRel);
                continue;
            }
            std::thread::spawn(move || {
                serve(stream, heard);
                CALLERS.fetch_sub(1, Ordering::AcqRel);
            });
        }
    });
    Ok(Listening { port, socket, stopped })
}

/// Closes the port. The connections there are stay.
pub(super) fn stop() {
    let Some(listening) = listening().take() else {
        return;
    };
    listening.stopped.store(true, Ordering::Release);
    // SAFETY: the descriptor is the listener's, which `listening` holds; this wakes the waiting `accept`.
    unsafe { libc::shutdown(listening.socket.as_raw_fd(), libc::SHUT_RDWR) };
}

/// One caller, from their first byte to their end.
fn serve(stream: TcpStream, heard: Heard) {
    let deadline = Instant::now() + HANDSHAKE_PATIENCE;
    let mut greeting = [0u8; 5];
    let mut wire = &stream;
    if !secure::wait_no_longer_than(&stream, deadline) || wire.read_exact(&mut greeting).is_err() {
        return;
    }
    if &greeting[..4] != GREETING {
        return;
    }
    let channel = match greeting[4] {
        1 => match secure::handshake(&stream, true, deadline) {
            Some(channel) => Some(channel),
            None => return,
        },
        _ => None,
    };
    if let Some(connection) = Connection::new(stream, channel, false) {
        net::read(&connection, Some(deadline), heard);
    }
}

fn dial(address: IpAddr, port: u16, patience: Duration, is_encrypted: bool) -> Option<Arc<Connection>> {
    let address = SocketAddr::new(address, port);
    let stream = TcpStream::connect_timeout(&address, patience).ok()?;
    let mut greeting = [0u8; 5];
    greeting[..4].copy_from_slice(GREETING);
    greeting[4] = u8::from(is_encrypted);
    stream.set_write_timeout(Some(HANDSHAKE_PATIENCE)).ok()?;
    (&stream).write_all(&greeting).ok()?;
    let channel = if is_encrypted {
        // Without the TLS that was wanted there is no connection: nothing is ever said in the open instead.
        Some(secure::handshake(&stream, false, Instant::now() + HANDSHAKE_PATIENCE)?)
    } else {
        None
    };
    Connection::new(stream, channel, true)
}

/// Connects on a thread of its own; `then` gets the connection, or `None` when it could not be made.
pub(super) fn connect(
    address: IpAddr,
    port: u16,
    patience: Duration,
    is_encrypted: bool,
    heard: Heard,
    then: impl FnOnce(Option<Arc<Connection>>) + Send + 'static,
) {
    std::thread::spawn(move || {
        let made = dial(address, port, patience, is_encrypted);
        then(made.clone());
        if let Some(made) = made {
            net::read(&made, None, heard);
        }
    });
}
