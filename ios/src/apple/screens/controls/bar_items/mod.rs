//! What iOS 7 and later added to bars: badges, item groups, item settings, titles with menus, and large titles.
//!
//! Used by `controls::register`, `controls::bar_layout` and `controls::navigation`. Uses `controls`, `core_data`,
//! `shared` and `apple_objects::runtime`.
//!
//! `badges`, `groups` and `item_settings` are the items'; `decorations` draws them. `navigation_settings`,
//! `title`, `renaming` and `documents` are a navigation item's, `large_titles` the bar's height.
//!
//! Main parts, in order: the parts, `register`, and drawing bars again after a change.

mod badges;
mod commands;
pub(in crate::apple::screens::controls) mod decorations;
mod document_properties;
pub(in crate::apple::screens::controls) mod groups;
mod item_settings;
pub(in crate::apple::screens::controls) mod large_titles;
mod navigation_settings;
mod renaming;
pub(in crate::apple::screens::controls) mod title;

use std::sync::atomic::{AtomicBool, Ordering};

use super::helpers::{class_is, later};
use crate::apple::core_data::collections;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id};

/// Registers the classes and methods of bar items and navigation items; after `bars` and `navigation`.
pub(super) fn register() {
    badges::register();
    groups::register();
    item_settings::register();
    navigation_settings::register();
    renaming::register();
    document_properties::register();
    large_titles::register();
    for bar in ["UINavigationBar", "UIToolbar"] {
        methods(
            runtime::class_named(bar),
            &[("gamebridgeToggleSelection:", decorations::toggle_selection as usize)],
        );
    }
}

/// Registers `_UIBarCommand` once `modern::actions` has defined `UIAction`.
pub(super) fn register_commands() {
    commands::register();
}

/// Every view in the app's windows.
pub(in crate::apple::screens::controls) fn views_on_screen() -> Vec<Id> {
    let application = runtime::send(runtime::class_named("UIApplication"), "sharedApplication", &[]);
    let mut waiting = collections::array_items(runtime::send(application, "windows", &[]));
    let mut found = Vec::new();
    while let Some(view) = waiting.pop() {
        found.push(view);
        waiting.extend(collections::array_items(runtime::send(view, "subviews", &[])));
    }
    found
}

/// Draws the bars again at the end of this turn: an item or a navigation item was changed.
///
/// Items do not know which bars show them, so every bar on screen is drawn.
pub(in crate::apple::screens::controls) fn changed() {
    static WAITS: AtomicBool = AtomicBool::new(false);
    if WAITS.swap(true, Ordering::Relaxed) {
        return;
    }
    later(|| {
        WAITS.store(false, Ordering::Relaxed);
        for view in views_on_screen() {
            if class_is(view, "UINavigationBar") {
                large_titles::fit(view);
                super::bars::refresh_bar(view);
            } else if class_is(view, "UIToolbar") {
                super::bars::refresh_bar(view);
            }
        }
    });
}
