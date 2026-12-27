//! Taking a link's text apart and changing one piece of it, the way `NSURL` does.
//!
//! Used by `super::urls` for every question about a link, and by `super::url_components` to accept
//! what `NSURL` accepts. Uses `super::url_grammar` for the characters each piece allows. No
//! Objective-C objects here.
//!
//! Main parts, in order: `Pieces` with its questions and changes, `cleaned` (percent codes for
//! characters a link may not hold), `resolved` (a link relative to another), and `file_text`.

use super::url_grammar::{encode, valid, Part};
use super::url_host_names::encoded_host;

/// A link's pieces as written: scheme, authority, path, query, fragment (RFC 3986 appendix B).
#[derive(Clone, Copy)]
pub(super) struct Pieces<'a> {
    pub(super) scheme: Option<&'a str>,
    pub(super) authority: Option<&'a str>,
    pub(super) path: &'a str,
    pub(super) query: Option<&'a str>,
    pub(super) fragment: Option<&'a str>,
}

/// The pieces of an authority: `user:password@host:port`.
#[derive(Default)]
pub(super) struct Account<'a> {
    pub(super) user: Option<&'a str>,
    pub(super) password: Option<&'a str>,
    pub(super) host: Option<&'a str>,
    pub(super) port: Option<&'a str>,
}

impl<'a> Pieces<'a> {
    pub(super) fn of(text: &'a str) -> Pieces<'a> {
        let (rest, fragment) = match text.split_once('#') {
            Some((rest, fragment)) => (rest, Some(fragment)),
            None => (text, None),
        };
        let (rest, query) = match rest.split_once('?') {
            Some((rest, query)) => (rest, Some(query)),
            None => (rest, None),
        };
        let (scheme, rest) = match rest.split_once(':') {
            Some((scheme, after)) if valid(Part::Scheme, scheme) => (Some(scheme), after),
            _ => (None, rest),
        };
        let (authority, path) = match rest.strip_prefix("//") {
            Some(after) => {
                let (authority, path) = after.split_at(after.find('/').unwrap_or(after.len()));
                (Some(authority), path)
            }
            None => (None, rest),
        };
        Pieces {
            scheme,
            authority,
            path,
            query,
            fragment,
        }
    }

    pub(super) fn joined(&self) -> String {
        let mut text = String::new();
        if let Some(scheme) = self.scheme {
            text += scheme;
            text.push(':');
        }
        if let Some(authority) = self.authority {
            text += "//";
            text += authority;
        }
        text += self.path;
        if let Some(query) = self.query {
            text.push('?');
            text += query;
        }
        if let Some(fragment) = self.fragment {
            text.push('#');
            text += fragment;
        }
        text
    }

    /// The same link with another path.
    fn with_path(&self, path: &str) -> String {
        Pieces { path, ..*self }.joined()
    }

    /// Whether the link has a path at all: `mailto:me@x.com`, `http://` and nothing do not.
    pub(super) fn has_path(&self) -> bool {
        match self.authority {
            Some(authority) => !authority.is_empty() || !self.path.is_empty(),
            None if self.scheme.is_some() => self.path.starts_with('/'),
            None => !self.path.is_empty(),
        }
    }

    pub(super) fn account(&self) -> Account<'a> {
        let Some(authority) = self.authority else {
            return Account::default();
        };
        let (user, password, place) = match authority.rsplit_once('@') {
            Some((account, place)) => match account.split_once(':') {
                Some((user, password)) => (Some(user), Some(password), place),
                None => (Some(account), None, place),
            },
            None => (None, None, authority),
        };
        let (host, port) = match place.strip_prefix('[').and_then(|inner| inner.split_once(']')) {
            Some((address, after)) => (address, after.strip_prefix(':')),
            None => match place.rsplit_once(':') {
                Some((host, port)) => (host, Some(port)),
                None => (place, None),
            },
        };
        Account {
            user,
            password,
            host: (!host.is_empty()).then_some(host),
            port,
        }
    }

    /// With one more step on the path; `component` is not yet percent-encoded.
    pub(super) fn appending(&self, component: &str) -> String {
        let step = encoded_path(component.trim_start_matches('/'));
        let between = if self.path.ends_with('/') { "" } else { "/" };
        self.with_path(&format!("{}{between}{step}", self.path))
    }

    /// Without the path's last step. Like Apple's, a path without one goes up through `..`.
    pub(super) fn deleting_last(&self) -> String {
        let trimmed = self.path.strip_suffix('/').unwrap_or(self.path);
        if trimmed == "." {
            return self.with_path("../");
        }
        let last = trimmed.rsplit('/').next().unwrap_or("");
        if last.is_empty() || last == ".." {
            let between = if self.path.is_empty() || self.path.ends_with('/') {
                ""
            } else {
                "/"
            };
            return self.with_path(&format!("{}{between}../", self.path));
        }
        match &trimmed[..trimmed.len() - last.len()] {
            "" => self.with_path("./"),
            parent => self.with_path(parent),
        }
    }

    /// With `.extension` after the last step; a folder keeps its closing "/".
    pub(super) fn appending_extension(&self, extension: &str) -> String {
        let extension = encode(Part::Path, extension);
        match self.path.strip_suffix('/') {
            Some(trimmed) if !trimmed.is_empty() => self.with_path(&format!("{trimmed}.{extension}/")),
            _ => self.with_path(&format!("{}.{extension}", self.path)),
        }
    }

    pub(super) fn deleting_extension(&self) -> String {
        let (trimmed, folder) = match self.path.strip_suffix('/') {
            Some(trimmed) => (trimmed, "/"),
            None => (self.path, ""),
        };
        let start = trimmed.rfind('/').map_or(0, |slash| slash + 1);
        match trimmed[start..].rfind('.') {
            // A name that starts with its only dot has no extension.
            Some(dot) if dot > 0 && start + dot + 1 < trimmed.len() => {
                self.with_path(&format!("{}{folder}", &trimmed[..start + dot]))
            }
            _ => self.joined(),
        }
    }

    pub(super) fn standardized(&self) -> String {
        self.with_path(&without_dots(self.path))
    }
}

/// The text with percent codes for characters a link may not hold.
///
/// `None` for an impossible host or port, and for a colon in the first step that ends no scheme.
pub(super) fn cleaned(text: &str) -> Option<String> {
    let pieces = Pieces::of(text);
    let first_step = pieces.path.split('/').next().unwrap_or("");
    if pieces.scheme.is_none() && pieces.authority.is_none() && first_step.contains(':') {
        return None;
    }
    let authority = match pieces.authority {
        Some(authority) => Some(cleaned_authority(authority)?),
        None => None,
    };
    let path = cleaned_piece(pieces.path, Part::Path, ":;");
    let query = pieces.query.map(|query| cleaned_piece(query, Part::Query, ""));
    let fragment = pieces
        .fragment
        .map(|fragment| cleaned_piece(fragment, Part::Fragment, ""));
    let cleaned = Pieces {
        scheme: pieces.scheme,
        authority: authority.as_deref(),
        path: &path,
        query: query.as_deref(),
        fragment: fragment.as_deref(),
    };
    Some(cleaned.joined())
}

fn cleaned_authority(authority: &str) -> Option<String> {
    let (account, place) = match authority.rsplit_once('@') {
        Some((account, place)) => (Some(cleaned_piece(account, Part::Password, ":")), place),
        None => (None, authority),
    };
    let wrong = |character: char| {
        character.is_ascii() && !character.is_ascii_alphanumeric() && !"-._~!$&'()*+,;=:%[]".contains(character)
    };
    let port = place.rsplit(']').next().and_then(|after| after.split_once(':'));
    let is_port = |port: &str| port.bytes().all(|digit| digit.is_ascii_digit());
    if place.chars().any(wrong) || port.is_some_and(|(_, port)| !is_port(port)) {
        return None;
    }
    let place = cleaned_piece(&encoded_host(place)?, Part::Host, ":[]");
    Some(match account {
        Some(account) => format!("{account}@{place}"),
        None => place,
    })
}

/// Encodes what neither `part` nor `also` allows.
///
/// Like Apple, a piece that needs any change is taken as plain text, so its "%" is encoded too.
fn cleaned_piece(text: &str, part: Part, also: &str) -> String {
    if text
        .split(|character| also.contains(character))
        .all(|run| valid(part, run))
    {
        return text.to_string();
    }
    let mut cleaned = String::with_capacity(text.len());
    for character in text.chars() {
        if also.contains(character) {
            cleaned.push(character);
        } else {
            cleaned += &encode(part, character.encode_utf8(&mut [0; 4]));
        }
    }
    cleaned
}

fn without_dots(path: &str) -> String {
    let mut output: Vec<&str> = Vec::new();
    let segments: Vec<&str> = path.split('/').collect();
    for (index, segment) in segments.iter().enumerate() {
        let last = index + 1 == segments.len();
        match *segment {
            "." => {
                if last {
                    output.push("");
                }
            }
            ".." => {
                if output.len() > 1 || output.first().is_some_and(|first| !first.is_empty()) {
                    output.pop();
                }
                if last {
                    output.push("");
                }
            }
            _ => output.push(segment),
        }
    }
    let joined = output.join("/");
    if path.starts_with('/') && !joined.starts_with('/') {
        format!("/{joined}")
    } else {
        joined
    }
}

/// Resolves `reference` against `base` (RFC 3986 section 5.2.2).
pub(super) fn resolved(base: &str, reference: &str) -> String {
    if reference.is_empty() {
        return base.to_string();
    }
    let (base, link) = (Pieces::of(base), Pieces::of(reference));
    let path;
    let whole = if link.scheme.is_some() {
        path = without_dots(link.path);
        Pieces { path: &path, ..link }
    } else if link.authority.is_some() {
        path = without_dots(link.path);
        Pieces {
            scheme: base.scheme,
            path: &path,
            ..link
        }
    } else if link.path.is_empty() {
        Pieces {
            query: link.query.or(base.query),
            fragment: link.fragment,
            ..base
        }
    } else {
        let merged = if link.path.starts_with('/') {
            link.path.to_string()
        } else if base.authority.is_some() && base.path.is_empty() {
            format!("/{}", link.path)
        } else {
            let folder = base.path.rfind('/').map_or(0, |slash| slash + 1);
            format!("{}{}", &base.path[..folder], link.path)
        };
        path = without_dots(&merged);
        Pieces {
            path: &path,
            query: link.query,
            fragment: link.fragment,
            ..base
        }
    };
    whole.joined()
}

/// The link to a file. Letters keep the exact bytes of the file's name on disk.
pub(super) fn file_text(path: &str) -> String {
    format!("file://{}", encoded_path(path))
}

/// A path from plain text: colons stay as they are and semicolons do not.
fn encoded_path(path: &str) -> String {
    let pieces: Vec<String> = path.split(':').map(|piece| encode(Part::Path, piece)).collect();
    pieces.join(":").replace(';', "%3B")
}
