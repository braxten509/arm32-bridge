//! GrapheneOS-safe POSIX offline socket and synthetic DNS layer for native C/C++ games.
//!
//! Used by 32-bit Android (`src/android/system_calls/`), 64-bit Android (`pacer/src/`), and iPhone
//! (`ios/src/apple_system/net/`). When GrapheneOS Network is OFF, `socket(AF_INET, ...)` fails with
//! `EACCES` at creation time and swapping later with `dup2` breaks `epoll`, duplicated descriptors,
//! and `FD_CLOEXEC`.
//!
//! Instead, in Offline Play mode we allocate an `AF_UNIX` stream socketpair right at `socket()`
//! time, preserve `SOCK_NONBLOCK`/`SOCK_CLOEXEC`, map hosts to synthetic `198.18.x.y` addresses,
//! and serve HTTP/1.1 requests in-process on `connect()`.
//!
//! Main parts, in order: synthetic IP range constants, `SyntheticSocket` metadata table, DNS lookup
//! table (`resolve_synthetic_host`), socket lifecycle helpers (`create_offline_socket`,
//! `connect_offline_socket`, `socket_error`, `close_offline_socket`), and HTTP/1.1 responder loop.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::io::{FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use crate::diagnostics::DiagnosticKind;
use crate::http::{effective_port, Request};
use crate::privacy::is_ad_or_tracker_host;
use crate::{answer_global, global_mode, record_global_diagnostic, OfflineMode};

/// RFC 2544 benchmark range (`198.18.0.0/15`) used exclusively for internal synthetic offline IPs.
const SYNTHETIC_FIRST_OCTET: u8 = 198;
const SYNTHETIC_SECOND_OCTET: u8 = 18;
const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;

/// Tracked metadata for one offline synthetic TCP socket allocated as an `AF_UNIX` socketpair.
#[derive(Debug)]
struct SyntheticSocket {
    peer_descriptor: Option<RawFd>,
    nonblocking: bool,
    connected_host: Option<String>,
    connected_port: u16,
    last_error: i32,
    connected: bool,
}

#[derive(Default)]
struct SyntheticNetworkState {
    host_to_ip: HashMap<String, [u8; 4]>,
    ip_to_host: HashMap<[u8; 4], String>,
    sockets: HashMap<RawFd, Arc<Mutex<SyntheticSocket>>>,
}

static NEXT_SYNTHETIC_IP: AtomicU32 = AtomicU32::new(1);
static ACTIVE_OFFLINE_SOCKETS: AtomicUsize = AtomicUsize::new(0);

fn network_state() -> &'static Mutex<SyntheticNetworkState> {
    static STATE: OnceLock<Mutex<SyntheticNetworkState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(SyntheticNetworkState::default()))
}

/// Returns true when the global offline engine is in `Offline` mode (synthetic sockets enabled).
pub fn offline_sockets_active() -> bool {
    global_mode() == OfflineMode::Offline
}

/// Maps `hostname` to a deterministic synthetic IPv4 address (`198.18.x.y`) in Offline mode.
///
/// Returns `None` for blocked ad/tracker hosts so games fail cleanly without hanging.
pub fn resolve_synthetic_host(hostname: &str) -> Option<[u8; 4]> {
    let lower = hostname.trim().to_ascii_lowercase();
    if lower.is_empty() || is_ad_or_tracker_host(&lower) {
        return None;
    }
    if lower == "localhost" || lower == "127.0.0.1" {
        return Some([127, 0, 0, 1]);
    }
    let mut state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(&address) = state.host_to_ip.get(&lower) {
        return Some(address);
    }
    let sequence = NEXT_SYNTHETIC_IP.fetch_add(1, Ordering::Relaxed);
    let address = [
        SYNTHETIC_FIRST_OCTET,
        SYNTHETIC_SECOND_OCTET + (((sequence >> 16) & 1) as u8),
        ((sequence >> 8) & 0xFF) as u8,
        ((sequence & 0xFF) as u8).max(1),
    ];
    state.host_to_ip.insert(lower.clone(), address);
    state.ip_to_host.insert(address, lower);
    Some(address)
}

/// Resolves a synthetic IPv4 address back to the hostname returned by `resolve_synthetic_host()`.
pub fn lookup_synthetic_host(address: [u8; 4]) -> Option<String> {
    let state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
    state.ip_to_host.get(&address).cloned()
}

/// Returns true when `address` falls inside our `198.18.0.0/15` synthetic offline address pool.
pub fn is_synthetic_ipv4(address: [u8; 4]) -> bool {
    address[0] == SYNTHETIC_FIRST_OCTET
        && (address[1] == SYNTHETIC_SECOND_OCTET || address[1] == SYNTHETIC_SECOND_OCTET + 1)
}

/// Allocates an `AF_UNIX` stream socketpair right at `socket()` time in Offline Play mode.
///
/// Preserves `SOCK_CLOEXEC` and `SOCK_NONBLOCK` on the returned client descriptor so `epoll`,
/// `poll`, `select`, `dup`, and `exec` behave identically to a real TCP socket without `dup2`.
pub fn create_offline_socket(domain: i32, socket_type: i32) -> Option<RawFd> {
    if !offline_sockets_active() {
        return None;
    }
    if domain != libc::AF_INET && domain != libc::AF_INET6 {
        return None;
    }
    let base_type = socket_type & !(libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC);
    if base_type != libc::SOCK_STREAM {
        return None;
    }
    let mut pair = [-1 as RawFd; 2];
    let created = unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_STREAM | libc::SOCK_CLOEXEC,
            0,
            pair.as_mut_ptr(),
        )
    };
    if created != 0 {
        return None;
    }
    let client_descriptor = pair[0];
    let server_descriptor = pair[1];
    let nonblocking = (socket_type & libc::SOCK_NONBLOCK) != 0;
    let close_on_exec = (socket_type & libc::SOCK_CLOEXEC) != 0;
    unsafe {
        if !close_on_exec {
            libc::fcntl(client_descriptor, libc::F_SETFD, 0);
        }
        if nonblocking {
            let flags = libc::fcntl(client_descriptor, libc::F_GETFL, 0);
            libc::fcntl(client_descriptor, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
    let mut state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
    let shared_socket = Arc::new(Mutex::new(SyntheticSocket {
        peer_descriptor: Some(server_descriptor),
        nonblocking,
        connected_host: None,
        connected_port: 0,
        last_error: 0,
        connected: false,
    }));
    if state.sockets.insert(client_descriptor, shared_socket).is_none() {
        ACTIVE_OFFLINE_SOCKETS.fetch_add(1, Ordering::Relaxed);
    }
    Some(client_descriptor)
}

/// Returns true when `descriptor` is an active synthetic offline socket.
pub fn is_offline_socket(descriptor: RawFd) -> bool {
    if ACTIVE_OFFLINE_SOCKETS.load(Ordering::Relaxed) == 0 {
        return false;
    }
    let state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
    state.sockets.contains_key(&descriptor)
}

/// Records non-blocking flag changes made via `fcntl(F_SETFL)` or `ioctl(FIONBIO)`.
pub fn set_offline_nonblocking(descriptor: RawFd, nonblocking: bool) {
    if ACTIVE_OFFLINE_SOCKETS.load(Ordering::Relaxed) == 0 {
        return;
    }
    let entry = {
        let state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
        state.sockets.get(&descriptor).cloned()
    };
    if let Some(shared_socket) = entry {
        shared_socket
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .nonblocking = nonblocking;
    }
}

/// Connects a tracked synthetic socket to `address:port`, attaching the in-process HTTP/1.1 responder.
///
/// Returns `Some(Ok(0))` on immediate connect, `Some(Err(errno))` for unknown/blocked peers or
/// `EINPROGRESS` semantics, or `None` when `descriptor` is not managed by the offline socket table.
pub fn connect_offline_socket(descriptor: RawFd, address: [u8; 4], port: u16) -> Option<Result<i32, i32>> {
    if ACTIVE_OFFLINE_SOCKETS.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let (host, shared_socket) = {
        let state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
        let shared = state.sockets.get(&descriptor)?.clone();
        (state.ip_to_host.get(&address).cloned(), shared)
    };
    let mut socket = shared_socket.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(host) = host else {
        socket.last_error = libc::EHOSTUNREACH;
        return Some(Err(libc::EHOSTUNREACH));
    };
    if is_ad_or_tracker_host(&host) {
        socket.last_error = libc::ECONNREFUSED;
        return Some(Err(libc::ECONNREFUSED));
    }
    let Some(server_descriptor) = socket.peer_descriptor.take() else {
        socket.last_error = libc::EISCONN;
        return Some(Err(libc::EISCONN));
    };
    socket.connected_host = Some(host.clone());
    socket.connected_port = port;
    socket.last_error = 0;
    socket.connected = true;
    drop(socket);

    spawn_http_responder(server_descriptor, host, port);
    Some(Ok(0))
}

/// Reads and clears `SO_ERROR` for a tracked synthetic socket.
pub fn take_offline_socket_error(descriptor: RawFd) -> Option<i32> {
    if ACTIVE_OFFLINE_SOCKETS.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let shared_socket = {
        let state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
        state.sockets.get(&descriptor)?.clone()
    };
    let mut socket = shared_socket.lock().unwrap_or_else(|poison| poison.into_inner());
    let error = socket.last_error;
    socket.last_error = 0;
    Some(error)
}

/// Returns the synthetic peer `(ipv4, port)` for `getpeername()` when connected.
pub fn offline_peer_address(descriptor: RawFd) -> Option<([u8; 4], u16)> {
    if ACTIVE_OFFLINE_SOCKETS.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let (shared_socket, ip_map_lookup) = {
        let state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
        let shared = state.sockets.get(&descriptor)?.clone();
        let socket = shared.lock().unwrap_or_else(|poison| poison.into_inner());
        let host = socket.connected_host.as_ref()?;
        let ip = *state.host_to_ip.get(host)?;
        (ip, socket.connected_port)
    };
    Some((shared_socket, ip_map_lookup))
}

/// Shares offline socket tracking across `dup` / `dup2` (closing any overwritten target descriptor).
pub fn duplicate_offline_socket(old_descriptor: RawFd, new_descriptor: RawFd) {
    if ACTIVE_OFFLINE_SOCKETS.load(Ordering::Relaxed) == 0 || old_descriptor == new_descriptor || new_descriptor < 0 {
        return;
    }
    let mut state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some(overwritten) = state.sockets.remove(&new_descriptor) {
        ACTIVE_OFFLINE_SOCKETS.fetch_sub(1, Ordering::Relaxed);
        release_unused_peer(overwritten);
    }
    if let Some(shared) = state.sockets.get(&old_descriptor).cloned() {
        state.sockets.insert(new_descriptor, shared);
        ACTIVE_OFFLINE_SOCKETS.fetch_add(1, Ordering::Relaxed);
    }
}

/// Cleans up tracked state and closes any unused server peer when the last reference closes.
pub fn close_offline_socket(descriptor: RawFd) {
    if ACTIVE_OFFLINE_SOCKETS.load(Ordering::Relaxed) == 0 {
        return;
    }
    let removed = {
        let mut state = network_state().lock().unwrap_or_else(|poison| poison.into_inner());
        state.sockets.remove(&descriptor)
    };
    if let Some(shared) = removed {
        ACTIVE_OFFLINE_SOCKETS.fetch_sub(1, Ordering::Relaxed);
        release_unused_peer(shared);
    }
}

fn release_unused_peer(shared: Arc<Mutex<SyntheticSocket>>) {
    if let Ok(mutex) = Arc::try_unwrap(shared) {
        if let Ok(mut socket) = mutex.into_inner() {
            if let Some(peer) = socket.peer_descriptor.take() {
                unsafe { libc::close(peer) };
            }
        }
    }
}

/// Serves HTTP/1.1 requests arriving on `server_descriptor` using a custom handler (also used by tests).
pub fn serve_http_stream(
    server_descriptor: RawFd,
    default_host: String,
    default_port: u16,
    handler: Arc<dyn Fn(&Request) -> Option<crate::http::Response> + Send + Sync>,
) {
    let mut stream = unsafe { UnixStream::from_raw_fd(server_descriptor) };
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];

    loop {
        if buffer.len() >= 2 && buffer[0] == 0x16 && buffer[1] == 0x03 {
            record_global_diagnostic(
                DiagnosticKind::LockedEncryptedConnection,
                format!("native-tls:{default_host}:{default_port}"),
                format!("Game opened statically-linked native HTTPS directly to {default_host}:{default_port}"),
                true,
            );
            break;
        }
        let Some((request, consumed, keep_alive)) = try_parse_http1_request(&buffer, &default_host, default_port)
        else {
            match stream.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => {
                    buffer.extend_from_slice(&chunk[..count]);
                    if buffer.len() > MAX_HTTP_HEADER_BYTES + MAX_HTTP_BODY_BYTES {
                        break;
                    }
                    continue;
                }
                Err(_) => break,
            }
        };
        buffer.drain(..consumed);

        let Some(response) = handler(&request) else {
            break;
        };
        let wire = response.to_bytes();
        if stream.write_all(&wire).is_err() || stream.flush().is_err() {
            break;
        }
        if !keep_alive {
            break;
        }
    }
}

fn spawn_http_responder(server_descriptor: RawFd, host: String, port: u16) {
    let _ = std::thread::Builder::new()
        .name("gb-offline-http".into())
        .spawn(move || {
            serve_http_stream(server_descriptor, host, port, Arc::new(answer_global));
        });
}

fn try_parse_http1_request(buffer: &[u8], default_host: &str, default_port: u16) -> Option<(Request, usize, bool)> {
    let header_end = buffer.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buffer[..header_end]);
    let mut lines = head.split("\r\n");
    let request_line = lines.next()?;
    let mut parts = request_line.split_whitespace();
    let method = parts.next()?.to_string();
    let uri = parts.next()?.to_string();
    let version = parts.next().unwrap_or("HTTP/1.1");

    let mut headers = Vec::new();
    let mut content_length = 0usize;
    let mut host_header = String::new();
    let mut connection_header = String::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let trimmed_name = name.trim().to_string();
            let trimmed_value = value.trim().to_string();
            if trimmed_name.eq_ignore_ascii_case("Content-Length") {
                content_length = trimmed_value.parse().unwrap_or(0);
            } else if trimmed_name.eq_ignore_ascii_case("Host") {
                host_header = trimmed_value.clone();
            } else if trimmed_name.eq_ignore_ascii_case("Connection") {
                connection_header = trimmed_value.to_ascii_lowercase();
            }
            headers.push((trimmed_name, trimmed_value));
        }
    }
    let body_start = header_end + 4;
    let total_length = body_start.checked_add(content_length)?;
    if buffer.len() < total_length {
        return None;
    }

    let (host, port) = if host_header.is_empty() {
        (default_host.to_string(), i32::from(default_port))
    } else if let Some((name, port_text)) = host_header.rsplit_once(':') {
        (name.to_string(), port_text.parse().unwrap_or(i32::from(default_port)))
    } else {
        (host_header, i32::from(default_port))
    };
    let scheme = if port == 443 { "https" } else { "http" };
    let request = Request {
        scheme: scheme.to_string(),
        host,
        port: effective_port(scheme, port),
        method,
        uri,
        headers,
        body: buffer[body_start..total_length].to_vec(),
    };
    let keep_alive = if connection_header.contains("close") {
        false
    } else if connection_header.contains("keep-alive") {
        true
    } else {
        version.eq_ignore_ascii_case("HTTP/1.1")
    };
    Some((request, total_length, keep_alive))
}
