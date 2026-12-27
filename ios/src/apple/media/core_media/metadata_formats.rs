//! Timed metadata format descriptions: the keys a metadata track may hold.
//!
//! Used by `super::register`. Uses `super::tags::code`, `crate::apple::core_data` and
//! `crate::apple::media::core_video`.
//!
//! Main parts, in order: a key, reading keys from dictionaries and specifications, `register`,
//! the makers, and the questions.

use super::tags::code;
use crate::apple::core_data::{collections, data, string};
use crate::apple::media::core_video::{make_description_part, with_part_ref};
use crate::apple_objects::runtime::Id;
use crate::loader::symbols::Registry;

const PARAMETER_WRONG: i32 = -12710;
const METADATA: u32 = code(b"meta");

/// The extension that holds the keys, each under its local number.
const KEY_TABLE: &str = "MetadataKeyTable";

/// One key of a metadata track, as its dictionary's entries without the local number.
struct Key {
    entries: Vec<(String, Id)>,
}

impl Key {
    fn value(&self, name: &str) -> Id {
        self.entries
            .iter()
            .find(|(found, _)| found == name)
            .map_or(0, |&(_, value)| value)
    }

    fn dictionary(&self, local_id: u32) -> Id {
        let mut pairs: Vec<(Id, Id)> = self
            .entries
            .iter()
            .filter(|(name, _)| name != "MetadataKeyLocalID")
            .map(|(name, value)| (string::hand_out(name), *value))
            .collect();
        pairs.push((
            string::hand_out("MetadataKeyLocalID"),
            collections::number_int(i64::from(local_id)),
        ));
        collections::dictionary_from(&pairs)
    }

    /// The key as `namespace/name`, the form Core Media calls its identifier.
    fn identifier(&self) -> String {
        let space = self.value("MetadataKeyNamespace");
        let space = if collections::is_number(space) {
            let number = collections::number_as_i64(space) as u32;
            number.to_be_bytes().iter().map(|&byte| char::from(byte)).collect()
        } else if space != 0 {
            string::get(space)
        } else {
            String::new()
        };
        let name = self.value("MetadataKeyValue");
        let name = if data::is_data(name) {
            String::from_utf8_lossy(&data::bytes(name)).into_owned()
        } else if name != 0 {
            string::get(name)
        } else {
            String::new()
        };
        format!("{space}/{name}")
    }

    fn from_dictionary(dictionary: Id) -> Option<Key> {
        if !collections::is_dictionary(dictionary) {
            return None;
        }
        let pairs = collections::dictionary_pairs(dictionary);
        let entries = pairs
            .into_iter()
            .map(|(key, value)| (string::get(key), value))
            .collect();
        let key = Key { entries };
        (key.value("MetadataKeyValue") != 0).then_some(key)
    }

    /// Builds a key from a specification, which names it by identifier.
    fn from_specification(specification: Id) -> Option<Key> {
        if !collections::is_dictionary(specification) {
            return None;
        }
        let entry = |name: &str| collections::dictionary_named(specification, name);
        let identifier = entry("MetadataIdentifier");
        let data_type = entry("MetadataDataType");
        if identifier == 0 || data_type == 0 {
            return None;
        }
        let identifier = string::get(identifier);
        let (space, name) = identifier.split_once('/')?;
        let space = <[u8; 4]>::try_from(space.as_bytes()).ok()?;
        let mut entries = vec![
            (
                "MetadataKeyNamespace".to_string(),
                collections::number_int(i64::from(code(&space))),
            ),
            ("MetadataKeyValue".to_string(), data::make(name.as_bytes())),
            ("MetadataKeyDataType".to_string(), data_type),
        ];
        for (from, to) in [
            ("MetadataExtendedLanguageTag", "MetadataKeyLanguageTag"),
            ("MetadataKeySetupData", "MetadataKeySetupData"),
            ("StructuralDependency", "MetadataKeyStructuralDependency"),
        ] {
            let value = entry(from);
            if value != 0 {
                entries.push((to.to_string(), value));
            }
        }
        Some(Key { entries })
    }
}

fn keys_of(list: Id, read: fn(Id) -> Option<Key>) -> Option<Vec<Key>> {
    if list == 0 {
        return Some(Vec::new());
    }
    if !collections::is_array(list) {
        return None;
    }
    collections::array_items(list).into_iter().map(read).collect()
}

/// The keys a description was made with, in the order of their local numbers.
fn keys_in(description: Id) -> Vec<Key> {
    let extensions = with_part_ref(description, |part| part.extensions).unwrap_or(0);
    if extensions == 0 {
        return Vec::new();
    }
    let table = collections::dictionary_named(extensions, KEY_TABLE);
    if !collections::is_dictionary(table) {
        return Vec::new();
    }
    let mut numbered: Vec<(i64, Id)> = collections::dictionary_pairs(table)
        .into_iter()
        .map(|(key, value)| (collections::number_as_i64(key), value))
        .collect();
    numbered.sort_by_key(|&(number, _)| number);
    numbered
        .into_iter()
        .filter_map(|(_, value)| Key::from_dictionary(value))
        .collect()
}

unsafe fn describe(metadata_type: u32, keys: Option<Vec<Key>>, out: *mut Id) -> i32 {
    let (Some(keys), false) = (keys, out.is_null()) else {
        return PARAMETER_WRONG;
    };
    let table: Vec<(Id, Id)> = (1u32..)
        .zip(&keys)
        .map(|(number, key)| (collections::number_int(i64::from(number)), key.dictionary(number)))
        .collect();
    let table = collections::dictionary_from(&table);
    let extensions = collections::dictionary_from(&[(string::hand_out(KEY_TABLE), table)]);
    *out = make_description_part(METADATA, metadata_type, extensions);
    crate::apple::shared::counted::release(table);
    crate::apple::shared::counted::release(extensions);
    0
}

fn metadata_type(description: Id) -> Option<u32> {
    with_part_ref(description, |part| {
        (part.media_type == METADATA).then_some(part.media_subtype)
    })
    .flatten()
}

/// Registers the metadata description functions.
pub(super) fn register(registry: &mut Registry) {
    for (name, function) in [
        ("CMMetadataFormatDescriptionCreateWithKeys", with_keys as usize),
        (
            "CMMetadataFormatDescriptionCreateWithMetadataSpecifications",
            with_specifications as usize,
        ),
        (
            "CMMetadataFormatDescriptionCreateWithMetadataFormatDescriptionAndMetadataSpecifications",
            extended as usize,
        ),
        (
            "CMMetadataFormatDescriptionCreateByMergingMetadataFormatDescriptions",
            merged as usize,
        ),
        ("CMMetadataFormatDescriptionGetKeyWithLocalID", key_with_id as usize),
        ("CMMetadataFormatDescriptionGetIdentifiers", identifiers as usize),
    ] {
        registry.function(name, function);
    }
}

unsafe extern "C" fn with_keys(_allocator: usize, metadata_type: u32, keys: Id, out: *mut Id) -> i32 {
    describe(metadata_type, keys_of(keys, Key::from_dictionary), out)
}

unsafe extern "C" fn with_specifications(
    _allocator: usize,
    metadata_type: u32,
    specifications: Id,
    out: *mut Id,
) -> i32 {
    describe(metadata_type, keys_of(specifications, Key::from_specification), out)
}

unsafe extern "C" fn extended(_allocator: usize, source: Id, specifications: Id, out: *mut Id) -> i32 {
    let (Some(kind), Some(added)) = (metadata_type(source), keys_of(specifications, Key::from_specification)) else {
        return PARAMETER_WRONG;
    };
    let mut keys = keys_in(source);
    keys.extend(added);
    describe(kind, Some(keys), out)
}

unsafe extern "C" fn merged(_allocator: usize, first: Id, second: Id, out: *mut Id) -> i32 {
    let (Some(kind), Some(other)) = (metadata_type(first), metadata_type(second)) else {
        return PARAMETER_WRONG;
    };
    if kind != other {
        return PARAMETER_WRONG;
    }
    let mut keys = keys_in(first);
    keys.extend(keys_in(second));
    describe(kind, Some(keys), out)
}

extern "C" fn key_with_id(description: Id, local_id: u32) -> Id {
    let extensions = with_part_ref(description, |part| part.extensions).unwrap_or(0);
    if extensions == 0 {
        return 0;
    }
    let table = collections::dictionary_named(extensions, KEY_TABLE);
    if !collections::is_dictionary(table) {
        return 0;
    }
    let number = collections::number_int(i64::from(local_id));
    collections::dictionary_get(table, number)
}

/// The list belongs to the description; it is made again only when asked for again.
extern "C" fn identifiers(description: Id) -> Id {
    if metadata_type(description).is_none() {
        return 0;
    }
    let names: Vec<Id> = keys_in(description)
        .iter()
        .map(|key| string::hand_out(&key.identifier()))
        .collect();
    crate::apple::shared::counted::autorelease(collections::array_from(&names))
}
