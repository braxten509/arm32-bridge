//! Shared iPhone HTTP transport bridging Apple web APIs to `gamebridge_offline`.
//!
//! Used by `connection.rs`, `session.rs`, `cfnetwork.rs`, `NSData`, and `UIWebView`/`WKWebView`.
//! Stays completely inert in `OfflineMode::Off` (preserving Game Bridge's offline-by-default iOS
//! behavior) and answers in-process with zero sockets in `OfflineMode::Offline`.
//!
//! In `OfflineMode::Record` and `Online`, performs live requests via Android `HttpURLConnection` on phones
//! (or local TCP HTTP during Linux host tests) and saves each exchange to the game's vault.
//!
//! Main parts, in order: request/response Objective-C converters, `execute_http()`,
//! `fetch_request_object()`, `fetch_url_bytes()`, and non-Android host TCP HTTP helper.

use std::io::Read;
use std::time::Duration;

use gamebridge_offline::http::{effective_port, split_url};
use gamebridge_offline::{answer_global, global_mode, record_global_exchange, OfflineMode, Request, Response};

use super::conversation::{converse, converse_with_credentials, CredentialsMode, Jar};
use super::session_transfer::Failure;
#[cfg(target_os = "android")]
use super::session_transfer::LiveOptions;
use super::session_upload::read_stream_chunk;
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

const NOT_CONNECTED_ERROR: isize = -1009;
const STREAM_PIECE_BYTES: usize = 65536;
const SYNC_STREAM_TIMEOUT: Duration = Duration::from_secs(60);

/// Creates the standard `NSURLErrorNotConnectedToInternet` (`-1009`) error object.
pub(crate) fn offline_error() -> Id {
    extras::error(
        "NSURLErrorDomain",
        NOT_CONNECTED_ERROR,
        "The Internet connection appears to be offline.",
    )
}

/// Extracts the absolute string from an `NSURL` object, if present.
pub(crate) fn extract_url_string(url_object: Id) -> Option<String> {
    if url_object == 0 {
        return None;
    }
    let text_object = if runtime::responds(url_object, "absoluteString") {
        runtime::send(url_object, "absoluteString", &[])
    } else {
        url_object
    };
    let text = string::get(text_object);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Converts an Objective-C `NSURLRequest` into `(url_object, Request, optional_body_stream)`
/// without eagerly draining `HTTPBodyStream`.
pub(super) fn extract_ns_url_request_parts(request_object: Id) -> Option<(Id, Request, Option<Id>)> {
    if request_object == 0 {
        return None;
    }
    let url_object = runtime::send(request_object, "URL", &[]);
    let url_text = extract_url_string(url_object)?;
    let (scheme, host, port, uri) = split_url(&url_text)?;
    let method_object = runtime::send(request_object, "HTTPMethod", &[]);
    let method = if method_object == 0 {
        "GET".to_string()
    } else {
        let text = string::get(method_object);
        if text.is_empty() {
            "GET".to_string()
        } else {
            text.to_ascii_uppercase()
        }
    };
    let mut headers = Vec::new();
    let header_dict = runtime::send(request_object, "allHTTPHeaderFields", &[]);
    if header_dict != 0 {
        for (key, value) in collections::dictionary_pairs(header_dict) {
            let name = string::get(key);
            if !name.is_empty() {
                headers.push((name, string::get(value)));
            }
        }
    }
    let body_object = runtime::send(request_object, "HTTPBody", &[]);
    let (body, body_stream) = if body_object != 0 {
        (data::bytes(body_object), None)
    } else {
        let stream = runtime::send(request_object, "HTTPBodyStream", &[]);
        (Vec::new(), (stream != 0).then_some(stream))
    };
    Some((
        url_object,
        Request {
            scheme: scheme.clone(),
            host,
            port: effective_port(&scheme, port),
            method,
            uri,
            headers,
            body,
        },
        body_stream,
    ))
}

/// Converts an Objective-C `NSURLRequest` into `(url_object, gamebridge_offline::Request)`.
pub(crate) fn extract_ns_url_request(request_object: Id) -> Option<(Id, Request)> {
    let (url_object, mut request, body_stream) = extract_ns_url_request_parts(request_object)?;
    // Without a network nothing is sent, and the stream stays unread for whoever else wants it.
    if request.body.is_empty() && global_mode() != OfflineMode::Off {
        if let Some(stream) = body_stream {
            request.body = body_from_stream(stream);
        }
    }
    Some((url_object, request))
}

/// Reads an `NSInputStream` until end-of-stream or error, waiting across temporary gaps.
fn body_from_stream(stream: Id) -> Vec<u8> {
    let mut body = Vec::new();
    if stream == 0 {
        return body;
    }
    let mut piece = vec![0u8; STREAM_PIECE_BYTES];
    loop {
        match read_stream_chunk(stream, &mut piece, None, SYNC_STREAM_TIMEOUT, SYNC_STREAM_TIMEOUT) {
            Ok(0) | Err(_) => break,
            Ok(count) => body.extend_from_slice(&piece[..count]),
        }
    }
    runtime::send(stream, "close", &[]);
    body
}

/// Builds an `NSData` (+1 retained) from `response`, streaming from disk if the body was spooled.
pub(super) fn data_from_response(response: &Response) -> Result<Id, Failure> {
    if response.blob_path.is_none() || !response.body.is_empty() {
        return Ok(data::make(&response.unpacked_body()));
    }
    let (mut reader, known) =
        gamebridge_offline::response_reader::response_reader(response).map_err(|_| Failure::Connect)?;
    let capacity = known.unwrap_or(0).min(usize::MAX as u64) as usize;
    let output = data::make_mutable(capacity);
    let mut piece = vec![0u8; STREAM_PIECE_BYTES];
    loop {
        match reader.read(&mut piece) {
            Ok(0) => return Ok(output),
            Ok(count) => {
                runtime::send(output, "appendBytes:length:", &[piece.as_ptr() as usize, count]);
            }
            Err(_) => {
                counted::release(output);
                return Err(Failure::Connect);
            }
        }
    }
}

/// Builds an `NSHTTPURLResponse` and uncompressed body bytes matching iOS automatic gzip decoding.
pub fn build_ns_http_response(url_object: Id, response: &Response) -> (Id, Vec<u8>) {
    let body = response.unpacked_body();
    (response_object(url_object, response, Some(body.len() as u64)), body)
}

/// Constructs HTTP metadata independently of the body so downloads can stay on disk.
pub(super) fn response_object(url_object: Id, response: &Response, length: Option<u64>) -> Id {
    let url_object = match &response.url {
        Some(url) => runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[string::make(url)]),
        None => url_object,
    };
    let mut fields: Vec<(&String, String)> = Vec::new();
    for (name, value) in &response.headers {
        if name.eq_ignore_ascii_case("Transfer-Encoding") || name.eq_ignore_ascii_case("Content-Length") {
            continue;
        }
        // Several of one name become one, as on Apple.
        match fields.iter_mut().find(|(known, _)| known.eq_ignore_ascii_case(name)) {
            Some((_, values)) => {
                values.push_str(", ");
                values.push_str(value);
            }
            None => fields.push((name, value.clone())),
        }
    }
    let mut pairs: Vec<(Id, Id)> = fields
        .iter()
        .map(|(name, value)| (string::hand_out(name), string::hand_out(value)))
        .collect();
    if let Some(length) = length {
        pairs.push((
            string::hand_out("Content-Length"),
            string::hand_out(&length.to_string()),
        ));
    }
    let header_dict = collections::dictionary_from(&pairs);
    let response_object = runtime::alloc_instance(runtime::class_named("NSHTTPURLResponse"));
    runtime::send(
        response_object,
        "initWithURL:statusCode:HTTPVersion:headerFields:",
        &[
            url_object,
            response.status as usize,
            string::hand_out("HTTP/1.1"),
            header_dict,
        ],
    )
}

/// Runs `request` through the shared offline engine (Record or Offline Play); returns `None` in Off mode.
pub(crate) fn execute_http(request: &Request) -> Option<Response> {
    execute_http_or_why(request).ok()
}

/// The same, saying why a live request got no answer; nothing where none was sent.
pub(super) fn execute_http_or_why(request: &Request) -> Result<Response, Option<Failure>> {
    match global_mode() {
        OfflineMode::Off => Err(None),
        OfflineMode::Offline => answer_global(request).ok_or(None),
        OfflineMode::Record | OfflineMode::Online => {
            let live = converse(request, Jar::shared(), perform_live).map_err(Some)?;
            let _ = record_global_exchange(request, &live);
            Ok(live)
        }
    }
}

/// Fetches an `NSURLRequest` object through the shared offline engine.
pub(crate) fn fetch_request_object(request_object: Id) -> Option<(Id, Response)> {
    let (url_object, request) = extract_ns_url_request(request_object)?;
    let response = execute_http(&request)?;
    Some((url_object, response))
}

/// Fetches an `NSURLRequest` using a specific `NSHTTPCookieStorage` and fetch credentials policy
/// carried through every redirect (used by `WKWebView` so private stores stay isolated).
pub(crate) fn fetch_request_with_cookies(
    request_object: Id,
    storage: Id,
    credentials: CredentialsMode,
    page_origin: Option<&str>,
) -> Option<(Id, Response)> {
    let (url_object, request) = extract_ns_url_request(request_object)?;
    let response = match global_mode() {
        OfflineMode::Off => None,
        OfflineMode::Offline => answer_global(&request),
        OfflineMode::Record | OfflineMode::Online => {
            let jar = Jar::for_storage(storage);
            let live = converse_with_credentials(&request, jar, credentials, page_origin, perform_live).ok()?;
            if storage == 0 || credentials != CredentialsMode::Omit {
                let _ = record_global_exchange(&request, &live);
            }
            Some(live)
        }
    }?;
    Some((url_object, response))
}

/// Fetches a GET URL string through the shared offline engine and returns its materialized body.
pub(crate) fn fetch_url_bytes(url_text: &str) -> Option<Vec<u8>> {
    if url_text
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("data:"))
    {
        return super::local_address::read_data(url_text)
            .ok()
            .map(|content| content.bytes);
    }
    if global_mode() == OfflineMode::Off {
        return None;
    }
    let (scheme, host, port, uri) = split_url(url_text)?;
    let request = Request {
        scheme: scheme.clone(),
        host,
        port: effective_port(&scheme, port),
        method: "GET".to_string(),
        uri,
        headers: Vec::new(),
        body: Vec::new(),
    };
    let response = execute_http(&request)?;
    if response.status >= 400 {
        return None;
    }
    Some(response.unpacked_body())
}

#[cfg(target_os = "android")]
fn perform_live(request: &Request) -> Result<Response, Failure> {
    let spool = std::path::Path::new(&crate::apple::core_data::foundation::home()).join("tmp");
    let _ = std::fs::create_dir_all(&spool);
    let mut response = crate::doors::media::perform_live_http(
        request,
        super::session_transfer::Limits::legacy(),
        LiveOptions {
            spool_folder: Some(&spool),
            ..LiveOptions::default()
        },
    )?;
    // A big answer comes by way of a file. Everyone who asks here takes it whole, so it is read and the
    // file removed at once: nothing is left behind, whatever becomes of the page that asked.
    if let Some(path) = response.blob_path.take() {
        let copy = super::session_transfer::Download::existing(path);
        response.body = std::fs::read(copy.path()).map_err(|_| Failure::WriteFile)?;
    }
    Ok(response)
}

#[cfg(not(target_os = "android"))]
fn perform_live(request: &Request) -> Result<Response, Failure> {
    // `curl` says how it failed by how it ends.
    const NO_SUCH_HOST: i32 = 6;
    const NOT_REACHED: i32 = 7;
    let (answer, ended) = perform_with_curl(request).ok_or(Failure::Connect)?;
    answer.ok_or(match ended {
        Some(NO_SUCH_HOST) => Failure::UnknownHost,
        Some(NOT_REACHED) => Failure::Connect,
        _ => Failure::Timeout,
    })
}

/// The answer `curl` brought, if any, and its exit code; nothing when it could not be run.
#[cfg(not(target_os = "android"))]
fn perform_with_curl(request: &Request) -> Option<(Option<Response>, Option<i32>)> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    // `curl` knows secure connections; `--raw` keeps the answer as the server sent it.
    let mut command = Command::new("curl");
    command.args([
        "--silent",
        "--globoff",
        "--include",
        "--raw",
        "--http1.1",
        "--max-time",
        "20",
    ]);
    if request.method == "HEAD" {
        command.arg("--head");
    } else {
        command.args(["--request", &request.method]);
    }
    for (name, value) in &request.headers {
        if !name.eq_ignore_ascii_case("Host") && !name.eq_ignore_ascii_case("Content-Length") {
            command.args(["--header", &format!("{name}: {value}")]);
        }
    }
    if !request.body.is_empty() {
        // Without this, curl first asks big requests may come, and the answer has two heads.
        command.args(["--header", "Expect:", "--data-binary", "@-"]);
    }
    command.arg("--");
    command.arg(format!(
        "{}://{}:{}{}",
        request.scheme, request.host, request.port, request.uri
    ));
    let mut curl = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().ok()?;
    curl.stdin.take()?.write_all(&request.body).ok()?;
    let output = curl.wait_with_output().ok()?;
    Some((parse_host_http_response(&output.stdout), output.status.code()))
}

#[cfg(not(target_os = "android"))]
fn parse_host_http_response(raw: &[u8]) -> Option<Response> {
    let header_end = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next()?;
    let status = status_line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    let mut headers = Vec::new();
    let mut is_chunked = false;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let trimmed_name = name.trim().to_string();
            let trimmed_value = value.trim().to_string();
            if trimmed_name.eq_ignore_ascii_case("Transfer-Encoding")
                && trimmed_value.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
            headers.push((trimmed_name, trimmed_value));
        }
    }
    let raw_body = &raw[header_end + 4..];
    let body = if is_chunked {
        decode_chunked(raw_body).unwrap_or_else(|| raw_body.to_vec())
    } else {
        raw_body.to_vec()
    };
    Some(Response::from_parts(status, headers, body))
}

#[cfg(not(target_os = "android"))]
fn decode_chunked(slice: &[u8]) -> Option<Vec<u8>> {
    let mut cursor = 0usize;
    let mut output = Vec::new();
    loop {
        let line_end = slice.get(cursor..)?.windows(2).position(|window| window == b"\r\n")?;
        let hex_text = std::str::from_utf8(&slice[cursor..cursor + line_end])
            .ok()?
            .split(';')
            .next()?
            .trim();
        let size = usize::from_str_radix(hex_text, 16).ok()?;
        cursor += line_end + 2;
        if size == 0 {
            return Some(output);
        }
        let end = cursor.checked_add(size)?;
        output.extend_from_slice(slice.get(cursor..end)?);
        cursor = end + 2;
    }
}
