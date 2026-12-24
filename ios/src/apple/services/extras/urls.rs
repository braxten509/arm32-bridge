//! Foundation `NSURL` stand-in with RFC 3986 relative link resolution.
//!
//! Used by `super::register` to expose `NSURL` constructors, component accessors, file-URL
//! path helpers, and relative URL resolution to iPhone games and frameworks.
//!
//! Uses `crate::apple::shared::{object, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::fw::{collections, string}`.
//!
//! File links work the way Apple's do: a folder's link ends in "/" (so a name resolved
//! against it lands inside the folder, as with a bundle's `resourceURL`), and `path` leaves
//! that "/" off.
//!
//! Main parts, in order: payload constants, RFC 3986 `Parts` struct, `register`,
//! internal URL parsing/resolution helpers, `file_url` and `disk_path`, and Objective-C
//! `NSURL` methods.

use std::path::Path;

use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, lock, Class, Id, Sel};

const PAYLOAD_OFFSET: usize = 8;

/// A link's parts: scheme, authority, path, query, fragment (RFC 3986 appendix B).
struct Parts<'a> {
    scheme: Option<&'a str>,
    authority: Option<&'a str>,
    path: &'a str,
    query: Option<&'a str>,
    fragment: Option<&'a str>,
}

/// Registers the `NSURL` class and its methods.
pub(super) fn register() {
    let url_class = define_class("NSURL", "NSObject", 16);
    class_methods(
        url_class,
        &[
            ("fileURLWithPath:", url_file as usize),
            ("fileURLWithPath:isDirectory:", url_file_directory as usize),
            ("fileURLWithPathComponents:", url_file_with_components as usize),
            ("URLWithString:", url_with_string as usize),
            ("URLWithString:relativeToURL:", url_with_string_relative as usize),
            (
                "URLWithString:encodingInvalidCharacters:",
                url_with_string_encoding as usize,
            ),
        ],
    );
    methods(
        url_class,
        &[
            ("initWithString:", url_init_with_string as usize),
            ("initWithString:relativeToURL:", url_init_with_string_relative as usize),
            ("initWithScheme:host:path:", url_init_scheme_host_path as usize),
            ("initFileURLWithPath:", url_init_file as usize),
            ("initFileURLWithPath:isDirectory:", url_init_file_directory as usize),
            ("absoluteString", url_absolute_string as usize),
            ("description", url_absolute_string as usize),
            ("path", url_path as usize),
            ("scheme", url_scheme as usize),
            ("host", url_host as usize),
            ("isFileURL", url_is_file as usize),
            ("isFileReferenceURL", stubs::return_false as usize),
            ("filePathURL", url_file_path_url as usize),
            ("fileReferenceURL", url_file_reference_url as usize),
            ("query", url_query as usize),
            ("fragment", url_fragment as usize),
            ("parameterString", url_parameter_string as usize),
            ("port", url_port as usize),
            ("resourceSpecifier", url_resource_specifier as usize),
            ("relativeString", url_absolute_string as usize),
            ("relativePath", url_path as usize),
            ("standardizedURL", url_standardized as usize),
            ("absoluteURL", url_self as usize),
            ("baseURL", stubs::return_nil as usize),
            ("user", stubs::return_nil as usize),
            ("password", stubs::return_nil as usize),
            ("URLByDeletingLastPathComponent", url_deleting_last as usize),
            ("pathExtension", url_path_extension as usize),
            ("pathComponents", url_path_components as usize),
            ("lastPathComponent", url_last_component as usize),
            ("URLByAppendingPathComponent:", url_appending_component as usize),
            (
                "URLByAppendingPathComponent:isDirectory:",
                url_appending_component_directory as usize,
            ),
            ("URLByAppendingPathExtension:", url_appending_extension as usize),
            ("URLByDeletingPathExtension", url_deleting_extension as usize),
            ("URLByStandardizingPath", url_standardizing_path as usize),
            ("URLByResolvingSymlinksInPath", url_resolving_symlinks as usize),
            ("isEqual:", url_is_equal as usize),
        ],
    );
    super::url_extras::register(url_class);
}

// ----- NSURL: { isa, text } (file links keep the plain path) -----

pub(super) fn url(text: &str, file: bool) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSURL"));
    let full = if file && !text.starts_with("file://") {
        format!("file://{text}")
    } else {
        text.to_string()
    };
    unsafe { *((object + PAYLOAD_OFFSET) as *mut Id) = string::make(&full) };
    object
}

/// A file link made the way Apple makes one: a relative path starts from the current folder,
/// and a folder's link ends in "/". `directory` says whether the path is a folder (`false`
/// also drops a "/" it ends in, except the root's); `None` asks the disk unless the path
/// already ends in "/", as `fileURLWithPath:` does.
pub(super) fn file_url(path: &str, directory: Option<bool>) -> Id {
    let plain = path.strip_prefix("file://").unwrap_or(path);
    let mut full = match std::env::current_dir() {
        Ok(current) if !plain.starts_with('/') => current.join(plain).to_string_lossy().into_owned(),
        _ => plain.to_string(),
    };
    match directory {
        Some(false) if full.len() > 1 && full.ends_with('/') => {
            full.pop();
        }
        Some(false) => {}
        _ if !full.ends_with('/') && directory.unwrap_or_else(|| Path::new(&full).is_dir()) => full.push('/'),
        _ => {}
    }
    url(&full, true)
}

/// A link's path with its %XX escapes decoded, for asking the disk about it.
fn disk_path(text: &str) -> String {
    let path = split_link(text).path.as_bytes();
    let mut bytes = Vec::with_capacity(path.len());
    let mut index = 0;
    while index < path.len() {
        let escaped = path
            .get(index + 1..index + 3)
            .filter(|_| path[index] == b'%')
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                bytes.push(byte);
                index += 3;
            }
            None => {
                bytes.push(path[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub(super) fn url_text(object: Id) -> String {
    string::get(unsafe { *((object + PAYLOAD_OFFSET) as *const Id) })
}

fn split_link(text: &str) -> Parts<'_> {
    let (rest, fragment) = match text.split_once('#') {
        Some((rest, fragment)) => (rest, Some(fragment)),
        None => (text, None),
    };
    let (rest, query) = match rest.split_once('?') {
        Some((rest, query)) => (rest, Some(query)),
        None => (rest, None),
    };
    let (scheme, rest) = match rest.find(':') {
        Some(colon) if colon > 0 && !rest[..colon].contains('/') => (Some(&rest[..colon]), &rest[colon + 1..]),
        _ => (None, rest),
    };
    let (authority, path) = match rest.strip_prefix("//") {
        Some(after) => {
            let end = after.find('/').unwrap_or(after.len());
            (Some(&after[..end]), &after[end..])
        }
        None => (None, rest),
    };
    Parts {
        scheme,
        authority,
        path,
        query,
        fragment,
    }
}

fn remove_dot_segments(path: &str) -> String {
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
fn resolve_link(base: &str, reference: &str) -> String {
    let (base_parts, reference_parts) = (split_link(base), split_link(reference));
    let (scheme, authority, path, query);
    if reference_parts.scheme.is_some() {
        (scheme, authority, path, query) = (
            reference_parts.scheme,
            reference_parts.authority,
            remove_dot_segments(reference_parts.path),
            reference_parts.query,
        );
    } else {
        scheme = base_parts.scheme;
        if reference_parts.authority.is_some() {
            (authority, path, query) = (
                reference_parts.authority,
                remove_dot_segments(reference_parts.path),
                reference_parts.query,
            );
        } else {
            authority = base_parts.authority;
            if reference_parts.path.is_empty() {
                (path, query) = (base_parts.path.to_string(), reference_parts.query.or(base_parts.query));
            } else {
                let merged = if reference_parts.path.starts_with('/') {
                    reference_parts.path.to_string()
                } else if base_parts.authority.is_some() && base_parts.path.is_empty() {
                    format!("/{}", reference_parts.path)
                } else {
                    format!(
                        "{}{}",
                        &base_parts.path[..base_parts.path.rfind('/').map_or(0, |slash| slash + 1)],
                        reference_parts.path
                    )
                };
                (path, query) = (remove_dot_segments(&merged), reference_parts.query);
            }
        }
    }
    let mut output = String::new();
    if let Some(scheme) = scheme {
        output += scheme;
        output.push(':');
    }
    if let Some(authority) = authority {
        output += "//";
        output += authority;
    }
    output += &path;
    if let Some(query) = query {
        output.push('?');
        output += query;
    }
    if let Some(fragment) = reference_parts.fragment {
        output.push('#');
        output += fragment;
    }
    output
}

extern "C" fn url_file(_: Class, _: Sel, path: Id) -> Id {
    if path == 0 {
        0
    } else {
        file_url(&string::get(path), None)
    }
}

extern "C" fn url_file_directory(_: Class, _: Sel, path: Id, directory: u8) -> Id {
    if path == 0 {
        0
    } else {
        file_url(&string::get(path), Some(directory != 0))
    }
}

extern "C" fn url_with_string(_: Class, _: Sel, text: Id) -> Id {
    if text == 0 {
        0
    } else {
        url(&string::get(text), false)
    }
}

/// Characters no part of an address may hold as they are get percent codes, or make it nil.
extern "C" fn url_with_string_encoding(class: Class, selector: Sel, text: Id, encodes: u8) -> Id {
    const PLAIN: &str = "-._~:/?#[]@!$&'()*+,;=%";
    if text == 0 {
        return 0;
    }
    let mut encoded = String::new();
    for byte in string::get(text).bytes() {
        if byte.is_ascii_alphanumeric() || PLAIN.contains(byte as char) && byte.is_ascii() {
            encoded.push(byte as char);
        } else if encodes != 0 {
            encoded.push_str(&format!("%{byte:02X}"));
        } else {
            return 0;
        }
    }
    url_with_string(class, selector, string::make(&encoded))
}

extern "C" fn url_init_with_string(_this: Id, _: Sel, text: Id) -> Id {
    if text == 0 {
        0
    } else {
        url(&string::get(text), false)
    }
}

extern "C" fn url_with_string_relative(_: Class, _: Sel, text: Id, base: Id) -> Id {
    match (text, base) {
        (0, _) => 0,
        (_, 0) => url(&string::get(text), false),
        _ => url(&resolve_link(&url_text(base), &string::get(text)), false),
    }
}

extern "C" fn url_init_with_string_relative(_this: Id, selector: Sel, text: Id, base: Id) -> Id {
    url_with_string_relative(0, selector, text, base)
}

extern "C" fn url_init_file(_this: Id, _: Sel, path: Id) -> Id {
    if path == 0 {
        0
    } else {
        file_url(&string::get(path), None)
    }
}

extern "C" fn url_absolute_string(this: Id, _: Sel) -> Id {
    string::make(&url_text(this))
}

pub(super) extern "C" fn url_path(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let rest = match text.find("://") {
        Some(index) => &text[index + 3..],
        None => return string::make(&text),
    };
    let path = match rest.find('/') {
        Some(index) => &rest[index..],
        None => "",
    };
    let path = path.split(['?', '#']).next().unwrap_or("");
    // Apple leaves a folder link's last "/" off the path (but keeps a lone "/").
    string::make(if path.len() > 1 {
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    })
}

extern "C" fn url_scheme(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    string::make(text.split("://").next().unwrap_or(""))
}

extern "C" fn url_host(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let rest = text.split("://").nth(1).unwrap_or("");
    string::make(rest.split(['/', '?', ':']).next().unwrap_or(""))
}

extern "C" fn url_query(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let before_fragment = text.split('#').next().unwrap_or("");
    match before_fragment.split_once('?') {
        Some((_, query)) => string::make(query),
        None => 0,
    }
}

extern "C" fn url_fragment(this: Id, _: Sel) -> Id {
    match url_text(this).split_once('#') {
        Some((_, fragment)) => string::make(fragment),
        None => 0,
    }
}

extern "C" fn url_port(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let rest = text.split("://").nth(1).unwrap_or("");
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    match authority
        .rsplit_once(':')
        .and_then(|(_, port_text)| port_text.parse::<i64>().ok())
    {
        Some(port) => collections::number_int(port),
        None => 0,
    }
}

/// Everything after the scheme's colon ("//host/path?query#fragment").
extern "C" fn url_resource_specifier(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    match split_link(&text).scheme {
        Some(scheme) => string::make(&text[scheme.len() + 1..]),
        None => string::make(&text),
    }
}

extern "C" fn url_self(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn url_deleting_last(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let trimmed = text.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(index) => url(&text[..=index], false),
        None => this,
    }
}

extern "C" fn url_path_extension(this: Id, selector: Sel) -> Id {
    runtime::send(url_path(this, selector), "pathExtension", &[])
}

extern "C" fn url_path_components(this: Id, selector: Sel) -> Id {
    runtime::send(url_path(this, selector), "pathComponents", &[])
}

pub(super) extern "C" fn url_is_file(this: Id, _: Sel) -> bool {
    url_text(this).starts_with("file://")
}

extern "C" fn url_last_component(this: Id, selector: Sel) -> Id {
    let path = url_path(this, selector);
    runtime::send(path, "lastPathComponent", &[])
}

/// The link's text with `part` added as one more path step.
fn appended_text(this: Id, part: Id) -> String {
    let text = url_text(this);
    if text.ends_with('/') {
        format!("{text}{}", string::get(part))
    } else {
        format!("{text}/{}", string::get(part))
    }
}

/// Like Apple, a file link that now names a folder on disk gets its "/".
extern "C" fn url_appending_component(this: Id, _: Sel, part: Id) -> Id {
    let mut joined = appended_text(this, part);
    let names_folder = {
        let parts = split_link(&joined);
        parts.scheme == Some("file")
            && parts.query.is_none()
            && parts.fragment.is_none()
            && !parts.path.ends_with('/')
            && Path::new(&disk_path(&joined)).is_dir()
    };
    if names_folder {
        joined.push('/');
    }
    url(&joined, false)
}

extern "C" fn url_is_equal(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && runtime::class_named("NSURL") == lock().class_of(other) && url_text(this) == url_text(other)
}

extern "C" fn url_file_with_components(_: Class, _: Sel, components: Id) -> Id {
    if components == 0 {
        return 0;
    }
    let path = runtime::send(runtime::class_named("NSString"), "pathWithComponents:", &[components]);
    if path == 0 {
        0
    } else {
        file_url(&string::get(path), None)
    }
}

extern "C" fn url_init_file_directory(_this: Id, selector: Sel, path: Id, directory: u8) -> Id {
    url_file_directory(0, selector, path, directory)
}

extern "C" fn url_init_scheme_host_path(_this: Id, _: Sel, scheme: Id, host: Id, path: Id) -> Id {
    let scheme_text = if scheme == 0 {
        String::new()
    } else {
        string::get(scheme)
    };
    let host_text = if host == 0 { String::new() } else { string::get(host) };
    let path_text = if path == 0 { String::new() } else { string::get(path) };
    if !path_text.is_empty() && !path_text.starts_with('/') {
        return 0;
    }
    let mut full = String::new();
    if !scheme_text.is_empty() {
        full.push_str(&scheme_text);
        full.push(':');
    }
    if !host_text.is_empty() {
        full.push_str("//");
        full.push_str(&host_text);
    }
    full.push_str(&path_text);
    url(&full, false)
}

extern "C" fn url_file_path_url(this: Id, _: Sel) -> Id {
    if url_is_file(this, 0) {
        this
    } else {
        0
    }
}

extern "C" fn url_file_reference_url(this: Id, _: Sel) -> Id {
    if url_is_file(this, 0) && Path::new(&string::get(url_path(this, 0))).exists() {
        this
    } else {
        0
    }
}

extern "C" fn url_parameter_string(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let before = text.split(['?', '#']).next().unwrap_or("");
    match before.split_once(';') {
        Some((_, parameter)) => string::make(parameter),
        None => 0,
    }
}

extern "C" fn url_standardized(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let parts = split_link(&text);
    let normalized = remove_dot_segments(parts.path);
    let mut output = String::new();
    if let Some(scheme) = parts.scheme {
        output.push_str(scheme);
        output.push(':');
    }
    if let Some(authority) = parts.authority {
        output.push_str("//");
        output.push_str(authority);
    }
    output.push_str(&normalized);
    if let Some(query) = parts.query {
        output.push('?');
        output.push_str(query);
    }
    if let Some(fragment) = parts.fragment {
        output.push('#');
        output.push_str(fragment);
    }
    url(&output, false)
}

extern "C" fn url_appending_component_directory(this: Id, _: Sel, part: Id, is_directory: u8) -> Id {
    let mut joined = appended_text(this, part);
    if is_directory != 0 && !joined.ends_with('/') {
        joined.push('/');
    } else if is_directory == 0 && joined.ends_with('/') && string::get(part).len() > 1 {
        joined.pop();
    }
    url(&joined, false)
}

extern "C" fn url_appending_extension(this: Id, _: Sel, extension: Id) -> Id {
    if extension == 0 {
        return this;
    }
    let suffix = string::get(extension);
    if suffix.is_empty() {
        return this;
    }
    let text = url_text(this);
    let trimmed = text.trim_end_matches('/');
    // A folder link keeps its "/" so names resolved against it stay inside.
    let folder = if trimmed.len() < text.len() { "/" } else { "" };
    url(&format!("{trimmed}.{suffix}{folder}"), false)
}

extern "C" fn url_deleting_extension(this: Id, _: Sel) -> Id {
    let path = url_path(this, 0);
    let stripped = string::get(runtime::send(path, "stringByDeletingPathExtension", &[]));
    if url_is_file(this, 0) {
        file_url(&stripped, Some(url_text(this).ends_with('/')))
    } else {
        let text = url_text(this);
        match text.rfind('.') {
            Some(dot) if text.rfind('/').is_none_or(|slash| dot > slash) => url(&text[..dot], false),
            _ => this,
        }
    }
}

extern "C" fn url_standardizing_path(this: Id, selector: Sel) -> Id {
    if url_is_file(this, 0) {
        let standardized = runtime::send(url_path(this, 0), "stringByStandardizingPath", &[]);
        file_url(&string::get(standardized), Some(url_text(this).ends_with('/')))
    } else {
        url_standardized(this, selector)
    }
}

extern "C" fn url_resolving_symlinks(this: Id, _: Sel) -> Id {
    if url_is_file(this, 0) {
        let resolved = runtime::send(url_path(this, 0), "stringByResolvingSymlinksInPath", &[]);
        file_url(&string::get(resolved), Some(url_text(this).ends_with('/')))
    } else {
        this
    }
}
