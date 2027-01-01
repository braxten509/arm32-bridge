//! Scoped local `file://` reads and bounded HTTP `Range` file streaming for web views.
//!
//! Used by `super::requests` for `file://` subresources and by `services::web_kit::loading` for
//! `loadFileURL:allowingReadAccessToURL:` main-frame checks. Uses `core_data::foundation::bundle`,
//! `services::file_kinds`, and `super::streams`.
//!
//! Main parts, in order: sandbox and `allowingReadAccessToURL:` path checks, `Range` header parsing,
//! and bounded file-stream opening (`serve_file`).

use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::PathBuf;

use super::requests::{header_value, Given, Reply};
use super::streams;
use crate::apple::core_data::foundation::bundle;
use crate::apple::core_data::string;
use crate::apple::services::file_kinds;
use crate::apple_objects::runtime::{self, Id};
use crate::loader;

const FINE: u16 = 200;
const PARTIAL_CONTENT: u16 = 206;
const RANGE_NOT_SATISFIABLE: u16 = 416;
const UNKNOWN_KIND: &str = "application/octet-stream";

/// The bytes of the file an `NSURL` names, if it lies in the app or among its own files.
pub fn file_bytes(url: Id) -> Option<Vec<u8>> {
    file_bytes_within(url, None)
}

/// The bytes of the file `url` names, checked against the app sandbox and an optional scope.
///
/// When `access_root` is given, both paths are canonicalized (resolving symlinks): a directory scope
/// allows files inside it, and a file scope allows only that exact file.
pub fn file_bytes_within(url: Id, access_root: Option<&str>) -> Option<Vec<u8>> {
    let path = string::get(runtime::send(url, "path", &[]));
    let canonical = allowed_path_within(&path, access_root)?;
    std::fs::read(canonical).ok()
}

/// Checks whether `path` (after resolving links) lies inside both the app sandbox and `access_root`.
pub fn path_is_allowed_within(path: &str, access_root: Option<&str>) -> bool {
    allowed_path_within(path, access_root).is_some()
}

fn allowed_path_within(path: &str, access_root: Option<&str>) -> Option<PathBuf> {
    let canonical = bundle::lies_in(path, &[loader::load::try_app_folder(), Some(bundle::home())])?;
    if let Some(root) = access_root {
        let canonical_root = std::fs::canonicalize(root).ok()?;
        let allowed = if canonical_root.is_dir() {
            canonical.starts_with(&canonical_root)
        } else {
            canonical == canonical_root
        };
        if !allowed {
            return None;
        }
    }
    Some(canonical)
}

enum ByteRange {
    Full,
    Partial(u64, u64),
    Unsatisfiable,
}

fn parse_byte_range(header: &str, total_size: u64) -> ByteRange {
    let trimmed = header.trim();
    let Some(spec) = trimmed.strip_prefix("bytes=").or_else(|| {
        trimmed
            .get(..6)
            .filter(|prefix| prefix.eq_ignore_ascii_case("bytes="))
            .map(|_| &trimmed[6..])
    }) else {
        return ByteRange::Full;
    };
    if spec.contains(',') {
        return ByteRange::Full;
    }
    let Some((start_text, end_text)) = spec.split_once('-') else {
        return ByteRange::Full;
    };
    let start_text = start_text.trim();
    let end_text = end_text.trim();
    if start_text.is_empty() {
        let Ok(suffix) = end_text.parse::<u64>() else {
            return ByteRange::Full;
        };
        if suffix == 0 || total_size == 0 {
            return ByteRange::Unsatisfiable;
        }
        let start = total_size.saturating_sub(suffix);
        return ByteRange::Partial(start, total_size - 1);
    }
    let Ok(start) = start_text.parse::<u64>() else {
        return ByteRange::Full;
    };
    if start >= total_size {
        return ByteRange::Unsatisfiable;
    }
    if end_text.is_empty() {
        return ByteRange::Partial(start, total_size - 1);
    }
    let Ok(requested_end) = end_text.parse::<u64>() else {
        return ByteRange::Full;
    };
    if requested_end < start {
        return ByteRange::Unsatisfiable;
    }
    ByteRange::Partial(start, requested_end.min(total_size - 1))
}

/// Serves a `file://` request as a bounded disk stream with full `206` / `416` `Range` support.
pub(super) fn serve_file(
    token: u64,
    address: &str,
    method: &str,
    headers: &[(String, String)],
    access_root: Option<&str>,
) -> Reply {
    let url = runtime::send(
        runtime::class_named("NSURL"),
        "URLWithString:",
        &[string::hand_out(address)],
    );
    let path = string::get(runtime::send(url, "path", &[]));
    let Some(canonical) = allowed_path_within(&path, access_root) else {
        return Reply::Refused;
    };
    let Ok(mut opened) = File::open(&canonical) else {
        return Reply::Refused;
    };
    let Ok(metadata) = opened.metadata() else {
        return Reply::Refused;
    };
    if !metadata.is_file() {
        return Reply::Refused;
    }
    let total_size = metadata.len();
    let ending = address.split(['?', '#']).next().unwrap_or("");
    let ending = ending.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let kind = file_kinds::mime_name_of_ending(&ending)
        .unwrap_or(UNKNOWN_KIND)
        .to_string();

    let range = header_value(headers, "Range")
        .map(|value| parse_byte_range(&value, total_size))
        .unwrap_or(ByteRange::Full);
    let (status, start, length, response_headers) = match range {
        ByteRange::Unsatisfiable => {
            return Reply::Given(Given {
                is_own: false,
                status: RANGE_NOT_SATISFIABLE,
                kind: "text/plain".to_string(),
                encoding: String::new(),
                headers: vec![
                    ("Accept-Ranges".to_string(), "bytes".to_string()),
                    ("Content-Range".to_string(), format!("bytes */{total_size}")),
                ],
                bytes: Vec::new(),
            });
        }
        ByteRange::Partial(start, end) => {
            let length = end - start + 1;
            (
                PARTIAL_CONTENT,
                start,
                length,
                vec![
                    ("Accept-Ranges".to_string(), "bytes".to_string()),
                    ("Content-Range".to_string(), format!("bytes {start}-{end}/{total_size}")),
                    ("Content-Length".to_string(), length.to_string()),
                ],
            )
        }
        ByteRange::Full => (
            FINE,
            0,
            total_size,
            vec![
                ("Accept-Ranges".to_string(), "bytes".to_string()),
                ("Content-Length".to_string(), total_size.to_string()),
            ],
        ),
    };

    if method.eq_ignore_ascii_case("HEAD") || length == 0 {
        return Reply::Given(Given {
            is_own: false,
            status,
            kind,
            encoding: String::new(),
            headers: response_headers,
            bytes: Vec::new(),
        });
    }
    if start > 0 && opened.seek(SeekFrom::Start(start)).is_err() {
        return Reply::Failed;
    }
    let Some(stream_id) = streams::open_file_stream(token, opened, length) else {
        return Reply::Failed;
    };
    Reply::Stream(
        stream_id,
        streams::StreamHead {
            status,
            kind,
            encoding: String::new(),
            headers: response_headers,
        },
    )
}
