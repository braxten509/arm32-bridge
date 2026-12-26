//! A bundle's texts with a wording for each number, from its `.stringsdict` files.
//!
//! Used by `super::bundle` when a game asks for a localized text. Uses `super::bundle_languages` for the
//! order of the languages and `core_data::string::make_localized` for the text that remembers its wordings.
//!
//! Main parts, in order: `text`, and the tables, read once.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use super::bundle::bundle_path_of;
use super::bundle_languages::{bundle_order, language_folders};
use crate::apple::core_data::{plist, string};
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Each key's entry with its language.
type Table = HashMap<String, (Id, String)>;

/// The text for `key`, when a `.stringsdict` file has it.
pub(super) fn text(bundle: Id, table: &str, key: &str) -> Option<Id> {
    let table = table_of(bundle, table);
    let (entry, language) = table.get(key)?;
    string::make_localized(*entry, language)
}

fn table_of(bundle: Id, table: &str) -> Arc<Table> {
    static TABLES: OnceLock<Mutex<HashMap<(String, String), Arc<Table>>>> = OnceLock::new();
    let tables = TABLES.get_or_init(Default::default);
    let base = bundle_path_of(bundle);
    let wanted = (base.clone(), table.to_string());
    if let Some(found) = tables.lock().unwrap_or_else(|closed| closed.into_inner()).get(&wanted) {
        return found.clone();
    }
    let read = Arc::new(read_table(bundle, &base, table));
    tables
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .insert(wanted, read.clone());
    read
}

fn read_table(bundle: Id, base: &str, table: &str) -> Table {
    let entries = |path: &Path, parse: fn(&[u8]) -> Option<plist::Value>| match std::fs::read(path)
        .ok()
        .and_then(|bytes| parse(&bytes))
    {
        Some(plist::Value::Dict(entries)) => entries.into_iter().collect(),
        _ => Vec::new(),
    };
    let mut found = Table::new();
    // A plain text in a language the player prefers wins over wordings in a later one.
    let mut plain = HashSet::new();
    let languages = bundle_order(bundle, &language_folders(base), "");
    let folders = languages
        .iter()
        .map(|language| (format!("{base}/{language}.lproj"), language.as_str()));
    for (folder, language) in folders.chain([(base.to_string(), "en")]) {
        let folder = Path::new(&folder);
        for (key, entry) in entries(&folder.join(format!("{table}.stringsdict")), plist::parse) {
            if !plain.contains(&key) && !found.contains_key(&key) {
                let entry = counted::retain(plist::to_immutable_object(&entry));
                let language = if language == "Base" { "en" } else { language };
                found.insert(key, (entry, language.to_string()));
            }
        }
        let words = entries(&folder.join(format!("{table}.strings")), plist::parse_strings);
        plain.extend(words.into_iter().map(|(key, _)| key));
    }
    found
}
