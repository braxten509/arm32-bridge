//! `NSString` file-path splitting, joining, extension, and standardization methods.
//!
//! Used by `super::register` to register Foundation path-manipulation selectors on `NSString`.
//!
//! Uses `super::{get, make}`, `crate::apple::core_data::collections`,
//! `crate::apple::shared::object::{class_methods, methods}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register_methods`, path component helpers, extension helpers, and
//! path-form queries.

use super::{get, hand_out, make, raise_argument};
use crate::apple::core_data::{collections, foundation, plist};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{Class, Id, Sel};

pub(super) fn register_methods(string: Class) {
    methods(
        string,
        &[
            ("pathComponents", path_components as usize),
            ("stringByAppendingPathComponent:", by_appending_path_component as usize),
            ("stringByAppendingPathExtension:", by_appending_path_extension as usize),
            ("lastPathComponent", last_path_component as usize),
            (
                "stringByDeletingLastPathComponent",
                by_deleting_last_path_component as usize,
            ),
            ("pathExtension", path_extension as usize),
            ("stringByDeletingPathExtension", by_deleting_path_extension as usize),
            ("isAbsolutePath", is_absolute_path as usize),
            ("stringByStandardizingPath", by_standardizing_path as usize),
            ("stringByExpandingTildeInPath", by_expanding_tilde as usize),
            ("stringByAbbreviatingWithTildeInPath", by_abbreviating_tilde as usize),
            ("stringByResolvingSymlinksInPath", by_resolving_symlinks as usize),
            ("stringsByAppendingPaths:", strings_by_appending_paths as usize),
            ("propertyList", property_list as usize),
            ("propertyListFromStringsFileFormat", property_list_from_strings as usize),
        ],
    );
    class_methods(string, &[("pathWithComponents:", path_with_components as usize)]);
}

/// A path with repeated slashes joined into one and no slash at its end, except for `/` itself.
fn tidy(path: &str) -> String {
    let inner: Vec<&str> = path.split('/').filter(|piece| !piece.is_empty()).collect();
    format!("{}{}", if path.starts_with('/') { "/" } else { "" }, inner.join("/"))
}

/// Where a tidy path's extension starts, after its dot. Hidden names (`.name`) and endings with a
/// space in them have none.
fn extension_start(path: &str) -> Option<usize> {
    let name_start = path.rfind('/').map_or(0, |slash| slash + 1);
    let dot = path[name_start..].rfind('.').filter(|&dot| dot > 0)?;
    let start = name_start + dot + 1;
    (start < path.len() && !path[start..].contains(' ')).then_some(start)
}

/// Lists a path's parts; the slash a path starts or ends with is a part of its own.
extern "C" fn path_components(this: Id, _: Sel) -> Id {
    let value = get(this);
    let mut parts: Vec<Id> = Vec::new();
    if value.starts_with('/') {
        parts.push(make("/"));
    }
    parts.extend(value.split('/').filter(|piece| !piece.is_empty()).map(make));
    if value.len() > 1 && value.ends_with('/') {
        parts.push(make("/"));
    }
    collections::array_from(&parts)
}

/// Joins path parts with `/`, keeping a leading `/` and collapsing empty parts or extra slashes.
extern "C" fn path_with_components(_: Class, _: Sel, components: Id) -> Id {
    let parts: Vec<String> = collections::array_items(components).into_iter().map(get).collect();
    let absolute = parts.first().is_some_and(|part| part.starts_with('/'));
    let inner: Vec<&str> = parts
        .iter()
        .flat_map(|part| part.split('/'))
        .filter(|piece| !piece.is_empty())
        .collect();
    hand_out(&format!("{}{}", if absolute { "/" } else { "" }, inner.join("/")))
}

extern "C" fn by_appending_path_component(this: Id, _: Sel, other: Id) -> Id {
    hand_out(&tidy(&match (get(this), get(other)) {
        (base, tail) if base.is_empty() => tail,
        (base, tail) => format!("{base}/{tail}"),
    }))
}

/// Gives nil for a path without a name to add the extension to.
extern "C" fn by_appending_path_extension(this: Id, _: Sel, other: Id) -> Id {
    if other == 0 {
        raise_argument("*** -[__NSCFString stringByAppendingPathExtension:]: nil argument");
        return this;
    }
    let (path, extension) = (tidy(&get(this)), get(other));
    match path.as_str() {
        "" | "/" => {
            crate::log!("cannot append extension '{extension}' to path '{path}'");
            0
        }
        _ if extension.is_empty() => hand_out(&path),
        _ => hand_out(&format!("{path}.{extension}")),
    }
}

extern "C" fn last_path_component(this: Id, _: Sel) -> Id {
    let path = tidy(&get(this));
    match path.rsplit('/').next() {
        Some("") | None => hand_out(&path),
        Some(name) => hand_out(name),
    }
}

extern "C" fn by_deleting_last_path_component(this: Id, _: Sel) -> Id {
    let path = tidy(&get(this));
    match path.rfind('/') {
        Some(0) => hand_out("/"),
        Some(index) => hand_out(&path[..index]),
        None => hand_out(""),
    }
}

extern "C" fn path_extension(this: Id, _: Sel) -> Id {
    let path = tidy(&get(this));
    hand_out(extension_start(&path).map_or("", |start| &path[start..]))
}

extern "C" fn by_deleting_path_extension(this: Id, _: Sel) -> Id {
    let path = tidy(&get(this));
    match extension_start(&path) {
        Some(start) => hand_out(&path[..start - 1]),
        None => hand_out(&path),
    }
}

extern "C" fn is_absolute_path(this: Id, _: Sel) -> bool {
    get(this).starts_with(['/', '~'])
}

fn home_folder() -> String {
    if std::env::var_os("IOS_HOME").is_some() || crate::loader::try_loaded().is_some() {
        foundation::home()
    } else {
        std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())
    }
}

fn expand_tilde_text(path: &str) -> String {
    if path == "~" {
        home_folder()
    } else if let Some(rest) = path.strip_prefix("~/") {
        format!("{}/{rest}", home_folder().trim_end_matches('/'))
    } else {
        path.to_string()
    }
}

fn standardize_text(path: &str) -> String {
    let expanded = expand_tilde_text(path);
    let absolute = expanded.starts_with('/');
    let mut stack: Vec<&str> = Vec::new();
    for part in expanded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if let Some(&top) = stack.last() {
                    if top != ".." {
                        stack.pop();
                    } else if !absolute {
                        stack.push("..");
                    }
                } else if !absolute {
                    stack.push("..");
                }
            }
            other => stack.push(other),
        }
    }
    if absolute {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    }
}

extern "C" fn by_standardizing_path(this: Id, _: Sel) -> Id {
    hand_out(&standardize_text(&get(this)))
}

extern "C" fn by_expanding_tilde(this: Id, _: Sel) -> Id {
    hand_out(&expand_tilde_text(&get(this)))
}

extern "C" fn by_abbreviating_tilde(this: Id, _: Sel) -> Id {
    let value = get(this);
    let home = home_folder();
    let trimmed_home = home.trim_end_matches('/');
    if value == trimmed_home || value == format!("{trimmed_home}/") {
        hand_out("~")
    } else if let Some(rest) = value.strip_prefix(&format!("{trimmed_home}/")) {
        hand_out(&format!("~/{rest}"))
    } else {
        hand_out(&value)
    }
}

extern "C" fn by_resolving_symlinks(this: Id, _: Sel) -> Id {
    let standardized = standardize_text(&get(this));
    match std::fs::canonicalize(&standardized) {
        Ok(resolved) => hand_out(&resolved.to_string_lossy()),
        Err(_) => hand_out(&standardized),
    }
}

extern "C" fn strings_by_appending_paths(this: Id, selector: Sel, paths: Id) -> Id {
    let appended: Vec<Id> = collections::array_items(paths)
        .into_iter()
        .map(|part| by_appending_path_component(this, selector, part))
        .collect();
    collections::array_from(&appended)
}

extern "C" fn property_list(this: Id, _: Sel) -> Id {
    let text = get(this);
    match plist::parse(text.as_bytes()) {
        Some(value) => plist::to_object(&value),
        None => 0,
    }
}

extern "C" fn property_list_from_strings(this: Id, _: Sel) -> Id {
    let text = get(this);
    match plist::parse_strings(text.as_bytes()) {
        Some(value) => plist::to_object(&value),
        None => 0,
    }
}
