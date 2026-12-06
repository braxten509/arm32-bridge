//! Shared dynamic `libssl` and `libcurl` request-boundary state machines for native C/C++ games.
//!
//! Used by `pacer/src/offline_hooks.rs` (64-bit Android) and `src/android/system_calls/` (32-bit
//! Android) to intercept cleartext HTTP/1.1 above TLS when `libssl` / `libboringssl` / `libcurl`
//! are dynamically linked. Uses `crate::{answer_global, global_mode, record_global_exchange}` and
//! `crate::http::{effective_port, split_url, Request, Response}`.
//!
//! Main parts, in order: `TlsStreamSession` for `SSL_set_tlsext_host_name`/`SSL_read`/`SSL_write`,
//! `CurlEasySession` for `curl_easy_setopt`/`curl_easy_perform`, and HTTP/1.1 wire parsers.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::config::OfflineMode;
use crate::http::{effective_port, split_url, Request, Response};
use crate::{answer_global, global_mode, record_global_exchange};

const MAX_BUFFERED_EXCHANGE_BYTES: usize = 16 * 1024 * 1024;

/// State tracked per dynamically-linked `SSL*` pointer for cleartext HTTP capture and replay.
#[derive(Debug, Default)]
pub struct TlsStreamSession {
    pub hostname: String,
    pub port: u16,
    pub outgoing_buffer: Vec<u8>,
    pub incoming_buffer: Vec<u8>,
    pub last_request: Option<Request>,
    pub offline_reply_buffer: Vec<u8>,
    pub offline_reply_cursor: usize,
}

/// State tracked per dynamically-linked `CURL*` easy handle.
#[derive(Debug, Default)]
pub struct CurlEasySession {
    pub url: String,
    pub method: String,
    pub request_headers: Vec<(String, String)>,
    pub request_body: Vec<u8>,
    pub postfields_pointer: usize,
    pub postfields_size: Option<usize>,
    pub write_function: usize,
    pub write_userdata: usize,
    pub header_function: usize,
    pub header_userdata: usize,
    pub last_http_code: i64,
    pub captured_headers: Vec<(String, String)>,
    pub captured_body: Vec<u8>,
}

fn tls_sessions() -> &'static Mutex<HashMap<usize, TlsStreamSession>> {
    static SESSIONS: OnceLock<Mutex<HashMap<usize, TlsStreamSession>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn curl_sessions() -> &'static Mutex<HashMap<usize, CurlEasySession>> {
    static SESSIONS: OnceLock<Mutex<HashMap<usize, CurlEasySession>>> = OnceLock::new();
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Records the SNI hostname associated with an `SSL*` handle (`SSL_set_tlsext_host_name`).
pub fn tls_note_hostname(ssl_handle: usize, hostname: String) {
    if ssl_handle == 0 || hostname.is_empty() {
        return;
    }
    let mut table = tls_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
    let session = table.entry(ssl_handle).or_default();
    session.hostname = hostname;
    if session.port == 0 {
        session.port = 443;
    }
}

/// Removes tracked state when `SSL_free(ssl)` is called.
pub fn tls_remove(ssl_handle: usize) {
    let mut table = tls_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
    table.remove(&ssl_handle);
}

/// Handles cleartext HTTP bytes written to `SSL_write`.
///
/// In `Offline` mode, returns `Some(written_len)` after queuing the vault's HTTP/1.1 response into
/// the session's offline read buffer. In `Record` mode, captures the outgoing HTTP request and
/// returns `None` so the real `SSL_write` proceeds over the network.
pub fn tls_on_write(ssl_handle: usize, bytes: &[u8]) -> Option<usize> {
    let mode = global_mode();
    if mode == OfflineMode::Off || ssl_handle == 0 || bytes.is_empty() {
        return None;
    }
    let mut table = tls_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
    let session = table.entry(ssl_handle).or_default();
    if session.outgoing_buffer.len() + bytes.len() <= MAX_BUFFERED_EXCHANGE_BYTES {
        session.outgoing_buffer.extend_from_slice(bytes);
    }
    let default_host = session.hostname.clone();
    let default_port = if session.port == 0 { 443 } else { session.port };
    let parsed = parse_http1_request(&session.outgoing_buffer, &default_host, default_port, "https");

    if mode == OfflineMode::Offline {
        if let Some((request, consumed)) = parsed {
            session.outgoing_buffer.drain(..consumed);
            drop(table);
            if let Some(response) = answer_global(&request) {
                let mut table = tls_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
                if let Some(session) = table.get_mut(&ssl_handle) {
                    session.offline_reply_buffer = response.to_bytes();
                    session.offline_reply_cursor = 0;
                }
            }
        }
        return Some(bytes.len());
    }

    if let Some((request, consumed)) = parsed {
        session.outgoing_buffer.drain(..consumed);
        session.last_request = Some(request);
        session.incoming_buffer.clear();
    }
    None
}

/// Reads buffered offline HTTP/1.1 bytes for `SSL_read` in `Offline` mode.
pub fn tls_offline_read(ssl_handle: usize, output: &mut [u8]) -> Option<usize> {
    if global_mode() != OfflineMode::Offline || ssl_handle == 0 {
        return None;
    }
    let mut table = tls_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
    let session = table.get_mut(&ssl_handle)?;
    if session.offline_reply_cursor >= session.offline_reply_buffer.len() {
        return Some(0);
    }
    let remaining = &session.offline_reply_buffer[session.offline_reply_cursor..];
    let count = remaining.len().min(output.len());
    output[..count].copy_from_slice(&remaining[..count]);
    session.offline_reply_cursor += count;
    Some(count)
}

/// Feeds cleartext bytes returned by a real `SSL_read` during `Record` mode into the vault.
pub fn tls_record_read(ssl_handle: usize, bytes: &[u8]) {
    if global_mode() != OfflineMode::Record || ssl_handle == 0 || bytes.is_empty() {
        return;
    }
    let mut table = tls_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(session) = table.get_mut(&ssl_handle) else {
        return;
    };
    if session.incoming_buffer.len() + bytes.len() <= MAX_BUFFERED_EXCHANGE_BYTES {
        session.incoming_buffer.extend_from_slice(bytes);
    }
    if let Some((response, consumed)) = parse_http1_response(&session.incoming_buffer) {
        session.incoming_buffer.drain(..consumed);
        if let Some(request) = session.last_request.take() {
            drop(table);
            let _ = record_global_exchange(&request, &response);
        }
    }
}

/// Ensures a tracked `CurlEasySession` exists for `handle` and runs `mutate` on it.
pub fn curl_update<R>(handle: usize, mutate: impl FnOnce(&mut CurlEasySession) -> R) -> R {
    let mut table = curl_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
    let session = table.entry(handle).or_default();
    mutate(session)
}

/// Removes tracked state when `curl_easy_cleanup(handle)` runs.
pub fn curl_remove(handle: usize) {
    let mut table = curl_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
    table.remove(&handle);
}

/// Answers a `curl_easy_perform(handle)` call from the offline vault, returning the HTTP response.
pub fn curl_answer_offline(handle: usize) -> Option<(Response, usize, usize, usize, usize)> {
    if global_mode() != OfflineMode::Offline {
        return None;
    }
    let (request, write_callback, write_data, header_callback, header_data) = {
        let table = curl_sessions().lock().unwrap_or_else(|poison| poison.into_inner());
        let session = table.get(&handle)?;
        let (scheme, host, port, uri) = split_url(&session.url)?;
        let method = if session.method.is_empty() {
            if session.request_body.is_empty() {
                "GET".to_string()
            } else {
                "POST".to_string()
            }
        } else {
            session.method.clone()
        };
        let request = Request {
            scheme: scheme.clone(),
            host,
            port: effective_port(&scheme, port),
            method,
            uri,
            headers: session.request_headers.clone(),
            body: session.request_body.clone(),
        };
        (
            request,
            session.write_function,
            session.write_userdata,
            session.header_function,
            session.header_userdata,
        )
    };
    let response = answer_global(&request)?;
    curl_update(handle, |session| {
        session.last_http_code = i64::from(response.status);
    });
    Some((response, write_callback, write_data, header_callback, header_data))
}

/// Records a completed live `curl_easy_perform(handle)` exchange into the vault in `Record` mode.
pub fn curl_finish_record(handle: usize, http_code: i64) {
    if global_mode() != OfflineMode::Record {
        return;
    }
    let captured = curl_update(handle, |session| {
        session.last_http_code = http_code;
        let url = session.url.clone();
        let method = if session.method.is_empty() {
            if session.request_body.is_empty() {
                "GET".to_string()
            } else {
                "POST".to_string()
            }
        } else {
            session.method.clone()
        };
        let request_headers = session.request_headers.clone();
        let request_body = session.request_body.clone();
        let response_headers = std::mem::take(&mut session.captured_headers);
        let response_body = std::mem::take(&mut session.captured_body);
        (
            url,
            method,
            request_headers,
            request_body,
            response_headers,
            response_body,
        )
    });
    let Some((scheme, host, port, uri)) = split_url(&captured.0) else {
        return;
    };
    let request = Request {
        scheme: scheme.clone(),
        host,
        port: effective_port(&scheme, port),
        method: captured.1,
        uri,
        headers: captured.2,
        body: captured.3,
    };
    let status = http_code.clamp(200, u16::MAX as i64) as u16;
    let response = Response::from_parts(status, captured.4, captured.5);
    let _ = record_global_exchange(&request, &response);
}

fn parse_http1_request(buffer: &[u8], default_host: &str, default_port: u16, scheme: &str) -> Option<(Request, usize)> {
    let header_end = buffer.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buffer[..header_end]);
    let mut lines = head.split("\r\n");
    let first_line = lines.next()?;
    let mut parts = first_line.split_whitespace();
    let method = parts.next()?.to_string();
    if !matches!(
        method.as_str(),
        "GET" | "POST" | "PUT" | "HEAD" | "DELETE" | "PATCH" | "OPTIONS"
    ) {
        return None;
    }
    let uri = parts.next()?.to_string();
    let mut headers = Vec::new();
    let mut content_length = 0usize;
    let mut host_header = String::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let trimmed_name = name.trim().to_string();
            let trimmed_value = value.trim().to_string();
            if trimmed_name.eq_ignore_ascii_case("Content-Length") {
                content_length = trimmed_value.parse().unwrap_or(0);
            } else if trimmed_name.eq_ignore_ascii_case("Host") {
                host_header = trimmed_value.clone();
            }
            headers.push((trimmed_name, trimmed_value));
        }
    }
    let body_start = header_end + 4;
    let total = body_start.checked_add(content_length)?;
    if buffer.len() < total {
        return None;
    }
    let (host, port) = if host_header.is_empty() {
        (default_host.to_string(), i32::from(default_port))
    } else if let Some((name, port_text)) = host_header.rsplit_once(':') {
        (name.to_string(), port_text.parse().unwrap_or(i32::from(default_port)))
    } else {
        (host_header, i32::from(default_port))
    };
    Some((
        Request {
            scheme: scheme.to_string(),
            host,
            port: effective_port(scheme, port),
            method,
            uri,
            headers,
            body: buffer[body_start..total].to_vec(),
        },
        total,
    ))
}

fn parse_http1_response(buffer: &[u8]) -> Option<(Response, usize)> {
    let header_end = buffer.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buffer[..header_end]);
    let mut lines = head.split("\r\n");
    let first_line = lines.next()?;
    if !first_line.starts_with("HTTP/") {
        return None;
    }
    let mut parts = first_line.splitn(3, ' ');
    let _version = parts.next()?;
    let status = parts.next()?.parse::<u16>().ok()?;
    let mut headers = Vec::new();
    let mut content_length: Option<usize> = None;
    let mut is_chunked = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let trimmed_name = name.trim().to_string();
            let trimmed_value = value.trim().to_string();
            if trimmed_name.eq_ignore_ascii_case("Content-Length") {
                content_length = trimmed_value.parse().ok();
            } else if trimmed_name.eq_ignore_ascii_case("Transfer-Encoding")
                && trimmed_value.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            headers.push((trimmed_name, trimmed_value));
        }
    }
    let body_start = header_end + 4;
    if let Some(length) = content_length {
        let total = body_start.checked_add(length)?;
        if buffer.len() < total {
            return None;
        }
        return Some((
            Response::from_parts(status, headers, buffer[body_start..total].to_vec()),
            total,
        ));
    }
    if is_chunked {
        let (decoded, consumed_body) = decode_chunked_body(&buffer[body_start..])?;
        return Some((
            Response::from_parts(status, headers, decoded),
            body_start + consumed_body,
        ));
    }
    None
}

fn decode_chunked_body(slice: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut cursor = 0usize;
    let mut decoded = Vec::new();
    loop {
        let line_end = slice[cursor..].windows(2).position(|window| window == b"\r\n")?;
        let size_line = std::str::from_utf8(&slice[cursor..cursor + line_end]).ok()?;
        let size_hex = size_line.split(';').next()?.trim();
        let chunk_size = usize::from_str_radix(size_hex, 16).ok()?;
        cursor += line_end + 2;
        if chunk_size == 0 {
            if slice.get(cursor..cursor + 2) != Some(b"\r\n") {
                return None;
            }
            return Some((decoded, cursor + 2));
        }
        let chunk_end = cursor.checked_add(chunk_size)?;
        if slice.len() < chunk_end + 2 {
            return None;
        }
        decoded.extend_from_slice(&slice[cursor..chunk_end]);
        cursor = chunk_end + 2;
    }
}
