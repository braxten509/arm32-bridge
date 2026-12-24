//! The RFC 3986 rules `NSURLComponents` follows.
//!
//! Which characters each part allows, percent encoding, splitting a string into parts, and joining
//! the parts again.
//!
//! Used by `super::{url_components, url_text, urls}`. Uses `crate::apple::core_data::scanner` for the same allowed
//! sets `NSCharacterSet` answers with. No Objective-C objects here.
//!
//! Main parts, in order: the `Part` and `Link` types, checking and encoding, `split`, and
//! `Link::joined` with each part's place in the result.

use crate::apple::core_data::scanner::{Builtin, Set};

const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";
const ESCAPE_BYTES: usize = 3;

/// A component of a URL, or the text of one query item's name or value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Scheme,
    User,
    Password,
    Host,
    Port,
    Path,
    Query,
    QueryItem,
    Fragment,
}

/// The percent-encoded parts of a URL; only the path always exists.
#[derive(Clone, Default, PartialEq)]
pub struct Link {
    pub scheme: Option<String>,
    pub user: Option<String>,
    pub password: Option<String>,
    pub host: Option<String>,
    pub port: Option<i64>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

/// Where each present part lies in the joined string: `(part, location, length)`.
pub type Spans = Vec<(Part, usize, usize)>;

fn allows(part: Part, character: char) -> bool {
    if !character.is_ascii() {
        return false;
    }
    let inside = |builtin: Builtin| Set::Builtin(builtin).contains(character as u32);
    match part {
        Part::Scheme => character.is_ascii_alphanumeric() || "+-.".contains(character),
        Part::User => inside(Builtin::UrlUser),
        Part::Password => inside(Builtin::UrlPassword),
        // Colons and brackets belong only to a bracketed address, checked by the caller.
        Part::Host => inside(Builtin::UrlHost) && !":[]".contains(character),
        Part::Port => character.is_ascii_digit(),
        Part::Path => inside(Builtin::UrlPath),
        Part::Query => inside(Builtin::UrlQuery),
        Part::QueryItem => inside(Builtin::UrlQuery) && !"&=".contains(character),
        Part::Fragment => inside(Builtin::UrlFragment),
    }
}

fn is_bracketed(text: &str) -> bool {
    text.len() >= 2 && text.starts_with('[') && text.ends_with(']')
}

/// Whether `text` is a correctly percent-encoded `part`.
pub fn valid(part: Part, text: &str) -> bool {
    if part == Part::Scheme {
        return text.starts_with(|first: char| first.is_ascii_alphabetic())
            && text.chars().all(|character| allows(part, character));
    }
    if part == Part::Host && is_bracketed(text) {
        let inner = &text[1..text.len() - 1];
        return inner
            .chars()
            .all(|character| character == ':' || character == '%' || allows(part, character));
    }
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            if !bytes
                .get(at + 1..at + ESCAPE_BYTES)
                .is_some_and(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            {
                return false;
            }
            at += ESCAPE_BYTES;
        } else if allows(part, bytes[at] as char) {
            at += 1;
        } else {
            return false;
        }
    }
    true
}

/// Percent-encodes the UTF-8 bytes of every character `part` does not allow.
pub fn encode(part: Part, text: &str) -> String {
    let address = part == Part::Host && is_bracketed(text);
    let mut encoded = String::with_capacity(text.len());
    for &byte in text.as_bytes() {
        if allows(part, byte as char) || (address && b":[]".contains(&byte)) {
            encoded.push(byte as char);
        } else {
            encoded.push('%');
            encoded.push(HEX_DIGITS[(byte >> 4) as usize] as char);
            encoded.push(HEX_DIGITS[(byte & 0xF) as usize] as char);
        }
    }
    encoded
}

/// Undoes percent encoding; `None` when the bytes are not UTF-8.
pub fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let escaped = bytes
            .get(at + 1..at + ESCAPE_BYTES)
            .filter(|hex| bytes[at] == b'%' && hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                at += ESCAPE_BYTES;
            }
            None => {
                decoded.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8(decoded).ok()
}

/// Splits a URL string; `None` when any part breaks the rules, as `initWithString:` answers nil.
pub fn split(text: &str) -> Option<Link> {
    let mut link = Link::default();
    let (mut rest, fragment) = match text.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (text, None),
    };
    link.fragment = fragment.map(str::to_string);
    if let Some((before, query)) = rest.split_once('?') {
        rest = before;
        link.query = Some(query.to_string());
    }
    // A colon before any slash ends the scheme.
    let first_segment = rest.split('/').next().unwrap_or("");
    if let Some(colon) = first_segment.find(':') {
        let scheme = &rest[..colon];
        if !valid(Part::Scheme, scheme) {
            return None;
        }
        link.scheme = Some(scheme.to_string());
        rest = &rest[colon + 1..];
    }
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find('/').unwrap_or(after.len());
        let (authority, path) = after.split_at(end);
        rest = path;
        let host_and_port = match authority.rsplit_once('@') {
            Some((account, host_and_port)) => {
                match account.split_once(':') {
                    Some((user, password)) => {
                        link.user = Some(user.to_string());
                        link.password = Some(password.to_string());
                    }
                    None => link.user = Some(account.to_string()),
                }
                host_and_port
            }
            None => authority,
        };
        let colon = host_and_port
            .rfind(':')
            .filter(|&colon| host_and_port.rfind(']').is_none_or(|bracket| colon > bracket));
        let host = match colon {
            Some(colon) => {
                let port = &host_and_port[colon + 1..];
                if !port.is_empty() {
                    if !valid(Part::Port, port) {
                        return None;
                    }
                    link.port = Some(port.parse().ok()?);
                }
                &host_and_port[..colon]
            }
            None => host_and_port,
        };
        link.host = Some(host.to_string());
    }
    link.path = rest.to_string();
    let checks = [
        (Part::User, &link.user),
        (Part::Password, &link.password),
        (Part::Host, &link.host),
        (Part::Query, &link.query),
        (Part::Fragment, &link.fragment),
    ];
    let parts_valid = checks
        .into_iter()
        .all(|(part, value)| value.as_deref().is_none_or(|value| valid(part, value)));
    // These two may stand in a path, though Apple encodes them in a path set by hand.
    let path = link.path.replace([':', ';'], "");
    (parts_valid && valid(Part::Path, &path)).then_some(link)
}

impl Link {
    /// The whole string and where its parts are; `None` when the parts cannot make a URL.
    pub fn joined(&self) -> Option<(String, Spans)> {
        let mut text = String::new();
        let mut spans = Spans::new();
        let mut add = |text: &mut String, part: Part, value: &str| {
            spans.push((part, text.len(), value.len()));
            text.push_str(value);
        };
        if let Some(scheme) = &self.scheme {
            add(&mut text, Part::Scheme, scheme);
            text.push(':');
        }
        let has_authority =
            self.user.is_some() || self.password.is_some() || self.host.is_some() || self.port.is_some();
        if has_authority {
            if !self.path.is_empty() && !self.path.starts_with('/') {
                return None;
            }
            text.push_str("//");
            if let Some(user) = &self.user {
                add(&mut text, Part::User, user);
            }
            if let Some(password) = &self.password {
                text.push(':');
                add(&mut text, Part::Password, password);
            }
            if self.user.is_some() || self.password.is_some() {
                text.push('@');
            }
            add(&mut text, Part::Host, self.host.as_deref().unwrap_or(""));
            if let Some(port) = self.port {
                text.push(':');
                add(&mut text, Part::Port, &port.to_string());
            }
        } else if self.path.starts_with("//") {
            return None;
        }
        // Without a scheme, a colon in the first segment would read back as one.
        let first_end = self.path.find('/').unwrap_or(self.path.len());
        if self.scheme.is_none() && !has_authority && self.path[..first_end].contains(':') {
            let escaped = self.path[..first_end].replace(':', "%3A") + &self.path[first_end..];
            add(&mut text, Part::Path, &escaped);
        } else {
            add(&mut text, Part::Path, &self.path);
        }
        if let Some(query) = &self.query {
            text.push('?');
            add(&mut text, Part::Query, query);
        }
        if let Some(fragment) = &self.fragment {
            text.push('#');
            add(&mut text, Part::Fragment, fragment);
        }
        Some((text, spans))
    }
}
