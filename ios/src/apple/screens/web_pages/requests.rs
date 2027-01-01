//! What a page's requests get: own bytes, scoped Range-streamed files, scheme tasks, or network fetches.
//!
//! Used by `loader::android_web` on Android's viewer loading threads, and by `super` and
//! `services::web_kit` for page content and file-scope checks. Uses `super::{bodies, rewriting,
//! schemes, streams}`, `media::web` for isolated cookie fetching, and `gamebridge_offline`.
//!
//! Main parts, in order: `Given`, `Part` and `Reply`, `open_request`, scoped Range file streaming,
//! isolated fetching with body/CORS/credentials translation, packet encoding, and error mapping.

use super::{bodies, files, held_view, page_context, rewriting, schemes, streams, with_page, PageContext};
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::web::{self, CredentialsMode};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use gamebridge_offline::{global_mode, OfflineMode};

const FINE: u16 = 200;
const NOT_FOUND: u16 = 404;
/// Packet tag for a network-level failure (Android throws IOException -> net::ERR_FAILED).
const TAG_FAILED: u8 = 0;
/// Packet tag for a complete buffered HTTP response.
const TAG_BUFFERED: u8 = 1;
/// Packet tag for a streaming HTTP response whose body is pulled via `requestRead`.
const TAG_STREAM: u8 = 2;

/// The content of a page or of a part of it.
#[derive(Clone, Default)]
pub struct Given {
    /// The app made it itself, so that no server can be asked for it again.
    pub is_own: bool,
    pub status: u16,
    pub kind: String,
    pub encoding: String,
    pub headers: Vec<(String, String)>,
    pub bytes: Vec<u8>,
}

impl Given {
    /// Content the app made itself.
    pub fn own(kind: &str, encoding: &str, bytes: Vec<u8>) -> Self {
        Self {
            is_own: true,
            status: FINE,
            kind: kind.to_string(),
            encoding: encoding.to_string(),
            headers: Vec::new(),
            bytes,
        }
    }

    pub(super) fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }
}

/// Something a page asks for, already translated back to its original scheme with any staged body.
pub struct Part {
    pub token: u64,
    pub address: String,
    pub method: String,
    /// The whole page, not a part of it or a frame in it.
    pub is_page: bool,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// What a request gets.
pub enum Reply {
    /// The phone's viewer asks the internet itself.
    Phone,
    /// An HTTP 404 refusal (for blocked/missing files).
    Refused,
    /// A network-level failure (for `didFailWithError:`, looks like `net::ERR_FAILED`, not 404).
    Failed,
    /// A complete in-memory response.
    Given(Given),
    /// A live streaming response opened via `streams::open_stream` or `streams::open_file_stream`.
    Stream(u64, streams::StreamHead),
}

/// Whether the viewer may ask the internet by itself: the game's internet is on and nothing is recorded.
pub(super) fn phone_may_load() -> bool {
    global_mode() == OfflineMode::Online
}

/// Opens a request from Android's `shouldInterceptRequest`; may block on viewer threads, never main.
///
/// `None` lets Android load it natively (never returned for `.gamebridge.invalid`). Otherwise returns
/// a tagged header packet: `[0]` network failure, `[1, ...]` buffered response, `[2, ...]` stream head.
pub fn open_request(
    token: u64,
    raw_address: &str,
    method: &str,
    is_page: bool,
    mut headers: Vec<(String, String)>,
) -> Option<Vec<u8>> {
    let mark = counted::pool_mark();
    let is_virtual = schemes::is_virtual(raw_address);
    let translated_address = if is_virtual {
        schemes::from_virtual(raw_address)
    } else {
        raw_address.to_string()
    };
    let raw_origin = header_value(&headers, "Origin")
        .or_else(|| header_value(&headers, "Referer").and_then(|referer| schemes::origin_part(&referer)));
    let body =
        match bodies::take_body_and_clean_headers(token, method, raw_address, raw_origin.as_deref(), &mut headers) {
            bodies::BodyOutcome::Refused => {
                counted::pool_drain(mark);
                return Some(vec![TAG_FAILED]);
            }
            bodies::BodyOutcome::Found { bytes, .. } => bytes,
            bodies::BodyOutcome::None => {
                if translated_address != raw_address {
                    match bodies::take_body_and_clean_headers(
                        token,
                        method,
                        &translated_address,
                        raw_origin.as_deref(),
                        &mut headers,
                    ) {
                        bodies::BodyOutcome::Refused => {
                            counted::pool_drain(mark);
                            return Some(vec![TAG_FAILED]);
                        }
                        bodies::BodyOutcome::Found { bytes, .. } => bytes,
                        bodies::BodyOutcome::None => Vec::new(),
                    }
                } else {
                    Vec::new()
                }
            }
        };
    let recorded_credentials =
        bodies::take_credentials(token, method, raw_address, raw_origin.as_deref()).or_else(|| {
            (translated_address != raw_address)
                .then(|| bodies::take_credentials(token, method, &translated_address, raw_origin.as_deref()))
                .flatten()
        });
    let mut virtual_origin: Option<String> = None;
    for (name, value) in &mut headers {
        if name.eq_ignore_ascii_case("Origin") && schemes::is_virtual(value) {
            virtual_origin = Some(value.clone());
            *value = schemes::translate_request_origin(value);
        } else if name.eq_ignore_ascii_case("Referer") && schemes::is_virtual(value) {
            if is_virtual {
                *value = schemes::translate_request_origin(value);
            } else {
                // WebKit sends no Referer from a custom scheme to a foreign http(s) address.
                value.clear();
            }
        }
    }
    headers.retain(|(name, value)| !(name.eq_ignore_ascii_case("Referer") && value.is_empty()));
    let part = Part {
        token,
        address: translated_address,
        method: method.to_ascii_uppercase(),
        is_page,
        headers,
        body,
    };
    let context = page_context(token);
    let reply = reply_to(
        token,
        &part,
        is_virtual,
        virtual_origin.as_deref(),
        recorded_credentials,
        &context,
    );
    counted::pool_drain(mark);
    match reply {
        Reply::Phone if !is_virtual => None,
        Reply::Phone | Reply::Failed => Some(vec![TAG_FAILED]),
        Reply::Refused => Some(written_refused()),
        Reply::Given(mut given) => {
            rewrite_response_headers(
                &mut given.headers,
                &given.kind,
                is_virtual,
                &context.schemes,
                virtual_origin.as_deref(),
            );
            if is_virtual && !context.schemes.is_empty() {
                rewrite_text_body(&mut given, &context.schemes);
            }
            Some(written_buffered(&given))
        }
        Reply::Stream(stream_id, mut head) => {
            rewrite_response_headers(
                &mut head.headers,
                &head.kind,
                is_virtual,
                &context.schemes,
                virtual_origin.as_deref(),
            );
            Some(written_stream_head(stream_id, &head))
        }
    }
}

fn reply_to(
    token: u64,
    part: &Part,
    is_virtual: bool,
    virtual_origin: Option<&str>,
    recorded_credentials: Option<CredentialsMode>,
    context: &PageContext,
) -> Reply {
    if part.is_page {
        if let Some(given) = with_page(token, |page| page.take_main(&part.address)).flatten() {
            return Reply::Given(given);
        }
    }
    // The view is held while its app is asked; the page may be closed meanwhile.
    let Some((view, news)) = held_view(token) else {
        return Reply::Failed;
    };
    let said = (news.part)(view, part);
    super::later(move || counted::release(view));
    if let Some(reply) = said {
        return reply;
    }
    if is_virtual {
        return Reply::Failed;
    }
    let scheme = part.address.split(':').next().unwrap_or("").to_ascii_lowercase();
    match scheme.as_str() {
        "file" => files::serve_file(
            token,
            &part.address,
            &part.method,
            &part.headers,
            context.file_access_root.as_deref(),
        ),
        "http" | "https" => match global_mode() {
            OfflineMode::Online if virtual_origin.is_some() => {
                fetched(part, context, recorded_credentials, virtual_origin.is_some())
            }
            OfflineMode::Online => Reply::Phone,
            OfflineMode::Off => Reply::Refused,
            OfflineMode::Record | OfflineMode::Offline => {
                fetched(part, context, recorded_credentials, virtual_origin.is_some())
            }
        },
        // Nothing of these leaves the viewer.
        "data" | "blob" | "about" => Reply::Phone,
        _ => Reply::Refused,
    }
}

pub(super) fn header_value(headers: &[(String, String)], wanted: &str) -> Option<String> {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(wanted))
        .map(|(_, value)| value.clone())
}

fn is_html_kind(kind: &str) -> bool {
    let lower = kind.to_ascii_lowercase();
    lower.starts_with("text/html") || lower.starts_with("application/xhtml+xml")
}

fn is_js_kind(kind: &str) -> bool {
    let lower = kind.to_ascii_lowercase();
    lower.starts_with("text/javascript")
        || lower.starts_with("application/javascript")
        || lower.starts_with("application/x-javascript")
        || lower.starts_with("text/ecmascript")
        || lower.starts_with("application/ecmascript")
}

fn rewrite_text_body(given: &mut Given, own_schemes: &[String]) {
    let lower = given.kind.to_ascii_lowercase();
    if lower.starts_with("text/css") {
        let text = String::from_utf8_lossy(&given.bytes);
        given.bytes = schemes::rewrite_css_urls(&text, own_schemes).into_bytes();
    } else if is_html_kind(&lower) {
        let text = String::from_utf8_lossy(&given.bytes);
        given.bytes = rewriting::rewrite_html(&text, own_schemes, true).into_bytes();
    } else if is_js_kind(&lower) {
        let text = String::from_utf8_lossy(&given.bytes);
        given.bytes = rewriting::rewrite_js_imports(&text, own_schemes).into_bytes();
    }
}

fn rewrite_response_headers(
    headers: &mut Vec<(String, String)>,
    kind: &str,
    is_virtual: bool,
    own_schemes: &[String],
    virtual_origin: Option<&str>,
) {
    let mut has_referrer_policy = false;
    for (name, value) in headers.iter_mut() {
        if name.eq_ignore_ascii_case("Access-Control-Allow-Origin") {
            let mapped = schemes::translate_allow_origin(value, own_schemes);
            if mapped != *value {
                *value = mapped;
            } else if let Some(origin) = virtual_origin {
                if value.trim() == schemes::from_virtual(origin) {
                    *value = origin.to_string();
                }
            }
        } else if !own_schemes.is_empty() && rewriting::is_csp_header(name) {
            *value = rewriting::rewrite_csp(value, own_schemes);
        } else if name.eq_ignore_ascii_case("Referrer-Policy") {
            has_referrer_policy = true;
            if is_virtual && is_html_kind(kind) {
                let lower = value.trim().to_ascii_lowercase();
                if lower != "no-referrer" && lower != "same-origin" {
                    *value = "same-origin".to_string();
                }
            }
        }
    }
    if is_virtual && is_html_kind(kind) && !has_referrer_policy {
        headers.push(("Referrer-Policy".to_string(), "same-origin".to_string()));
    }
}

// ----- Fetching (isolated per data store + credentials mode through redirects) -----

fn fetched(
    part: &Part,
    context: &PageContext,
    recorded_credentials: Option<CredentialsMode>,
    is_cross_origin_from_virtual: bool,
) -> Reply {
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::hand_out(&part.address)],
    );
    let request = runtime::send(runtime::class_named("NSMutableURLRequest"), "requestWithURL:", &[url]);
    runtime::send(request, "setHTTPMethod:", &[string::hand_out(&part.method)]);
    let credentials = recorded_credentials.unwrap_or_else(|| {
        if is_cross_origin_from_virtual {
            let has_cookie_header = part.headers.iter().any(|(name, _)| name.eq_ignore_ascii_case("Cookie"));
            if has_cookie_header {
                CredentialsMode::Include
            } else {
                CredentialsMode::SameOrigin
            }
        } else if part.is_page {
            CredentialsMode::Include
        } else {
            CredentialsMode::SameOrigin
        }
    });
    for (name, value) in &part.headers {
        if name.eq_ignore_ascii_case("Accept-Encoding") || name.eq_ignore_ascii_case("Content-Length") {
            continue;
        }
        if credentials == CredentialsMode::Omit && name.eq_ignore_ascii_case("Cookie") {
            continue;
        }
        let words = [string::hand_out(value), string::hand_out(name)];
        runtime::send(request, "setValue:forHTTPHeaderField:", &words);
    }
    if !part.body.is_empty() {
        let payload = data::make(&part.body);
        runtime::send(request, "setHTTPBody:", &[payload]);
        counted::release(payload);
    }
    let page_origin = (!context.page_origin.is_empty()).then_some(context.page_origin.as_str());
    match web::fetch_request_with_cookies(request, context.cookie_storage, credentials, page_origin) {
        Some((url, answer)) => {
            let (response, bytes) = web::build_ns_http_response(url, &answer);
            let given = given_from(counted::autorelease(response), bytes);
            Reply::Given(given)
        }
        None => Reply::Failed,
    }
}

/// The content that came with an `NSURLResponse`.
pub fn given_from(response: Id, bytes: Vec<u8>) -> Given {
    let head = head_from(response);
    Given {
        is_own: false,
        status: head.status,
        kind: head.kind,
        encoding: head.encoding,
        headers: head.headers,
        bytes,
    }
}

/// Extracts status, MIME type, encoding, and headers from an `NSURLResponse`.
pub fn head_from(response: Id) -> streams::StreamHead {
    let mut headers = Vec::new();
    let mut status = FINE;
    if runtime::responds(response, "allHeaderFields") {
        status = runtime::send(response, "statusCode", &[]) as u16;
        let fields = runtime::send(response, "allHeaderFields", &[]);
        headers = collections::dictionary_pairs(fields)
            .into_iter()
            .map(|(name, value)| (string::get(name), string::get(value)))
            .collect();
    }
    streams::StreamHead {
        status,
        kind: string::get(runtime::send(response, "MIMEType", &[])),
        encoding: string::get(runtime::send(response, "textEncodingName", &[])),
        headers,
    }
}

/// The bytes of a program's `NSData`, or none.
pub fn bytes_of(payload: Id) -> Vec<u8> {
    match payload {
        0 => Vec::new(),
        payload => data::bytes(payload),
    }
}

// ----- For the app -----

/// Headers stripped for unpacked buffered responses.
const BUFFERED_STRIP_HEADERS: [&str; 4] = ["content-encoding", "content-length", "transfer-encoding", "connection"];
/// Headers stripped for streaming responses (preserving Content-Length / Content-Range / Accept-Ranges).
const STREAM_STRIP_HEADERS: [&str; 3] = ["content-encoding", "transfer-encoding", "connection"];

fn plain_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn normalized_status(status: u16) -> u16 {
    match status {
        100..=199 | 300..=399 => NOT_FOUND,
        0 => FINE,
        status => status,
    }
}

fn normalized_kind(kind: &str) -> String {
    let base = kind.split(';').next().unwrap_or("").trim();
    if base.is_empty() {
        "text/html".to_string()
    } else {
        plain_line(base)
    }
}

fn written_refused() -> Vec<u8> {
    let mut out = vec![TAG_BUFFERED];
    out.extend_from_slice(b"404\ntext/plain\nutf-8\n\n");
    out
}

fn written_buffered(given: &Given) -> Vec<u8> {
    let status = normalized_status(given.status);
    let kind = normalized_kind(&given.kind);
    let mut out = vec![TAG_BUFFERED];
    out.extend_from_slice(format!("{status}\n{kind}\n{}\n", plain_line(&given.encoding)).as_bytes());
    for (name, value) in &given.headers {
        if !BUFFERED_STRIP_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
            out.extend_from_slice(format!("{}: {}\n", plain_line(name), plain_line(value)).as_bytes());
        }
    }
    out.push(b'\n');
    out.extend_from_slice(&given.bytes);
    out
}

fn written_stream_head(stream_id: u64, head: &streams::StreamHead) -> Vec<u8> {
    let status = normalized_status(head.status);
    let kind = normalized_kind(&head.kind);
    let mut out = vec![TAG_STREAM];
    out.extend_from_slice(format!("{stream_id}\n{status}\n{kind}\n{}\n", plain_line(&head.encoding)).as_bytes());
    for (name, value) in &head.headers {
        if !STREAM_STRIP_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
            out.extend_from_slice(format!("{}: {}\n", plain_line(name), plain_line(value)).as_bytes());
        }
    }
    out.push(b'\n');
    out
}

/// Apple's number for one of Android's `WebViewClient` errors.
pub(super) fn url_error(android: i32) -> isize {
    match android {
        -2 => -1003,
        -6 => -1004,
        -8 => -1001,
        -9 => -1007,
        -10 => -1002,
        -11 => -1200,
        -12 => -1000,
        -14 => -1100,
        _ => -1009,
    }
}
