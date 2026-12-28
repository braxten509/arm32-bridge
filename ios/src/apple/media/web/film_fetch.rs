//! Fetches one piece of a film, never taking in more than the caller allows.
//!
//! Films come from servers the game doesn't control, so the limit holds while the bytes arrive and
//! while they are unpacked, and a secure address is never followed to a plain one. Ordinary web
//! requests keep going through `super::transport`, without these limits.
//!
//! Used by `crate::apple::media::media::streaming::http_source`; `super::session_transfer` asks
//! `limit()` while bytes arrive. Uses `super::conversation`, `super::session_transfer` and
//! `gamebridge_offline`.
//!
//! Main parts, in order: `limit`, `fetch_film`, the recorded answer, the live one, and the copy that
//! stops at the limit.

use std::cell::Cell;
use std::io::{self, Read, Write};

use gamebridge_offline::http::{effective_port, split_url};
use gamebridge_offline::{answer_global, global_mode, record_global_exchange, OfflineMode, Request, Response};

use super::conversation::{converse, Jar};
use super::session_transfer::{self, Download, Failure, Limits};
use crate::apple::services::connectivity;

/// How long one piece may take: waiting for the next bytes, and all of it.
const IDLE_SECONDS: u64 = 20;
const WHOLE_SECONDS: u64 = 3600;

thread_local! {
    static LIMIT: Cell<Option<u64>> = const { Cell::new(None) };
}

/// The most bytes this thread's live request may take, while it is a film's.
pub(super) fn limit() -> Option<u64> {
    LIMIT.with(Cell::get)
}

/// Asks for `url_text` and writes its unpacked body, at most `most` bytes, to `into`.
///
/// The answer comes back without a body. The error is Apple's `NSURLErrorDomain` number.
pub(crate) fn fetch_film(
    method: &str,
    url_text: &str,
    headers: &[(String, String)],
    most: u64,
    into: &mut dyn Write,
) -> Result<Response, isize> {
    if global_mode() == OfflineMode::Off {
        return Err(Failure::Offline.code());
    }
    let Some((scheme, host, port, uri)) = split_url(url_text) else {
        return Err(-1000);
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return Err(-1002);
    }
    let request = Request {
        scheme: scheme.clone(),
        host,
        port: effective_port(&scheme, port),
        method: method.to_ascii_uppercase(),
        uri,
        headers: headers.to_vec(),
        body: Vec::new(),
    };
    let secure = scheme.eq_ignore_ascii_case("https");
    let answer = match global_mode() {
        OfflineMode::Record | OfflineMode::Online => live(&request, secure, most, into),
        _ => recorded(&request, secure, most, into),
    };
    answer.map_err(|failure| failure.told().code())
}

fn recorded(request: &Request, secure: bool, most: u64, into: &mut dyn Write) -> Result<Response, Failure> {
    let unreachable = if connectivity::current() == connectivity::Path::Unavailable {
        Failure::Offline
    } else {
        Failure::Connect
    };
    let mut answer = answer_global(request).ok_or(unreachable)?;
    let ended_plain = answer
        .url
        .as_deref()
        .is_some_and(|url| url.get(..5).is_some_and(|start| start.eq_ignore_ascii_case("http:")));
    if secure && ended_plain {
        return Err(Failure::InsecureRedirect);
    }
    let (reader, _) = gamebridge_offline::response_reader::response_reader(&answer).map_err(|_| Failure::Connect)?;
    copy_at_most(reader, most, into)?;
    strip_body(&mut answer);
    Ok(answer)
}

fn live(request: &Request, secure: bool, most: u64, into: &mut dyn Write) -> Result<Response, Failure> {
    let limits = Limits {
        idle: std::time::Duration::from_secs(IDLE_SECONDS),
        resource: std::time::Duration::from_secs(WHOLE_SECONDS),
    };
    let (download, file) = Download::new()?;
    drop(file);
    LIMIT.with(|limit| limit.set(Some(most)));
    let answer = converse(request, Jar::shared(), |asked| {
        if secure && !asked.scheme.eq_ignore_ascii_case("https") {
            return Err(Failure::InsecureRedirect);
        }
        session_transfer::live(asked, limits, Some(download.path()), 0).map_err(|failure| match failure {
            // Android only says that the progress callback refused more bytes.
            Failure::Connect if std::fs::metadata(download.path()).is_ok_and(|file| file.len() > most) => {
                Failure::TooLarge
            }
            other => other,
        })
    });
    LIMIT.with(|limit| limit.set(None));
    let mut answer = answer?;
    let body = std::fs::File::open(download.path()).map_err(|_| Failure::WriteFile)?;
    copy_at_most(body, most, into)?;
    answer.body = Vec::new();
    answer.blob_path = Some(download.path().to_path_buf());
    let _ = record_global_exchange(request, &answer);
    strip_body(&mut answer);
    Ok(answer)
}

/// Leaves only what the server said about the body, which is unpacked by now.
fn strip_body(answer: &mut Response) {
    answer.body = Vec::new();
    answer.blob_path = None;
    answer
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("Content-Encoding"));
}

fn copy_at_most(reader: impl Read, most: u64, into: &mut dyn Write) -> Result<(), Failure> {
    let copied = io::copy(&mut reader.take(most.saturating_add(1)), into).map_err(|_| Failure::WriteFile)?;
    if copied > most {
        return Err(Failure::TooLarge);
    }
    Ok(())
}
