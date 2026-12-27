//! SafariServices modern classes, content blockers, reading list, and prewarming.
//!
//! Used by `super::register`. Adds `SFAddToHomeScreenInfo`, `SFContentBlocker*`,
//! `SFSafariExtension*`, `SFSafariSettings`, `SFSafariViewController*`, `SSReadingList`, and
//! missing `SFSafariViewController` properties and prewarming class methods.
//!
//! Uses `crate::apple::core_data::string`, `crate::apple::shared`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: `Described` tables, `register`, and custom async/reading-list methods.

use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::described::Answer::{Fill, Nothing, Shared};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{call_block, BlockHeader};

const CLASSES: &[Described] = &[
    Described {
        name: "SFAddToHomeScreenInfo",
        properties: &[("manifest", Strong), ("websiteCookies", Copied)],
        of_object: &[("initWithManifest:", Fill(&["manifest"]))],
        ..BARE
    },
    Described {
        name: "SFContentBlockerState",
        properties: &[("enabled", Flag(false))],
        ..BARE
    },
    Described {
        name: "SFContentBlockerManager",
        ..BARE
    },
    Described {
        name: "SFSafariExtensionState",
        properties: &[("enabled", Flag(false))],
        ..BARE
    },
    Described {
        name: "SFSafariExtensionManager",
        ..BARE
    },
    Described {
        name: "SFSafariSettings",
        ..BARE
    },
    Described {
        name: "SFSafariViewControllerActivityButton",
        properties: &[("templateImage", Strong), ("extensionIdentifier", Copied)],
        of_object: &[(
            "initWithTemplateImage:extensionIdentifier:",
            Fill(&["templateImage", "extensionIdentifier"]),
        )],
        ..BARE
    },
    Described {
        name: "SFSafariViewControllerPrewarmingToken",
        of_object: &[("invalidate", Nothing)],
        ..BARE
    },
    Described {
        name: "SFSafariViewControllerDataStore",
        of_class: &[("defaultDataStore", Shared)],
        ..BARE
    },
    Described {
        name: "SSReadingList",
        of_class: &[("defaultReadingList", Shared)],
        ..BARE
    },
];

const EXTENSIONS: &[Described] = &[Described {
    name: "SFSafariViewController",
    properties: &[("preferredBarTintColor", Strong), ("preferredControlTintColor", Strong)],
    ..BARE
}];

/// Registers SafariServices modern classes and methods.
pub(super) fn register() {
    describe(CLASSES);
    extend(EXTENSIONS);
    register_custom_methods();
}

fn register_custom_methods() {
    let blocker = runtime::class_named("SFContentBlockerManager");
    if blocker != 0 {
        class_methods(
            blocker,
            &[
                (
                    "reloadContentBlockerWithIdentifier:completionHandler:",
                    complete_nil_error as usize,
                ),
                (
                    "getStateOfContentBlockerWithIdentifier:completionHandler:",
                    blocker_get_state as usize,
                ),
            ],
        );
    }

    let extension = runtime::class_named("SFSafariExtensionManager");
    if extension != 0 {
        class_methods(
            extension,
            &[(
                "getStateOfExtensionWithIdentifier:completionHandler:",
                extension_get_state as usize,
            )],
        );
    }

    let settings = runtime::class_named("SFSafariSettings");
    if settings != 0 {
        class_methods(
            settings,
            &[
                (
                    "openExtensionsSettingsForIdentifiers:completionHandler:",
                    complete_nil_error as usize,
                ),
                (
                    "openExportBrowsingDataSettingsWithCompletionHandler:",
                    complete_single_error as usize,
                ),
            ],
        );
    }

    let safari = runtime::class_named("SFSafariViewController");
    if safari != 0 {
        class_methods(safari, &[("prewarmConnectionsToURLs:", safari_prewarm_urls as usize)]);
    }

    let store = runtime::class_named("SFSafariViewControllerDataStore");
    if store != 0 {
        methods(
            store,
            &[("clearWebsiteDataWithCompletionHandler:", complete_void as usize)],
        );
    }

    let reading_list = runtime::class_named("SSReadingList");
    if reading_list != 0 {
        class_methods(reading_list, &[("supportsURL:", reading_list_supports_url as usize)]);
        methods(
            reading_list,
            &[(
                "addReadingListItemWithURL:title:previewText:error:",
                reading_list_add_item as usize,
            )],
        );
    }
}

extern "C" fn complete_void(_this: Id, _: Sel, completion: usize) {
    if completion != 0 {
        unsafe { call_block(completion) };
    }
}

extern "C" fn complete_single_error(_class: Class, _: Sel, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0);
    }
}

extern "C" fn complete_nil_error(_class: Class, _: Sel, _identifier: Id, completion: usize) {
    if completion != 0 {
        let invoke: extern "C" fn(usize, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, 0);
    }
}

extern "C" fn blocker_get_state(_class: Class, _: Sel, _identifier: Id, completion: usize) {
    if completion != 0 {
        let state = runtime::send(
            runtime::alloc_instance(runtime::class_named("SFContentBlockerState")),
            "init",
            &[],
        );
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, state, 0);
        counted::release(state);
    }
}

extern "C" fn extension_get_state(_class: Class, _: Sel, _identifier: Id, completion: usize) {
    if completion != 0 {
        let state = runtime::send(
            runtime::alloc_instance(runtime::class_named("SFSafariExtensionState")),
            "init",
            &[],
        );
        let invoke: extern "C" fn(usize, Id, Id) =
            unsafe { std::mem::transmute((*(completion as *const BlockHeader)).invoke) };
        invoke(completion, state, 0);
        counted::release(state);
    }
}

extern "C" fn safari_prewarm_urls(_class: Class, _: Sel, _urls: Id) -> Id {
    counted::autorelease(runtime::send(
        runtime::alloc_instance(runtime::class_named("SFSafariViewControllerPrewarmingToken")),
        "init",
        &[],
    ))
}

extern "C" fn reading_list_supports_url(_class: Class, _: Sel, url: Id) -> bool {
    if url == 0 || !runtime::responds(url, "scheme") {
        return false;
    }
    let scheme = string::get(runtime::send(url, "scheme", &[])).to_ascii_lowercase();
    matches!(scheme.as_str(), "http" | "https")
}

extern "C" fn reading_list_add_item(
    _this: Id,
    _: Sel,
    url: Id,
    _title: Id,
    _preview_text: Id,
    error_out: *mut Id,
) -> bool {
    if reading_list_supports_url(0, 0, url) {
        return true;
    }
    if !error_out.is_null() {
        let error = crate::apple::services::extras::error(
            "SSReadingListErrorDomain",
            1,
            "URL scheme is not supported by Reading List.",
        );
        unsafe { *error_out = counted::autorelease(error) };
    }
    false
}
