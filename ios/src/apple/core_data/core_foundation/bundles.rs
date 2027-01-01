//! CoreFoundation `CFBundle` resource, Info.plist, localization, and symbol-lookup functions.
//!
//! Used by `super::register` at startup and by `super::plugins` (`CFBundleGetPlugIn`). Bridges
//! directly onto Foundation's `NSBundle` class and its executable loading so apps can locate
//! resources, inspect Info.plist metadata, query localizations, and resolve exported symbols.
//!
//! Uses `super::urls`, `crate::apple::core_data::{collections, plist, string}`,
//! `crate::apple::shared::{counted, type_ids}`, `crate::apple_objects::runtime`, and
//! `crate::apple::core_data::foundation::bundle_loading`.
//!
//! Main parts, in order: architecture/package constants, `register`, bundle path/resource
//! helpers, and the `CFBundle*` C entry points.

use std::path::Path;
use std::sync::OnceLock;

use super::urls::{file_path_of, make_file_url};
use crate::apple::core_data::foundation::bundle_loading;
use crate::apple::core_data::{collections, engine_settings, plist, string, told_version};
use crate::apple::shared::{counted, type_ids};
use crate::apple_objects::runtime::{self, Id};
use crate::loader::symbols::Registry;

const PACKAGE_TYPE_APPL: u32 = u32::from_be_bytes(*b"APPL");
const PACKAGE_CREATOR_UNKNOWN: u32 = u32::from_be_bytes(*b"????");
const ARCH_ARM64: i64 = 0x0100_000C;
const ARCH_ARM: i64 = 0x0000_000C;
const DEFAULT_VERSION_NUMBER: u32 = 0x0100_8000;

static BUNDLE_TYPE_ID: OnceLock<usize> = OnceLock::new();

/// Registers all 49 missing `CFBundle*` C functions and the `CFBundle` runtime type ID.
pub(super) fn register(registry: &mut Registry) {
    let bundle_class = runtime::class_named("NSBundle");
    if bundle_class != 0 {
        BUNDLE_TYPE_ID.set(type_ids::register(bundle_class)).ok();
    }

    registry.function(
        "CFBundleCopyExecutableArchitectures",
        cf_bundle_copy_executable_architectures as usize,
    );
    registry.function(
        "CFBundleCopyExecutableArchitecturesForURL",
        cf_bundle_copy_executable_architectures_for_url as usize,
    );
    registry.function("CFBundleCopyExecutableURL", cf_bundle_copy_executable_url as usize);
    registry.function(
        "_CFBundleCopyBundleURLForExecutableURL",
        cf_bundle_copy_bundle_url_for_executable_url as usize,
    );
    registry.function(
        "CFBundleCopyInfoDictionaryForURL",
        cf_bundle_copy_info_dictionary_for_url as usize,
    );
    registry.function(
        "CFBundleCopyInfoDictionaryInDirectory",
        cf_bundle_copy_info_dictionary_in_directory as usize,
    );
    registry.function("CFBundleCreate", cf_bundle_create as usize);
    registry.function(
        "CFBundleCreateBundlesFromDirectory",
        cf_bundle_create_bundles_from_directory as usize,
    );
    registry.function("CFBundleGetAllBundles", cf_bundle_get_all_bundles as usize);
    registry.function(
        "CFBundleGetBundleWithIdentifier",
        cf_bundle_get_bundle_with_identifier as usize,
    );
    registry.function(
        "CFBundleGetDataPointerForName",
        cf_bundle_get_data_pointer_for_name as usize,
    );
    registry.function(
        "CFBundleGetDataPointersForNames",
        cf_bundle_get_data_pointers_for_names as usize,
    );
    registry.function(
        "CFBundleGetDevelopmentRegion",
        cf_bundle_get_development_region as usize,
    );
    registry.function(
        "CFBundleGetFunctionPointerForName",
        cf_bundle_get_function_pointer_for_name as usize,
    );
    registry.function(
        "CFBundleGetFunctionPointersForNames",
        cf_bundle_get_function_pointers_for_names as usize,
    );
    registry.function("CFBundleGetIdentifier", cf_bundle_get_identifier as usize);
    registry.function("CFBundleGetInfoDictionary", cf_bundle_get_info_dictionary as usize);
    registry.function(
        "CFBundleGetLocalInfoDictionary",
        cf_bundle_get_local_info_dictionary as usize,
    );
    registry.function("CFBundleGetPackageInfo", cf_bundle_get_package_info as usize);
    registry.function(
        "CFBundleGetPackageInfoInDirectory",
        cf_bundle_get_package_info_in_directory as usize,
    );
    registry.function("CFBundleGetPlugIn", cf_bundle_get_plugin as usize);
    registry.function("CFBundleGetTypeID", cf_bundle_get_type_id as usize);
    registry.function(
        "CFBundleGetValueForInfoDictionaryKey",
        cf_bundle_get_value_for_info_key as usize,
    );
    registry.function("CFBundleGetVersionNumber", cf_bundle_get_version_number as usize);
    registry.function("CFBundleIsExecutableLoaded", cf_bundle_is_executable_loaded as usize);
    registry.function("CFBundleLoadExecutable", cf_bundle_load_executable as usize);
    registry.function(
        "CFBundleLoadExecutableAndReturnError",
        cf_bundle_load_executable_and_return_error as usize,
    );
    registry.function("CFBundlePreflightExecutable", cf_bundle_preflight_executable as usize);
    registry.function("CFBundleUnloadExecutable", cf_bundle_unload_executable as usize);
}

pub(super) fn bundle_folder(bundle: Id) -> Option<String> {
    if bundle == 0 {
        return None;
    }
    let path = runtime::send(bundle, "bundlePath", &[]);
    if path == 0 {
        None
    } else {
        Some(string::get(path))
    }
}

fn info_dict_for_directory(directory: &str) -> Id {
    let candidates = [
        format!("{directory}/Info.plist"),
        format!("{directory}/Contents/Info.plist"),
    ];
    for candidate in candidates {
        if let Ok(bytes) = std::fs::read(&candidate) {
            if let Some(mut parsed) = plist::parse(&bytes) {
                if crate::loader::try_app_folder()
                    .is_some_and(|app| app.trim_end_matches('/') == directory.trim_end_matches('/'))
                {
                    told_version::apply(&mut parsed);
                    engine_settings::apply(&mut parsed, directory);
                }
                return plist::to_immutable_object(&parsed);
            }
        }
    }
    collections::dictionary_from(&[])
}

fn lookup_symbol_address(bundle: Id, symbol_name: Id) -> usize {
    if symbol_name == 0 {
        return 0;
    }
    bundle_loading::symbol_address(bundle, &string::get(symbol_name))
}

fn parse_fourcc(text: &str, fallback: u32) -> u32 {
    let bytes = text.as_bytes();
    if bytes.len() >= 4 {
        u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
    } else {
        fallback
    }
}

extern "C" fn cf_bundle_get_type_id() -> usize {
    *BUNDLE_TYPE_ID.get().unwrap_or(&0)
}

extern "C" fn cf_bundle_copy_executable_architectures(_bundle: Id) -> Id {
    collections::array_from(&[collections::number_int(ARCH_ARM64), collections::number_int(ARCH_ARM)])
}

extern "C" fn cf_bundle_copy_executable_architectures_for_url(_url: Id) -> Id {
    cf_bundle_copy_executable_architectures(0)
}

extern "C" fn cf_bundle_copy_executable_url(bundle: Id) -> Id {
    if bundle == 0 {
        return 0;
    }
    let path = runtime::send(bundle, "executablePath", &[]);
    if path == 0 {
        0
    } else {
        make_file_url(&string::get(path), false)
    }
}

/// The bundle folder of a program or library file: the folder it is in, or for a Mac-style
/// layout the folder around "Contents/MacOS" or "Versions/<name>".
extern "C" fn cf_bundle_copy_bundle_url_for_executable_url(url: Id) -> Id {
    let Some(path) = file_path_of(url) else {
        return 0;
    };
    let Some(mut folder) = Path::new(&path).parent() else {
        return 0;
    };
    let name_of = |folder: &Path| folder.file_name().and_then(|name| name.to_str()).map(String::from);
    let parent_name = folder.parent().and_then(name_of);
    let in_versions = parent_name.as_deref() == Some("Versions");
    let in_contents = parent_name.as_deref() == Some("Contents") && name_of(folder).as_deref() == Some("MacOS");
    if in_versions || in_contents {
        folder = folder.parent().and_then(Path::parent).unwrap_or(folder);
    }
    match folder.to_str() {
        Some(folder) if !folder.is_empty() => make_file_url(folder, true),
        _ => 0,
    }
}

extern "C" fn cf_bundle_copy_info_dictionary_for_url(url: Id) -> Id {
    file_path_of(url).map_or_else(
        || collections::dictionary_from(&[]),
        |path| info_dict_for_directory(&path),
    )
}

extern "C" fn cf_bundle_copy_info_dictionary_in_directory(bundle_url: Id) -> Id {
    cf_bundle_copy_info_dictionary_for_url(bundle_url)
}

extern "C" fn cf_bundle_create(_allocator: usize, bundle_url: Id) -> Id {
    let Some(path) = file_path_of(bundle_url) else {
        return 0;
    };
    runtime::send(
        runtime::class_named("NSBundle"),
        "bundleWithPath:",
        &[string::make(&path)],
    )
}

extern "C" fn cf_bundle_create_bundles_from_directory(_allocator: usize, directory_url: Id, bundle_type: Id) -> Id {
    let Some(directory) = file_path_of(directory_url) else {
        return collections::array_from(&[]);
    };
    let suffix = (bundle_type != 0).then(|| string::get(bundle_type));
    let bundles: Vec<Id> = std::fs::read_dir(&directory)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if !path.is_dir() {
                return None;
            }
            if let Some(expected) = suffix.as_deref().filter(|text| !text.is_empty()) {
                if path.extension().and_then(|ext| ext.to_str()) != Some(expected) {
                    return None;
                }
            }
            let text = path.to_str()?;
            let bundle = runtime::send(
                runtime::class_named("NSBundle"),
                "bundleWithPath:",
                &[string::hand_out(text)],
            );
            (bundle != 0).then_some(bundle)
        })
        .collect();
    collections::array_from(&bundles)
}

/// Every open bundle: what `+allBundles` and `+allFrameworks` list between them.
extern "C" fn cf_bundle_get_all_bundles() -> Id {
    let class = runtime::class_named("NSBundle");
    let mut bundles: Vec<Id> = ["allBundles", "allFrameworks"]
        .iter()
        .flat_map(|list| collections::array_items(runtime::send(class, list, &[])))
        .collect();
    let main = runtime::send(class, "mainBundle", &[]);
    if main != 0 && !bundles.contains(&main) {
        bundles.insert(0, main);
    }
    collections::array_from(&bundles)
}

extern "C" fn cf_bundle_get_bundle_with_identifier(bundle_id: Id) -> Id {
    if bundle_id == 0 {
        return 0;
    }
    let class = runtime::class_named("NSBundle");
    let main = runtime::send(class, "mainBundle", &[]);
    let main_id = runtime::send(main, "bundleIdentifier", &[]);
    if main_id != 0 && string::get(main_id) == string::get(bundle_id) {
        main
    } else {
        runtime::send(class, "bundleWithIdentifier:", &[bundle_id])
    }
}

extern "C" fn cf_bundle_get_data_pointer_for_name(bundle: Id, symbol_name: Id) -> usize {
    lookup_symbol_address(bundle, symbol_name)
}

extern "C" fn cf_bundle_get_data_pointers_for_names(bundle: Id, symbol_names: Id, table: *mut usize) {
    if table.is_null() {
        return;
    }
    for (index, name) in collections::array_items(symbol_names).into_iter().enumerate() {
        unsafe { *table.add(index) = lookup_symbol_address(bundle, name) };
    }
}

extern "C" fn cf_bundle_get_development_region(bundle: Id) -> Id {
    let value = cf_bundle_get_value_for_info_key(bundle, string::make("CFBundleDevelopmentRegion"));
    if value != 0 {
        value
    } else {
        string::make("en")
    }
}

extern "C" fn cf_bundle_get_function_pointer_for_name(bundle: Id, function_name: Id) -> usize {
    lookup_symbol_address(bundle, function_name)
}

extern "C" fn cf_bundle_get_function_pointers_for_names(bundle: Id, function_names: Id, table: *mut usize) {
    cf_bundle_get_data_pointers_for_names(bundle, function_names, table);
}

extern "C" fn cf_bundle_get_identifier(bundle: Id) -> Id {
    if bundle == 0 {
        0
    } else {
        runtime::send(bundle, "bundleIdentifier", &[])
    }
}

extern "C" fn cf_bundle_get_info_dictionary(bundle: Id) -> Id {
    if bundle == 0 {
        0
    } else {
        runtime::send(bundle, "infoDictionary", &[])
    }
}

extern "C" fn cf_bundle_get_local_info_dictionary(bundle: Id) -> Id {
    if bundle == 0 {
        0
    } else {
        runtime::send(bundle, "localizedInfoDictionary", &[])
    }
}

extern "C" fn cf_bundle_get_package_info(bundle: Id, package_type: *mut u32, package_creator: *mut u32) {
    let type_value = cf_bundle_get_value_for_info_key(bundle, string::make("CFBundlePackageType"));
    let creator_value = cf_bundle_get_value_for_info_key(bundle, string::make("CFBundleSignature"));
    unsafe {
        if !package_type.is_null() {
            *package_type = if type_value != 0 {
                parse_fourcc(&string::get(type_value), PACKAGE_TYPE_APPL)
            } else {
                PACKAGE_TYPE_APPL
            };
        }
        if !package_creator.is_null() {
            *package_creator = if creator_value != 0 {
                parse_fourcc(&string::get(creator_value), PACKAGE_CREATOR_UNKNOWN)
            } else {
                PACKAGE_CREATOR_UNKNOWN
            };
        }
    }
}

extern "C" fn cf_bundle_get_package_info_in_directory(
    url: Id,
    package_type: *mut u32,
    package_creator: *mut u32,
) -> bool {
    let Some(path) = file_path_of(url) else {
        return false;
    };
    let info = info_dict_for_directory(&path);
    let type_value = collections::dictionary_named(info, "CFBundlePackageType");
    let creator_value = collections::dictionary_named(info, "CFBundleSignature");
    unsafe {
        if !package_type.is_null() {
            *package_type = if type_value != 0 {
                parse_fourcc(&string::get(type_value), PACKAGE_TYPE_APPL)
            } else {
                PACKAGE_TYPE_APPL
            };
        }
        if !package_creator.is_null() {
            *package_creator = if creator_value != 0 {
                parse_fourcc(&string::get(creator_value), PACKAGE_CREATOR_UNKNOWN)
            } else {
                PACKAGE_CREATOR_UNKNOWN
            };
        }
    }
    true
}

extern "C" fn cf_bundle_get_plugin(bundle: Id) -> Id {
    bundle
}

extern "C" fn cf_bundle_get_value_for_info_key(bundle: Id, key: Id) -> Id {
    if bundle == 0 || key == 0 {
        0
    } else {
        runtime::send(bundle, "objectForInfoDictionaryKey:", &[key])
    }
}

extern "C" fn cf_bundle_get_version_number(bundle: Id) -> u32 {
    let value = cf_bundle_get_value_for_info_key(bundle, string::make("CFBundleVersion"));
    if value == 0 {
        return DEFAULT_VERSION_NUMBER;
    }
    let text = string::get(value);
    let mut parts = text.split('.').map(|segment| segment.parse::<u32>().unwrap_or(0));
    let major = parts.next().unwrap_or(1).min(99);
    let minor = parts.next().unwrap_or(0).min(15);
    let patch = parts.next().unwrap_or(0).min(15);
    let major_bcd = ((major / 10) << 4) | (major % 10);
    (major_bcd << 24) | (minor << 20) | (patch << 16) | 0x8000
}

extern "C" fn cf_bundle_is_executable_loaded(bundle: Id) -> bool {
    bundle_loading::is_loaded(bundle)
}

extern "C" fn cf_bundle_load_executable(bundle: Id) -> bool {
    bundle != 0 && bundle_loading::load(bundle).is_ok()
}

extern "C" fn cf_bundle_load_executable_and_return_error(bundle: Id, error: *mut Id) -> bool {
    bundle != 0 && succeeded(bundle_loading::load(bundle).map(drop), error)
}

extern "C" fn cf_bundle_preflight_executable(bundle: Id, error: *mut Id) -> bool {
    bundle != 0 && succeeded(bundle_loading::preflight(bundle), error)
}

/// Whether it worked; a failure's `CFError` goes to the caller, who releases it.
fn succeeded(result: Result<(), bundle_loading::Failure>, error: *mut Id) -> bool {
    match result {
        Ok(()) => true,
        Err(failure) => {
            if !error.is_null() {
                unsafe { *error = counted::retain(failure.error()) };
            }
            false
        }
    }
}

extern "C" fn cf_bundle_unload_executable(_bundle: Id) {}
