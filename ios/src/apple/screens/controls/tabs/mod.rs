//! `UITabBarController`, `UITabBar`, `UITabBarItem` and the tabs, sidebar and accessory of iOS 18 and 26.
//!
//! Used by `controls::register`, and by `controls::scroll` for the bar that shrinks while scrolling. Uses
//! `controls`, `core_data`, `graphics`, `screens`, `shared` and `apple_objects::runtime`.
//!
//! `bar` and `bar_drawing` are the bar; `controller` chooses the screen; `model` is `UITab` and its kin;
//! `sidebar` and `sidebar_rows` the wide screen's sidebar; `more` and `customizing` what a phone adds.
//!
//! Main parts, in order: the parts, `register`, and the scroll hook.

mod accessory;
mod bar;
mod bar_drawing;
mod controller;
mod covered;
mod customizing;
mod minimizing;
mod model;
mod more;
mod saved;
mod selecting;
mod sidebar;
mod sidebar_rows;

use crate::apple_objects::runtime::Id;

/// Registers the tab classes; after `navigation` and the table classes' parents.
pub(super) use covered::covered_below;

pub(super) fn register() {
    bar::register();
    customizing::register();
    model::register();
    sidebar::register();
    accessory::register();
    controller::register();
}

/// Registers what builds on classes registered after the tabs.
pub(super) fn register_after_tables() {
    more::register();
}

/// A scroll view a tab bar controller watches has moved.
pub(super) fn scrolled(controller: Id, scroll: Id) {
    minimizing::scrolled(controller, scroll);
}
