//! Notes a game or the system hangs on video and sample buffers: `CVBuffer` and `CM` attachments.
//!
//! Used by `super::register` and `super::lifetime` (`forget`). Uses
//! `crate::apple::core_data::{collections, string}` and `crate::apple::shared::counted`.
//!
//! Main parts, in order: the table, `register`, `forget`, and the C functions.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

/// The mode of notes that go along when a buffer is made from another.
const SHOULD_PROPAGATE: u32 = 1;

struct Note {
    key: Id,
    name: String,
    value: Id,
    mode: u32,
}

static NOTES: Mutex<Option<HashMap<Id, Vec<Note>>>> = Mutex::new(None);

/// Registers the attachment functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CVBufferSetAttachment", set_one as usize),
        ("CVBufferGetAttachment", get_one as usize),
        ("CVBufferCopyAttachment", copy_one as usize),
        ("CVBufferHasAttachment", has_one as usize),
        ("CVBufferRemoveAttachment", remove_one as usize),
        ("CVBufferRemoveAllAttachments", remove_all as usize),
        ("CVBufferGetAttachments", get_all as usize),
        ("CVBufferCopyAttachments", copy_all as usize),
        ("CVBufferSetAttachments", set_all as usize),
        ("CVBufferPropagateAttachments", propagate as usize),
        ("CMSetAttachment", set_one as usize),
        ("CMGetAttachment", get_one as usize),
        ("CMRemoveAttachment", remove_one as usize),
        ("CMRemoveAllAttachments", remove_all as usize),
        ("CMSetAttachments", set_all as usize),
        ("CMPropagateAttachments", propagate as usize),
        ("CMCopyDictionaryOfAttachments", copy_dictionary as usize),
    ] {
        registry.function(name, function);
    }
}

fn notes() -> MutexGuard<'static, Option<HashMap<Id, Vec<Note>>>> {
    NOTES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn release_notes(gone: Vec<Note>) {
    for note in gone {
        counted::release(note.key);
        counted::release(note.value);
    }
}

/// The text a program attached to `buffer` under the key whose text is `name`.
pub fn note_text(buffer: Id, name: &str) -> Option<String> {
    let value = {
        let table = notes();
        let list = table.as_ref()?.get(&buffer)?;
        list.iter().find(|note| note.name == name)?.value
    };
    Some(string::get(value))
}

/// Lets go of a dead buffer's notes.
pub(super) fn forget(buffer: Id) {
    let gone = notes().as_mut().and_then(|table| table.remove(&buffer));
    release_notes(gone.unwrap_or_default());
}

extern "C" fn set_one(buffer: Id, key: Id, value: Id, mode: u32) {
    if buffer == 0 || key == 0 {
        return;
    }
    remove_one(buffer, key);
    if value == 0 {
        return;
    }
    counted::retain(key);
    counted::retain(value);
    let name = string::get(key);
    let note = Note { key, name, value, mode };
    notes()
        .get_or_insert_with(HashMap::new)
        .entry(buffer)
        .or_default()
        .push(note);
}

/// For our own code: the attachment called `name`, not retained.
pub(crate) fn find(buffer: Id, name: &str) -> Option<Id> {
    let table = notes();
    let list = table.as_ref()?.get(&buffer)?;
    list.iter().find(|note| note.name == name).map(|note| note.value)
}

/// For our own code: sets the attachment called `name`; the buffer keeps its own reference.
pub(crate) fn attach(buffer: Id, name: &str, value: Id, mode: u32) {
    let key = string::make(name);
    set_one(buffer, key, value, mode);
    counted::release(key);
}

unsafe extern "C" fn get_one(buffer: Id, key: Id, mode: *mut u32) -> Id {
    if key == 0 {
        return 0;
    }
    let name = string::get(key);
    let found = notes()
        .as_ref()
        .and_then(|table| table.get(&buffer))
        .and_then(|list| list.iter().find(|note| note.name == name))
        .map(|note| (note.value, note.mode));
    if !mode.is_null() {
        *mode = found.map_or(0, |(_, mode)| mode);
    }
    found.map_or(0, |(value, _)| value)
}

unsafe extern "C" fn copy_one(buffer: Id, key: Id, mode: *mut u32) -> Id {
    counted::retain(get_one(buffer, key, mode))
}

extern "C" fn has_one(buffer: Id, key: Id) -> bool {
    unsafe { get_one(buffer, key, std::ptr::null_mut()) != 0 }
}

extern "C" fn remove_one(buffer: Id, key: Id) {
    if key == 0 {
        return;
    }
    let name = string::get(key);
    let mut gone = Vec::new();
    if let Some(list) = notes().as_mut().and_then(|table| table.get_mut(&buffer)) {
        if let Some(place) = list.iter().position(|note| note.name == name) {
            gone.push(list.remove(place));
        }
    }
    release_notes(gone);
}

extern "C" fn remove_all(buffer: Id) {
    forget(buffer);
}

fn listed(buffer: Id, mode: u32) -> Vec<(Id, Id)> {
    let table = notes();
    let list = table.as_ref().and_then(|table| table.get(&buffer));
    list.map_or_else(Vec::new, |list| {
        let wanted = list.iter().filter(|note| note.mode == mode);
        wanted.map(|note| (note.key, note.value)).collect()
    })
}

/// The notes of one mode, or nil when there are none.
extern "C" fn copy_all(buffer: Id, mode: u32) -> Id {
    let list = listed(buffer, mode);
    if list.is_empty() {
        return 0;
    }
    collections::dictionary_from(&list)
}

extern "C" fn get_all(buffer: Id, mode: u32) -> Id {
    match copy_all(buffer, mode) {
        0 => 0,
        dictionary => counted::autorelease(dictionary),
    }
}

extern "C" fn copy_dictionary(_allocator: usize, buffer: Id, mode: u32) -> Id {
    copy_all(buffer, mode)
}

extern "C" fn set_all(buffer: Id, attachments: Id, mode: u32) {
    if attachments == 0 {
        return;
    }
    for (key, value) in collections::dictionary_pairs(attachments) {
        set_one(buffer, key, value, mode);
    }
}

pub(crate) extern "C" fn propagate(from: Id, to: Id) {
    for (key, value) in listed(from, SHOULD_PROPAGATE) {
        set_one(to, key, value, SHOULD_PROPAGATE);
    }
}
