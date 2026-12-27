//! `WKWebExtensionController` and its configuration: contexts, and the app's windows and tabs.
//!
//! Used by `super` for registration. Uses `core_data::{collections, string}` and `super::context`.
//!
//! Main parts, in order: `register`, configurations, loading contexts, windows and tabs, and data.

use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::call_block_later;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

use super::{give_error, items_of, keep_items, keep_new, part, CONTEXT_ERRORS, UNKNOWN};

pub(super) fn register() {
    register_configuration();
    let controller = define_class("WKWebExtensionController", "NSObject", 8);
    class_methods(controller, &[("allExtensionDataTypes", all_data_types as usize)]);
    methods(
        controller,
        &[
            ("init", init as usize),
            ("initWithConfiguration:", init_with as usize),
            ("configuration", configuration as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("extensionContexts", contexts as usize),
            ("extensions", extensions as usize),
            ("extensionContextForExtension:", context_of_extension as usize),
            ("extensionContextForURL:", context_of_url as usize),
            ("loadExtensionContext:error:", load as usize),
            ("unloadExtensionContext:error:", unload as usize),
            ("fetchDataRecordsOfTypes:completionHandler:", fetch_records as usize),
            (
                "fetchDataRecordOfTypes:forExtensionContext:completionHandler:",
                fetch_record as usize,
            ),
            (
                "removeDataOfTypes:fromDataRecords:completionHandler:",
                remove_data as usize,
            ),
        ],
    );
    // The window and tab news is the same for a controller and a single context.
    for class in [controller, runtime::class_named("WKWebExtensionContext")] {
        methods(
            class,
            &[
                ("didOpenWindow:", opened_window as usize),
                ("didCloseWindow:", closed_window as usize),
                ("didFocusWindow:", focused_window as usize),
                ("didOpenTab:", opened_tab as usize),
                ("didCloseTab:windowIsClosing:", closed_tab as usize),
                ("didActivateTab:previousActiveTab:", activated_tab as usize),
                ("didSelectTabs:", selected_tabs as usize),
                ("didDeselectTabs:", deselected_tabs as usize),
                ("didMoveTab:fromIndex:inWindow:", moved_tab as usize),
                ("didReplaceTab:withTab:", replaced_tab as usize),
                ("didChangeTabProperties:forTab:", changed_tab as usize),
            ],
        );
    }
}

// ----- Configurations -----

fn register_configuration() {
    let configuration = define_class("WKWebExtensionControllerConfiguration", "NSObject", 8);
    class_methods(
        configuration,
        &[
            ("defaultConfiguration", default_configuration as usize),
            ("nonPersistentConfiguration", temporary_configuration as usize),
            ("configurationWithIdentifier:", identified_configuration as usize),
        ],
    );
    methods(
        configuration,
        &[
            ("isPersistent", persistent as usize),
            ("identifier", identifier as usize),
            ("webViewConfiguration", web_configuration as usize),
            ("setWebViewConfiguration:", set_web_configuration as usize),
            ("defaultWebsiteDataStore", data_store as usize),
            ("setDefaultWebsiteDataStore:", set_data_store as usize),
        ],
    );
}

fn new_configuration(persistent: bool, identifier: Id) -> Id {
    let configuration = crate::apple::services::web_kit::autoreleased("WKWebExtensionControllerConfiguration");
    property_set(configuration, "persistent", u64::from(persistent));
    property_set_object(configuration, "identifier", identifier);
    configuration
}

extern "C" fn default_configuration(_: Class, _: Sel) -> Id {
    new_configuration(true, 0)
}

extern "C" fn temporary_configuration(_: Class, _: Sel) -> Id {
    new_configuration(false, 0)
}

extern "C" fn identified_configuration(_: Class, _: Sel, identifier: Id) -> Id {
    new_configuration(true, identifier)
}

extern "C" fn persistent(this: Id, _: Sel) -> bool {
    property_get(this, "persistent") == Some(1)
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    part(this, "identifier")
}

extern "C" fn web_configuration(this: Id, _: Sel) -> Id {
    if part(this, "webViewConfiguration") == 0 {
        keep_new(
            this,
            "webViewConfiguration",
            crate::apple::services::web_kit::new_of("WKWebViewConfiguration"),
        );
    }
    part(this, "webViewConfiguration")
}

extern "C" fn set_web_configuration(this: Id, _: Sel, configuration: Id) {
    property_set_object(this, "webViewConfiguration", configuration);
}

extern "C" fn data_store(this: Id, _: Sel) -> Id {
    match part(this, "dataStore") {
        0 => runtime::send(runtime::class_named("WKWebsiteDataStore"), "defaultDataStore", &[]),
        store => store,
    }
}

extern "C" fn set_data_store(this: Id, _: Sel, store: Id) {
    property_set_object(this, "dataStore", store);
}

// ----- Contexts -----

extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set_object(this, "configuration", new_configuration(true, 0));
    this
}

extern "C" fn init_with(this: Id, _: Sel, configuration: Id) -> Id {
    let copy = if configuration == 0 {
        new_configuration(true, 0)
    } else {
        configuration
    };
    property_set_object(this, "configuration", copy);
    this
}

extern "C" fn configuration(this: Id, _: Sel) -> Id {
    part(this, "configuration")
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    part(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

/// No context is ever loaded, so the lists stay empty.
extern "C" fn contexts(_: Id, _: Sel) -> Id {
    super::set_of(&[])
}

extern "C" fn extensions(_: Id, _: Sel) -> Id {
    super::set_of(&[])
}

extern "C" fn context_of_extension(_: Id, _: Sel, _extension: Id) -> Id {
    0
}

extern "C" fn context_of_url(_: Id, _: Sel, _url: Id) -> Id {
    0
}

extern "C" fn load(_: Id, _: Sel, _context: Id, error: *mut Id) -> bool {
    give_error(
        error,
        CONTEXT_ERRORS,
        UNKNOWN,
        "Web extensions can't run on this device",
    );
    false
}

extern "C" fn unload(_: Id, _: Sel, _context: Id, error: *mut Id) -> bool {
    // `WKWebExtensionContextErrorNotLoaded`.
    give_error(error, CONTEXT_ERRORS, 3, "The context is not loaded");
    false
}

// ----- Windows and tabs -----

/// The controller that keeps the lists: itself, or the context's.
fn keeper(object: Id) -> Id {
    match part(object, "controller") {
        0 => object,
        controller => controller,
    }
}

fn change(object: Id, key: &'static str, edit: impl FnOnce(&mut Vec<Id>)) {
    let keeper = keeper(object);
    let mut list = items_of(keeper, key);
    edit(&mut list);
    keep_items(keeper, key, &list);
}

fn add(list: &mut Vec<Id>, item: Id) {
    if item != 0 && !list.contains(&item) {
        list.push(item);
    }
}

extern "C" fn opened_window(this: Id, _: Sel, window: Id) {
    change(this, "openWindows", |list| add(list, window));
}

extern "C" fn closed_window(this: Id, _: Sel, window: Id) {
    change(this, "openWindows", |list| list.retain(|&kept| kept != window));
    let keeper = keeper(this);
    if part(keeper, "focusedWindow") == window {
        property_set_object(keeper, "focusedWindow", 0);
    }
}

extern "C" fn focused_window(this: Id, _: Sel, window: Id) {
    property_set_object(keeper(this), "focusedWindow", window);
}

extern "C" fn opened_tab(this: Id, _: Sel, tab: Id) {
    change(this, "openTabs", |list| add(list, tab));
}

extern "C" fn closed_tab(this: Id, _: Sel, tab: Id, _window_closing: u8) {
    change(this, "openTabs", |list| list.retain(|&kept| kept != tab));
    change(this, "selectedTabs", |list| list.retain(|&kept| kept != tab));
}

extern "C" fn activated_tab(this: Id, _: Sel, tab: Id, _previous: Id) {
    change(this, "openTabs", |list| add(list, tab));
    property_set_object(keeper(this), "activeTab", tab);
}

extern "C" fn selected_tabs(this: Id, _: Sel, tabs: Id) {
    let tabs = collections::array_items(tabs);
    change(this, "selectedTabs", |list| {
        tabs.into_iter().for_each(|tab| add(list, tab))
    });
}

extern "C" fn deselected_tabs(this: Id, _: Sel, tabs: Id) {
    let tabs = collections::array_items(tabs);
    change(this, "selectedTabs", |list| list.retain(|tab| !tabs.contains(tab)));
}

/// A moved tab is still open; its place is the window's business.
extern "C" fn moved_tab(this: Id, _: Sel, tab: Id, _from: usize, _window: Id) {
    change(this, "openTabs", |list| add(list, tab));
}

extern "C" fn replaced_tab(this: Id, _: Sel, old: Id, new: Id) {
    change(this, "openTabs", |list| {
        list.retain(|&kept| kept != new);
        match list.iter().position(|&kept| kept == old) {
            Some(at) => list[at] = new,
            None => add(list, new),
        }
    });
}

extern "C" fn changed_tab(this: Id, _: Sel, _properties: usize, tab: Id) {
    change(this, "openTabs", |list| add(list, tab));
}

// ----- Data -----

extern "C" fn all_data_types(_: Class, _: Sel) -> Id {
    let names = [
        "WKWebExtensionDataTypeLocal",
        "WKWebExtensionDataTypeSession",
        "WKWebExtensionDataTypeSynchronized",
    ];
    super::set_of_texts(&names.map(str::to_string))
}

/// Extensions never ran, so they stored nothing.
extern "C" fn fetch_records(_: Id, _: Sel, _types: Id, handler: usize) {
    call_block_later(handler, [collections::array_autoreleased(&[]), 0, 0]);
}

extern "C" fn fetch_record(_: Id, _: Sel, _types: Id, context: Id, handler: usize) {
    let record = crate::apple::services::web_kit::autoreleased("WKWebExtensionDataRecord");
    let name = runtime::send(part(context, "webExtension"), "displayName", &[]);
    property_set_object(record, "displayName", name);
    property_set_object(record, "uniqueIdentifier", part(context, "uniqueIdentifier"));
    property_set_object(record, "recordName", string::hand_out(""));
    crate::apple::services::web_kit::answer_later(handler, [record, 0, 0], &[record]);
}

extern "C" fn remove_data(_: Id, _: Sel, _types: Id, _records: Id, handler: usize) {
    call_block_later(handler, [0, 0, 0]);
}
