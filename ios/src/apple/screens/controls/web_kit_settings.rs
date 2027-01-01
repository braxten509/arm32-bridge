//! `WKWebViewConfiguration` and the settings objects it holds, and `WKSnapshotConfiguration`.
//!
//! Used by `super::register`, after `web_views`. Uses `super::{helpers, web_kit_scripts,
//! web_kit_store}`, `core_data::string`, `graphics::{drawing, geometry}`, `shared`, and
//! `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, the configuration and what it holds, the preference objects,
//! the web view's configuration, and snapshots.
//!
//! The settings are kept and read back; with no web engine behind them they change nothing. A
//! snapshot shows what the web view draws here.

use super::helpers::{call_block_later_releasing, copied, get_id, view_class, OBJECT_INSTANCE_SIZE};
use super::{web_kit_scripts, web_kit_store};
use crate::apple::core_data::string;
use crate::apple::graphics::drawing::layer_picture;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::web_pages;
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

/// `WKErrorUnknown`.
const UNKNOWN_ERROR: isize = 1;

/// Registers the configuration classes and the web view methods that use them.
pub(super) fn register(registry: &mut crate::loader::symbols::Registry) {
    web_kit_scripts::register();
    web_kit_store::register(registry);
    register_configuration();
    register_preferences();
    let snapshot = define_class("WKSnapshotConfiguration", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        snapshot,
        &[
            ("init", snapshot_init as usize),
            ("rect", snapshot_rect as usize),
            ("setRect:", set_snapshot_rect as usize),
            ("snapshotWidth", snapshot_width as usize),
            ("setSnapshotWidth:", set_snapshot_width as usize),
            ("afterScreenUpdates", after_updates as usize),
            ("setAfterScreenUpdates:", set_after_updates as usize),
        ],
    );
    methods(
        view_class("WKWebView", "UIView"),
        &[
            ("configuration", web_view_configuration as usize),
            (
                "takeSnapshotWithConfiguration:completionHandler:",
                take_snapshot as usize,
            ),
        ],
    );
}

fn register_configuration() {
    let configuration = runtime::class_named("WKWebViewConfiguration");
    methods(
        configuration,
        &[
            ("userContentController", content_controller as usize),
            ("setUserContentController:", set_content_controller as usize),
            ("preferences", preferences as usize),
            ("setPreferences:", set_preferences as usize),
            ("processPool", process_pool as usize),
            ("setProcessPool:", set_process_pool as usize),
            ("websiteDataStore", data_store as usize),
            ("setWebsiteDataStore:", set_data_store as usize),
            ("defaultWebpagePreferences", page_preferences as usize),
            ("setDefaultWebpagePreferences:", set_page_preferences as usize),
            ("applicationNameForUserAgent", agent_name as usize),
            ("setApplicationNameForUserAgent:", set_agent_name as usize),
            ("allowsInlineMediaPlayback", inline_media as usize),
            ("setAllowsInlineMediaPlayback:", set_inline_media as usize),
            ("mediaTypesRequiringUserActionForPlayback", media_types as usize),
            ("setMediaTypesRequiringUserActionForPlayback:", set_media_types as usize),
            ("allowsAirPlayForMediaPlayback", airplay as usize),
            ("setAllowsAirPlayForMediaPlayback:", set_airplay as usize),
            ("allowsPictureInPictureMediaPlayback", picture_in_picture as usize),
            (
                "setAllowsPictureInPictureMediaPlayback:",
                set_picture_in_picture as usize,
            ),
            ("suppressesIncrementalRendering", suppresses as usize),
            ("setSuppressesIncrementalRendering:", set_suppresses as usize),
            ("dataDetectorTypes", detector_types as usize),
            ("setDataDetectorTypes:", set_detector_types as usize),
            ("_allowUniversalAccessFromFileURLs", universal_file_access as usize),
            (
                "_setAllowUniversalAccessFromFileURLs:",
                set_universal_file_access as usize,
            ),
            ("copyWithZone:", copy as usize),
        ],
    );
    stored_settings(
        configuration,
        &[("allowUniversalAccessFromFileURLs", Setting::Flag(false))],
    );
}

fn register_preferences() {
    let preferences = define_class("WKPreferences", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        preferences,
        &[
            ("minimumFontSize", minimum_font as usize),
            ("setMinimumFontSize:", set_minimum_font as usize),
            ("javaScriptEnabled", script_enabled as usize),
            ("setJavaScriptEnabled:", set_script_enabled as usize),
            ("javaScriptCanOpenWindowsAutomatically", opens_windows as usize),
            ("setJavaScriptCanOpenWindowsAutomatically:", set_opens_windows as usize),
            ("isFraudulentWebsiteWarningEnabled", fraud_warning as usize),
            ("setFraudulentWebsiteWarningEnabled:", set_fraud_warning as usize),
            ("isTextInteractionEnabled", text_interaction as usize),
            ("setTextInteractionEnabled:", set_text_interaction as usize),
            ("isElementFullscreenEnabled", element_fullscreen as usize),
            ("setElementFullscreenEnabled:", set_element_fullscreen as usize),
            ("_allowFileAccessFromFileURLs", file_access_from_file as usize),
            ("_setAllowFileAccessFromFileURLs:", set_file_access_from_file as usize),
            ("_setDeveloperExtrasEnabled:", ignore_flag as usize),
        ],
    );
    stored_settings(preferences, &[("allowFileAccessFromFileURLs", Setting::Flag(false))]);
    define_class("WKProcessPool", "NSObject", OBJECT_INSTANCE_SIZE);
    let page = define_class("WKWebpagePreferences", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        page,
        &[
            ("preferredContentMode", content_mode as usize),
            ("setPreferredContentMode:", set_content_mode as usize),
            ("allowsContentJavaScript", content_script as usize),
            ("setAllowsContentJavaScript:", set_content_script as usize),
        ],
    );
}

/// The object a configuration keeps under `key`, made by `make` when first asked for.
fn held(this: Id, key: &'static str, make: impl FnOnce() -> Id) -> Id {
    match get_id(this, key) {
        0 => {
            let made = make();
            property_set_object(this, key, made);
            made
        }
        held => held,
    }
}

fn new_of(class: &str) -> Id {
    runtime::send(runtime::send(runtime::class_named(class), "alloc", &[]), "init", &[])
}

macro_rules! held_object {
    ($get:ident, $set:ident, $key:literal, $make:expr) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            held(this, $key, $make)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            property_set_object(this, $key, value);
        }
    };
}
held_object!(content_controller, set_content_controller, "contentController", || {
    new_of("WKUserContentController")
});
held_object!(preferences, set_preferences, "preferences", || new_of("WKPreferences"));
held_object!(process_pool, set_process_pool, "processPool", || new_of(
    "WKProcessPool"
));
held_object!(data_store, set_data_store, "dataStore", web_kit_store::default_store);
held_object!(page_preferences, set_page_preferences, "pagePreferences", || new_of(
    "WKWebpagePreferences"
));

extern "C" fn agent_name(this: Id, _: Sel) -> Id {
    held(this, "agentName", || string::make("Mobile/15E148"))
}

extern "C" fn set_agent_name(this: Id, _: Sel, name: Id) {
    property_set_object(this, "agentName", copied(name));
}

define_property!(inline_media, set_inline_media, "inlineMedia", bool, false);
define_property!(media_types, set_media_types, "mediaTypes", isize, 0);
define_property!(airplay, set_airplay, "airPlay", bool, true);
define_property!(
    picture_in_picture,
    set_picture_in_picture,
    "pictureInPicture",
    bool,
    true
);
define_property!(suppresses, set_suppresses, "suppresses", bool, false);
define_property!(detector_types, set_detector_types, "detectorTypes", isize, 0);

define_property!(minimum_font, set_minimum_font, "minimumFont", f64, 0.0);
define_property!(script_enabled, set_script_enabled, "scriptEnabled", bool, true);
define_property!(opens_windows, set_opens_windows, "opensWindows", bool, false);
define_property!(fraud_warning, set_fraud_warning, "fraudWarning", bool, true);
define_property!(text_interaction, set_text_interaction, "textInteraction", bool, true);
define_property!(
    element_fullscreen,
    set_element_fullscreen,
    "elementFullscreen",
    bool,
    false
);
define_property!(content_mode, set_content_mode, "contentMode", isize, 0);
define_property!(content_script, set_content_script, "contentScript", bool, true);

extern "C" fn file_access_from_file(this: Id, _: Sel) -> bool {
    property_get(this, "allowFileAccessFromFileURLs").unwrap_or(0) != 0
}

extern "C" fn set_file_access_from_file(this: Id, _: Sel, value: u8) {
    property_set(this, "allowFileAccessFromFileURLs", u64::from(value != 0));
}

extern "C" fn universal_file_access(this: Id, _: Sel) -> bool {
    property_get(this, "allowUniversalAccessFromFileURLs").unwrap_or(0) != 0
}

extern "C" fn set_universal_file_access(this: Id, _: Sel, value: u8) {
    property_set(this, "allowUniversalAccessFromFileURLs", u64::from(value != 0));
}

extern "C" fn ignore_flag(_this: Id, _: Sel, _value: u8) {}

/// A shallow copy: the objects it holds are shared, as WebKit's copy shares them.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    content_controller(this, 0);
    preferences(this, 0);
    process_pool(this, 0);
    data_store(this, 0);
    page_preferences(this, 0);
    let copy = new_of("WKWebViewConfiguration");
    for key in [
        "contentController",
        "preferences",
        "processPool",
        "dataStore",
        "pagePreferences",
        "agentName",
        "schemeHandlers",
    ] {
        property_set_object(copy, key, get_id(this, key));
    }
    for key in [
        "inlineMedia",
        "mediaTypes",
        "airPlay",
        "pictureInPicture",
        "suppresses",
        "detectorTypes",
        "requiresUserActionForMediaPlayback",
        "limitsNavigationsToAppBoundDomains",
        "upgradeKnownHostsToHTTPS",
        "allowUniversalAccessFromFileURLs",
    ] {
        if let Some(value) = property_get(this, key) {
            property_set(copy, key, value);
        }
    }
    copy
}

extern "C" fn web_view_configuration(this: Id, _: Sel) -> Id {
    let stored = held(this, "webConfiguration", || new_of("WKWebViewConfiguration"));
    counted::autorelease(runtime::send(stored, "copy", &[]))
}

// ----- Snapshots -----

/// `CGRectNull`: the whole view.
const NULL_RECT: Rect = Rect {
    origin: Point {
        x: f64::INFINITY,
        y: f64::INFINITY,
    },
    size: Size {
        width: 0.0,
        height: 0.0,
    },
};

fn rect_of(this: Id) -> Rect {
    let part = |key: &'static str, fallback: f64| property_get(this, key).map_or(fallback, f64::from_bits);
    Rect::new(
        part("snapshotX", NULL_RECT.origin.x),
        part("snapshotY", NULL_RECT.origin.y),
        part("snapshotRectWidth", 0.0),
        part("snapshotRectHeight", 0.0),
    )
}

extern "C" fn snapshot_init(this: Id, _: Sel) -> Id {
    this
}

extern "C" fn snapshot_rect(this: Id, _: Sel) -> Rect {
    rect_of(this)
}

extern "C" fn set_snapshot_rect(this: Id, _: Sel, rect: Rect) {
    for (key, value) in [
        ("snapshotX", rect.origin.x),
        ("snapshotY", rect.origin.y),
        ("snapshotRectWidth", rect.size.width),
        ("snapshotRectHeight", rect.size.height),
    ] {
        property_set(this, key, value.to_bits());
    }
}

extern "C" fn snapshot_width(this: Id, _: Sel) -> Id {
    get_id(this, "snapshotWidth")
}

extern "C" fn set_snapshot_width(this: Id, _: Sel, width: Id) {
    property_set_object(this, "snapshotWidth", width);
}

define_property!(after_updates, set_after_updates, "afterUpdates", bool, true);

fn bounds_of(view: Id) -> Rect {
    let selector = runtime::sel("bounds");
    match runtime::imp_for(view, selector) {
        Some(implementation) => {
            let function: extern "C" fn(Id, Sel) -> Rect = unsafe { std::mem::transmute(implementation) };
            function(view, selector)
        }
        None => Rect::default(),
    }
}

/// Draws the view into a picture and hands it over later: `void (^)(UIImage *, NSError *)`.
extern "C" fn take_snapshot(this: Id, _: Sel, configuration: Id, handler: usize) {
    if !web_pages::is_open(this) {
        return snapshot_now(this, configuration, handler);
    }
    let held = [this, configuration].into_iter().filter(|&object| object != 0);
    let held: Vec<Id> = held.map(counted::retain).collect();
    let handler = block_copy(handler as *mut BlockHeader) as usize;
    web_pages::take_picture(this, move || {
        snapshot_now(this, configuration, handler);
        block_release(handler as *mut BlockHeader);
        held.into_iter().for_each(counted::release);
    });
}

fn snapshot_now(this: Id, configuration: Id, handler: usize) {
    let bounds = bounds_of(this);
    let asked = if configuration == 0 {
        NULL_RECT
    } else {
        rect_of(configuration)
    };
    let area = if asked.origin.x.is_finite() { asked } else { bounds };
    let width = get_id(configuration, "snapshotWidth");
    let selector = runtime::sel("doubleValue");
    let factor = match runtime::imp_for(width, selector) {
        Some(implementation) if area.size.width > 0.0 => {
            let function: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(implementation) };
            function(width, selector) / area.size.width
        }
        _ => 1.0,
    };
    let picture = layer_picture(runtime::send(this, "layer", &[]), area, factor);
    if handler == 0 {
        return;
    }
    if picture == 0 {
        let error = extras::error("WKErrorDomain", UNKNOWN_ERROR, "The snapshot has no size");
        call_block_later_releasing(handler, [0, error, 0], vec![error]);
    } else {
        // Kept until the handler has had it.
        runtime::send(picture, "retain", &[]);
        super::helpers::call_block_later_releasing(handler, [picture, 0, 0], vec![picture]);
    }
}
