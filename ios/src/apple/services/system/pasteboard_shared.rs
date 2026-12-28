//! Named pasteboards in files, so that one maker's apps, each in its own process, see the same ones.
//!
//! Used by `pasteboard`. Uses `shared_folder` (the maker's folder, on the phone only), `core_data::{collections,
//! plist, string}` and UIKit's `UIImage` and Foundation's `NSURL` for what is not a property list.
//!
//! A board's file holds its items and change count. Text, data, numbers and lists are kept as they are, links by
//! their text and pictures as PNG; anything else stays in the app that put it there.
//!
//! Main parts, in order: where a board is, writing, reading what another app wrote, and removing.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};

use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::{counted, shared_folder};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols;

/// The phone's own board, which stays in each app.
const GENERAL: &str = "com.apple.UIKit.pboard.general";
/// What a kept value is: a property list, a link's text, or a picture's PNG bytes.
const LIST: &str = "p";
const LINK: &str = "u";
const PICTURE: &str = "i";

/// Each board's file as it was when last read or written here.
static SEEN: LazyLock<Mutex<HashMap<String, (i64, i64, u64, u64)>>> = LazyLock::new(Mutex::default);

fn file_of(name: &str) -> Option<PathBuf> {
    let shared = shared_folder::on_phone() && name != GENERAL;
    shared.then(|| shared_folder::path("pasteboards", &format!("{name}.plist")))
}

/// Whether another app made this board.
pub(super) fn exists(name: &str) -> bool {
    file_of(name).is_some_and(|file| file.is_file())
}

fn seen(name: &str, stamp: (i64, i64, u64, u64)) -> bool {
    let mut seen = SEEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    seen.insert(name.to_string(), stamp) == Some(stamp)
}

fn png_of(image: Id) -> Option<Vec<u8>> {
    let (address, _) = symbols::lookup("_UIImagePNGRepresentation")?;
    // SAFETY: `NSData *UIImagePNGRepresentation(UIImage *)`.
    let pack: extern "C" fn(Id) -> Id = unsafe { std::mem::transmute(address) };
    match pack(image) {
        0 => None,
        bytes => Some(data::bytes(bytes)),
    }
}

fn kept(value: Id) -> Option<Value> {
    let is = |class: &str| runtime::is_kind_of(value, runtime::class_named(class));
    let (tag, content) = if is("NSURL") {
        let text = runtime::send(value, "absoluteString", &[]);
        (LINK, Value::String(string::get(text)))
    } else if is("UIImage") {
        (PICTURE, Value::Data(png_of(value)?))
    } else {
        (LIST, plist::from_object(value)?)
    };
    Some(Value::Array(vec![Value::String(tag.to_string()), content]))
}

/// The object a kept value stands for, lent to the caller.
fn object_of(value: &Value) -> Option<Id> {
    let Value::Array(parts) = value else { return None };
    let [Value::String(tag), content] = parts.as_slice() else {
        return None;
    };
    let made = match (tag.as_str(), content) {
        (LINK, Value::String(text)) => {
            let class = runtime::class_named("NSURL");
            runtime::send(class, "URLWithString:", &[string::hand_out(text)])
        }
        (PICTURE, Value::Data(bytes)) => {
            let bytes = counted::autorelease(data::make(bytes));
            runtime::send(runtime::class_named("UIImage"), "imageWithData:", &[bytes])
        }
        (LIST, list) => counted::autorelease(plist::to_immutable_object(list)),
        _ => 0,
    };
    (made != 0).then_some(made)
}

/// Writes a board's items (an array of dictionaries from kind to value, or 0) for the maker's other apps.
pub(super) fn write(name: &str, items: Id, count: u64) {
    let Some(file) = file_of(name) else { return };
    let entries: Vec<Value> = collections::array_items(items)
        .into_iter()
        .map(|item| {
            let pairs = collections::dictionary_pairs(item);
            let pairs = pairs.into_iter();
            Value::Dict(
                pairs
                    .filter_map(|(kind, value)| Some((string::get(kind), kept(value)?)))
                    .collect(),
            )
        })
        .collect();
    let board = Value::Dict(vec![
        ("count".to_string(), Value::Integer(count as i64)),
        ("items".to_string(), Value::Array(entries)),
    ]);
    let Some(_held) = shared_folder::lock(&file) else {
        crate::log!("pasteboard: {name} is busy, and keeps what another app put there");
        return;
    };
    match shared_folder::write_atomically(&file, &plist::to_binary(&board), 0o600) {
        Ok(()) => {
            seen(name, shared_folder::stamp(&file));
        }
        Err(error) => crate::log!("pasteboard: {name} can't be shared: {error}"),
    }
}

/// The items and change count, when another app wrote the board since it was last seen here. The items are lent.
pub(super) fn newer(name: &str) -> Option<(Id, u64)> {
    let file = file_of(name)?;
    let stamp = shared_folder::stamp(&file);
    if stamp.2 == 0 || seen(name, stamp) {
        return None;
    }
    let board = plist::parse(&std::fs::read(&file).ok()?)?;
    let Some(Value::Array(entries)) = board.get("items") else {
        return None;
    };
    let count = match board.get("count") {
        Some(Value::Integer(count)) => u64::try_from(*count).unwrap_or(0),
        _ => 0,
    };
    let items: Vec<Id> = entries
        .iter()
        .filter_map(|entry| match entry {
            Value::Dict(pairs) => Some(pairs),
            _ => None,
        })
        .map(|pairs| {
            let pairs: Vec<(Id, Id)> = pairs
                .iter()
                .filter_map(|(kind, value)| Some((string::hand_out(kind), object_of(value)?)))
                .collect();
            counted::autorelease(collections::dictionary_from(&pairs))
        })
        .collect();
    Some((collections::array_autoreleased(&items), count))
}

pub(super) fn remove(name: &str) {
    if let Some(file) = file_of(name) {
        let _ = std::fs::remove_file(file);
    }
}
