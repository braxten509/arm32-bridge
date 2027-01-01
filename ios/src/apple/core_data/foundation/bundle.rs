//! `NSBundle`, `CFBundle` lookups, localized `.strings` tables, and app data folders.
//!
//! Used by `super::{bundle_info, bundle_loading, bundle_search, defaults, register,
//! foundation_tests}`, `crate::apple::core_data::keychain`, `crate::apple_system::extra`,
//! `crate::loader::android`, and `crate::apple::screens::views`.
//!
//! Uses `crate::apple::core_data::{collections, plist, string}`, `crate::apple::shared::object`,
//! `crate::apple_objects::runtime`, `crate::apple_system::system_information`, and `crate::loader`.
//!
//! Main parts, in order: folder constants and caches, public `bundle_identifier`/`home`/
//! `register`, resource search, and Objective-C handlers.
//!
//! What each bundle reports from its `Info.plist` (Apple's frameworks included) is in
//! `super::bundle_info`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::bundle_info::{
    bundle_identifier_method, framework_at, info_dictionary, info_for_bundle, object_for_info_key,
};
use super::bundle_languages::{language_folders, language_objects, ordered, resource_places, strings_table};
use crate::apple::core_data::files::locale::language_preferences;
use crate::apple::core_data::{collections, engine_settings, plist, string, told_version};
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::system_information;
use crate::loader;
use crate::loader::symbols::Registry;

const NS_APPLICATION_DIRECTORY: usize = 1;
const NS_LIBRARY_DIRECTORY: usize = 5;
const NS_DOCUMENT_DIRECTORY: usize = 9;
const NS_CACHES_DIRECTORY: usize = 13;
const NS_APPLICATION_SUPPORT_DIRECTORY: usize = 14;
const NS_ALL_APPLICATIONS_DIRECTORY: usize = 100;
const NS_ALL_LIBRARIES_DIRECTORY: usize = 101;
const BUNDLE_INSTANCE_SIZE: usize = 16;
const BUNDLE_PATH_OFFSET: usize = 8;

static INFO: OnceLock<Id> = OnceLock::new();
static MAIN_BUNDLE: OnceLock<Id> = OnceLock::new();

/// Bundles opened by path, cached one per folder as on Apple.
static BUNDLES: Mutex<Option<HashMap<String, Id>>> = Mutex::new(None);

/// Returns `CFBundleIdentifier` from the app's `Info.plist`, or `"unknown.app"` if missing.
pub fn bundle_identifier() -> String {
    let info = info_dictionary_object();
    let value = collections::dictionary_named(info, "CFBundleIdentifier");
    if value == 0 {
        "unknown.app".into()
    } else {
        string::get(value)
    }
}

/// The file or folder `path` names, links followed, if it lies in one of `folders`: the boundary for a path
/// a game or its page hands over.
pub fn lies_in(path: &str, folders: &[Option<String>]) -> Option<PathBuf> {
    let path = std::fs::canonicalize(path).ok()?;
    folders
        .iter()
        .flatten()
        .filter_map(|folder| std::fs::canonicalize(folder).ok())
        .any(|folder| path.starts_with(folder))
        .then_some(path)
}

/// Returns the app's writable home folder (creating `Documents`, `Library/*`, and `tmp`).
pub fn home() -> String {
    static HOME: OnceLock<String> = OnceLock::new();
    HOME.get_or_init(|| {
        let base = std::env::var("IOS_HOME").unwrap_or_else(|_| {
            let data = std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| {
                format!(
                    "{}/.local/share",
                    std::env::var("HOME").unwrap_or_else(|_| "/tmp".into())
                )
            });
            format!("{data}/gamebridge-ios/{}", bundle_identifier())
        });
        for subfolder in [
            "Documents",
            "Library/Preferences",
            "Library/Caches",
            "Library/Application Support",
            "tmp",
        ] {
            let _ = std::fs::create_dir_all(format!("{base}/{subfolder}"));
        }
        crate::log!("app home folder: {base}");
        base
    })
    .clone()
}

/// Returns the folder path list for an `NSSearchPathDirectory` constant.
pub fn search_paths_for_directory(directory: usize) -> Vec<String> {
    let home = home();
    let path = match directory {
        NS_APPLICATION_DIRECTORY | NS_ALL_APPLICATIONS_DIRECTORY => {
            // On iOS `<sandbox>/<Name>.app` sits next to `<sandbox>/Applications`, and early UE3
            // strips `/Applications` to find `<Name>.app`. Anchor to the loaded bundle's parent.
            let root = loader::try_app_folder()
                .and_then(|folder| {
                    Path::new(&folder)
                        .parent()
                        .map(|parent| parent.to_string_lossy().into_owned())
                })
                .filter(|parent| !parent.is_empty())
                .unwrap_or_else(|| home.clone());
            format!("{root}/Applications")
        }
        NS_DOCUMENT_DIRECTORY => format!("{home}/Documents"),
        NS_LIBRARY_DIRECTORY | NS_ALL_LIBRARIES_DIRECTORY => format!("{home}/Library"),
        NS_CACHES_DIRECTORY => format!("{home}/Library/Caches"),
        NS_APPLICATION_SUPPORT_DIRECTORY => format!("{home}/Library/Application Support"),
        7 => "/Users".to_string(),
        8 | 11 | 16 | 20 | 22 => format!(
            "{home}/Library/{}",
            match directory {
                8 => "Documentation",
                11 => "Autosave Information",
                16 => "Input Methods",
                20 => "Printers/PPDs",
                _ => "PreferencePanes",
            }
        ),
        10 => "/System/Library/CoreServices".to_string(),
        12 | 15 | 17 | 18 | 19 | 21 | 102 => format!(
            "{home}/{}",
            match directory {
                12 => "Desktop",
                15 => "Downloads",
                17 => "Movies",
                18 => "Music",
                19 => "Pictures",
                21 => "Public",
                _ => ".Trash",
            }
        ),
        other => {
            crate::log!("NSSearchPathForDirectoriesInDomains: folder kind {other} not known, answered none");
            return Vec::new();
        }
    };
    vec![path]
}

/// Registers folder search C functions, `CFBundle` functions, and the `NSBundle` class.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "NSSearchPathForDirectoriesInDomains",
        search_path_for_directories as usize,
    );
    registry.function("NSHomeDirectory", home_directory as usize);
    registry.function("NSTemporaryDirectory", temporary_directory as usize);
    registry.function("CFBundleGetMainBundle", cf_bundle_get_main_bundle as usize);
    registry.function("CFBundleCopyBundleURL", cf_bundle_copy_bundle_url as usize);

    let bundle = define_class("NSBundle", "NSObject", BUNDLE_INSTANCE_SIZE);
    class_methods(
        bundle,
        &[
            ("mainBundle", main_bundle as usize),
            ("bundleWithPath:", bundle_with_path as usize),
            ("bundleWithURL:", bundle_with_url as usize),
            (
                "preferredLocalizationsFromArray:",
                preferred_localizations_from as usize,
            ),
            (
                "preferredLocalizationsFromArray:forPreferences:",
                preferred_localizations_for as usize,
            ),
        ],
    );
    methods(
        bundle,
        &[
            ("initWithPath:", bundle_init_with_path as usize),
            ("initWithURL:", bundle_init_with_url as usize),
            ("bundlePath", bundle_path as usize),
            ("bundleURL", bundle_url as usize),
            ("resourcePath", bundle_path as usize),
            ("resourceURL", bundle_url as usize),
            ("executablePath", executable_path as usize),
            ("executableURL", executable_url as usize),
            ("bundleIdentifier", bundle_identifier_method as usize),
            ("infoDictionary", info_dictionary as usize),
            ("localizedInfoDictionary", info_dictionary as usize),
            ("objectForInfoDictionaryKey:", object_for_info_key as usize),
            ("pathForResource:ofType:", path_for_resource as usize),
            ("pathForResource:ofType:inDirectory:", path_for_resource_in as usize),
            (
                "pathForResource:ofType:inDirectory:forLocalization:",
                path_for_resource_localized as usize,
            ),
            ("URLForResource:withExtension:", url_for_resource as usize),
            (
                "URLForResource:withExtension:subdirectory:",
                url_for_resource_in as usize,
            ),
            (
                "URLForResource:withExtension:subdirectory:localization:",
                url_for_resource_localized as usize,
            ),
            ("localizedStringForKey:value:table:", localized_string as usize),
            ("preferredLocalizations", preferred_localizations as usize),
            ("localizations", localizations as usize),
            ("pathsForResourcesOfType:inDirectory:", paths_for_resources as usize),
            (
                "pathsForResourcesOfType:inDirectory:forLocalization:",
                paths_for_resources_localized as usize,
            ),
            (
                "URLsForResourcesWithExtension:subdirectory:",
                urls_for_resources as usize,
            ),
            (
                "URLsForResourcesWithExtension:subdirectory:localization:",
                urls_for_resources_localized as usize,
            ),
        ],
    );
    super::bundle_extras::register(bundle);
}

pub(super) fn all_cached_bundles() -> Vec<Id> {
    let mut list = Vec::new();
    if loader::try_loaded().is_some() {
        list.push(main_bundle(0, 0));
    }
    if let Some(table) = BUNDLES.lock().unwrap().as_ref() {
        for &bundle in table.values() {
            if !list.contains(&bundle) {
                list.push(bundle);
            }
        }
    }
    list
}

/// Whether `this` is the app's own bundle (known once the program is loaded).
pub(super) fn is_main_bundle(this: Id) -> bool {
    loader::try_loaded().is_some() && this == main_bundle(0, 0)
}

pub(super) fn bundle_path_of(this: Id) -> String {
    string::get(unsafe { *((this + BUNDLE_PATH_OFFSET) as *const Id) })
}

pub(super) fn file_url_from_path(path: Id) -> Id {
    if path == 0 {
        return 0;
    }
    runtime::send(runtime::class_named("NSURL"), "fileURLWithPath:", &[path])
}

fn app_folder() -> String {
    loader::app_folder()
}

pub(super) fn info_dictionary_object() -> Id {
    *INFO.get_or_init(|| {
        let path = format!("{}/Info.plist", app_folder());
        match std::fs::read(&path).ok().and_then(|bytes| plist::parse(&bytes)) {
            Some(mut value) => {
                told_version::apply(&mut value);
                engine_settings::apply(&mut value, &app_folder());
                plist::to_object(&value)
            }
            None => {
                crate::log!("can't read {path}");
                collections::dictionary_from(&[])
            }
        }
    })
}

fn bundle_for_path(path: Id, fresh: Option<Id>) -> Option<Id> {
    if path == 0 {
        return None;
    }
    bundle_for_folder(string::get(path), fresh)
}

/// Resolves an existing folder, or one of Apple's frameworks, to its cached `NSBundle` (relative
/// paths resolve inside the app folder).
pub(super) fn bundle_for_folder(mut text: String, fresh: Option<Id>) -> Option<Id> {
    if !text.starts_with('/') {
        text = format!("{}/{text}", app_folder());
    }
    while text.len() > 1 && text.ends_with('/') {
        text.pop();
    }
    if !Path::new(&text).is_dir() && framework_at(&text).is_none() {
        return None;
    }
    if loader::try_loaded().is_some() && text == app_folder().trim_end_matches('/') {
        return Some(main_bundle(0, 0));
    }
    let mut guard = BUNDLES.lock().unwrap();
    let object = *guard
        .get_or_insert_with(Default::default)
        .entry(text.clone())
        .or_insert_with(|| {
            let object = fresh.unwrap_or_else(|| runtime::alloc_instance(runtime::class_named("NSBundle")));
            unsafe { *((object + BUNDLE_PATH_OFFSET) as *mut Id) = string::make(&text) };
            object
        });
    Some(object)
}

/// Searches the bundle folder and its `.lproj` subfolders, preferring `~iphone`/`~ipad` variants.
fn find_resource(this: Id, name: Id, kind: Id, folder: Id, localization: Id) -> Option<String> {
    let stem = string::get(name);
    let kind = string::get(kind);
    let kind = kind.trim_start_matches('.');
    let (stem, kind) = if kind.is_empty() {
        // When `ofType:` is nil/empty, insert device suffixes before the extension in `name`.
        match stem.rsplit_once('.') {
            Some((prefix, extension)) if !prefix.is_empty() => (prefix.to_string(), extension.to_string()),
            _ => (stem.clone(), String::new()),
        }
    } else {
        (stem, kind.to_string())
    };
    if stem.is_empty() && kind.is_empty() {
        return None;
    }
    let device = if system_information::device_model().starts_with("iPad") {
        "ipad"
    } else {
        "iphone"
    };
    let filename = |suffix: &str| {
        if kind.is_empty() {
            format!("{stem}{suffix}")
        } else {
            format!("{stem}{suffix}.{kind}")
        }
    };
    let files = [filename(&format!("~{device}")), filename("")];
    let places = resource_places(this, &string::get(folder), &string::get(localization));
    places
        .iter()
        .flat_map(|folder_path| files.iter().map(move |file_name| format!("{folder_path}/{file_name}")))
        .find(|path| Path::new(path).exists())
}

extern "C" fn search_path_for_directories(directory: usize, _domains: usize, _expand: bool) -> Id {
    let items: Vec<Id> = search_paths_for_directory(directory)
        .iter()
        .map(|path| string::hand_out(path))
        .collect();
    collections::array_from(&items)
}

pub(super) extern "C" fn home_directory() -> Id {
    string::make(&home())
}

extern "C" fn temporary_directory() -> Id {
    string::make(&format!("{}/tmp/", home()))
}

extern "C" fn main_bundle(_: Class, _: Sel) -> Id {
    *MAIN_BUNDLE.get_or_init(|| {
        let object = runtime::alloc_instance(runtime::class_named("NSBundle"));
        unsafe { *((object + BUNDLE_PATH_OFFSET) as *mut Id) = string::make(&app_folder()) };
        object
    })
}

extern "C" fn bundle_with_path(_: Class, _: Sel, path: Id) -> Id {
    bundle_for_path(path, None).unwrap_or(0)
}

extern "C" fn bundle_with_url(_: Class, _: Sel, url: Id) -> Id {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    bundle_for_path(path, None).unwrap_or(0)
}

extern "C" fn bundle_init_with_path(this: Id, _: Sel, path: Id) -> Id {
    bundle_for_path(path, Some(this)).unwrap_or(0)
}

extern "C" fn bundle_init_with_url(this: Id, _: Sel, url: Id) -> Id {
    let path = if url == 0 { 0 } else { runtime::send(url, "path", &[]) };
    bundle_for_path(path, Some(this)).unwrap_or(0)
}

extern "C" fn bundle_path(this: Id, _: Sel) -> Id {
    string::make(&bundle_path_of(this))
}

/// `-[NSBundle bundleURL]`: returns a file URL for the bundle's directory.
extern "C" fn bundle_url(this: Id, _: Sel) -> Id {
    file_url_from_path(string::make(&bundle_path_of(this)))
}

/// `CFBundleGetMainBundle`: returns the same object as `+[NSBundle mainBundle]`.
extern "C" fn cf_bundle_get_main_bundle() -> Id {
    main_bundle(0, 0)
}

/// `CFBundleCopyBundleURL`: returns a file URL for `bundle`.
extern "C" fn cf_bundle_copy_bundle_url(bundle: Id) -> Id {
    if bundle == 0 {
        return 0;
    }
    runtime::send(bundle, "bundleURL", &[])
}

/// Where the program of a bundle other than the app's is: `<bundle>/<CFBundleExecutable>`,
/// or without the key a file with the folder's name. Also whether the key named it.
pub(super) fn program_file(this: Id) -> (String, bool) {
    let folder = bundle_path_of(this);
    let name = collections::dictionary_named(info_for_bundle(this), "CFBundleExecutable");
    let (name, named) = if name != 0 {
        (string::get(name), true)
    } else {
        let stem = Path::new(&folder).file_stem().and_then(|stem| stem.to_str());
        (stem.unwrap_or_default().to_string(), false)
    };
    (format!("{folder}/{name}"), named)
}

/// `-[NSBundle executablePath]`: the app's program, or another bundle's (nil when it has no
/// program, like a bundle of pictures).
extern "C" fn executable_path(this: Id, _: Sel) -> Id {
    if is_main_bundle(this) {
        return string::make(&loader::program_path());
    }
    let (path, named) = program_file(this);
    if named || Path::new(&path).is_file() {
        string::make(&path)
    } else {
        0
    }
}

extern "C" fn executable_url(this: Id, selector: Sel) -> Id {
    file_url_from_path(executable_path(this, selector))
}

extern "C" fn path_for_resource(this: Id, _: Sel, name: Id, kind: Id) -> Id {
    find_resource(this, name, kind, 0, 0)
        .map(|path| string::make(&path))
        .unwrap_or(0)
}

extern "C" fn path_for_resource_in(this: Id, _: Sel, name: Id, kind: Id, folder: Id) -> Id {
    find_resource(this, name, kind, folder, 0)
        .map(|path| string::make(&path))
        .unwrap_or(0)
}

extern "C" fn path_for_resource_localized(this: Id, _: Sel, name: Id, kind: Id, folder: Id, localization: Id) -> Id {
    find_resource(this, name, kind, folder, localization)
        .map(|path| string::make(&path))
        .unwrap_or(0)
}

extern "C" fn url_for_resource(this: Id, selector: Sel, name: Id, extension: Id) -> Id {
    file_url_from_path(path_for_resource(this, selector, name, extension))
}

extern "C" fn url_for_resource_in(this: Id, selector: Sel, name: Id, extension: Id, folder: Id) -> Id {
    file_url_from_path(path_for_resource_in(this, selector, name, extension, folder))
}

extern "C" fn url_for_resource_localized(
    this: Id,
    selector: Sel,
    name: Id,
    extension: Id,
    folder: Id,
    localization: Id,
) -> Id {
    file_url_from_path(path_for_resource_localized(
        this,
        selector,
        name,
        extension,
        folder,
        localization,
    ))
}

/// Looks up `key` in `table` (default `"Localizable"`), falling back to `value` or `key`.
extern "C" fn localized_string(this: Id, _: Sel, key: Id, value: Id, table: Id) -> Id {
    let name = Some(string::get(table))
        .filter(|table_name| !table_name.is_empty())
        .unwrap_or_else(|| "Localizable".into());
    if key != 0 {
        if let Some(text) = super::bundle_plurals::text(this, &name, &string::get(key)) {
            return text;
        }
        if let Some(text) = strings_table(this, &name).get(&string::get(key)) {
            return string::make(text);
        }
    }
    if value != 0 && !string::get(value).is_empty() {
        value
    } else {
        key
    }
}

extern "C" fn preferred_localizations(this: Id, _: Sel) -> Id {
    let offered = language_folders(&bundle_path_of(this));
    let choices = super::bundle_languages::bundle_order(this, &offered, "");
    if choices.is_empty() {
        language_objects(&language_preferences())
    } else {
        language_objects(&choices)
    }
}

extern "C" fn localizations(this: Id, _: Sel) -> Id {
    language_objects(&language_folders(&bundle_path_of(this)))
}

extern "C" fn preferred_localizations_from(class: Class, selector: Sel, offered: Id) -> Id {
    preferred_localizations_for(class, selector, offered, 0)
}

extern "C" fn preferred_localizations_for(_: Class, _: Sel, offered: Id, preferences: Id) -> Id {
    let offered: Vec<String> = collections::array_items(offered).into_iter().map(string::get).collect();
    let preferences: Vec<String> = collections::array_items(preferences)
        .into_iter()
        .map(string::get)
        .collect();
    let default_preferences;
    let wanted = if preferences.is_empty() {
        default_preferences = language_preferences();
        &default_preferences
    } else {
        &preferences
    };
    language_objects(&ordered(&offered, wanted, ""))
}

/// Lists all matching resource paths in a bundle folder and its active (or requested) `.lproj` folder.
fn matching_resource_paths(this: Id, kind: Id, folder: Id, localization: Id) -> Vec<Id> {
    let kind = string::get(kind);
    let kind = kind.trim_start_matches('.');
    let places = resource_places(this, &string::get(folder), &string::get(localization));
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    for place in places {
        let Ok(entries) = std::fs::read_dir(&place) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().to_str().map(String::from))
            .collect();
        names.sort();
        for name in names {
            // Multi-part suffixes such as `"uispec.plist"` match the full file ending.
            let matches = kind.is_empty()
                || name
                    .strip_suffix(kind)
                    .and_then(|stem| stem.strip_suffix('.'))
                    .is_some_and(|stem| !stem.is_empty());
            if matches && !name.ends_with(".lproj") && seen.insert(name.clone()) {
                found.push(string::make(&format!("{place}/{name}")));
            }
        }
    }
    found
}

extern "C" fn paths_for_resources(this: Id, _: Sel, kind: Id, folder: Id) -> Id {
    collections::array_from(&matching_resource_paths(this, kind, folder, 0))
}

extern "C" fn paths_for_resources_localized(this: Id, _: Sel, kind: Id, folder: Id, localization: Id) -> Id {
    collections::array_from(&matching_resource_paths(this, kind, folder, localization))
}

extern "C" fn urls_for_resources(this: Id, _: Sel, extension: Id, folder: Id) -> Id {
    let urls: Vec<Id> = matching_resource_paths(this, extension, folder, 0)
        .into_iter()
        .map(file_url_from_path)
        .collect();
    collections::array_from(&urls)
}

extern "C" fn urls_for_resources_localized(this: Id, _: Sel, extension: Id, folder: Id, localization: Id) -> Id {
    let urls: Vec<Id> = matching_resource_paths(this, extension, folder, localization)
        .into_iter()
        .map(file_url_from_path)
        .collect();
    collections::array_from(&urls)
}
