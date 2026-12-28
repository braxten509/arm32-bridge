//! Saved games (`GKSavedGame`) of the signed-in player, one file each in the game's own container.
//!
//! Used by `super::start`. Uses `super::store` for the files, `core_data::plist` for their form and
//! `super::super::answer_later`.
//!
//! A game saved again under a name takes the old one's place. There is only this phone, so two saves
//! of one name never stand against each other.
//!
//! Main parts, in order: `install`, the files, saving and listing, deleting, and loading a save's bytes.

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use super::{failure, items, list, made, store, text, too_early, words};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::services::extras;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

use super::super::{answer_later, answered_at_once};

const FOLDER: &str = "saved-games";
const ENDING: &str = "save";
/// The longest name, in bytes: a file is named after it, two letters for each byte.
const LONGEST_NAME: usize = 120;
const NAME: &str = "name";
const DEVICE: &str = "deviceName";
const DATE: &str = "modificationDate";

/// One writer at a time, so that two never fill the same unfinished file.
static WRITING: Mutex<()> = Mutex::new(());

pub(super) fn install() {
    methods(
        runtime::class_named("GKLocalPlayer"),
        &[
            ("saveGameData:withName:completionHandler:", save_game as usize),
            ("fetchSavedGamesWithCompletionHandler:", fetch as usize),
            ("deleteSavedGamesWithName:completionHandler:", delete as usize),
            (
                "resolveConflictingSavedGames:withData:completionHandler:",
                resolve as usize,
            ),
        ],
    );
    methods(
        runtime::class_named("GKSavedGame"),
        &[("loadDataWithCompletionHandler:", load_data as usize)],
    );
}

fn folder() -> PathBuf {
    store::folder().join(FOLDER)
}

fn file_of(name: &str) -> PathBuf {
    let hex: String = name.bytes().map(|byte| format!("{byte:02x}")).collect();
    folder().join(format!("{hex}.{ENDING}"))
}

fn bytes_of(data: Id) -> Vec<u8> {
    if data == 0 {
        return Vec::new();
    }
    let start = runtime::send(data, "bytes", &[]) as *const u8;
    let length = runtime::send(data, "length", &[]);
    if start.is_null() {
        return Vec::new();
    }
    // SAFETY: an `NSData` holds `length` bytes from `bytes` on.
    unsafe { std::slice::from_raw_parts(start, length) }.to_vec()
}

fn saved_object(name: &str, device: &str, date: f64) -> Id {
    let saved = made("GKSavedGame");
    property_set_object(saved, NAME, text(name));
    property_set_object(saved, DEVICE, text(device));
    property_set_object(saved, DATE, super::date(date));
    saved
}

/// Writes one saved game and gives the object that stands for it, or the error.
fn write(name: &str, data: Id) -> Result<Id, Id> {
    if let Some(error) = too_early() {
        return Err(error);
    }
    if name.is_empty() || name.len() > LONGEST_NAME || answered_at_once::holds_nothing(data) {
        return Err(failure(super::INVALID_PARAMETER));
    }
    let device = runtime::send(runtime::class_named("UIDevice"), "currentDevice", &[]);
    let device = words(runtime::send(device, "name", &[]));
    let date = extras::now_since_2001();
    let entry = store::dictionary(vec![
        ("name", Value::String(name.to_string())),
        ("device", Value::String(device.clone())),
        ("date", Value::Real(date)),
        ("data", Value::Data(bytes_of(data))),
    ]);
    let written = {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        store::replace(&file_of(name), &plist::to_binary(&entry))
    };
    match written {
        Ok(()) => Ok(saved_object(name, &device, date)),
        Err(error) => {
            crate::log!("Game Center: can't save a game: {error}");
            Err(failure(super::COMMUNICATIONS_FAILURE))
        }
    }
}

extern "C" fn save_game(_: Id, _: Sel, data: Id, name: Id, handler: usize) {
    if answered_at_once::holds_nothing(data) {
        return answered_at_once::answer_now(handler, 0, failure(super::INVALID_PARAMETER));
    }
    match write(&words(name), data) {
        Ok(saved) => answer_later(handler, [saved, 0]),
        Err(error) => answer_later(handler, [0, error]),
    }
}

extern "C" fn fetch(_: Id, _: Sel, handler: usize) {
    if let Some(error) = too_early() {
        return answer_later(handler, [0, error]);
    }
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder())
        .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default();
    paths.retain(|path| path.extension().is_some_and(|ending| ending == ENDING));
    paths.sort();
    let saved: Vec<Id> = paths
        .iter()
        .filter_map(|path| {
            let entry = store::read(path)?;
            let name = store::word(entry.get("name"))?;
            let device = store::word(entry.get("device")).unwrap_or_default();
            Some(saved_object(name, device, store::number(entry.get("date"))))
        })
        .collect();
    answer_later(handler, [list(&saved), 0]);
}

/// Needs no player signed in, as on an iPhone.
extern "C" fn delete(_: Id, _: Sel, name: Id, handler: usize) {
    let name = words(name);
    let error = if name.is_empty() {
        failure(super::INVALID_PARAMETER)
    } else {
        let removed = {
            let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
            std::fs::remove_file(file_of(&name))
        };
        match removed {
            // Deleting what is not there leaves things as asked.
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                crate::log!("Game Center: can't delete a saved game: {error}");
                failure(super::COMMUNICATIONS_FAILURE)
            }
            _ => 0,
        }
    };
    answer_later(handler, [error]);
}

extern "C" fn resolve(_: Id, _: Sel, games: Id, data: Id, handler: usize) {
    let first = items(games).first().copied().unwrap_or(0);
    let name = if first == 0 {
        String::new()
    } else {
        words(runtime::send(first, NAME, &[]))
    };
    match write(&name, data) {
        Ok(saved) => answer_later(handler, [list(&[saved]), 0]),
        Err(error) => answer_later(handler, [0, error]),
    }
}

extern "C" fn load_data(this: Id, _: Sel, handler: usize) {
    let name = words(property_get(this, NAME).unwrap_or(0) as Id);
    let entry = store::read(&file_of(&name));
    let bytes = entry.as_ref().and_then(|entry| match entry.get("data") {
        Some(Value::Data(bytes)) => Some(bytes),
        _ => None,
    });
    match bytes {
        Some(bytes) => {
            let data = runtime::send(
                runtime::class_named("NSData"),
                "dataWithBytes:length:",
                &[bytes.as_ptr() as usize, bytes.len()],
            );
            answer_later(handler, [data, 0]);
        }
        None => answer_later(handler, [0, failure(super::INVALID_PARAMETER)]),
    }
}
