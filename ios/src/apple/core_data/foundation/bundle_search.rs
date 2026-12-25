//! Which bundles there are, and which one a class or a loaded file belongs to.
//!
//! Used by `super::bundle_extras` (`NSBundle` methods). Uses `super::{bundle, bundle_info}`,
//! `crate::loader::images` and `crate::apple_objects`.
//!
//! On a device every loaded framework has its bundle before anyone asks for it by path.
//! Here those of the game's loaded files, and of Apple's frameworks they are linked with,
//! are made when a bundle is looked for by name or the bundles are listed.
//!
//! A 32-bit game has no 64-bit files, so it keeps to the bundles it opened.
//!
//! Main parts, in order: `of_class`, `owns_class`, `listed`, `with_identifier`, and the
//! bundles of loaded files.

use std::path::Path;

use super::bundle::{all_cached_bundles, bundle_for_folder, bundle_path_of, is_main_bundle};
use super::bundle_info::info_for_bundle;
use crate::apple::core_data::{collections, string};
use crate::apple_objects::reflect::is_made_at_runtime;
use crate::apple_objects::runtime::{self, Class, Id};
use crate::loader::images::{self, Dependency, Loaded};
use crate::loader::{self, try_loaded};

const APPLE_FRAMEWORKS: &str = "/System/Library/Frameworks/";
/// Apple frameworks every program has loaded, named or not.
const ALWAYS_LOADED: &[&str] = &["CoreFoundation", "Foundation"];
/// Folder endings that make the folder of a loaded file a bundle.
const BUNDLE_ENDINGS: &[&str] = &["framework", "bundle", "appex"];

/// The bundle of the file `class` came from; the app's own for Apple's classes and those
/// made while running (0 without a 64-bit program).
pub(super) fn of_class(class: Class) -> Id {
    if class == 0 || try_loaded().is_none() {
        return 0;
    }
    match images::image_containing(class) {
        Some(file) => of_file(file),
        None => bundle_for_folder(loader::app_folder(), None).unwrap_or(0),
    }
}

/// Whether the class called `name` is one of `bundle`'s own. Which of Apple's frameworks
/// has a class of ours is not recorded, so each of them answers for all of Apple's.
pub(super) fn owns_class(bundle: Id, name: &str, class: Class) -> bool {
    if try_loaded().is_none() {
        return true;
    }
    if let Some(file) = images::image_containing(class) {
        return of_file(file) == bundle;
    }
    if is_made_at_runtime(class) {
        return is_main_bundle(bundle);
    }
    // A stand-in for a class we lack belongs to nothing.
    bundle_path_of(bundle).starts_with(APPLE_FRAMEWORKS) && runtime::existing_class(name, false).is_some()
}

/// Every bundle that is a framework (`frameworks`) or every other one.
pub(super) fn listed(frameworks: bool) -> Vec<Id> {
    open_loaded();
    all_cached_bundles()
        .into_iter()
        .filter(|&bundle| bundle_path_of(bundle).ends_with(".framework") == frameworks)
        .collect()
}

/// The bundle with this `CFBundleIdentifier` (0: none).
pub(super) fn with_identifier(wanted: &str) -> Id {
    open_loaded();
    let key = string::make("CFBundleIdentifier");
    all_cached_bundles()
        .into_iter()
        .find(|&bundle| {
            let value = collections::dictionary_get(info_for_bundle(bundle), key);
            value != 0 && string::get(value) == wanted
        })
        .unwrap_or(0)
}

/// The bundle of a loaded file: that of the folder it is in.
fn of_file(file: &Loaded) -> Id {
    bundle_for_folder(folder_of(&file.path).to_string(), None).unwrap_or(0)
}

fn folder_of(path: &str) -> &str {
    Path::new(path).parent().and_then(Path::to_str).unwrap_or_default()
}

/// Makes the bundles of what is loaded: the game's frameworks and Apple's.
fn open_loaded() {
    if try_loaded().is_none() {
        return;
    }
    let mut apple: Vec<String> = ALWAYS_LOADED
        .iter()
        .map(|name| format!("{APPLE_FRAMEWORKS}{name}.framework"))
        .collect();
    for file in images::all_images() {
        let folder = folder_of(&file.path);
        let is_bundle = Path::new(folder)
            .extension()
            .and_then(|ending| ending.to_str())
            .is_some_and(|ending| BUNDLE_ENDINGS.contains(&ending));
        // The app's own folder ends in ".app", so it is not taken here.
        if is_bundle {
            of_file(file);
        }
        apple.extend(file.dependencies.iter().filter_map(|dependency| match dependency {
            Dependency::System(path) | Dependency::Layered(path, _) if path.starts_with(APPLE_FRAMEWORKS) => {
                let end = path.find(".framework/")? + ".framework".len();
                Some(path[..end].to_string())
            }
            _ => None,
        }));
    }
    for folder in apple {
        bundle_for_folder(folder, None);
    }
}
