//! Extended `NSBundle` class and instance lookup, lifecycle, and subfolder methods.
//!
//! Companion module called by `super::bundle::register` so `bundle.rs` stays under the file-size
//! limit. Leaves `-loadNibNamed:owner:options:` to `crate::apple::screens::nib::loader`.
//!
//! Uses `super::{bundle, bundle_info, bundle_loading, bundle_search, notifications}`,
//! `crate::apple::core_data::{collections, string}`, `crate::apple::shared::{object, stubs}`
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: architecture constant, `register`, subfolder path helper, class lookup
//! handlers, and instance metadata/lifecycle handlers.

use std::path::Path;

use super::bundle::{bundle_path_of, file_url_from_path};
use super::bundle_info::info_for_bundle;
use super::bundle_loading;
use super::bundle_search;
use super::notifications::post;
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Mach-O `CPU_TYPE_ARM` identifier for `executableArchitectures`.
const CPU_TYPE_ARM: i64 = 12;

/// Attaches extended `NSBundle` class and instance methods.
pub(super) fn register(bundle: Class) {
    class_methods(
        bundle,
        &[
            ("bundleForClass:", bundle_for_class as usize),
            ("bundleWithIdentifier:", bundle_with_identifier as usize),
            ("allBundles", all_bundles as usize),
            ("allFrameworks", all_frameworks as usize),
            ("pathForResource:ofType:inDirectory:", class_path_for_resource as usize),
            (
                "URLForResource:withExtension:subdirectory:inBundleWithURL:",
                class_url_for_resource as usize,
            ),
            (
                "URLsForResourcesWithExtension:subdirectory:inBundleWithURL:",
                class_urls_for_resources as usize,
            ),
        ],
    );
    methods(
        bundle,
        &[
            ("isLoaded", is_loaded as usize),
            ("load", load as usize),
            ("loadAndReturnError:", load_and_return_error as usize),
            ("preflightAndReturnError:", preflight_and_return_error as usize),
            ("unload", stubs::return_false as usize),
            ("principalClass", principal_class as usize),
            ("classNamed:", class_named as usize),
            ("developmentLocalization", development_localization as usize),
            ("executableArchitectures", executable_architectures as usize),
            ("appStoreReceiptURL", app_store_receipt_url as usize),
            ("builtInPlugInsPath", plugins_path as usize),
            ("builtInPlugInsURL", plugins_url as usize),
            ("privateFrameworksPath", frameworks_path as usize),
            ("privateFrameworksURL", frameworks_url as usize),
            ("sharedFrameworksPath", shared_frameworks_path as usize),
            ("sharedFrameworksURL", shared_frameworks_url as usize),
            ("sharedSupportPath", shared_support_path as usize),
            ("sharedSupportURL", shared_support_url as usize),
            ("pathForAuxiliaryExecutable:", path_for_auxiliary as usize),
            ("URLForAuxiliaryExecutable:", url_for_auxiliary as usize),
        ],
    );
}

fn subfolder_path(this: Id, relative: &str) -> Id {
    let base = bundle_path_of(this);
    string::make(&format!("{base}/{relative}"))
}

extern "C" fn bundle_for_class(_: Class, _: Sel, target_class: Class) -> Id {
    bundle_search::of_class(target_class)
}

extern "C" fn bundle_with_identifier(_class: Class, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        0
    } else {
        bundle_search::with_identifier(&string::get(identifier))
    }
}

extern "C" fn all_bundles(_class: Class, _: Sel) -> Id {
    collections::array_from(&bundle_search::listed(false))
}

extern "C" fn all_frameworks(_class: Class, _: Sel) -> Id {
    collections::array_from(&bundle_search::listed(true))
}

extern "C" fn class_path_for_resource(class: Class, _: Sel, name: Id, kind: Id, directory: Id) -> Id {
    let target = runtime::send(class, "bundleWithPath:", &[directory]);
    if target == 0 {
        return 0;
    }
    runtime::send(target, "pathForResource:ofType:", &[name, kind])
}

extern "C" fn class_url_for_resource(
    class: Class,
    _: Sel,
    name: Id,
    extension: Id,
    subdirectory: Id,
    bundle_url: Id,
) -> Id {
    let target = runtime::send(class, "bundleWithURL:", &[bundle_url]);
    if target == 0 {
        return 0;
    }
    runtime::send(
        target,
        "URLForResource:withExtension:subdirectory:",
        &[name, extension, subdirectory],
    )
}

extern "C" fn class_urls_for_resources(class: Class, _: Sel, extension: Id, subdirectory: Id, bundle_url: Id) -> Id {
    let target = runtime::send(class, "bundleWithURL:", &[bundle_url]);
    if target == 0 {
        return 0;
    }
    runtime::send(
        target,
        "URLsForResourcesWithExtension:subdirectory:",
        &[extension, subdirectory],
    )
}

extern "C" fn is_loaded(this: Id, _: Sel) -> bool {
    bundle_loading::is_loaded(this)
}

extern "C" fn load(this: Id, selector: Sel) -> bool {
    load_and_return_error(this, selector, std::ptr::null_mut())
}

extern "C" fn load_and_return_error(this: Id, _: Sel, error: *mut Id) -> bool {
    match bundle_loading::load(this) {
        Ok(classes) => {
            if let Some(classes) = classes {
                let key = string::make("NSLoadedClasses");
                let info = collections::dictionary_from(&[(key, collections::array_from(&classes))]);
                post("NSBundleDidLoadNotification", this, info);
            }
            true
        }
        Err(failure) => report(&failure, error),
    }
}

extern "C" fn preflight_and_return_error(this: Id, _: Sel, error: *mut Id) -> bool {
    match bundle_loading::preflight(this) {
        Ok(()) => true,
        Err(failure) => report(&failure, error),
    }
}

fn report(failure: &bundle_loading::Failure, error: *mut Id) -> bool {
    if !error.is_null() {
        unsafe { *error = failure.error() };
    }
    false
}

extern "C" fn principal_class(this: Id, selector: Sel) -> Class {
    if !load(this, selector) {
        return 0;
    }
    bundle_loading::principal_class(this)
}

extern "C" fn class_named(this: Id, selector: Sel, name: Id) -> Class {
    if name == 0 || !load(this, selector) {
        return 0;
    }
    let name = string::get(name);
    let class = runtime::class_named(&name);
    if class != 0 && bundle_search::owns_class(this, &name, class) {
        class
    } else {
        0
    }
}

extern "C" fn development_localization(this: Id, _: Sel) -> Id {
    let info = info_for_bundle(this);
    let value = collections::dictionary_get(info, string::make("CFBundleDevelopmentRegion"));
    if value != 0 && !string::get(value).is_empty() {
        value
    } else {
        string::make("en")
    }
}

extern "C" fn executable_architectures(_this: Id, _: Sel) -> Id {
    collections::array_from(&[collections::number_int(CPU_TYPE_ARM)])
}

extern "C" fn app_store_receipt_url(this: Id, _: Sel) -> Id {
    let base = bundle_path_of(this);
    let parent = Path::new(&base)
        .parent()
        .map(|folder| folder.to_string_lossy().into_owned())
        .unwrap_or(base);
    file_url_from_path(string::make(&format!("{parent}/StoreKit/receipt")))
}

extern "C" fn plugins_path(this: Id, _: Sel) -> Id {
    subfolder_path(this, "PlugIns")
}

extern "C" fn plugins_url(this: Id, selector: Sel) -> Id {
    file_url_from_path(plugins_path(this, selector))
}

extern "C" fn frameworks_path(this: Id, _: Sel) -> Id {
    subfolder_path(this, "Frameworks")
}

extern "C" fn frameworks_url(this: Id, selector: Sel) -> Id {
    file_url_from_path(frameworks_path(this, selector))
}

extern "C" fn shared_frameworks_path(this: Id, _: Sel) -> Id {
    subfolder_path(this, "SharedFrameworks")
}

extern "C" fn shared_frameworks_url(this: Id, selector: Sel) -> Id {
    file_url_from_path(shared_frameworks_path(this, selector))
}

extern "C" fn shared_support_path(this: Id, _: Sel) -> Id {
    subfolder_path(this, "SharedSupport")
}

extern "C" fn shared_support_url(this: Id, selector: Sel) -> Id {
    file_url_from_path(shared_support_path(this, selector))
}

extern "C" fn path_for_auxiliary(this: Id, _: Sel, executable_name: Id) -> Id {
    if executable_name == 0 {
        return 0;
    }
    let candidate = format!("{}/{}", bundle_path_of(this), string::get(executable_name));
    if Path::new(&candidate).exists() {
        string::make(&candidate)
    } else {
        0
    }
}

extern "C" fn url_for_auxiliary(this: Id, selector: Sel, executable_name: Id) -> Id {
    file_url_from_path(path_for_auxiliary(this, selector, executable_name))
}
