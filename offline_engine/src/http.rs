//! HTTP request, response, encoding, range, and conditional helpers for the shared offline engine.
//!
//! Used by every module in `gamebridge-offline`, by `src/offline_servers/`, and by the Android and
//! iPhone web hooks. Uses `flate2` for gzip/deflate decoding and `sha2` for content fingerprints.
//!
//! Main parts, in order: `Request` and `Response` types, URL/form/query helpers, compression and
//! header fidelity helpers, conditional/range processing, and HTTP/1.1 wire encoding and decoding.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};

/// One HTTP request made by a game through Java, native code, or Apple frameworks.
#[derive(Debug, Clone, Default)]
pub struct Request {
    pub scheme: String,
    pub host: String,
    pub port: i32,
    pub method: String,
    /// Path and query ("/api.php?method=login"), or a full URL for clients that send one.
    pub uri: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// One HTTP response answered from a game-family stand-in, the vault, or an embedded pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub reason: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// Optional content-addressed file on disk when the body is kept out of memory until read.
    pub blob_path: Option<PathBuf>,
    /// The address that answered, when the server sent the question on to another one.
    pub url: Option<String>,
}

impl Request {
    /// Returns the raw path without scheme/authority, query, or fragment.
    pub fn path(&self) -> &str {
        let trimmed = self.uri.split_once("://").map_or(self.uri.as_str(), |(_, rest)| {
            rest.find('/').map_or("/", |offset| &rest[offset..])
        });
        trimmed.split(['?', '#']).next().unwrap_or("/")
    }

    /// Returns a normalized path starting with `/` with empty segments collapsed.
    pub fn normalized_path(&self) -> String {
        normalize_path(self.path())
    }

    /// Returns the raw query string without `?` or `#fragment`.
    pub fn raw_query(&self) -> &str {
        self.uri
            .split_once('?')
            .map(|(_, query)| query.split('#').next().unwrap_or(""))
            .unwrap_or("")
    }

    /// Returns a canonically sorted query string (`key=value&...`) for stable indexing.
    pub fn canonical_query(&self) -> String {
        canonicalize_query(self.raw_query(), &[])
    }

    /// Returns decoded query parameters.
    pub fn query(&self) -> HashMap<String, String> {
        form_decode(self.raw_query())
    }

    /// Returns decoded `application/x-www-form-urlencoded` body parameters.
    pub fn form(&self) -> HashMap<String, String> {
        form_decode(&String::from_utf8_lossy(&self.body))
    }

    /// Returns the first header value matching `name` case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header_name, _)| header_name.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Returns normalized `scheme://host:port` origin for indexing and matching.
    pub fn origin(&self) -> String {
        let scheme = if self.scheme.is_empty() {
            "http".to_string()
        } else {
            self.scheme.to_ascii_lowercase()
        };
        let host = self.host.trim().to_ascii_lowercase();
        let port = effective_port(&scheme, self.port);
        format!("{scheme}://{host}:{port}")
    }

    /// Returns the normalized lower-case HTTP method.
    pub fn normalized_method(&self) -> String {
        if self.method.is_empty() {
            "GET".to_string()
        } else {
            self.method.trim().to_ascii_uppercase()
        }
    }

    /// Returns a SHA-256 hex digest of the request body when non-empty.
    pub fn body_fingerprint(&self) -> Option<String> {
        if self.body.is_empty() {
            None
        } else {
            Some(sha256_hex(&self.body))
        }
    }
}

impl Response {
    /// Builds a 200 OK response with a single `Content-Type` header.
    pub fn ok(content_type: &str, body: Vec<u8>) -> Self {
        Self {
            status: 200,
            reason: "OK".into(),
            headers: vec![("Content-Type".into(), content_type.into())],
            body,
            blob_path: None,
            url: None,
        }
    }

    /// Builds a 200 OK JSON response.
    pub fn json(text: String) -> Self {
        Self::ok("application/json", text.into_bytes())
    }

    /// Builds a 404 Not Found response.
    pub fn not_found() -> Self {
        Self {
            status: 404,
            reason: "Not Found".into(),
            headers: vec![("Content-Type".into(), "text/plain".into())],
            body: b"not in the offline vault".to_vec(),
            blob_path: None,
            url: None,
        }
    }

    /// Builds a response from status code, ordered headers, and body bytes.
    pub fn from_parts(status: u16, headers: Vec<(String, String)>, body: Vec<u8>) -> Self {
        Self {
            status,
            reason: status_reason(status).into(),
            headers,
            body,
            blob_path: None,
            url: None,
        }
    }

    /// Returns the first header value matching `name` case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header_name, _)| header_name.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// Returns the response `Content-Type`, defaulting to `application/octet-stream`.
    pub fn content_type(&self) -> &str {
        self.header("Content-Type").unwrap_or("application/octet-stream")
    }

    /// Loads body bytes from disk if this response references a blob path.
    pub fn materialized_body(&self) -> Vec<u8> {
        if !self.body.is_empty() {
            return self.body.clone();
        }
        if let Some(path) = &self.blob_path {
            return std::fs::read(path).unwrap_or_default();
        }
        Vec::new()
    }

    /// The body as an iPhone hands it over: unpacked when the server packed it.
    ///
    /// One that says it is packed but isn't (Android unpacked it already) stays as it is.
    pub fn unpacked_body(&self) -> Vec<u8> {
        let body = self.materialized_body();
        let mut headers = self.headers.iter();
        let encoding = headers.find(|(name, _)| name.eq_ignore_ascii_case("Content-Encoding"));
        encoding
            .and_then(|(_, encoding)| decode_compressed_body(encoding, &body))
            .unwrap_or(body)
    }

    /// Serializes the response as HTTP/1.1 wire bytes for Java adapters and socket replay.
    pub fn to_bytes(&self) -> Vec<u8> {
        let body = self.materialized_body();
        let reason = if self.reason.is_empty() {
            status_reason(self.status)
        } else {
            self.reason.as_str()
        };
        let mut output = format!("HTTP/1.1 {} {reason}\r\n", self.status).into_bytes();
        let mut has_content_type = false;
        let mut has_accept_ranges = false;
        for (name, value) in &self.headers {
            if name.eq_ignore_ascii_case("Content-Length")
                || name.eq_ignore_ascii_case("Transfer-Encoding")
                || name.eq_ignore_ascii_case("Connection")
            {
                continue;
            }
            if name.eq_ignore_ascii_case("Content-Type") {
                has_content_type = true;
            }
            if name.eq_ignore_ascii_case("Accept-Ranges") {
                has_accept_ranges = true;
            }
            output.extend_from_slice(name.as_bytes());
            output.extend_from_slice(b": ");
            output.extend_from_slice(value.as_bytes());
            output.extend_from_slice(b"\r\n");
        }
        if !has_content_type && self.status != 304 && self.status != 204 {
            output.extend_from_slice(b"Content-Type: application/octet-stream\r\n");
        }
        if !has_accept_ranges && self.status == 200 {
            output.extend_from_slice(b"Accept-Ranges: bytes\r\n");
        }
        output.extend_from_slice(format!("Content-Length: {}\r\n\r\n", body.len()).as_bytes());
        output.extend_from_slice(&body);
        output
    }

    /// Parses an HTTP/1.1 byte stream produced by `to_bytes()` back into a `Response`.
    pub fn parse_http1_bytes(raw: &[u8]) -> Option<Self> {
        let header_end = raw.windows(4).position(|window| window == b"\r\n\r\n")?;
        let head = String::from_utf8_lossy(&raw[..header_end]);
        let mut lines = head.split("\r\n");
        let status_line = lines.next()?;
        let mut parts = status_line.splitn(3, ' ');
        let _version = parts.next()?;
        let status = parts.next()?.parse::<u16>().ok()?;
        let reason = parts.next().unwrap_or_else(|| status_reason(status)).to_string();
        let mut headers = Vec::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_string(), value.trim().to_string()));
            }
        }
        let body = raw[header_end + 4..].to_vec();
        Some(Self {
            status,
            reason,
            headers,
            body,
            blob_path: None,
            url: None,
        })
    }
}

/// Returns standard HTTP reason phrases for common status codes.
pub fn status_reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        410 => "Gone",
        416 => "Range Not Satisfiable",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

/// Returns the default TCP port for `scheme` when `port <= 0`.
pub fn effective_port(scheme: &str, port: i32) -> i32 {
    if port > 0 {
        port
    } else if scheme.eq_ignore_ascii_case("https") {
        443
    } else {
        80
    }
}

/// Collapses repeated slashes and normalizes relative dot segments in a URL path.
pub fn normalize_path(path: &str) -> String {
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." {
            continue;
        }
        if segment == ".." {
            segments.pop();
        } else {
            segments.push(segment);
        }
    }
    if segments.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", segments.join("/"))
    }
}

/// Sorts query parameters canonically and optionally drops volatile keys.
pub fn canonicalize_query(raw_query: &str, ignored_keys: &[&str]) -> String {
    if raw_query.is_empty() {
        return String::new();
    }
    let mut pairs: Vec<(String, String)> = raw_query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .filter(|(key, _)| !ignored_keys.iter().any(|ignored| key.eq_ignore_ascii_case(ignored)))
        .collect();
    pairs.sort();
    pairs
        .into_iter()
        .map(|(key, value)| format!("{}={}", percent_encode(&key), percent_encode(&value)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Decodes `a=1&b=x%20y` into a map (`+` becomes a space).
pub fn form_decode(text: &str) -> HashMap<String, String> {
    text.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

/// Decodes percent-encoded UTF-8 query/form text.
pub fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => output.push(b' '),
            b'%' if i + 2 < bytes.len() => match std::str::from_utf8(&bytes[i + 1..i + 3])
                .ok()
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
            {
                Some(byte) => {
                    output.push(byte);
                    i += 2;
                }
                None => output.push(b'%'),
            },
            byte => output.push(byte),
        }
        i += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// Percent-encodes a query key or value into deterministic ASCII.
pub fn percent_encode(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

/// Computes lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

pub use crate::matching::BodyHasher;

/// Guesses a sensible `Content-Type` from a file path extension.
pub fn guess_content_type(name: &str) -> &'static str {
    match Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        "xml" | "plist" => "application/xml",
        "txt" | "manifest" => "text/plain",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "application/javascript",
        "ogg" => "audio/ogg",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "zip" => "application/zip",
        _ => "application/octet-stream",
    }
}

/// Decodes a gzip or deflate response body when `encoding` names one; returns `None` if decoding fails.
pub fn decode_compressed_body(encoding: &str, bytes: &[u8]) -> Option<Vec<u8>> {
    let normalized = encoding.trim().to_ascii_lowercase();
    if normalized.is_empty() || normalized == "identity" {
        return Some(bytes.to_vec());
    }
    if normalized.contains("gzip") {
        let mut decoder = GzDecoder::new(bytes);
        let mut decoded = Vec::new();
        decoder.read_to_end(&mut decoded).ok()?;
        return Some(decoded);
    }
    if normalized.contains("deflate") {
        let mut zlib_decoder = ZlibDecoder::new(bytes);
        let mut decoded = Vec::new();
        if zlib_decoder.read_to_end(&mut decoded).is_ok() {
            return Some(decoded);
        }
        let mut raw_decoder = DeflateDecoder::new(bytes);
        let mut raw_decoded = Vec::new();
        raw_decoder.read_to_end(&mut raw_decoded).ok()?;
        return Some(raw_decoded);
    }
    None
}

/// Compresses `bytes` with gzip.
pub fn encode_gzip(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).ok()?;
    encoder.finish().ok()
}

/// Reconciles `Content-Encoding` header against actual body bytes and client `Accept-Encoding`.
///
/// If stored bytes are gzipped while the caller does not accept gzip, decompresses them and removes
/// `Content-Encoding`. If headers claim gzip/deflate while the bytes are already decoded (as Android
/// `HttpURLConnection` sometimes returns), removes the stale `Content-Encoding` header cleanly.
pub fn reconcile_encoding(request: &Request, response: &mut Response, stored_encoding: &str) {
    let header_encoding = response
        .header("Content-Encoding")
        .unwrap_or(stored_encoding)
        .trim()
        .to_ascii_lowercase();
    if header_encoding.is_empty() || header_encoding == "identity" {
        return;
    }
    let body = response.materialized_body();
    let looks_gzip = body.len() >= 2 && body[0] == 0x1F && body[1] == 0x8B;
    let client_accepts_gzip = request
        .header("Accept-Encoding")
        .is_some_and(|accepted| accepts_encoding(accepted, "gzip"));
    let client_accepts_deflate = request
        .header("Accept-Encoding")
        .is_some_and(|accepted| accepts_encoding(accepted, "deflate"));

    if header_encoding.contains("gzip") {
        if !looks_gzip {
            strip_header(&mut response.headers, "Content-Encoding");
            return;
        }
        if !client_accepts_gzip {
            if let Some(decoded) = decode_compressed_body("gzip", &body) {
                response.body = decoded;
                response.blob_path = None;
                strip_header(&mut response.headers, "Content-Encoding");
            }
        }
    } else if header_encoding.contains("deflate") && !client_accepts_deflate {
        if let Some(decoded) = decode_compressed_body("deflate", &body) {
            response.body = decoded;
            response.blob_path = None;
            strip_header(&mut response.headers, "Content-Encoding");
        } else {
            strip_header(&mut response.headers, "Content-Encoding");
        }
    }
}

/// Applies `If-None-Match` (304), `If-Modified-Since` (304), `HEAD`, and `Range` (`206`/`416`).
pub fn apply_conditional_and_range(request: &Request, mut response: Response) -> Response {
    if response.status != 200 {
        return response;
    }
    if let Some(wanted_etag) = request.header("If-None-Match") {
        if let Some(response_etag) = response.header("ETag") {
            if etag_matches(wanted_etag, response_etag) {
                response.status = 304;
                response.reason = "Not Modified".into();
                response.body.clear();
                response.blob_path = None;
                return response;
            }
        }
    } else if let (Some(since), Some(modified)) =
        (request.header("If-Modified-Since"), response.header("Last-Modified"))
    {
        if since.trim().eq_ignore_ascii_case(modified.trim()) {
            response.status = 304;
            response.reason = "Not Modified".into();
            response.body.clear();
            response.blob_path = None;
            return response;
        }
    }
    if request.normalized_method() == "HEAD" {
        let total = response.materialized_body().len();
        response.body.clear();
        response.blob_path = None;
        strip_header(&mut response.headers, "Content-Length");
        response.headers.push(("Content-Length".into(), total.to_string()));
        return response;
    }
    let Some(range_header) = request.header("Range") else {
        return response;
    };
    if let Some(if_range) = request.header("If-Range") {
        let trimmed = if_range.trim();
        let etag_ok = response.header("ETag").is_some_and(|tag| etag_matches(trimmed, tag));
        let date_ok = response
            .header("Last-Modified")
            .is_some_and(|modified| trimmed.eq_ignore_ascii_case(modified.trim()));
        if !etag_ok && !date_ok {
            return response;
        }
    }
    let full_body = response.materialized_body();
    let total = full_body.len();
    match parse_byte_range(range_header, total) {
        Some(Ok((start, end_inclusive))) => {
            response.status = 206;
            response.reason = "Partial Content".into();
            response.body = full_body[start..=end_inclusive].to_vec();
            response.blob_path = None;
            strip_header(&mut response.headers, "Content-Range");
            strip_header(&mut response.headers, "Accept-Ranges");
            response.headers.push(("Accept-Ranges".into(), "bytes".into()));
            response
                .headers
                .push(("Content-Range".into(), format!("bytes {start}-{end_inclusive}/{total}")));
            response
        }
        Some(Err(())) => Response {
            status: 416,
            reason: "Range Not Satisfiable".into(),
            headers: vec![("Content-Range".into(), format!("bytes */{total}"))],
            body: Vec::new(),
            blob_path: None,
            url: None,
        },
        None => response,
    }
}

fn accepts_encoding(header_value: &str, target: &str) -> bool {
    for part in header_value.split(',') {
        let mut segments = part.split(';');
        let coding = segments.next().unwrap_or("").trim();
        if !coding.eq_ignore_ascii_case(target) {
            continue;
        }
        let mut quality = 1.0f32;
        for parameter in segments {
            if let Some(raw_quality) = parameter
                .trim()
                .strip_prefix("q=")
                .or_else(|| parameter.trim().strip_prefix("Q="))
            {
                if let Ok(parsed) = raw_quality.trim().parse::<f32>() {
                    quality = parsed;
                }
            }
        }
        if quality > 0.0 {
            return true;
        }
    }
    false
}

/// Removes all headers matching `name` case-insensitively.
pub fn strip_header(headers: &mut Vec<(String, String)>, name: &str) {
    headers.retain(|(header_name, _)| !header_name.eq_ignore_ascii_case(name));
}

/// Parses an HTTP `URL` (`scheme://host[:port]/path?query`) into `(scheme, host, port, uri)`.
pub fn split_url(url: &str) -> Option<(String, String, i32, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let (authority, path_part) = match rest.find('/') {
        Some(slash) => (&rest[..slash], &rest[slash..]),
        None => (rest, "/"),
    };
    let (host, port) = if let Some(bracket_end) = authority.rfind(']') {
        let host_slice = &authority[..=bracket_end];
        let port = authority[bracket_end + 1..]
            .strip_prefix(':')
            .and_then(|port_text| port_text.parse::<i32>().ok())
            .unwrap_or(-1);
        (host_slice.to_string(), port)
    } else if let Some((host_slice, port_text)) = authority.rsplit_once(':') {
        let port = port_text.parse::<i32>().unwrap_or(-1);
        (host_slice.to_string(), port)
    } else {
        (authority.to_string(), -1)
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), host, port, path_part.to_string()))
}

fn etag_matches(header: &str, current: &str) -> bool {
    fn normalize(tag: &str) -> &str {
        tag.trim().trim_start_matches("W/").trim()
    }
    let target = normalize(current);
    header.split(',').any(|candidate| {
        let trimmed = candidate.trim();
        trimmed == "*" || normalize(trimmed) == target
    })
}

fn parse_byte_range(header: &str, total: usize) -> Option<Result<(usize, usize), ()>> {
    let spec = header.trim().strip_prefix("bytes=")?;
    let first_range = spec.split(',').next()?.trim();
    let (start_text, end_text) = first_range.split_once('-')?;
    if total == 0 {
        return Some(Err(()));
    }
    if start_text.is_empty() {
        let suffix: usize = end_text.parse().ok()?;
        if suffix == 0 {
            return Some(Err(()));
        }
        let start = total.saturating_sub(suffix);
        return Some(Ok((start, total - 1)));
    }
    let start: usize = start_text.parse().ok()?;
    if start >= total {
        return Some(Err(()));
    }
    let end = if end_text.is_empty() {
        total - 1
    } else {
        let parsed: usize = end_text.parse().ok()?;
        if parsed < start {
            return Some(Err(()));
        }
        parsed.min(total - 1)
    };
    Some(Ok((start, end)))
}
