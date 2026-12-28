//! `NSFileWrapper`: a file, a link or a whole folder of them, held in memory.
//!
//! Used by `super::register`, `super::attributed_documents` for Rich Text with files, and `super::text_attachment`.
//! Uses `packed` for the one-piece form, `disk` for real files, `super::{collections, data, string}` and `shared`.
//!
//! Main parts, in order: `register`, the parts of a wrapper, making one, its facts, the files of a folder, and saving.

mod disk;
mod packed;
#[cfg(feature = "own_tests")]
mod tests;

use std::time::{SystemTime, UNIX_EPOCH};

use packed::{Entry, Item};

use super::{collections, data, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// What the wrapper holds: `NSData`, an `NSMutableDictionary` of wrappers, or the `NSURL` of a link.
const HELD: &str = "wrapper.held";
const NAME: &str = "wrapper.filename";
const PREFERRED_NAME: &str = "wrapper.preferredFilename";
const FACTS: &str = "wrapper.attributes";
const SAVED_FORM_KEY: &str = "NSFileWrapperData";
const FOLDER_PERMISSIONS: i64 = 0o777;
const FILE_PERMISSIONS: i64 = 0o666;
/// From the start of 1970 to the start of 2001, which Apple counts from.
const APPLE_START: f64 = 978_307_200.0;

pub(super) fn register() {
    let class = define_class("NSFileWrapper", "NSObject", 8);
    class_methods(class, &[("supportsSecureCoding", supports_secure_coding as usize)]);
    methods(
        class,
        &[
            ("initDirectoryWithFileWrappers:", init_folder as usize),
            ("initRegularFileWithContents:", init_file as usize),
            ("initSymbolicLinkWithDestinationURL:", init_link as usize),
            ("initWithSerializedRepresentation:", init_with_packed as usize),
            ("initWithURL:options:error:", disk::init_with_url as usize),
            ("initWithCoder:", init_with_coder as usize),
            ("encodeWithCoder:", encode_with_coder as usize),
            ("isDirectory", is_folder as usize),
            ("isRegularFile", is_file as usize),
            ("isSymbolicLink", is_link as usize),
            ("filename", name as usize),
            ("setFilename:", set_name as usize),
            ("preferredFilename", preferred_name as usize),
            ("setPreferredFilename:", set_preferred_name as usize),
            ("fileAttributes", facts as usize),
            ("setFileAttributes:", set_facts as usize),
            ("regularFileContents", file_contents as usize),
            ("symbolicLinkDestinationURL", link_destination as usize),
            ("fileWrappers", inner_wrappers as usize),
            ("addFileWrapper:", add_wrapper as usize),
            ("addRegularFileWithContents:preferredFilename:", add_file as usize),
            ("removeFileWrapper:", remove_wrapper as usize),
            ("keyForFileWrapper:", key_for_wrapper as usize),
            ("serializedRepresentation", packed_form as usize),
            ("matchesContentsOfURL:", disk::matches_contents as usize),
            ("readFromURL:options:error:", disk::read_from_url as usize),
            (
                "writeToURL:options:originalContentsURL:error:",
                disk::write_to_url as usize,
            ),
        ],
    );
}

fn held(this: Id) -> Id {
    property_get(this, HELD).unwrap_or(0) as Id
}

fn holds(this: Id, class: &str) -> bool {
    runtime::is_kind_of(held(this), runtime::class_named(class))
}

fn text(this: Id, key: &'static str) -> Id {
    property_get(this, key).unwrap_or(0) as Id
}

fn set_text(this: Id, key: &'static str, value: Id) {
    let copy = if value == 0 {
        0
    } else {
        runtime::send(value, "copy", &[])
    };
    property_set_object(this, key, copy);
    counted::release_extra_copy(copy);
}

/// Calls for another kind of wrapper stop the program, as on iOS.
fn stop_for_kind(this: Id, call: &str) {
    let reason = format!("-[NSFileWrapper {call}]: this wrapper {this:#x} is of another kind");
    collections::raise_named("NSInternalInconsistencyException", reason);
}

fn give_first_facts(this: Id, kind: &str, permissions: i64, changed: Option<Id>) {
    let permissions = collections::number_int(permissions);
    let mut pairs = vec![
        (string::hand_out("NSFileType"), string::hand_out(kind)),
        (string::hand_out("NSFilePosixPermissions"), permissions),
    ];
    pairs.extend(changed.map(|date| (string::hand_out("NSFileModificationDate"), date)));
    let all = collections::dictionary_from(&pairs);
    property_set_object(this, FACTS, all);
    counted::release(all);
    counted::release(permissions);
}

fn seconds_now() -> f64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0.0, |time| time.as_secs_f64())
}

// ----- Making one -----

extern "C" fn supports_secure_coding(_: Class, _: Sel) -> bool {
    true
}

extern "C" fn init_folder(this: Id, _: Sel, wrappers: Id) -> Id {
    let table = runtime::send(runtime::class_named("NSMutableDictionary"), "alloc", &[]);
    let table = runtime::send(table, "init", &[]);
    property_set_object(this, HELD, table);
    counted::release(table);
    if wrappers != 0 {
        for (key, wrapper) in collections::dictionary_pairs(wrappers) {
            if text(wrapper, PREFERRED_NAME) == 0 {
                set_text(wrapper, PREFERRED_NAME, key);
            }
            runtime::send(held(this), "setObject:forKey:", &[wrapper, key]);
        }
    }
    give_first_facts(this, "NSFileTypeDirectory", FOLDER_PERMISSIONS, None);
    this
}

extern "C" fn init_file(this: Id, _: Sel, contents: Id) -> Id {
    let empty = counted::autorelease(data::make(&[]));
    set_text(this, HELD, if contents == 0 { empty } else { contents });
    let now = extras::date(seconds_now() - APPLE_START);
    give_first_facts(this, "NSFileTypeRegular", FILE_PERMISSIONS, Some(now));
    this
}

extern "C" fn init_link(this: Id, _: Sel, destination: Id) -> Id {
    property_set_object(this, HELD, destination);
    give_first_facts(this, "NSFileTypeSymbolicLink", FILE_PERMISSIONS, None);
    this
}

/// A new wrapper for a file.
pub(super) fn make_file(contents: Id, preferred: Option<&str>) -> Id {
    let wrapper = init_file(new_wrapper(), 0, contents);
    if let Some(preferred) = preferred {
        set_text(wrapper, PREFERRED_NAME, string::hand_out(preferred));
    }
    wrapper
}

/// A new wrapper for an empty folder.
pub(super) fn make_folder() -> Id {
    init_folder(new_wrapper(), 0, 0)
}

fn new_wrapper() -> Id {
    runtime::send(runtime::class_named("NSFileWrapper"), "alloc", &[])
}

extern "C" fn init_with_packed(this: Id, _: Sel, form: Id) -> Id {
    let entry = (form != 0)
        .then(|| data::bytes(form))
        .and_then(|bytes| packed::unpack(&bytes));
    match entry {
        Some(entry) => {
            fill(this, entry);
            this
        }
        None => {
            crate::log!("NSFileWrapper: this data is no package");
            runtime::send(this, "release", &[]);
            0
        }
    }
}

/// Makes `this` hold what `entry` does.
fn fill(this: Id, entry: Entry) {
    let kind = match entry.item {
        Item::Folder(entries) => {
            init_folder(this, 0, 0);
            for inner in entries {
                let wrapper = new_wrapper();
                let name = string::hand_out(&inner.name);
                fill(wrapper, inner);
                set_text(wrapper, NAME, name);
                set_text(wrapper, PREFERRED_NAME, name);
                runtime::send(held(this), "setObject:forKey:", &[wrapper, name]);
                counted::release(wrapper);
            }
            "NSFileTypeDirectory"
        }
        Item::File(bytes) => {
            init_file(this, 0, counted::autorelease(data::make(&bytes)));
            if !entry.name.is_empty() {
                set_text(this, PREFERRED_NAME, string::hand_out(&entry.name));
            }
            "NSFileTypeRegular"
        }
        Item::Link(target) => {
            let class = runtime::class_named("NSURL");
            init_link(
                this,
                0,
                runtime::send(class, "fileURLWithPath:", &[string::hand_out(&target)]),
            );
            "NSFileTypeSymbolicLink"
        }
    };
    let changed = (entry.changed != 0).then(|| extras::date(f64::from(entry.changed) - APPLE_START));
    give_first_facts(this, kind, entry.permissions.into(), changed);
}

// ----- What it is -----

pub(super) extern "C" fn is_folder(this: Id, _: Sel) -> bool {
    holds(this, "NSDictionary")
}

extern "C" fn is_file(this: Id, _: Sel) -> bool {
    holds(this, "NSData")
}

extern "C" fn is_link(this: Id, _: Sel) -> bool {
    holds(this, "NSURL")
}

extern "C" fn name(this: Id, _: Sel) -> Id {
    text(this, NAME)
}

extern "C" fn set_name(this: Id, _: Sel, value: Id) {
    set_text(this, NAME, value);
}

pub(super) extern "C" fn preferred_name(this: Id, _: Sel) -> Id {
    text(this, PREFERRED_NAME)
}

extern "C" fn set_preferred_name(this: Id, _: Sel, value: Id) {
    set_text(this, PREFERRED_NAME, value);
}

extern "C" fn facts(this: Id, _: Sel) -> Id {
    text(this, FACTS)
}

extern "C" fn set_facts(this: Id, _: Sel, value: Id) {
    set_text(this, FACTS, value);
}

pub(super) extern "C-unwind" fn file_contents(this: Id, _: Sel) -> Id {
    if !is_file(this, 0) {
        stop_for_kind(this, "regularFileContents");
        return 0;
    }
    held(this)
}

extern "C-unwind" fn link_destination(this: Id, _: Sel) -> Id {
    if !is_link(this, 0) {
        stop_for_kind(this, "symbolicLinkDestinationURL");
        return 0;
    }
    held(this)
}

// ----- The files of a folder -----

pub(super) extern "C-unwind" fn inner_wrappers(this: Id, _: Sel) -> Id {
    if !is_folder(this, 0) {
        stop_for_kind(this, "fileWrappers");
        return 0;
    }
    counted::autorelease(runtime::send(held(this), "copy", &[]))
}

/// The name the file gets in the folder, which differs from its own when that is taken.
pub(super) extern "C-unwind" fn add_wrapper(this: Id, _: Sel, added: Id) -> Id {
    if !is_folder(this, 0) {
        stop_for_kind(this, "addFileWrapper:");
        return 0;
    }
    let preferred = if added == 0 { 0 } else { preferred_name(added, 0) };
    if preferred == 0 || string::get(preferred).is_empty() {
        let reason = "*** -[NSFileWrapper addFileWrapper:]: a preferred filename is needed".to_string();
        collections::raise_named("NSInvalidArgumentException", reason);
        return 0;
    }
    let preferred = string::get(preferred);
    let is_taken = |key: &str| collections::dictionary_named(held(this), key) != 0;
    let mut key = preferred.clone();
    let mut number = 1;
    while is_taken(&key) {
        key = format!("{number}__#$!@%!#__{preferred}");
        number += 1;
    }
    let key = string::hand_out(&key);
    runtime::send(held(this), "setObject:forKey:", &[added, key]);
    key
}

extern "C-unwind" fn add_file(this: Id, selector: Sel, contents: Id, preferred: Id) -> Id {
    let wrapper = counted::autorelease(make_file(contents, None));
    set_text(wrapper, PREFERRED_NAME, preferred);
    add_wrapper(this, selector, wrapper)
}

extern "C-unwind" fn key_for_wrapper(this: Id, _: Sel, wanted: Id) -> Id {
    if !is_folder(this, 0) {
        stop_for_kind(this, "keyForFileWrapper:");
        return 0;
    }
    let mut pairs = collections::dictionary_pairs(held(this)).into_iter();
    pairs.find(|&(_, wrapper)| wrapper == wanted).map_or(0, |(key, _)| key)
}

extern "C-unwind" fn remove_wrapper(this: Id, selector: Sel, removed: Id) {
    let key = key_for_wrapper(this, selector, removed);
    if key != 0 {
        runtime::send(held(this), "removeObjectForKey:", &[key]);
    }
}

// ----- Saving -----

/// Everything the wrapper holds, under the name `key`.
fn entry_of(this: Id, key: String) -> Entry {
    let item = if is_folder(this, 0) {
        let pairs = collections::dictionary_pairs(held(this)).into_iter();
        Item::Folder(pairs.map(|(key, inner)| entry_of(inner, string::get(key))).collect())
    } else if is_link(this, 0) {
        let path = runtime::send(held(this), "relativePath", &[]);
        Item::Link(if path == 0 { String::new() } else { string::get(path) })
    } else {
        Item::File(data::bytes(held(this)))
    };
    let own_facts = facts(this, 0);
    let fact = |name: &str| match own_facts {
        0 => 0,
        all => collections::dictionary_named(all, name),
    };
    let changed = match fact("NSFileModificationDate") {
        0 => 0.0,
        date => super::dates::date_seconds(date) + APPLE_START,
    };
    let permissions = match fact("NSFilePosixPermissions") {
        0 => FILE_PERMISSIONS,
        number => collections::number_as_i64(number),
    };
    Entry {
        name: key,
        item,
        changed: changed as u32,
        permissions: permissions as u32,
    }
}

pub(super) extern "C" fn packed_form(this: Id, _: Sel) -> Id {
    let preferred = preferred_name(this, 0);
    let name = if preferred == 0 {
        String::new()
    } else {
        string::get(preferred)
    };
    let mut entry = entry_of(this, name);
    // Apple keeps no date for a file packed by itself.
    entry.changed = 0;
    counted::autorelease(data::make(&packed::pack(&entry)))
}

extern "C" fn encode_with_coder(this: Id, _: Sel, coder: Id) {
    let form = packed_form(this, 0);
    runtime::send(coder, "encodeObject:forKey:", &[form, string::hand_out(SAVED_FORM_KEY)]);
}

extern "C" fn init_with_coder(this: Id, selector: Sel, coder: Id) -> Id {
    let form = collections::saved_object(coder, SAVED_FORM_KEY, &["NSData"]);
    init_with_packed(this, selector, form)
}
