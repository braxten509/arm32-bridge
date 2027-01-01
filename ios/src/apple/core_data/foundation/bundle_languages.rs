//! Which of a bundle's languages is used first, for its files and its tables of words.
//!
//! Used by `super::bundle`. Uses `crate::apple::core_data::files::locale` for the wanted languages and
//! `super::bundle_info` for the one the game was written in.
//!
//! Main parts, in order: `ordered`, `bundle_order`, the language folders, `resource_places`, and
//! `strings_table`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use super::bundle::bundle_path_of;
use super::bundle_info::info_for_bundle;
use crate::apple::core_data::files::locale::{language_preferences, localization_tag};
use crate::apple::core_data::{collections, plist, string};
use crate::apple_objects::runtime::Id;

/// Matches each preferred dialect, then its parent language, before the next preference.
pub(super) fn ordered(offered: &[String], wanted: &[String], development: &str) -> Vec<String> {
    let tags: Vec<String> = offered.iter().map(|name| localization_tag(name)).collect();
    let mut choices = Vec::new();
    let mut add = |tag: String| {
        let mut local = tag.as_str();
        loop {
            if let Some(index) = tags.iter().position(|candidate| candidate == local) {
                if !choices.contains(&offered[index]) {
                    choices.push(offered[index].clone());
                }
                break;
            }
            if let Some((parent, _)) = local.rsplit_once('-') {
                local = parent;
            } else {
                // Prefer an exact language before any regional variant of that language.
                if let Some(index) = tags.iter().position(|candidate| {
                    candidate
                        .strip_prefix(local)
                        .is_some_and(|suffix| suffix.starts_with('-'))
                }) {
                    if !choices.contains(&offered[index]) {
                        choices.push(offered[index].clone());
                    }
                }
                break;
            }
        }
    };
    for name in wanted {
        add(localization_tag(name));
    }
    add(localization_tag(development));
    add("base".into());
    if choices.is_empty() {
        choices.extend(offered.first().cloned());
    }
    choices
}

type StringsTables = HashMap<(String, String), Arc<HashMap<String, String>>>;
static TABLES: OnceLock<Mutex<StringsTables>> = OnceLock::new();

/// Clears cached `.strings` tables after the device language changes at runtime.
pub fn clear_strings_cache() {
    if let Some(tables) = TABLES.get() {
        tables.lock().unwrap_or_else(|closed| closed.into_inner()).clear();
    }
}

pub(super) fn bundle_order(bundle: Id, offered: &[String], requested: &str) -> Vec<String> {
    let info = info_for_bundle(bundle);
    let development = string::get(collections::dictionary_named(info, "CFBundleDevelopmentRegion"));
    if requested.is_empty() {
        ordered(offered, &language_preferences(), &development)
    } else {
        ordered(offered, &[requested.to_string()], &development)
    }
}

pub(super) fn language_objects(names: &[String]) -> Id {
    collections::array_from(&names.iter().map(|name| string::hand_out(name)).collect::<Vec<_>>())
}

/// Lists the localization directories once per bundle or resource directory.
pub(super) fn language_folders(place: &str) -> Arc<Vec<String>> {
    type Folders = HashMap<String, Arc<Vec<String>>>;
    static FOUND: OnceLock<Mutex<Folders>> = OnceLock::new();
    let found = FOUND.get_or_init(Default::default);
    if let Some(languages) = found.lock().unwrap_or_else(|closed| closed.into_inner()).get(place) {
        return languages.clone();
    }
    let mut languages: Vec<String> = std::fs::read_dir(place)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            if !entry.path().is_dir() {
                return None;
            }
            Some(entry.file_name().to_str()?.strip_suffix(".lproj")?.to_string())
        })
        .collect();
    languages.sort();
    let languages = Arc::new(languages);
    found
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .insert(place.to_string(), languages.clone());
    languages
}

/// Both `language.lproj/Subfolder` and the older `Subfolder/language.lproj` layout occur.
pub(super) fn resource_places(bundle: Id, folder: &str, requested: &str) -> Vec<String> {
    let base = bundle_path_of(bundle);
    let place = if folder.is_empty() {
        base.clone()
    } else {
        format!("{base}/{folder}")
    };
    let mut languages = language_folders(&base).as_ref().clone();
    for name in language_folders(&place).iter() {
        if !languages.contains(name) {
            languages.push(name.clone());
        }
    }
    let mut places = vec![place.clone()];
    for language in bundle_order(bundle, &languages, requested) {
        if !folder.is_empty() {
            places.push(format!("{base}/{language}.lproj/{folder}"));
        }
        places.push(format!("{place}/{language}.lproj"));
    }
    places
}

/// Reads each table once, filling missing keys from the same language fallback order.
pub(super) fn strings_table(bundle: Id, table: &str) -> Arc<HashMap<String, String>> {
    let tables = TABLES.get_or_init(Default::default);
    let base = bundle_path_of(bundle);
    let wanted = (base.clone(), table.to_string());
    if let Some(found) = tables.lock().unwrap_or_else(|closed| closed.into_inner()).get(&wanted) {
        return found.clone();
    }
    let folders = bundle_order(bundle, &language_folders(&base), "")
        .into_iter()
        .map(|language| format!("{base}/{language}.lproj"))
        .chain([base.clone()]);
    let mut words = HashMap::new();
    for folder in folders {
        let path = Path::new(&folder).join(format!("{table}.strings"));
        if let Some(plist::Value::Dict(entries)) =
            std::fs::read(path).ok().and_then(|bytes| plist::parse_strings(&bytes))
        {
            for (key, entry) in entries {
                if let plist::Value::String(text) = entry {
                    words.entry(key).or_insert(text);
                }
            }
        }
    }
    let words = Arc::new(words);
    tables
        .lock()
        .unwrap_or_else(|closed| closed.into_inner())
        .insert(wanted, words.clone());
    words
}
