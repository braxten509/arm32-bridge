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
use crate::apple::core_data::collections;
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
            ("stringByExpandingTildeInPath", by_standardizing_path as usize),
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

extern "C" fn by_standardizing_path(this: Id, _: Sel) -> Id {
    this
}
