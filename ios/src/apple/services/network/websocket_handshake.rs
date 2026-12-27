//! RFC 6455 client and server HTTP upgrade handshakes over plain TCP for `nw_connection_t`.
//!
//! Used by `super::websocket_transport` to perform non-blocking WebSocket handshakes before a
//! connection enters `nw_connection_state_ready`, honoring extra headers, subprotocol negotiation,
//! `Sec-WebSocket-Accept` verification, and server-side `nw_ws_options_set_client_request_handler`.
//!
//! Uses `super::{connections, endpoints, support, websocket, websocket_frames}`,
//! `crate::apple::shared::counted`, `crate::apple_objects::runtime::Id`,
//! `crate::apple_system::{host_errno, io, mach::BlockHeader}`, and `tungstenite`.
//!
//! Main parts, in order: `HandshakeOutcome`, client handshake (`perform_client_handshake`), server
//! handshake (`perform_server_handshake`), header/key validation helpers, and non-blocking poll
//! I/O helpers.

use std::fmt::Write as FmtWrite;
use std::io::{ErrorKind, Read, Write};
use std::net::SocketAddr;
use std::os::unix::io::RawFd;
use std::sync::{Arc, Condvar, Mutex};

use tungstenite::handshake::client::{generate_key, generate_request, Response as ClientResponse};
use tungstenite::handshake::derive_accept_key;
use tungstenite::handshake::machine::TryParse;
use tungstenite::handshake::server::{create_response, Request as ServerRequest};
use tungstenite::http::header::{HeaderName, HeaderValue};
use tungstenite::http::{HeaderMap, Method, Request as HttpRequest, StatusCode, Uri, Version};
use tungstenite::protocol::frame::FrameSocket;

use super::connections::ConnectionInner;
use super::endpoints::{apple_bytes_to_socket_address, EndpointKind};
use super::support::dispatch_closure;
use super::websocket::{create_ws_request, create_ws_response, read_ws_response, RESPONSE_STATUS_ACCEPT};
use super::websocket_frames::{ClientRequestHandler, TransportStream, WebSocketOptionsSnapshot};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::apple_system::io::apple_errno;
use crate::apple_system::mach::BlockHeader;

const HANDSHAKE_POLL_MILLISECONDS: i32 = 250;
const HANDSHAKE_READ_CHUNK_BYTES: usize = 4096;
const MAX_HANDSHAKE_BYTES: usize = 64 * 1024;
const WEBSOCKET_KEY_ENCODED_LENGTH: usize = 24;

/// Result of attempting a WebSocket HTTP upgrade handshake on a connected TCP/TLS stream.
pub(super) enum HandshakeOutcome {
    Ready(FrameSocket<TransportStream>),
    Cancelled,
    Failed(i32),
}

enum HandshakeStop {
    Cancelled,
    Failed(i32),
}

/// Performs an RFC 6455 client opening handshake and stores the server's `OS_nw_ws_response`.
pub(super) fn perform_client_handshake(
    inner: &Arc<ConnectionInner>,
    stream: TransportStream,
    options: &WebSocketOptionsSnapshot,
    endpoint_kind: Option<&EndpointKind>,
    url_path: Option<&str>,
) -> HandshakeOutcome {
    match client_handshake_steps(inner, stream, options, endpoint_kind, url_path) {
        Ok(frame_socket) => HandshakeOutcome::Ready(frame_socket),
        Err(HandshakeStop::Cancelled) => HandshakeOutcome::Cancelled,
        Err(HandshakeStop::Failed(code)) => HandshakeOutcome::Failed(code),
    }
}

/// Performs an RFC 6455 server opening handshake, honoring `client_request_handler` or options.
pub(super) fn perform_server_handshake(
    inner: &Arc<ConnectionInner>,
    stream: TransportStream,
    options: &WebSocketOptionsSnapshot,
) -> HandshakeOutcome {
    match server_handshake_steps(inner, stream, options) {
        Ok(frame_socket) => HandshakeOutcome::Ready(frame_socket),
        Err(HandshakeStop::Cancelled) => HandshakeOutcome::Cancelled,
        Err(HandshakeStop::Failed(code)) => HandshakeOutcome::Failed(code),
    }
}

fn client_handshake_steps(
    inner: &Arc<ConnectionInner>,
    mut stream: TransportStream,
    options: &WebSocketOptionsSnapshot,
    endpoint_kind: Option<&EndpointKind>,
    url_path: Option<&str>,
) -> Result<FrameSocket<TransportStream>, HandshakeStop> {
    let is_secure = matches!(stream, TransportStream::Tls(_));
    let remote_address = inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remote_address;
    let default_host = format_host_header(endpoint_kind, remote_address, is_secure);
    let custom_host = options
        .additional_headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, value)| value.as_str());
    let host_header = custom_host.unwrap_or(default_host.as_str());

    let request_path = url_path.filter(|path| !path.is_empty()).unwrap_or("/");
    let request_uri = request_path.parse::<Uri>().unwrap_or_else(|_| Uri::from_static("/"));
    let random_key = generate_key();
    let expected_accept = derive_accept_key(random_key.as_bytes());

    let mut offered_subprotocols = options.subprotocols.clone();
    for (name, value) in &options.additional_headers {
        if name.eq_ignore_ascii_case("sec-websocket-protocol") {
            collect_header_tokens(value, &mut offered_subprotocols);
        }
    }

    let mut builder = HttpRequest::builder()
        .method(Method::GET)
        .uri(request_uri)
        .version(Version::HTTP_11)
        .header("Host", host_header)
        .header("Connection", "Upgrade")
        .header("Upgrade", "websocket")
        .header("Sec-WebSocket-Version", "13")
        .header("Sec-WebSocket-Key", random_key.as_str());
    if !offered_subprotocols.is_empty() {
        builder = builder.header("Sec-WebSocket-Protocol", offered_subprotocols.join(", "));
    }
    for (name, value) in &options.additional_headers {
        if is_client_reserved_header(name) {
            continue;
        }
        if let (Ok(header_name), Ok(header_value)) =
            (HeaderName::from_bytes(name.as_bytes()), HeaderValue::from_str(value))
        {
            builder = builder.header(header_name, header_value);
        }
    }
    let request = builder.body(()).map_err(|_| HandshakeStop::Failed(darwin_eproto()))?;
    let (wire_request, _) = generate_request(request).map_err(|_| HandshakeStop::Failed(darwin_eproto()))?;

    write_all_nonblocking(inner, &mut stream, &wire_request)?;
    let (response, trailing_bytes) = read_until_parsed::<ClientResponse>(inner, &mut stream)?;
    let (selected_subprotocol, extra_headers) =
        verify_client_response(&response, &expected_accept, &offered_subprotocols)?;

    let response_object = create_ws_response(RESPONSE_STATUS_ACCEPT, selected_subprotocol.as_deref(), extra_headers);
    store_server_response(inner, response_object);

    Ok(FrameSocket::from_partially_read(stream, trailing_bytes))
}

fn server_handshake_steps(
    inner: &Arc<ConnectionInner>,
    mut stream: TransportStream,
    options: &WebSocketOptionsSnapshot,
) -> Result<FrameSocket<TransportStream>, HandshakeStop> {
    let (request, trailing_bytes) = match read_until_parsed::<ServerRequest>(inner, &mut stream) {
        Ok(parsed) => parsed,
        Err(HandshakeStop::Cancelled) => return Err(HandshakeStop::Cancelled),
        Err(HandshakeStop::Failed(code)) => {
            if code == darwin_eproto() {
                write_reject_response(inner, &mut stream, &[]);
            }
            return Err(HandshakeStop::Failed(code));
        }
    };

    let accept_value = match validate_server_request(&request) {
        Ok(value) => value,
        Err(code) => {
            write_reject_response(inner, &mut stream, &[]);
            return Err(HandshakeStop::Failed(code));
        }
    };

    let mut client_subprotocols = Vec::new();
    for header in request.headers().get_all("sec-websocket-protocol") {
        if let Ok(text) = header.to_str() {
            collect_header_tokens(text, &mut client_subprotocols);
        }
    }
    let client_headers = collect_additional_headers(request.headers(), is_server_request_standard_header);

    let (accepted, selected_subprotocol, response_headers) = if let Some(handler) = &options.client_request_handler {
        decide_with_client_request_handler(handler, client_subprotocols, client_headers)
    } else {
        // Without the app's say no subprotocol is chosen, even one that both ends name.
        (true, None, options.additional_headers.clone())
    };

    if !accepted {
        write_reject_response(inner, &mut stream, &response_headers);
        return Err(HandshakeStop::Failed(darwin_eproto()));
    }

    let wire_response =
        format_server_accept_response(&accept_value, selected_subprotocol.as_deref(), &response_headers);
    write_all_nonblocking(inner, &mut stream, wire_response.as_bytes())?;

    let response_object = create_ws_response(
        RESPONSE_STATUS_ACCEPT,
        selected_subprotocol.as_deref(),
        response_headers,
    );
    store_server_response(inner, response_object);

    Ok(FrameSocket::from_partially_read(stream, trailing_bytes))
}

fn verify_client_response(
    response: &ClientResponse,
    expected_accept: &str,
    offered_subprotocols: &[String],
) -> Result<(Option<String>, Vec<(String, String)>), HandshakeStop> {
    if response.status() != StatusCode::SWITCHING_PROTOCOLS {
        return Err(HandshakeStop::Failed(darwin_eproto()));
    }
    let headers = response.headers();
    if !header_contains_token(headers, "upgrade", "websocket") {
        return Err(HandshakeStop::Failed(darwin_eproto()));
    }
    if !header_contains_token(headers, "connection", "upgrade") {
        return Err(HandshakeStop::Failed(darwin_eproto()));
    }
    let accept_matches = headers
        .get("sec-websocket-accept")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.trim() == expected_accept);
    if !accept_matches {
        return Err(HandshakeStop::Failed(darwin_eproto()));
    }
    let has_extensions = headers
        .get_all("sec-websocket-extensions")
        .iter()
        .any(|value| !value.as_bytes().iter().all(u8::is_ascii_whitespace));
    if has_extensions {
        return Err(HandshakeStop::Failed(darwin_eproto()));
    }

    let mut returned_protocols = Vec::new();
    for header in headers.get_all("sec-websocket-protocol") {
        let text = header.to_str().map_err(|_| HandshakeStop::Failed(darwin_eproto()))?;
        collect_header_tokens(text, &mut returned_protocols);
    }
    let selected_subprotocol = match returned_protocols.len() {
        0 => None,
        1 => {
            let chosen = returned_protocols.pop().unwrap();
            if !offered_subprotocols.iter().any(|offered| offered == &chosen) {
                return Err(HandshakeStop::Failed(darwin_eproto()));
            }
            Some(chosen)
        }
        _ => return Err(HandshakeStop::Failed(darwin_eproto())),
    };

    let extra_headers = collect_additional_headers(headers, is_response_standard_header);
    Ok((selected_subprotocol, extra_headers))
}

fn validate_server_request(request: &ServerRequest) -> Result<String, i32> {
    if !request.headers().contains_key("host") {
        return Err(darwin_eproto());
    }
    let key_bytes = request
        .headers()
        .get("sec-websocket-key")
        .map(|value| value.as_bytes().trim_ascii())
        .ok_or_else(darwin_eproto)?;
    if !is_valid_websocket_key(key_bytes) {
        return Err(darwin_eproto());
    }
    let response = create_response(request).map_err(|_| darwin_eproto())?;
    let accept = response
        .headers()
        .get("sec-websocket-accept")
        .and_then(|value| value.to_str().ok())
        .ok_or_else(darwin_eproto)?;
    Ok(accept.to_string())
}

fn decide_with_client_request_handler(
    handler: &Arc<ClientRequestHandler>,
    client_subprotocols: Vec<String>,
    client_headers: Vec<(String, String)>,
) -> (bool, Option<String>, Vec<(String, String)>) {
    let request_object = create_ws_request(client_subprotocols, client_headers);
    if request_object == 0 {
        return (false, None, Vec::new());
    }
    let response_object = if handler.queue != 0 {
        let waiter = Arc::new((Mutex::new(None::<Id>), Condvar::new()));
        let waiter_clone = waiter.clone();
        let handler_clone = handler.clone();
        dispatch_closure(handler.queue, move || {
            let invoke: extern "C" fn(usize, Id) -> Id =
                unsafe { std::mem::transmute((*(handler_clone.handler as *const BlockHeader)).invoke) };
            let returned = invoke(handler_clone.handler, request_object);
            counted::release(request_object);
            let (lock, signal) = &*waiter_clone;
            let mut slot = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            *slot = Some(returned);
            signal.notify_one();
        });
        let (lock, signal) = &*waiter;
        let mut slot = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while slot.is_none() {
            slot = signal.wait(slot).unwrap_or_else(|poisoned| poisoned.into_inner());
        }
        slot.take().unwrap_or(0)
    } else {
        let invoke: extern "C" fn(usize, Id) -> Id =
            unsafe { std::mem::transmute((*(handler.handler as *const BlockHeader)).invoke) };
        let returned = invoke(handler.handler, request_object);
        counted::release(request_object);
        returned
    };
    if response_object == 0 {
        return (false, None, Vec::new());
    }
    let parsed = read_ws_response(response_object);
    counted::release(response_object);
    match parsed {
        Some((status, selected, headers)) if status == RESPONSE_STATUS_ACCEPT => (true, selected, headers),
        Some((_, _, headers)) => (false, None, headers),
        None => (false, None, Vec::new()),
    }
}

fn format_server_accept_response(
    accept_value: &str,
    selected_subprotocol: Option<&str>,
    additional_headers: &[(String, String)],
) -> String {
    let mut output = String::new();
    let _ = write!(
        output,
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept_value}\r\n"
    );
    if let Some(subprotocol) = selected_subprotocol.filter(|value| !value.is_empty() && is_safe_header_value(value)) {
        let _ = write!(output, "Sec-WebSocket-Protocol: {subprotocol}\r\n");
    }
    append_safe_headers(&mut output, additional_headers, is_response_standard_header);
    output.push_str("\r\n");
    output
}

fn write_reject_response(
    inner: &Arc<ConnectionInner>,
    stream: &mut TransportStream,
    additional_headers: &[(String, String)],
) {
    let mut output = String::from("HTTP/1.1 400 Bad Request\r\nConnection: close\r\nContent-Length: 0\r\n");
    append_safe_headers(&mut output, additional_headers, |name| {
        is_response_standard_header(name) || name.eq_ignore_ascii_case("content-length")
    });
    output.push_str("\r\n");
    let _ = write_all_nonblocking(inner, stream, output.as_bytes());
}

fn append_safe_headers(output: &mut String, headers: &[(String, String)], skip: fn(&str) -> bool) {
    for (name, value) in headers {
        if skip(name) {
            continue;
        }
        if HeaderName::from_bytes(name.as_bytes()).is_ok() && is_safe_header_value(value) {
            let _ = write!(output, "{name}: {value}\r\n");
        }
    }
}

fn store_server_response(inner: &Arc<ConnectionInner>, response_object: Id) {
    if response_object == 0 {
        return;
    }
    let previous = {
        let mut core = inner.core.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::replace(&mut core.websocket_server_response, response_object)
    };
    if previous != 0 {
        counted::release(previous);
    }
}

fn format_host_header(
    endpoint_kind: Option<&EndpointKind>,
    remote_address: Option<SocketAddr>,
    is_secure: bool,
) -> String {
    let default_port = if is_secure { 443 } else { 80 };
    match endpoint_kind {
        Some(EndpointKind::Host { hostname, port }) => {
            let host = hostname.to_string_lossy();
            format_host_and_port(&host, *port, default_port)
        }
        Some(EndpointKind::Address { apple_sockaddr, .. }) => {
            if let Some(address) = apple_bytes_to_socket_address(apple_sockaddr) {
                format_host_and_port(&address.ip().to_string(), address.port(), default_port)
            } else {
                "localhost".to_string()
            }
        }
        _ => remote_address.map_or_else(
            || "localhost".to_string(),
            |address| format_host_and_port(&address.ip().to_string(), address.port(), default_port),
        ),
    }
}

fn format_host_and_port(host: &str, port: u16, default_port: u16) -> String {
    let formatted_host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    if port == 0 || port == default_port {
        formatted_host
    } else {
        format!("{formatted_host}:{port}")
    }
}

fn collect_header_tokens(value: &str, output: &mut Vec<String>) {
    for token in value.split(',') {
        let trimmed = token.trim();
        if !trimmed.is_empty() && !output.iter().any(|existing| existing == trimmed) {
            output.push(trimmed.to_string());
        }
    }
}

fn collect_additional_headers(headers: &HeaderMap, skip: fn(&str) -> bool) -> Vec<(String, String)> {
    let mut output = Vec::new();
    for (name, value) in headers {
        if skip(name.as_str()) {
            continue;
        }
        if let Ok(text) = value.to_str() {
            output.push((name.as_str().to_string(), text.to_string()));
        }
    }
    output
}

fn header_contains_token(headers: &HeaderMap, name: &str, expected: &str) -> bool {
    headers.get_all(name).iter().any(|value| {
        value
            .to_str()
            .ok()
            .is_some_and(|text| text.split(',').any(|token| token.trim().eq_ignore_ascii_case(expected)))
    })
}

fn is_client_reserved_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("host")
        || name.eq_ignore_ascii_case("connection")
        || name.eq_ignore_ascii_case("upgrade")
        || name.eq_ignore_ascii_case("sec-websocket-version")
        || name.eq_ignore_ascii_case("sec-websocket-key")
        || name.eq_ignore_ascii_case("sec-websocket-protocol")
}

fn is_server_request_standard_header(name: &str) -> bool {
    is_client_reserved_header(name)
}

fn is_response_standard_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("connection")
        || name.eq_ignore_ascii_case("upgrade")
        || name.eq_ignore_ascii_case("sec-websocket-accept")
        || name.eq_ignore_ascii_case("sec-websocket-protocol")
}

fn is_safe_header_value(value: &str) -> bool {
    !value.bytes().any(|byte| byte == b'\r' || byte == b'\n' || byte == 0)
}

fn is_valid_websocket_key(bytes: &[u8]) -> bool {
    if bytes.len() != WEBSOCKET_KEY_ENCODED_LENGTH || bytes[22] != b'=' || bytes[23] != b'=' {
        return false;
    }
    let mut last_six_bits = 0u8;
    for &byte in &bytes[..22] {
        let Some(six_bits) = base64_sextet(byte) else {
            return false;
        };
        last_six_bits = six_bits;
    }
    (last_six_bits & 0x0f) == 0
}

fn base64_sextet(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn read_until_parsed<T: TryParse>(
    inner: &Arc<ConnectionInner>,
    stream: &mut TransportStream,
) -> Result<(T, Vec<u8>), HandshakeStop> {
    let mut incoming = Vec::new();
    let mut chunk = [0u8; HANDSHAKE_READ_CHUNK_BYTES];
    loop {
        if is_connection_cancelled(inner) {
            return Err(HandshakeStop::Cancelled);
        }
        if !incoming.is_empty() {
            match T::try_parse(&incoming) {
                Ok(Some((consumed, parsed))) => {
                    let trailing = incoming.split_off(consumed);
                    return Ok((parsed, trailing));
                }
                Ok(None) => {
                    if incoming.len() >= MAX_HANDSHAKE_BYTES {
                        return Err(HandshakeStop::Failed(darwin_eproto()));
                    }
                }
                Err(_) => return Err(HandshakeStop::Failed(darwin_eproto())),
            }
        }
        match stream.read(&mut chunk) {
            Ok(0) => return Err(HandshakeStop::Failed(apple_errno(libc::ECONNRESET))),
            Ok(received) => {
                incoming.extend_from_slice(&chunk[..received]);
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                poll_handshake_socket(inner, stream.descriptor(), libc::POLLIN)?;
            }
            Err(error) => {
                return Err(HandshakeStop::Failed(apple_errno(
                    error.raw_os_error().unwrap_or(libc::EIO),
                )));
            }
        }
    }
}

fn write_all_nonblocking(
    inner: &Arc<ConnectionInner>,
    stream: &mut TransportStream,
    bytes: &[u8],
) -> Result<(), HandshakeStop> {
    let mut offset = 0usize;
    while offset < bytes.len() {
        if is_connection_cancelled(inner) {
            return Err(HandshakeStop::Cancelled);
        }
        match stream.write(&bytes[offset..]) {
            Ok(0) => return Err(HandshakeStop::Failed(apple_errno(libc::ECONNRESET))),
            Ok(written) => {
                offset += written;
            }
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                poll_handshake_socket(inner, stream.descriptor(), libc::POLLOUT)?;
            }
            Err(error) => {
                return Err(HandshakeStop::Failed(apple_errno(
                    error.raw_os_error().unwrap_or(libc::EIO),
                )));
            }
        }
    }
    while stream.has_pending_write() {
        if is_connection_cancelled(inner) {
            return Err(HandshakeStop::Cancelled);
        }
        match stream.flush() {
            Ok(()) => break,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                poll_handshake_socket(inner, stream.descriptor(), libc::POLLOUT)?;
            }
            Err(error) => {
                return Err(HandshakeStop::Failed(apple_errno(
                    error.raw_os_error().unwrap_or(libc::EIO),
                )));
            }
        }
    }
    Ok(())
}

fn poll_handshake_socket(inner: &Arc<ConnectionInner>, descriptor: RawFd, events: i16) -> Result<(), HandshakeStop> {
    let Some(pipe) = inner.wake_pipe.as_ref() else {
        return Err(HandshakeStop::Failed(darwin_eproto()));
    };
    let mut entries = [
        libc::pollfd {
            fd: descriptor,
            events,
            revents: 0,
        },
        libc::pollfd {
            fd: pipe.read_descriptor(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    let ready = unsafe {
        libc::poll(
            entries.as_mut_ptr(),
            entries.len() as libc::nfds_t,
            HANDSHAKE_POLL_MILLISECONDS,
        )
    };
    if ready < 0 {
        let host_error = unsafe { *crate::apple_system::host_errno() };
        if host_error != libc::EINTR {
            return Err(HandshakeStop::Failed(apple_errno(host_error)));
        }
    }
    if entries[1].revents != 0 {
        pipe.drain();
    }
    if is_connection_cancelled(inner) {
        return Err(HandshakeStop::Cancelled);
    }
    Ok(())
}

fn is_connection_cancelled(inner: &Arc<ConnectionInner>) -> bool {
    inner
        .core
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .cancelled
}

fn darwin_eproto() -> i32 {
    apple_errno(libc::EPROTO)
}
