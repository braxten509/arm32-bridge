//! Entries of a saved object, read by name: how the game kits take in what Apple's editors saved.
//!
//! Used by `crate::apple::graphics::sprite_kit` and `crate::apple::services::gameplay_kit`. Uses `super::unarchiver`
//! for the archive itself, `crate::apple::core_data::plist` and `crate::apple::graphics::geometry`.
//!
//! Main parts, in order: `Saved` with where it reads from, single values, values with parts, objects, and lists.

use std::sync::Arc;

use super::unarchiver::{
    close_reader, entry_object, entry_real, followed, open_reader, outermost_entries, read_entry, saved_class_name,
    unarchive_quietly,
};
use crate::apple::core_data::collections;
use crate::apple::core_data::plist::{self, Value};
use crate::apple::graphics::geometry::{numbers, Point, Rect, Size};
use crate::apple_objects::runtime::{self, Class, Id};

/// What an archive holds of one object.
#[derive(Clone)]
pub(crate) struct Saved {
    /// 0 when there is nothing to read.
    coder: Id,
    /// Held by everything that still reads an archive opened here.
    open: Option<Arc<Opened>>,
    /// The entries, for a part read without making an object of it; else those of the object being read now.
    part: Option<Value>,
}

/// An archive opened for reading, closed when nobody reads it any more.
struct Opened(Id);

impl Drop for Opened {
    fn drop(&mut self) {
        close_reader(self.0);
    }
}

impl Saved {
    /// The object whose `initWithCoder:` was called with `coder`.
    ///
    /// Only an `NSKeyedUnarchiver` can be asked; there is nothing to read with any other coder.
    pub(crate) fn of(coder: Id) -> Saved {
        let known = runtime::is_kind_of(coder, runtime::class_named("NSKeyedUnarchiver"));
        Saved {
            coder: if known { coder } else { 0 },
            open: None,
            part: (!known).then(|| Value::Dict(Vec::new())),
        }
    }

    /// The outermost entries of an archive, where `classes` stand in for the classes of these names.
    pub(crate) fn open(archive: &[u8], classes: &[(&str, Class)]) -> Option<Saved> {
        let value = plist::parse(archive)?;
        let coder = open_reader(value, classes)?;
        Some(Saved {
            open: Some(Arc::new(Opened(coder))),
            ..Saved::of(coder)
        })
    }

    /// The object that an archive inside another one holds; 0 when it can't be read.
    pub(crate) fn root_of(archive: &[u8]) -> Id {
        plist::parse(archive)
            .and_then(|value| unarchive_quietly(&value))
            .unwrap_or(0)
    }

    /// The outermost entries of the archive this is in.
    pub(crate) fn outermost(&self) -> Saved {
        Saved {
            coder: self.coder,
            open: self.open.clone(),
            part: outermost_entries(self.coder),
        }
    }

    /// The class the object had when it was saved.
    pub(crate) fn class_name(&self) -> String {
        saved_class_name(self.coder, self.part.as_ref()).unwrap_or_default()
    }

    /// The game's own class a node was given in Apple's scene editor: the part of the program it is in, and its name.
    pub(super) fn own_class_name(&self) -> Option<(String, String)> {
        let info = self.pairs("_info");
        let find = |name: &str| info.iter().find(|(key, _)| key == name).map(|(_, value)| value.text());
        let name = find("_PB_previewSKNodeCustomClassName").filter(|name| !name.is_empty())?;
        Some((find("_PB_previewSKNodeCustomModuleName").unwrap_or_default(), name))
    }

    /// An entry as it is written, before it is looked up.
    fn entry(&self, key: &str) -> Option<Value> {
        match &self.part {
            Some(part) => part.get(key).cloned(),
            None => read_entry(self.coder, Some(key.to_string())),
        }
    }

    /// What an entry stands for; `None` when it is missing or nil.
    fn value(&self, key: &str) -> Option<Value> {
        followed(self.coder, self.entry(key)?)
    }

    // ----- Single values -----

    pub(crate) fn has(&self, key: &str) -> bool {
        self.value(key).is_some()
    }

    pub(crate) fn real(&self, key: &str, usual: f64) -> f64 {
        match self.value(key) {
            Some(Value::String(text)) => text.trim().parse().unwrap_or(usual),
            Some(value @ (Value::Integer(_) | Value::Unsigned(_) | Value::Real(_) | Value::Bool(_))) => {
                entry_real(Some(value))
            }
            _ => usual,
        }
    }

    pub(crate) fn whole(&self, key: &str, usual: i64) -> i64 {
        match self.value(key) {
            Some(Value::Integer(number)) => number,
            Some(Value::Unsigned(number)) => number as i64,
            _ => self.real(key, usual as f64) as i64,
        }
    }

    pub(crate) fn flag(&self, key: &str, usual: bool) -> bool {
        self.whole(key, i64::from(usual)) != 0
    }

    /// A text that is not empty.
    pub(crate) fn text(&self, key: &str) -> Option<String> {
        match self.value(key)? {
            Value::String(text) => Some(text).filter(|text| !text.is_empty()),
            _ => None,
        }
    }

    pub(crate) fn bytes(&self, key: &str) -> Option<Vec<u8>> {
        bytes_in(self.value(key)?)
    }

    // ----- Values with parts -----

    /// The numbers of a point, size or box, saved as text like `{1, 2}` or as an `NSValue`.
    fn numbers<const COUNT: usize>(&self, key: &str) -> Option<[f64; COUNT]> {
        written_numbers(self.coder, self.value(key)?)
    }

    pub(crate) fn point(&self, key: &str) -> Option<Point> {
        self.numbers(key).map(|[x, y]| Point { x, y })
    }

    pub(crate) fn size(&self, key: &str) -> Option<Size> {
        self.numbers(key).map(|[width, height]| Size { width, height })
    }

    pub(crate) fn rect(&self, key: &str) -> Option<Rect> {
        self.numbers(key)
            .map(|[x, y, width, height]| Rect::new(x, y, width, height))
    }

    /// A color saved as four entries, `keyR` to `keyA`.
    pub(crate) fn color(&self, key: &str) -> Option<[f64; 4]> {
        let has_color = self.has(&format!("{key}R"));
        has_color.then(|| ["R", "G", "B", "A"].map(|part| self.real(&format!("{key}{part}"), 1.0)))
    }

    /// Another saved object, to be read without making it.
    pub(crate) fn part(&self, key: &str) -> Option<Saved> {
        self.as_part(self.entry(key)?)
    }

    fn as_part(&self, entry: Value) -> Option<Saved> {
        let part = followed(self.coder, entry).filter(|value| matches!(value, Value::Dict(_)))?;
        Some(Saved {
            coder: self.coder,
            open: self.open.clone(),
            part: Some(part),
        })
    }

    /// The whole numbers of a saved list.
    pub(crate) fn wholes(&self, key: &str) -> Vec<i64> {
        let members = self.members_of_list(key);
        members.iter().map(SavedObject::whole).collect()
    }

    /// The members of a saved list, as they are written.
    fn items(&self, key: &str) -> Vec<Value> {
        self.value(key).map_or_else(Vec::new, list_items)
    }

    /// The members of a saved list, to be read without making them.
    pub(crate) fn parts(&self, key: &str) -> Vec<Saved> {
        self.items(key)
            .into_iter()
            .filter_map(|item| self.as_part(item))
            .collect()
    }

    // ----- Objects -----

    /// The object of an entry, made now if it was not before; 0 for none.
    pub(crate) fn object(&self, key: &str) -> Id {
        entry_object(self.coder, self.entry(key))
    }

    /// The objects of a saved list.
    pub(crate) fn objects(&self, key: &str) -> Vec<Id> {
        let made = self
            .items(key)
            .into_iter()
            .map(|item| entry_object(self.coder, Some(item)));
        made.filter(|&object| object != 0).collect()
    }

    /// The members of a saved list, each with what makes its object.
    pub(crate) fn members_of_list(&self, key: &str) -> Vec<SavedObject> {
        self.items(key).into_iter().map(|entry| self.member_of(entry)).collect()
    }

    /// The object of an entry, or an `NSNumber` where a plain number is written; 0 for none.
    pub(crate) fn object_or_number(&self, key: &str) -> Id {
        match self.entry(key) {
            Some(Value::Integer(number)) => collections::number_int(number),
            Some(Value::Unsigned(number)) => collections::number_unsigned(number),
            Some(Value::Real(number)) => collections::number_float(number),
            Some(Value::Bool(flag)) => collections::number_bool(flag),
            entry => entry_object(self.coder, entry),
        }
    }

    /// The entries of a saved dictionary: each key with what makes its object.
    pub(crate) fn pairs(&self, key: &str) -> Vec<(String, SavedObject)> {
        self.part(key).map_or_else(Vec::new, |part| part.members())
    }

    /// The entries of the dictionary that is read here itself.
    pub(crate) fn members(&self) -> Vec<(String, SavedObject)> {
        let [names, entries] = match &self.part {
            Some(part) if part.get("NS.keys").is_none() => ["NS.key", "NS.object"].map(|name| numbered(part, name)),
            _ => ["NS.keys", "NS.objects"].map(|name| self.items(name)),
        };
        let named = names.into_iter().zip(entries);
        named
            .filter_map(|(name, entry)| match followed(self.coder, name)? {
                Value::String(name) => Some((name, self.member_of(entry))),
                _ => None,
            })
            .collect()
    }

    fn member_of(&self, entry: Value) -> SavedObject {
        SavedObject {
            coder: self.coder,
            open: self.open.clone(),
            entry,
        }
    }

    /// One entry of the dictionary that is read here itself.
    pub(crate) fn member(&self, name: &str) -> Option<SavedObject> {
        let members = self.members().into_iter();
        members.filter(|(key, _)| key == name).map(|(_, member)| member).next()
    }
}

/// An object of an archive that need not be made yet.
#[derive(Clone)]
pub(crate) struct SavedObject {
    coder: Id,
    open: Option<Arc<Opened>>,
    entry: Value,
}

impl SavedObject {
    pub(crate) fn make(&self) -> Id {
        entry_object(self.coder, Some(self.entry.clone()))
    }

    pub(crate) fn real(&self) -> f64 {
        entry_real(followed(self.coder, self.entry.clone()))
    }

    pub(crate) fn whole(&self) -> i64 {
        super::unarchiver::entry_integer(followed(self.coder, self.entry.clone()))
    }

    pub(crate) fn bytes(&self) -> Option<Vec<u8>> {
        bytes_in(followed(self.coder, self.entry.clone())?)
    }

    /// The text it is; empty for anything else.
    pub(crate) fn text(&self) -> String {
        match followed(self.coder, self.entry.clone()) {
            Some(Value::String(text)) => text,
            _ => String::new(),
        }
    }

    /// The points of a list of them.
    pub(crate) fn points(&self) -> Vec<Point> {
        let list = followed(self.coder, self.entry.clone()).map_or_else(Vec::new, list_items);
        list.into_iter()
            .filter_map(|item| written_numbers(self.coder, followed(self.coder, item)?))
            .map(|[x, y]| Point { x, y })
            .collect()
    }

    /// The object to be read without making it.
    pub(crate) fn read(&self) -> Option<Saved> {
        let whole = Saved {
            coder: self.coder,
            open: self.open.clone(),
            part: None,
        };
        whole.as_part(self.entry.clone())
    }
}

/// The members a container has one by one, as `NS.object.0`, `NS.object.1` and so on.
pub(super) fn numbered(entries: &Value, name: &str) -> Vec<Value> {
    (0..)
        .map_while(|place| entries.get(&format!("{name}.{place}")).cloned())
        .collect()
}

/// The members of a list: one written as it is, or an `NSArray`.
fn list_items(value: Value) -> Vec<Value> {
    match value {
        Value::Array(list) => list,
        Value::Dict(_) => match value.get("NS.objects") {
            Some(Value::Array(list)) => list.clone(),
            _ => numbered(&value, "NS.object"),
        },
        _ => Vec::new(),
    }
}

/// The bytes of an entry, or of an `NSData`.
fn bytes_in(value: Value) -> Option<Vec<u8>> {
    match value {
        Value::Data(bytes) => Some(bytes),
        Value::Dict(_) => match value.get("NS.data").or_else(|| value.get("NS.bytes"))? {
            Value::Data(bytes) => Some(bytes.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// The numbers in a text, or in an `NSValue` that holds one.
fn written_numbers<const COUNT: usize>(coder: Id, value: Value) -> Option<[f64; COUNT]> {
    match value {
        Value::String(text) => Some(numbers(&text)),
        Value::Dict(entries) => {
            let kinds = ["NS.pointval", "NS.sizeval", "NS.rectval"];
            let (_, held) = entries.into_iter().find(|(name, _)| kinds.contains(&name.as_str()))?;
            match followed(coder, held)? {
                Value::String(text) => Some(numbers(&text)),
                _ => None,
            }
        }
        _ => None,
    }
}
