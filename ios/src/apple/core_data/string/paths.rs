//! `NSString` file-path splitting, joining, extension, and standardization methods.
//!
//! Used by `super::register` to register Foundation path-manipulation selectors on `NSString`.
//!
//! Uses `super::{get, make}`, `crate::apple::core_data::collections`,
//! `crate::apple::shared::object::{class_methods, methods}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: `register_methods`, path component helpers, extension helpers, and
//! path-form queries.

use super::{get, make};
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

extern "C" fn path_components(this: Id, _: Sel) -> Id {
    let value = get(this);
    let mut parts: Vec<Id> = Vec::new();
    if value.starts_with('/') {
        parts.push(make("/"));
    }
    for part in value.split('/').filter(|piece| !piece.is_empty()) {
        parts.push(make(part));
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
    make(&format!("{}{}", if absolute { "/" } else { "" }, inner.join("/")))
}

extern "C" fn by_appending_path_component(this: Id, _: Sel, other: Id) -> Id {
    let base = get(this);
    let tail = get(other);
    let joined = if base.is_empty() {
        tail
    } else if base.ends_with('/') {
        format!("{base}{}", tail.trim_start_matches('/'))
    } else {
        format!("{base}/{}", tail.trim_start_matches('/'))
    };
    make(&joined)
}

extern "C" fn by_appending_path_extension(this: Id, _: Sel, other: Id) -> Id {
    make(&format!("{}.{}", get(this).trim_end_matches('/'), get(other)))
}

extern "C" fn last_path_component(this: Id, _: Sel) -> Id {
    let value = get(this);
    let trimmed = value.trim_end_matches('/');
    make(trimmed.rsplit('/').next().unwrap_or(""))
}

extern "C" fn by_deleting_last_path_component(this: Id, _: Sel) -> Id {
    let value = get(this);
    let trimmed = value.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(0) => make("/"),
        Some(index) => make(&trimmed[..index]),
        None => make(""),
    }
}

extern "C" fn path_extension(this: Id, _: Sel) -> Id {
    let value = get(this);
    let last = value.rsplit('/').next().unwrap_or("");
    make(last.rfind('.').map(|i| &last[i + 1..]).unwrap_or(""))
}

extern "C" fn by_deleting_path_extension(this: Id, _: Sel) -> Id {
    let value = get(this);
    let slash = value.rfind('/').map(|i| i + 1).unwrap_or(0);
    match value[slash..].rfind('.') {
        Some(index) if index > 0 => make(&value[..slash + index]),
        _ => make(&value),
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
    make(&standardize_text(&get(this)))
}

extern "C" fn by_expanding_tilde(this: Id, _: Sel) -> Id {
    make(&expand_tilde_text(&get(this)))
}

extern "C" fn by_abbreviating_tilde(this: Id, _: Sel) -> Id {
    let value = get(this);
    let home = home_folder();
    let trimmed_home = home.trim_end_matches('/');
    if value == trimmed_home || value == format!("{trimmed_home}/") {
        make("~")
    } else if let Some(rest) = value.strip_prefix(&format!("{trimmed_home}/")) {
        make(&format!("~/{rest}"))
    } else {
        make(&value)
    }
}

extern "C" fn by_resolving_symlinks(this: Id, _: Sel) -> Id {
    let standardized = standardize_text(&get(this));
    match std::fs::canonicalize(&standardized) {
        Ok(resolved) => make(&resolved.to_string_lossy()),
        Err(_) => make(&standardized),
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
