//! Reads wrappers from real files and folders, and writes them out.
//!
//! Used by `super::register`.
//! Uses `super`'s ways to make wrappers and `crate::apple::core_data::files` for errors and safe saving.
//!
//! Main parts, in order: reading, comparing, and writing.

use std::io;
use std::path::Path;

use super::{fill, held, is_folder, is_link, new_wrapper, set_text, text, Entry, Item, FACTS, NAME, PREFERRED_NAME};
use crate::apple::core_data::files::{file_error, give, save, Doing};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `NSFileWrapperWritingAtomic` and `NSFileWrapperWritingWithNameUpdating`.
const SAFELY: usize = 1;
const WITH_NAMES: usize = 2;
const DATE: &str = "NSFileModificationDate";
const SIZE: &str = "NSFileSize";

fn path_of(url: Id) -> Option<String> {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    (path != 0).then(|| string::get(path))
}

fn file_facts(path: &str) -> Id {
    let manager = runtime::send(runtime::class_named("NSFileManager"), "defaultManager", &[]);
    runtime::send(manager, "attributesOfItemAtPath:error:", &[string::hand_out(path), 0])
}

fn last_part(path: &str) -> String {
    let name = Path::new(path).file_name();
    name.map_or(String::new(), |name| name.to_string_lossy().into_owned())
}

/// Makes `this` hold the file, link or folder at `path`.
fn load(this: Id, path: &str) -> io::Result<()> {
    let kind = std::fs::symlink_metadata(path)?.file_type();
    let item = if kind.is_dir() {
        Item::Folder(Vec::new())
    } else if kind.is_symlink() {
        Item::Link(std::fs::read_link(path)?.to_string_lossy().into_owned())
    } else {
        Item::File(std::fs::read(path)?)
    };
    fill(
        this,
        Entry {
            name: String::new(),
            item,
            changed: 0,
            permissions: 0,
        },
    );
    if kind.is_dir() {
        for inner in std::fs::read_dir(path)? {
            let inner = inner?.path();
            let wrapper = new_wrapper();
            let loaded = load(wrapper, &inner.to_string_lossy());
            if loaded.is_ok() {
                let key = string::hand_out(&last_part(&inner.to_string_lossy()));
                runtime::send(held(this), "setObject:forKey:", &[wrapper, key]);
            }
            counted::release(wrapper);
            loaded?;
        }
    }
    let name = string::hand_out(&last_part(path));
    set_text(this, NAME, name);
    set_text(this, PREFERRED_NAME, name);
    set_text(this, FACTS, file_facts(path));
    Ok(())
}

pub(super) extern "C" fn read_from_url(this: Id, _: Sel, url: Id, _options: usize, error: *mut Id) -> bool {
    let path = path_of(url).unwrap_or_default();
    match load(this, &path) {
        Ok(()) => true,
        Err(problem) => {
            give(error, file_error(Doing::Reading, &path, &problem));
            false
        }
    }
}

pub(super) extern "C" fn init_with_url(this: Id, selector: Sel, url: Id, options: usize, error: *mut Id) -> Id {
    if read_from_url(this, selector, url, options, error) {
        return this;
    }
    // An initialiser that answers nil lets go of its object.
    runtime::send(this, "release", &[]);
    0
}

/// Whether the file is still the one that was read; of a folder iOS only asks that it is there.
pub(super) extern "C" fn matches_contents(this: Id, _: Sel, url: Id) -> bool {
    let Some(path) = path_of(url) else { return false };
    let Ok(found) = std::fs::symlink_metadata(&path) else {
        return false;
    };
    if is_folder(this, 0) || is_link(this, 0) {
        return found.is_dir() == is_folder(this, 0);
    }
    let (known, now) = (text(this, FACTS), file_facts(&path));
    found.is_file()
        && [DATE, SIZE].iter().all(|name| {
            let of = |facts: Id| {
                if facts == 0 {
                    0
                } else {
                    collections::dictionary_named(facts, name)
                }
            };
            let (known, now) = (of(known), of(now));
            known == 0 || (now != 0 && runtime::send(known, "isEqual:", &[now]) & 0xFF != 0)
        })
}

fn write(this: Id, path: &str, options: usize, error: *mut Id) -> bool {
    let made = if is_folder(this, 0) {
        match std::fs::create_dir(path) {
            Err(problem) if problem.kind() == io::ErrorKind::AlreadyExists && Path::new(path).is_dir() => Ok(()),
            other => other,
        }
    } else if is_link(this, 0) {
        let target = runtime::send(held(this), "relativePath", &[]);
        let target = if target == 0 {
            String::new()
        } else {
            string::get(target)
        };
        std::os::unix::fs::symlink(target, path)
    } else {
        return save(path, &data::bytes(held(this)), options & SAFELY != 0, error);
    };
    if let Err(problem) = made {
        give(error, file_error(Doing::Saving, path, &problem));
        return false;
    }
    if !is_folder(this, 0) {
        return true;
    }
    collections::dictionary_pairs(held(this))
        .into_iter()
        .all(|(key, inner)| {
            let name = string::get(key);
            // A name from a file must not lead out of the folder.
            let is_safe = !name.contains('/') && name != "." && name != "..";
            let done = is_safe && write(inner, &format!("{path}/{name}"), options, error);
            if done && options & WITH_NAMES != 0 {
                set_text(inner, NAME, key);
            }
            done
        })
}

pub(super) extern "C" fn write_to_url(
    this: Id,
    _: Sel,
    url: Id,
    options: usize,
    _original: Id,
    error: *mut Id,
) -> bool {
    path_of(url).is_some_and(|path| write(this, &path, options, error))
}
