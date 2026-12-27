//! `WKWebExtensionContext`: an extension with the permissions it was given, and what it may reach.
//!
//! Used by `super` and the controller. Uses `super::{extension, match_patterns}` and
//! `NSNotificationCenter` for permission news.
//!
//! Main parts, in order: `register`, making a context, permission statuses, setting them, access
//! questions and the rest of the context.

mod permissions;

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::call_block_later_releasing;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::extension::all_pattern_texts;
use super::{items_of, keep_new, part, CONTEXT_ERRORS};

/// `WKWebExtensionContextErrorNoBackgroundContent` and `...BackgroundContentFailedToLoad`.
const NO_BACKGROUND: isize = 4;
const BACKGROUND_FAILED: isize = 5;

pub(super) fn register() {
    let class = define_class("WKWebExtensionContext", "NSObject", 8);
    class_methods(class, &[("contextForExtension:", context_for as usize)]);
    methods(
        class,
        &[
            ("initForExtension:", init_for as usize),
            ("webExtension", web_extension as usize),
            ("webExtensionController", controller as usize),
            ("isLoaded", not_loaded as usize),
            ("errors", errors as usize),
            ("baseURL", base_url as usize),
            ("setBaseURL:", set_base_url as usize),
            ("uniqueIdentifier", unique_identifier as usize),
            ("setUniqueIdentifier:", set_unique_identifier as usize),
            ("isInspectable", inspectable as usize),
            ("setInspectable:", set_inspectable as usize),
            ("inspectionName", inspection_name as usize),
            ("setInspectionName:", set_inspection_name as usize),
            ("unsupportedAPIs", unsupported as usize),
            ("setUnsupportedAPIs:", set_unsupported as usize),
            ("webViewConfiguration", no_configuration as usize),
            ("optionsPageURL", options_url as usize),
            ("overrideNewTabPageURL", new_tab_url as usize),
            ("hasInjectedContent", has_injected as usize),
            ("hasInjectedContentForURL:", injected_for as usize),
            ("hasContentModificationRules", has_rules as usize),
            ("loadBackgroundContentWithCompletionHandler:", load_background as usize),
            ("openWindows", open_windows as usize),
            ("focusedWindow", focused_window as usize),
            ("openTabs", open_tabs as usize),
        ],
    );
    permissions::register(class);
}

fn made_for(context: Id, extension: Id) -> Id {
    property_set_object(context, "webExtension", extension);
    let uuid = runtime::send(runtime::class_named("NSUUID"), "UUID", &[]);
    let identifier = runtime::send(uuid, "UUIDString", &[]);
    property_set_object(context, "uniqueIdentifier", identifier);
    let address = format!("webkit-extension://{}/", string::get(identifier).to_ascii_lowercase());
    let url = crate::apple::services::web_kit::url_of(&address);
    property_set_object(context, "baseURL", url);
    context
}

extern "C" fn context_for(_: Class, _: Sel, extension: Id) -> Id {
    made_for(
        crate::apple::services::web_kit::autoreleased("WKWebExtensionContext"),
        extension,
    )
}

extern "C" fn init_for(this: Id, _: Sel, extension: Id) -> Id {
    made_for(this, extension)
}

extern "C" fn web_extension(this: Id, _: Sel) -> Id {
    part(this, "webExtension")
}

extern "C" fn controller(this: Id, _: Sel) -> Id {
    part(this, "controller")
}

extern "C" fn not_loaded(_: Id, _: Sel) -> bool {
    false
}

extern "C" fn errors(_: Id, _: Sel) -> Id {
    collections::array_autoreleased(&[])
}

extern "C" fn base_url(this: Id, _: Sel) -> Id {
    part(this, "baseURL")
}

extern "C" fn set_base_url(this: Id, _: Sel, url: Id) {
    property_set_object(this, "baseURL", url);
}

extern "C" fn unique_identifier(this: Id, _: Sel) -> Id {
    part(this, "uniqueIdentifier")
}

extern "C" fn set_unique_identifier(this: Id, _: Sel, identifier: Id) {
    property_set_object(this, "uniqueIdentifier", identifier);
}

extern "C" fn inspectable(this: Id, _: Sel) -> bool {
    property_get(this, "inspectable") == Some(1)
}

extern "C" fn set_inspectable(this: Id, _: Sel, value: u8) {
    property_set(this, "inspectable", u64::from(value != 0));
}

extern "C" fn inspection_name(this: Id, _: Sel) -> Id {
    part(this, "inspectionName")
}

extern "C" fn set_inspection_name(this: Id, _: Sel, name: Id) {
    property_set_object(this, "inspectionName", name);
}

extern "C" fn unsupported(this: Id, _: Sel) -> Id {
    match part(this, "unsupportedAPIs") {
        0 => super::set_of(&[]),
        set => set,
    }
}

extern "C" fn set_unsupported(this: Id, _: Sel, set: Id) {
    property_set_object(this, "unsupportedAPIs", set);
}

extern "C" fn no_configuration(_: Id, _: Sel) -> Id {
    0
}

/// An address inside the extension, for a file the manifest names.
fn page_url(context: Id, file: Id) -> Id {
    if file == 0 {
        return 0;
    }
    let base = crate::apple::services::web_kit::address_of(part(context, "baseURL"));
    let file = string::get(file);
    crate::apple::services::web_kit::url_of(&format!("{base}{}", file.trim_start_matches('/')))
}

fn manifest_entry(context: Id, names: &[&str]) -> Id {
    let manifest = part(part(context, "webExtension"), "manifest");
    names
        .iter()
        .fold(manifest, |found, name| collections::dictionary_named(found, name))
}

extern "C" fn options_url(this: Id, _: Sel) -> Id {
    let file = match manifest_entry(this, &["options_ui", "page"]) {
        0 => manifest_entry(this, &["options_page"]),
        file => file,
    };
    page_url(this, file)
}

extern "C" fn new_tab_url(this: Id, _: Sel) -> Id {
    page_url(this, manifest_entry(this, &["chrome_url_overrides", "newtab"]))
}

extern "C" fn has_injected(this: Id, _: Sel) -> bool {
    manifest_entry(this, &["content_scripts"]) != 0
}

extern "C" fn injected_for(this: Id, _: Sel, url: Id) -> bool {
    let scripts = collections::array_items(manifest_entry(this, &["content_scripts"]));
    scripts.into_iter().any(|script| {
        collections::array_items(collections::dictionary_named(script, "matches"))
            .into_iter()
            .any(|text| {
                let pattern = super::match_patterns::pattern_object(&string::get(text));
                super::match_patterns::url_matches(pattern, url, 0)
            })
    })
}

extern "C" fn has_rules(this: Id, _: Sel) -> bool {
    manifest_entry(this, &["declarative_net_request"]) != 0
}

/// Nothing can be loaded, so there is no background content to start either.
extern "C" fn load_background(this: Id, _: Sel, handler: usize) {
    let (code, text) = if manifest_entry(this, &["background"]) == 0 {
        (NO_BACKGROUND, "The extension has no background content")
    } else {
        (BACKGROUND_FAILED, "Web extensions can't run on this device")
    };
    let error = crate::apple::services::extras::error(CONTEXT_ERRORS, code, text);
    call_block_later_releasing(handler, [error, 0, 0], vec![error]);
}

extern "C" fn open_windows(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&items_of(part(this, "controller"), "openWindows"))
}

extern "C" fn focused_window(this: Id, _: Sel) -> Id {
    part(part(this, "controller"), "focusedWindow")
}

extern "C" fn open_tabs(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&items_of(part(this, "controller"), "openTabs"))
}

/// Every address pattern the manifest names, as patterns.
pub(super) fn requested_patterns(context: Id) -> Vec<String> {
    all_pattern_texts(part(context, "webExtension"))
}

/// Keeps a new object under a context's property.
pub(super) fn keep(context: Id, key: &'static str, value: Id) {
    keep_new(context, key, value);
}
