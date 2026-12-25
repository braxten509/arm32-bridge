//! `NSFileManager`'s lookup of the standard folders (Documents, Caches...) as file addresses.
//!
//! Used by `super::file_manager`, which adds these methods to the `NSFileManager` class.
//!
//! Uses `super::{file_manager, file_manager_extras}` for errors and file addresses, and
//! `crate::apple::core_data::foundation` for where each folder is.
//!
//! Main parts, in order: `register`, the lookups, and the folder for a file's next version.

use std::fs;

use super::file_errors::Doing;
use super::file_manager::{answered, set_error};
use super::file_manager_extras::file_url;
use crate::apple::core_data::{collections, foundation, string};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `NSItemReplacementDirectory`: a new folder of its own to write a file's next version in.
const ITEM_REPLACEMENT_DIRECTORY: usize = 99;

pub(super) fn register(manager: Class) {
    methods(
        manager,
        &[
            ("URLsForDirectory:inDomains:", urls_for_directory as usize),
            (
                "URLForDirectory:inDomain:appropriateForURL:create:error:",
                url_for_directory as usize,
            ),
            ("temporaryDirectory", temporary_directory as usize),
        ],
    );
}

extern "C" fn urls_for_directory(_this: Id, _: Sel, directory: usize, _domains: usize) -> Id {
    let urls: Vec<Id> = foundation::search_paths_for_directory(directory)
        .iter()
        .map(|path| file_url(path))
        .collect();
    collections::array_from(&urls)
}

extern "C" fn url_for_directory(
    _this: Id,
    _: Sel,
    directory: usize,
    _domain: usize,
    appropriate_url: Id,
    should_create: u8,
    error: *mut Id,
) -> Id {
    if directory == ITEM_REPLACEMENT_DIRECTORY && appropriate_url != 0 {
        return replacement_folder(error);
    }
    let Some(path) = foundation::search_paths_for_directory(directory).into_iter().next() else {
        set_error(error, format!("unknown search path directory {directory}"));
        return 0;
    };
    if should_create != 0 && !answered(fs::create_dir_all(&path), Doing::Saving, &path, error) {
        return 0;
    }
    file_url(&path)
}

extern "C" fn temporary_directory(_this: Id, _: Sel) -> Id {
    file_url(&format!("{}/tmp", foundation::home()))
}

/// Apple makes the folder whether or not the caller asked it to.
fn replacement_folder(error: *mut Id) -> Id {
    let unique = string::get(runtime::send(
        runtime::send(runtime::class_named("NSUUID"), "UUID", &[]),
        "UUIDString",
        &[],
    ));
    let path = format!("{}/tmp/{unique}", foundation::home());
    if !answered(fs::create_dir_all(&path), Doing::Saving, &path, error) {
        return 0;
    }
    file_url(&path)
}
