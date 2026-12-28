//! What a page's requests get: the page's own bytes, the app's files, recorded answers or the internet.
//!
//! Used by `loader::android_web`, on the viewer's loading threads, and by `super` and
//! `services::web_kit` for what a page is made of. Uses `media::web` for fetching and
//! `gamebridge_offline` for whether the game may use the internet.
//!
//! Main parts, in order: `Given`, `Part` and `Reply`, `answer`, files, fetching, writing an answer
//! and Android's error numbers.

use std::path::{Path, PathBuf};

use super::{held_view, with_page};
use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::web;
use crate::apple::services::file_kinds;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use crate::loader;
use gamebridge_offline::{global_mode, OfflineMode};

const NOT_FOUND: u16 = 404;
const FINE: u16 = 200;
const UNKNOWN_KIND: &str = "application/octet-stream";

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

/// Something a page asks for.
pub struct Part {
    pub address: String,
    pub method: String,
    /// The whole page, not a part of it or a frame in it.
    pub is_page: bool,
    pub headers: Vec<(String, String)>,
}

/// What a request gets.
pub enum Reply {
    /// The phone's viewer asks the internet itself.
    Phone,
    Refused,
    Given(Given),
}

/// Whether the viewer may ask the internet by itself: the game's internet is on and nothing is recorded.
pub(super) fn phone_may_load() -> bool {
    global_mode() == OfflineMode::Online
}

/// The answer to a request of page `token`; may wait, so never call it on the main thread.
///
/// `None` lets the phone load it, and an empty answer refuses it.
pub fn answer(token: u64, part: &Part) -> Option<Vec<u8>> {
    let mark = counted::pool_mark();
    let reply = reply_to(token, part);
    counted::pool_drain(mark);
    match reply {
        Reply::Phone => None,
        Reply::Refused => Some(Vec::new()),
        Reply::Given(given) => Some(written(&given)),
    }
}

fn reply_to(token: u64, part: &Part) -> Reply {
    if part.is_page {
        if let Some(given) = with_page(token, |page| page.take_main(&part.address)).flatten() {
            return Reply::Given(given);
        }
    }
    // The view is held while its app is asked; the page may be closed meanwhile.
    let Some((view, news)) = held_view(token) else {
        return Reply::Refused;
    };
    let said = (news.part)(view, part);
    super::later(move || counted::release(view));
    if let Some(reply) = said {
        return reply;
    }
    let scheme = part.address.split(':').next().unwrap_or("").to_ascii_lowercase();
    match scheme.as_str() {
        "file" => file(&part.address),
        "http" | "https" => match global_mode() {
            OfflineMode::Online => Reply::Phone,
            OfflineMode::Off => Reply::Refused,
            OfflineMode::Record | OfflineMode::Offline => fetched(part),
        },
        // Nothing of these leaves the viewer.
        "data" | "blob" | "about" => Reply::Phone,
        _ => Reply::Refused,
    }
}

// ----- Files -----

/// The bytes of the file an `NSURL` names, if it lies in the app or among its own files.
pub fn file_bytes(url: Id) -> Option<Vec<u8>> {
    let path = string::get(runtime::send(url, "path", &[]));
    std::fs::read(allowed_path(&path)?).ok()
}

fn allowed_path(path: &str) -> Option<PathBuf> {
    let path = std::fs::canonicalize(path).ok()?;
    let homes = [loader::load::try_app_folder(), Some(bundle::home())];
    homes
        .into_iter()
        .flatten()
        .filter_map(|home| std::fs::canonicalize(Path::new(&home)).ok())
        .any(|home| path.starts_with(home))
        .then_some(path)
}

fn file(address: &str) -> Reply {
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::hand_out(address)],
    );
    let Some(bytes) = file_bytes(url) else {
        return Reply::Refused;
    };
    let ending = address.split(['?', '#']).next().unwrap_or("");
    let ending = ending.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    Reply::Given(Given {
        is_own: false,
        status: FINE,
        kind: file_kinds::mime_name_of_ending(&ending)
            .unwrap_or(UNKNOWN_KIND)
            .to_string(),
        encoding: String::new(),
        headers: Vec::new(),
        bytes,
    })
}

// ----- Fetching -----

/// The recorded or live answer of a server, through the same way as the game's own requests.
fn fetched(part: &Part) -> Reply {
    if part.method != "GET" && part.method != "HEAD" {
        // Android does not tell what a form or script sends.
        crate::log!("web page: \"{} {}\" is not sent", part.method, part.address);
        return Reply::Refused;
    }
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::hand_out(&part.address)],
    );
    let request = runtime::send(runtime::class_named("NSMutableURLRequest"), "requestWithURL:", &[url]);
    runtime::send(request, "setHTTPMethod:", &[string::hand_out(&part.method)]);
    for (name, value) in &part.headers {
        if !name.eq_ignore_ascii_case("Accept-Encoding") {
            let words = [string::hand_out(value), string::hand_out(name)];
            runtime::send(request, "setValue:forHTTPHeaderField:", &words);
        }
    }
    match web::fetch_request_object(request) {
        Some((url, answer)) => {
            let (response, bytes) = web::build_ns_http_response(url, &answer);
            let given = given_from(counted::autorelease(response), bytes);
            Reply::Given(given)
        }
        None => Reply::Refused,
    }
}

/// The content that came with an `NSURLResponse`.
pub fn given_from(response: Id, bytes: Vec<u8>) -> Given {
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
    Given {
        is_own: false,
        status,
        kind: string::get(runtime::send(response, "MIMEType", &[])),
        encoding: string::get(runtime::send(response, "textEncodingName", &[])),
        headers,
        bytes,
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

/// Headers that speak of the bytes as they came over the line; these here are unpacked.
const LINE_HEADERS: [&str; 4] = ["content-encoding", "content-length", "transfer-encoding", "connection"];

/// An answer as the app reads it: status, kind, encoding and headers on a line each, an empty line,
/// then the bytes.
fn written(given: &Given) -> Vec<u8> {
    let plain = |text: &str| text.replace(['\r', '\n'], " ");
    // Android takes no redirections here, and `media::web` has followed them.
    let status = match given.status {
        100..=199 | 300..=399 => NOT_FOUND,
        0 => FINE,
        status => status,
    };
    let kind = given.kind.split(';').next().unwrap_or("").trim();
    let kind = if kind.is_empty() { "text/html" } else { kind };
    let mut out = format!("{status}\n{}\n{}\n", plain(kind), plain(&given.encoding)).into_bytes();
    for (name, value) in &given.headers {
        if !LINE_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
            out.extend_from_slice(format!("{}: {}\n", plain(name), plain(value)).as_bytes());
        }
    }
    out.push(b'\n');
    out.extend_from_slice(&given.bytes);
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
