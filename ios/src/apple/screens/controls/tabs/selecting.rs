//! Choosing a tab or a screen, by the app or by a tap on the bar.
//!
//! Used by `super::controller`, which registers these methods, and by the bar, the sidebar and "More". Uses
//! `super::{bar, bar_drawing, controller, model, more}`, `controls::helpers`, `core_data::collections`,
//! `shared::properties` and `apple_objects::runtime`.
//!
//! The delegate is asked before a tap changes the screen and told after; the app's own choices ask nobody.
//!
//! Main parts, in order: tabs, indexes and controllers, "More", and taps.

use super::controller::{
    adopt, bar_tabs, list_of, more_of, refresh, root_tab, shown_controller, tab_bar_of, tabs_of, NOT_FOUND,
};
use super::{bar, bar_drawing, model, more};
use crate::apple::core_data::collections;
use crate::apple::screens::controls::helpers::{get_flag, get_id, tell};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

// ----- Tabs -----

/// Shows a tab: its group remembers it, and its controller becomes a child.
pub(super) fn select_tab(this: Id, tab: Id) {
    if tab == 0 {
        return;
    }
    // A group stands for the child it shows.
    let target = match model::is_group(tab) && get_id(tab, "managingNavigationController") == 0 {
        true if get_id(tab, "provider") == 0 => model::shown_child(tab),
        _ => tab,
    };
    let target = if target == 0 { tab } else { target };
    let parent = get_id(target, "parent");
    if parent != 0 {
        property_set(parent, "selectedChild", target as u64);
    }
    property_set_object(this, "selectedTab", target);
    property_set(this, "showsMore", 0);
    let controller = model::controller_of(target);
    if controller != 0 && get_id(controller, "parentController") != this {
        adopt(this, &[], &[controller]);
    }
    refresh(this);
    if get_flag(target, "automaticallyActivatesSearch", false) {
        activate_search(controller);
    }
}

fn activate_search(controller: Id) {
    if controller == 0 {
        return;
    }
    let top = match runtime::responds(controller, "topViewController") {
        true => runtime::send(controller, "topViewController", &[]),
        false => controller,
    };
    if top == 0 {
        return;
    }
    let item = runtime::send(top, "navigationItem", &[]);
    let search = runtime::send(item, "searchController", &[]);
    if search != 0 {
        runtime::send(search, "setActive:", &[1]);
    }
}

fn select_index(this: Id, index: usize) {
    if index >= list_of(this).len() {
        return;
    }
    property_set(this, "selectedIndex", index as u64);
    property_set(this, "showsMore", 0);
    refresh(this);
}

pub(super) extern "C" fn selected_index(this: Id, _: Sel) -> usize {
    if get_flag(this, "showsMore", false) {
        return NOT_FOUND;
    }
    if !tabs_of(this).is_empty() {
        let current = root_tab(get_id(this, "selectedTab"));
        return bar_tabs(this)
            .iter()
            .position(|&tab| tab == current)
            .unwrap_or(NOT_FOUND);
    }
    property_get(this, "selectedIndex").unwrap_or(NOT_FOUND as u64) as usize
}

pub(super) extern "C" fn set_selected_index(this: Id, _: Sel, index: usize) {
    if tabs_of(this).is_empty() {
        select_index(this, index);
    } else if let Some(&tab) = bar_tabs(this).get(index) {
        select_tab(this, tab);
    }
}

pub(super) extern "C" fn selected_controller(this: Id, _: Sel) -> Id {
    shown_controller(this)
}

pub(super) extern "C" fn set_selected_controller(this: Id, _: Sel, controller: Id) {
    if controller != 0 && controller == get_id(this, "moreNavigationController") {
        show_more(this);
    } else if let Some(index) = list_of(this).iter().position(|&item| item == controller) {
        select_index(this, index);
    } else {
        let all = model::every_tab(&tabs_of(this));
        let tab = all.into_iter().find(|&tab| get_id(tab, "made") == controller);
        select_tab(this, tab.unwrap_or(0));
    }
}

fn show_more(this: Id) {
    let places = bar_drawing::shown_items(tab_bar_of(this)).len().saturating_sub(1);
    more::show(this, places);
    property_set(this, "showsMore", 1);
    refresh(this);
}

/// Asks the delegate whether a tab may be chosen, chooses it and says so.
pub(super) fn choose_tab(this: Id, tab: Id) {
    let delegate = get_id(this, "delegate");
    let previous = get_id(this, "selectedTab");
    let allowed = tell(delegate, "tabBarController:shouldSelectTab:", &[this, tab]);
    if allowed.is_some_and(|answer| answer & 0xFF == 0) || !get_flag(tab, "enabled", true) {
        return;
    }
    select_tab(this, tab);
    let arguments = [this, get_id(this, "selectedTab"), previous];
    tell(delegate, "tabBarController:didSelectTab:previousTab:", &arguments);
}

/// A tap on the screen already showing brings its navigation back to the start.
fn back_to_root(controller: Id) {
    if controller != 0 && runtime::responds(controller, "popToRootViewControllerAnimated:") {
        runtime::send(controller, "popToRootViewControllerAnimated:", &[1]);
    }
}

/// The user tapped `item` in the bar.
pub(super) fn tapped(this: Id, item: Id) {
    let bar = tab_bar_of(this);
    if item != 0 && item == get_id(bar, "moreItem") {
        match get_flag(this, "showsMore", false) {
            true => back_to_root(more_of(this)),
            false => show_more(this),
        }
        return;
    }
    let tab = get_id(item, "tabOfItem");
    if tab != 0 {
        if root_tab(get_id(this, "selectedTab")) == tab && !get_flag(this, "showsMore", false) {
            back_to_root(shown_controller(this));
        }
        choose_tab(this, tab);
        return;
    }
    let items = bar::items_of(bar);
    let Some(index) = items.iter().position(|&one| one == item) else {
        return;
    };
    let Some(&target) = list_of(this).get(index) else {
        return;
    };
    let delegate = get_id(this, "delegate");
    let allowed = tell(
        delegate,
        "tabBarController:shouldSelectViewController:",
        &[this, target],
    );
    if allowed.is_some_and(|answer| answer & 0xFF == 0) {
        return;
    }
    if target == shown_controller(this) {
        back_to_root(target);
    }
    select_index(this, index);
    tell(delegate, "tabBarController:didSelectViewController:", &[this, target]);
}

/// Tells the delegate that a tab was hidden or shown.
pub(super) fn told_visibility(this: Id, tab: Id) {
    let list = collections::array_autoreleased(&[tab]);
    let delegate = get_id(this, "delegate");
    tell(delegate, "tabBarController:visibilityDidChangeForTabs:", &[this, list]);
}
