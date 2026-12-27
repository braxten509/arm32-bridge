//! Loads addresses that need no server: files on this phone, and `data:` addresses that hold their own content.
//!
//! Used by `super::url_protocol`, `super::connection`, and `super::transport`.
//! Uses `crate::apple::services::{extras, file_kinds}` and `crate::apple::core_data`.
//!
//! Main parts, in order: what was read, reading a file, reading a `data:` address, and the answer as Apple's objects.

use super::escape::plain_bytes;
use super::transport::extract_url_string;
use crate::apple::core_data::{plist, string};
use crate::apple::services::{extras, file_kinds};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};
use std::path::Path;

const NOT_FOUND: isize = -1100;
const FOLDER_FOUND: isize = -1101;
const NOT_ALLOWED: isize = -1102;
const BAD_ADDRESS: isize = -1000;
/// What an unnamed `data:` address and a file of an unknown kind hold.
const PLAIN_TEXT: &str = "text/plain";
const UNKNOWN_KIND: &str = "application/octet-stream";

/// The content of an address, with its kind and the way its text is written.
pub(super) struct Content {
    pub(super) bytes: Vec<u8>,
    kind: String,
    text_encoding: Option<String>,
}

/// Whether `address` is one that this file can load.
pub(super) fn is_local(address: &str) -> bool {
    let scheme = address.split(':').next().unwrap_or_default();
    ["file", "data"].iter().any(|known| scheme.eq_ignore_ascii_case(known))
}

fn read_file(path: &str) -> Result<Content, isize> {
    let path = Path::new(path);
    if path.is_dir() {
        return Err(FOLDER_FOUND);
    }
    let bytes = std::fs::read(path).map_err(|error| match error.kind() {
        std::io::ErrorKind::PermissionDenied => NOT_ALLOWED,
        _ => NOT_FOUND,
    })?;
    let ending = path.extension().map(|ending| ending.to_string_lossy().into_owned());
    let kind = ending.and_then(|ending| file_kinds::mime_name_of_ending(&ending));
    Ok(Content {
        bytes,
        kind: kind.unwrap_or(UNKNOWN_KIND).to_string(),
        text_encoding: None,
    })
}

/// Reads `data:kind;charset=name;base64,content`, where everything before the comma may be missing.
pub(super) fn read_data(address: &str) -> Result<Content, isize> {
    let (_, rest) = address.split_once(':').ok_or(BAD_ADDRESS)?;
    let (head, content) = rest.split_once(',').ok_or(BAD_ADDRESS)?;
    let content = content.split('#').next().unwrap_or_default();
    let mut parts = head.split(';');
    let kind = parts.next().unwrap_or_default();
    let (mut packed, mut text_encoding) = (false, None);
    for part in parts {
        match part.split_once('=') {
            Some((name, value)) if name.eq_ignore_ascii_case("charset") => text_encoding = Some(value.to_string()),
            None if part.eq_ignore_ascii_case("base64") => packed = true,
            _ => {}
        }
    }
    let bytes = plain_bytes(content).ok_or(BAD_ADDRESS)?;
    if kind.is_empty() && text_encoding.is_none() {
        text_encoding = Some("US-ASCII".to_string());
    }
    Ok(Content {
        bytes: if packed {
            plist::base64_decode(&String::from_utf8_lossy(&bytes))
        } else {
            bytes
        },
        kind: if kind.is_empty() { PLAIN_TEXT } else { kind }.to_string(),
        text_encoding,
    })
}

/// The response and content for a request, or its error; nothing when a server is needed.
pub(super) fn answer(request: Id) -> Option<(Id, Vec<u8>, Id)> {
    if request == 0 {
        return None;
    }
    let url = runtime::send(request, "URL", &[]);
    let address = extract_url_string(url).filter(|address| is_local(address))?;
    let content = if address.as_bytes()[0].eq_ignore_ascii_case(&b'd') {
        read_data(&address)
    } else {
        read_file(&string::get(runtime::send(url, "path", &[])))
    };
    Some(match content {
        // Both go straight to whoever asked, who holds them if it delivers them later.
        Ok(content) => (counted::autorelease(response(url, &content)), content.bytes, 0),
        Err(code) => (0, Vec::new(), counted::autorelease(failure(code))),
    })
}

fn response(url: Id, content: &Content) -> Id {
    let encoding = content.text_encoding.as_deref().map_or(0, string::hand_out);
    let object = runtime::alloc_instance(runtime::class_named("NSURLResponse"));
    runtime::send(
        object,
        "initWithURL:MIMEType:expectedContentLength:textEncodingName:",
        &[url, string::hand_out(&content.kind), content.bytes.len(), encoding],
    )
}

fn failure(code: isize) -> Id {
    let description = match code {
        NOT_FOUND => "The requested URL was not found on this server.",
        FOLDER_FOUND => "file is directory",
        NOT_ALLOWED => "You do not have permission to access the requested resource.",
        _ => "bad URL",
    };
    extras::error("NSURLErrorDomain", code, description)
}
