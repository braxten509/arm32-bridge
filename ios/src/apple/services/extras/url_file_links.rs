//! File links relative to another link, links as raw bytes, and forgetting looked-up values.
//!
//! Used by `super::urls::register`; these are the `NSURL` methods Swift's own `URL` calls for
//! `URL(fileURLWithPath:relativeTo:)`, `dataRepresentation` and its resource values.
//!
//! Uses `super::{url_extras, url_text, urls}` for the links themselves and
//! `crate::apple::core_data::{data, string}`.
//!
//! Main parts, in order: `register`, relative file links, links as bytes.

use std::ffi::{c_char, CStr};
use std::path::{Path, PathBuf};

use super::url_extras::{forget_value, forget_values, url_check_reachable, url_resource_values, url_set_value};
use super::url_text::{cleaned, file_text, Pieces};
use super::urls::{file_url, link, own_text};
use crate::apple::core_data::system_version::newer_rules;
use crate::apple::core_data::{data, string};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Adds these methods to `NSURL`.
pub(super) fn register(url_class: Class) {
    class_methods(
        url_class,
        &[
            ("fileURLWithPath:relativeToURL:", file_from as usize),
            (
                "fileURLWithPath:isDirectory:relativeToURL:",
                file_directory_from as usize,
            ),
            (
                "fileURLWithFileSystemRepresentation:isDirectory:relativeToURL:",
                file_bytes_from as usize,
            ),
            ("URLWithDataRepresentation:relativeToURL:", from_bytes as usize),
            (
                "absoluteURLWithDataRepresentation:relativeToURL:",
                absolute_from_bytes as usize,
            ),
        ],
    );
    methods(
        url_class,
        &[
            ("initFileURLWithPath:relativeToURL:", file_from as usize),
            (
                "initFileURLWithPath:isDirectory:relativeToURL:",
                file_directory_from as usize,
            ),
            (
                "initFileURLWithFileSystemRepresentation:isDirectory:relativeToURL:",
                file_bytes_from as usize,
            ),
            ("initWithDataRepresentation:relativeToURL:", from_bytes as usize),
            (
                "initAbsoluteURLWithDataRepresentation:relativeToURL:",
                absolute_from_bytes as usize,
            ),
            ("dataRepresentation", as_bytes as usize),
            ("hasDirectoryPath", has_directory_path as usize),
            ("setTemporaryResourceValue:forKey:", url_set_value as usize),
            ("removeCachedResourceValueForKey:", forget_value as usize),
            ("removeAllCachedResourceValues", forget_values as usize),
            (
                "checkPromisedItemIsReachableAndReturnError:",
                url_check_reachable as usize,
            ),
            ("promisedItemResourceValuesForKeys:error:", url_resource_values as usize),
        ],
    );
}

/// A link to `path` that keeps `base`; a whole path, or no base, gives a plain file link.
///
/// With `directory` not said, the disk is asked whether the path is a folder.
fn relative_file(path: &str, directory: Option<bool>, base: Id) -> Id {
    if base == 0 || path.starts_with('/') {
        return file_url(path, directory);
    }
    if path.is_empty() {
        return 0;
    }
    let encoded = file_text(&format!("/{path}"));
    let mut text = encoded.trim_start_matches("file:///").to_string();
    // A name like "a:b" would read as a link of its own kind without this.
    if text.split('/').next().is_some_and(|name| name.contains(':')) {
        text.insert_str(0, "./");
    }
    let made = link(&text, base);
    let folder = directory.unwrap_or_else(|| path != "." && base_folder(base).join(path).is_dir());
    if folder == text.ends_with('/') {
        return made;
    }
    if folder {
        text.push('/');
    } else {
        text.pop();
    }
    link(&text, base)
}

/// The folder that a path beside `base` starts from.
fn base_folder(base: Id) -> PathBuf {
    let full = runtime::send(base, "path", &[]);
    let place = PathBuf::from(if full == 0 { String::new() } else { string::get(full) });
    match own_text(base).ends_with('/') {
        true => place,
        false => place.parent().map(Path::to_path_buf).unwrap_or(place),
    }
}

extern "C" fn file_from(_: Id, _: Sel, path: Id, base: Id) -> Id {
    match path {
        0 => 0,
        path => relative_file(&string::get(path), None, base),
    }
}

extern "C" fn file_directory_from(_: Id, _: Sel, path: Id, directory: u8, base: Id) -> Id {
    match path {
        0 => 0,
        path => relative_file(&string::get(path), Some(directory != 0), base),
    }
}

extern "C" fn file_bytes_from(_: Id, _: Sel, path: *const c_char, directory: u8, base: Id) -> Id {
    if path.is_null() {
        return 0;
    }
    let path = unsafe { CStr::from_ptr(path) }.to_string_lossy();
    relative_file(&path, Some(directory != 0), base)
}

extern "C" fn from_bytes(_: Id, _: Sel, bytes: Id, base: Id) -> Id {
    match bytes {
        0 => 0,
        bytes => cleaned(&String::from_utf8_lossy(&data::bytes(bytes))).map_or(0, |text| link(&text, base)),
    }
}

extern "C" fn absolute_from_bytes(this: Id, selector: Sel, bytes: Id, base: Id) -> Id {
    match from_bytes(this, selector, bytes, base) {
        0 => 0,
        made => runtime::send(made, "absoluteURL", &[]),
    }
}

/// The link's own text, without its base, as bytes.
extern "C" fn as_bytes(this: Id, _: Sel) -> Id {
    data::make(own_text(this).as_bytes())
}

/// Whether the link's own path ends in "/", or in a "." or ".." after one.
extern "C" fn has_directory_path(this: Id, _: Sel) -> bool {
    let text = own_text(this);
    let pieces = Pieces::of(&text);
    let path = pieces.path;
    // `mailto:x/` holds no path of folders.
    let opaque = pieces.scheme.is_some() && !path.starts_with('/');
    // Which iOS 26 and later no longer mind.
    (!opaque || newer_rules()) && ["/", "/.", "/.."].iter().any(|end| path.ends_with(end))
}
