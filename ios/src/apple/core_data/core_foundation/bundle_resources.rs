//! CoreFoundation `CFBundle` resource URL, subdirectory, localization, and resource-map calls.
//!
//! Used by `super::register` at startup to complement `super::bundles` with resource discovery
//! and localization lookups backed by `NSBundle` and the local bundle directory.
//!
//! Uses `super::bundles::bundle_folder`, `super::urls::{file_path_of, make_file_url}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple_objects::runtime`, and
//! `crate::loader::symbols`.
//!
//! Main parts, in order: resource-map constant, `register`, directory scan helpers, and
//! resource/localization `CFBundle*` C entry points.

use std::path::Path;

use super::bundles::bundle_folder;
use super::urls::{file_path_of, make_file_url};
use crate::apple::core_data::{collections, string};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const RESOURCE_MAP_CLOSED: i16 = -1;

/// Registers the 21 resource-lookup and localization `CFBundle*` C functions.
pub(super) fn register(registry: &mut Registry) {
    registry.function(
        "CFBundleCopyBundleLocalizations",
        cf_bundle_copy_bundle_localizations as usize,
    );
    registry.function(
        "CFBundleCopyLocalizationsForPreferences",
        cf_bundle_copy_localizations_for_preferences as usize,
    );
    registry.function(
        "CFBundleCopyLocalizationsForURL",
        cf_bundle_copy_localizations_for_url as usize,
    );
    registry.function("CFBundleCopyLocalizedString", cf_bundle_copy_localized_string as usize);
    registry.function(
        "CFBundleCopyPreferredLocalizationsFromArray",
        cf_bundle_copy_preferred_localizations as usize,
    );
    registry.function("CFBundleCopyResourceURL", cf_bundle_copy_resource_url as usize);
    registry.function(
        "CFBundleCopyResourceURLForLocalization",
        cf_bundle_copy_resource_url_for_localization as usize,
    );
    registry.function(
        "CFBundleCopyResourceURLInDirectory",
        cf_bundle_copy_resource_url_in_directory as usize,
    );
    registry.function(
        "CFBundleCopyResourceURLsOfType",
        cf_bundle_copy_resource_urls_of_type as usize,
    );
    registry.function(
        "CFBundleCopyResourceURLsOfTypeForLocalization",
        cf_bundle_copy_resource_urls_of_type_for_localization as usize,
    );
    registry.function(
        "CFBundleCopyResourceURLsOfTypeInDirectory",
        cf_bundle_copy_resource_urls_of_type_in_directory as usize,
    );
    registry.function(
        "CFBundleCopyResourcesDirectoryURL",
        cf_bundle_copy_resources_directory_url as usize,
    );
    registry.function(
        "CFBundleCopySharedFrameworksURL",
        cf_bundle_copy_shared_frameworks_url as usize,
    );
    registry.function(
        "CFBundleCopySharedSupportURL",
        cf_bundle_copy_shared_support_url as usize,
    );
    registry.function(
        "CFBundleCopySupportFilesDirectoryURL",
        cf_bundle_copy_support_files_directory_url as usize,
    );
    registry.function(
        "CFBundleCopyAuxiliaryExecutableURL",
        cf_bundle_copy_auxiliary_executable_url as usize,
    );
    registry.function(
        "CFBundleCopyBuiltInPlugInsURL",
        cf_bundle_copy_built_in_plugins_url as usize,
    );
    registry.function(
        "CFBundleCopyPrivateFrameworksURL",
        cf_bundle_copy_private_frameworks_url as usize,
    );
    registry.function("CFBundleCloseBundleResourceMap", cf_bundle_close_resource_map as usize);
    registry.function(
        "CFBundleOpenBundleResourceFiles",
        cf_bundle_open_resource_files as usize,
    );
    registry.function("CFBundleOpenBundleResourceMap", cf_bundle_open_resource_map as usize);
}

fn list_localizations_in(directory: &str) -> Id {
    let items: Vec<Id> = std::fs::read_dir(directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().to_str()?.to_string();
            name.strip_suffix(".lproj").map(string::hand_out)
        })
        .collect();
    collections::array_from(&items)
}

fn copy_subpath_url(bundle: Id, subpath: &str, is_directory: bool) -> Id {
    let Some(base) = bundle_folder(bundle) else {
        return 0;
    };
    let joined = if subpath.is_empty() {
        base
    } else {
        format!("{base}/{subpath}")
    };
    make_file_url(&joined, is_directory)
}

fn find_resource_in_directory(
    directory: &str,
    name: Id,
    resource_type: Id,
    subdir: Id,
    localization: Option<&str>,
) -> Id {
    let stem = string::get(name);
    let extension = string::get(resource_type);
    let filename = if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{}", extension.trim_start_matches('.'))
    };
    if filename.is_empty() {
        return 0;
    }
    let folder = string::get(subdir);
    let base = if folder.is_empty() {
        directory.to_string()
    } else {
        format!("{directory}/{folder}")
    };
    let mut candidates = Vec::new();
    if let Some(language) = localization {
        candidates.push(format!("{base}/{language}.lproj/{filename}"));
    }
    candidates.push(format!("{base}/{filename}"));
    for candidate in candidates {
        if Path::new(&candidate).exists() {
            return make_file_url(&candidate, Path::new(&candidate).is_dir());
        }
    }
    0
}

fn list_resources_of_type_in_directory(
    directory: &str,
    resource_type: Id,
    subdir: Id,
    localization: Option<&str>,
) -> Id {
    let extension = string::get(resource_type).trim_start_matches('.').to_string();
    let folder = string::get(subdir);
    let base = if folder.is_empty() {
        directory.to_string()
    } else {
        format!("{directory}/{folder}")
    };
    let target_directory = match localization {
        Some(language) => format!("{base}/{language}.lproj"),
        None => base,
    };
    let urls: Vec<Id> = std::fs::read_dir(&target_directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if !extension.is_empty() && path.extension().and_then(|ext| ext.to_str()) != Some(extension.as_str()) {
                return None;
            }
            let text = path.to_str()?;
            Some(make_file_url(text, path.is_dir()))
        })
        .collect();
    collections::array_from(&urls)
}

extern "C" fn cf_bundle_copy_bundle_localizations(bundle: Id) -> Id {
    if bundle == 0 {
        return collections::array_from(&[]);
    }
    let list = runtime::send(bundle, "localizations", &[]);
    collections::array_from(&collections::array_items(list))
}

extern "C" fn cf_bundle_copy_localizations_for_preferences(localizations: Id, preferences: Id) -> Id {
    let result = runtime::send(
        runtime::class_named("NSBundle"),
        "preferredLocalizationsFromArray:forPreferences:",
        &[localizations, preferences],
    );
    collections::array_from(&collections::array_items(result))
}

extern "C" fn cf_bundle_copy_localizations_for_url(url: Id) -> Id {
    file_path_of(url).map_or_else(|| collections::array_from(&[]), |path| list_localizations_in(&path))
}

extern "C" fn cf_bundle_copy_localized_string(bundle: Id, key: Id, value: Id, table_name: Id) -> Id {
    if bundle == 0 {
        return if value != 0 {
            string::make(&string::get(value))
        } else {
            string::make(&string::get(key))
        };
    }
    let found = runtime::send(bundle, "localizedStringForKey:value:table:", &[key, value, table_name]);
    string::make(&string::get(found))
}

extern "C" fn cf_bundle_copy_preferred_localizations(localizations: Id) -> Id {
    let result = runtime::send(
        runtime::class_named("NSBundle"),
        "preferredLocalizationsFromArray:",
        &[localizations],
    );
    collections::array_from(&collections::array_items(result))
}

extern "C" fn cf_bundle_copy_resource_url(bundle: Id, name: Id, resource_type: Id, subdir: Id) -> Id {
    if bundle == 0 {
        return 0;
    }
    let path = runtime::send(
        bundle,
        "pathForResource:ofType:inDirectory:",
        &[name, resource_type, subdir],
    );
    if path == 0 {
        0
    } else {
        let resolved = string::get(path);
        make_file_url(&resolved, Path::new(&resolved).is_dir())
    }
}

extern "C" fn cf_bundle_copy_resource_url_for_localization(
    bundle: Id,
    name: Id,
    resource_type: Id,
    subdir: Id,
    localization: Id,
) -> Id {
    let Some(base) = bundle_folder(bundle) else {
        return 0;
    };
    let language = (localization != 0).then(|| string::get(localization));
    let direct = find_resource_in_directory(&base, name, resource_type, subdir, language.as_deref());
    if direct != 0 {
        direct
    } else {
        cf_bundle_copy_resource_url(bundle, name, resource_type, subdir)
    }
}

extern "C" fn cf_bundle_copy_resource_url_in_directory(bundle_url: Id, name: Id, resource_type: Id, subdir: Id) -> Id {
    file_path_of(bundle_url).map_or(0, |path| {
        find_resource_in_directory(&path, name, resource_type, subdir, None)
    })
}

extern "C" fn cf_bundle_copy_resource_urls_of_type(bundle: Id, resource_type: Id, subdir: Id) -> Id {
    if bundle == 0 {
        return collections::array_from(&[]);
    }
    let paths = runtime::send(bundle, "pathsForResourcesOfType:inDirectory:", &[resource_type, subdir]);
    let urls: Vec<Id> = collections::array_items(paths)
        .into_iter()
        .map(|entry| {
            let text = string::get(entry);
            make_file_url(&text, Path::new(&text).is_dir())
        })
        .collect();
    collections::array_from(&urls)
}

extern "C" fn cf_bundle_copy_resource_urls_of_type_for_localization(
    bundle: Id,
    resource_type: Id,
    subdir: Id,
    localization: Id,
) -> Id {
    let Some(base) = bundle_folder(bundle) else {
        return collections::array_from(&[]);
    };
    let language = (localization != 0).then(|| string::get(localization));
    list_resources_of_type_in_directory(&base, resource_type, subdir, language.as_deref())
}

extern "C" fn cf_bundle_copy_resource_urls_of_type_in_directory(bundle_url: Id, resource_type: Id, subdir: Id) -> Id {
    file_path_of(bundle_url).map_or_else(
        || collections::array_from(&[]),
        |path| list_resources_of_type_in_directory(&path, resource_type, subdir, None),
    )
}

extern "C" fn cf_bundle_copy_resources_directory_url(bundle: Id) -> Id {
    copy_subpath_url(bundle, "", true)
}

extern "C" fn cf_bundle_copy_shared_frameworks_url(bundle: Id) -> Id {
    copy_subpath_url(bundle, "SharedFrameworks", true)
}

extern "C" fn cf_bundle_copy_shared_support_url(bundle: Id) -> Id {
    copy_subpath_url(bundle, "SharedSupport", true)
}

extern "C" fn cf_bundle_copy_support_files_directory_url(bundle: Id) -> Id {
    copy_subpath_url(bundle, "", true)
}

extern "C" fn cf_bundle_copy_auxiliary_executable_url(bundle: Id, executable_name: Id) -> Id {
    if executable_name == 0 {
        return 0;
    }
    copy_subpath_url(bundle, &string::get(executable_name), false)
}

extern "C" fn cf_bundle_copy_built_in_plugins_url(bundle: Id) -> Id {
    copy_subpath_url(bundle, "PlugIns", true)
}

extern "C" fn cf_bundle_copy_private_frameworks_url(bundle: Id) -> Id {
    copy_subpath_url(bundle, "Frameworks", true)
}

extern "C" fn cf_bundle_close_resource_map(_bundle: Id, _reference_number: i16) {}

extern "C" fn cf_bundle_open_resource_files(
    _bundle: Id,
    reference_number: *mut i16,
    localized_reference_number: *mut i16,
) -> i32 {
    unsafe {
        if !reference_number.is_null() {
            *reference_number = RESOURCE_MAP_CLOSED;
        }
        if !localized_reference_number.is_null() {
            *localized_reference_number = RESOURCE_MAP_CLOSED;
        }
    }
    0
}

extern "C" fn cf_bundle_open_resource_map(_bundle: Id) -> i16 {
    RESOURCE_MAP_CLOSED
}
