//! Foundation `NSURL` stand-in with RFC 3986 relative link resolution.
//!
//! Used by `super::register` to expose `NSURL` constructors, component accessors, file-URL
//! path helpers, and relative URL resolution to iPhone games and frameworks.
//!
//! Uses `crate::apple::shared::{object, stubs}`, `crate::apple_objects::runtime`,
//! and `crate::fw::{collections, string}`.
//!
//! Main parts, in order: payload constants, RFC 3986 `Parts` struct, `register`,
//! internal URL parsing/resolution helpers, and Objective-C `NSURL` methods.

use crate::apple::core_data::collections;
use crate::apple::core_data::string;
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
            ("URLWithString:", url_with_string as usize),
            ("URLWithString:relativeToURL:", url_with_string_relative as usize),
        ],
    );
    methods(
        url_class,
        &[
            ("initWithString:", url_init_with_string as usize),
            ("initWithString:relativeToURL:", url_init_with_string_relative as usize),
            ("initFileURLWithPath:", url_init_file as usize),
            ("absoluteString", url_absolute_string as usize),
            ("description", url_absolute_string as usize),
            ("path", url_path as usize),
            ("scheme", url_scheme as usize),
            ("host", url_host as usize),
            ("isFileURL", url_is_file as usize),
            ("query", url_query as usize),
            ("fragment", url_fragment as usize),
            ("port", url_port as usize),
            ("resourceSpecifier", url_resource_specifier as usize),
            ("relativeString", url_absolute_string as usize),
            ("relativePath", url_path as usize),
            ("standardizedURL", url_self as usize),
            ("absoluteURL", url_self as usize),
            ("baseURL", stubs::return_nil as usize),
            ("user", stubs::return_nil as usize),
            ("password", stubs::return_nil as usize),
            ("URLByDeletingLastPathComponent", url_deleting_last as usize),
            ("pathExtension", url_path_extension as usize),
            ("pathComponents", url_path_components as usize),
            ("lastPathComponent", url_last_component as usize),
            ("URLByAppendingPathComponent:", url_appending_component as usize),
            ("isEqual:", url_is_equal as usize),
            ("setResourceValue:forKey:error:", url_set_resource_value as usize),
        ],
    );
}

// ----- NSURL: { isa, text } (file links keep the plain path) -----

fn url(text: &str, file: bool) -> Id {
    let object = runtime::alloc_instance(runtime::class_named("NSURL"));
    let full = if file && !text.starts_with("file://") {
        format!("file://{text}")
    } else {
        text.to_string()
    };
    unsafe { *((object + PAYLOAD_OFFSET) as *mut Id) = string::make(&full) };
    object
}

fn url_text(object: Id) -> String {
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
        url(&string::get(path), true)
    }
}

extern "C" fn url_file_directory(class: Class, selector: Sel, path: Id, _directory: u8) -> Id {
    url_file(class, selector, path)
}

extern "C" fn url_with_string(_: Class, _: Sel, text: Id) -> Id {
    if text == 0 {
        0
    } else {
        url(&string::get(text), false)
    }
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
        url(&string::get(path), true)
    }
}

extern "C" fn url_absolute_string(this: Id, _: Sel) -> Id {
    string::make(&url_text(this))
}

extern "C" fn url_path(this: Id, _: Sel) -> Id {
    let text = url_text(this);
    let rest = match text.find("://") {
        Some(index) => &text[index + 3..],
        None => return string::make(&text),
    };
    let path = match rest.find('/') {
        Some(index) => &rest[index..],
        None => "",
    };
    string::make(path.split(['?', '#']).next().unwrap_or(""))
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

extern "C" fn url_is_file(this: Id, _: Sel) -> bool {
    url_text(this).starts_with("file://")
}

extern "C" fn url_last_component(this: Id, selector: Sel) -> Id {
    let path = url_path(this, selector);
    runtime::send(path, "lastPathComponent", &[])
}

extern "C" fn url_appending_component(this: Id, _: Sel, part: Id) -> Id {
    let text = url_text(this);
    let joined = if text.ends_with('/') {
        format!("{text}{}", string::get(part))
    } else {
        format!("{text}/{}", string::get(part))
    };
    url(&joined, false)
}

extern "C" fn url_is_equal(this: Id, _: Sel, other: Id) -> bool {
    other != 0 && runtime::class_named("NSURL") == lock().class_of(other) && url_text(this) == url_text(other)
}

extern "C" fn url_set_resource_value(_this: Id, _: Sel, _value: Id, _key: Id, _error: usize) -> bool {
    true
}
