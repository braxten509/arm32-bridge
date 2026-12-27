//! `UITab`, `UITabGroup` and `UISearchTab`: what a tab bar controller's tabs are, apart from their drawing.
//!
//! Used by `super` and its parts. Uses `super::controller`, `controls::helpers`, `core_data::collections`,
//! `shared::{counted, object, properties}`, `apple_objects::runtime` and `apple_system::mach`.
//!
//! A tab makes its view controller only when first shown, by asking the app's block. A group shows the
//! child that is selected, through its navigation controller if it was given one.
//!
//! Main parts, in order: properties, `register`, the initializers, the tree, and view controllers.

use super::{controller, selecting};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::{get_flag, get_id};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// `UITabPlacement` values that keep a tab out of a phone's bar, or at its end.
pub(super) const OPTIONAL: u64 = 2;
pub(super) const PINNED: u64 = 4;
pub(super) const SIDEBAR_ONLY: u64 = 6;

/// Generates the getter and setter of an object a tab holds, copied where Apple copies.
macro_rules! object {
    ($get:ident, $set:ident, $key:literal, $copies:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            get_id(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            keep(this, $key, value, $copies);
            changed(this);
        }
    };
}

/// Generates the getter and setter of a yes-or-no.
macro_rules! flag {
    ($get:ident, $set:ident, $key:literal, $usual:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> bool {
            get_flag(this, $key, $usual)
        }
        extern "C" fn $set(this: Id, _: Sel, value: bool) {
            property_set(this, $key, value.into());
            changed(this);
        }
    };
}

/// Generates the getter and setter of a whole number.
macro_rules! whole {
    ($get:ident, $set:ident, $key:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> isize {
            property_get(this, $key).unwrap_or(0) as isize
        }
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            property_set(this, $key, value as u64);
            changed(this);
        }
    };
}

pub(super) fn keep(this: Id, key: &'static str, value: Id, copies: bool) {
    if copies && value != 0 {
        let own = runtime::send(value, "copy", &[]);
        property_set_object(this, key, own);
        counted::release(own);
    } else {
        property_set_object(this, key, value);
    }
}

/// Has the controller that shows the tab drawn again.
fn changed(tab: Id) {
    let owner = owner_of(tab);
    if owner != 0 {
        controller::refresh(owner);
    }
}

object!(title, set_title, "title", true);
object!(image, set_image, "image", false);
object!(subtitle, set_subtitle, "subtitle", true);
object!(badge, set_badge, "badgeValue", true);
object!(user_info, set_user_info, "userInfo", false);
object!(default_child, set_default_child, "defaultChildIdentifier", true);
object!(order, set_order, "displayOrderIdentifiers", true);
object!(navigation, set_navigation, "managingNavigationController", false);
object!(actions, set_actions, "sidebarActions", true);
object!(customization, set_customization, "customizationIdentifier", true);
flag!(allows_hiding, set_allows_hiding, "allowsHiding", false);
flag!(is_enabled, set_enabled, "enabled", true);
flag!(allows_reordering, set_allows_reordering, "allowsReordering", false);
flag!(
    activates_search,
    set_activates_search,
    "automaticallyActivatesSearch",
    false
);
whole!(placement, set_placement, "preferredPlacement");
whole!(appearance, set_appearance, "sidebarAppearance");

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    get_id(this, "identifier")
}

extern "C" fn is_hidden(this: Id, _: Sel) -> bool {
    hidden(this)
}

/// Hides or shows a tab and tells the controller's delegate.
extern "C" fn set_hidden(this: Id, _: Sel, value: bool) {
    let was = hidden(this);
    property_set(this, "hidden", value.into());
    if was != value {
        changed(this);
        let owner = owner_of(this);
        if owner != 0 {
            selecting::told_visibility(owner, this);
        }
    }
}

extern "C" fn is_hidden_by_default(this: Id, _: Sel) -> bool {
    get_flag(this, "hiddenByDefault", false)
}

extern "C" fn set_hidden_by_default(this: Id, _: Sel, value: bool) {
    property_set(this, "hiddenByDefault", value.into());
    changed(this);
}

pub(super) fn hidden(tab: Id) -> bool {
    property_get(tab, "hidden").map_or_else(|| get_flag(tab, "hiddenByDefault", false), |value| value != 0)
}

extern "C" fn parent(this: Id, _: Sel) -> Id {
    get_id(this, "parent")
}

extern "C" fn tab_bar_controller(this: Id, _: Sel) -> Id {
    owner_of(this)
}

extern "C" fn view_controller(this: Id, _: Sel) -> Id {
    controller_of(this)
}

extern "C" fn managed_by(this: Id, _: Sel) -> Id {
    let mut group = get_id(this, "parent");
    while group != 0 && get_id(group, "managingNavigationController") == 0 {
        group = get_id(group, "parent");
    }
    group
}

pub(super) fn register() {
    let tab = define_class("UITab", "NSObject", 8);
    methods(
        tab,
        &[
            ("initWithTitle:image:identifier:viewControllerProvider:", init as usize),
            ("identifier", identifier as usize),
            ("title", title as usize),
            ("setTitle:", set_title as usize),
            ("image", image as usize),
            ("setImage:", set_image as usize),
            ("subtitle", subtitle as usize),
            ("setSubtitle:", set_subtitle as usize),
            ("badgeValue", badge as usize),
            ("setBadgeValue:", set_badge as usize),
            ("userInfo", user_info as usize),
            ("setUserInfo:", set_user_info as usize),
            ("customizationIdentifier", customization as usize),
            ("setCustomizationIdentifier:", set_customization as usize),
            ("preferredPlacement", placement as usize),
            ("setPreferredPlacement:", set_placement as usize),
            ("allowsHiding", allows_hiding as usize),
            ("setAllowsHiding:", set_allows_hiding as usize),
            ("isEnabled", is_enabled as usize),
            ("setEnabled:", set_enabled as usize),
            ("isHidden", is_hidden as usize),
            ("setHidden:", set_hidden as usize),
            ("isHiddenByDefault", is_hidden_by_default as usize),
            ("setHiddenByDefault:", set_hidden_by_default as usize),
            ("parent", parent as usize),
            ("tabBarController", tab_bar_controller as usize),
            ("viewController", view_controller as usize),
            ("managingTabGroup", managed_by as usize),
        ],
    );
    let group = define_class("UITabGroup", "UITab", 8);
    methods(
        group,
        &[
            (
                "initWithTitle:image:identifier:children:viewControllerProvider:",
                init_group as usize,
            ),
            ("children", children as usize),
            ("setChildren:", set_children as usize),
            ("tabForIdentifier:", tab_for as usize),
            ("selectedChild", selected_child as usize),
            ("setSelectedChild:", set_selected_child as usize),
            ("defaultChildIdentifier", default_child as usize),
            ("setDefaultChildIdentifier:", set_default_child as usize),
            ("allowsReordering", allows_reordering as usize),
            ("setAllowsReordering:", set_allows_reordering as usize),
            ("displayOrderIdentifiers", order as usize),
            ("setDisplayOrderIdentifiers:", set_order as usize),
            ("managingNavigationController", navigation as usize),
            ("setManagingNavigationController:", set_navigation as usize),
            ("sidebarActions", actions as usize),
            ("setSidebarActions:", set_actions as usize),
            ("sidebarAppearance", appearance as usize),
            ("setSidebarAppearance:", set_appearance as usize),
        ],
    );
    let search = define_class("UISearchTab", "UITab", 8);
    methods(
        search,
        &[
            ("initWithViewControllerProvider:", init_search as usize),
            ("automaticallyActivatesSearch", activates_search as usize),
            ("setAutomaticallyActivatesSearch:", set_activates_search as usize),
        ],
    );
}

// ----- Initializers -----

extern "C" fn init(this: Id, _: Sel, title: Id, image: Id, identifier: Id, provider: Id) -> Id {
    keep(this, "title", title, true);
    keep(this, "image", image, false);
    keep(this, "identifier", identifier, true);
    keep(this, "provider", provider, true);
    this
}

extern "C" fn init_group(this: Id, selector: Sel, title: Id, image: Id, identifier: Id, list: Id, provider: Id) -> Id {
    init(this, selector, title, image, identifier, provider);
    adopt(this, &collections::array_items(list));
    this
}

extern "C" fn init_search(this: Id, _: Sel, provider: Id) -> Id {
    keep(this, "title", string::hand_out("Search"), true);
    let glass = string::hand_out("magnifyingglass");
    let picture = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[glass]);
    keep(this, "image", picture, false);
    keep(this, "identifier", string::hand_out("UISearchTab"), true);
    keep(this, "provider", provider, true);
    property_set(this, "preferredPlacement", PINNED);
    this
}

// ----- The tree -----

fn adopt(group: Id, list: &[Id]) {
    for &old in &children_of(group) {
        if !list.contains(&old) && get_id(old, "parent") == group {
            property_set(old, "parent", 0);
        }
    }
    for &child in list {
        property_set(child, "parent", group as u64);
    }
    let array = collections::array_from(list);
    property_set_object(group, "children", array);
    counted::release(array);
}

pub(super) fn is_group(tab: Id) -> bool {
    let class = runtime::class_named("UITabGroup");
    runtime::send(tab, "isKindOfClass:", &[class]) & 0xFF != 0
}

pub(super) fn is_search(tab: Id) -> bool {
    let class = runtime::class_named("UISearchTab");
    runtime::send(tab, "isKindOfClass:", &[class]) & 0xFF != 0
}

/// A group's children in the order they are displayed in.
pub(super) fn children_of(group: Id) -> Vec<Id> {
    let mut list = collections::array_items(get_id(group, "children"));
    let order: Vec<String> = collections::array_items(get_id(group, "displayOrderIdentifiers"))
        .into_iter()
        .map(string::get)
        .collect();
    if !order.is_empty() {
        // Those the order leaves out keep their places after those it names.
        list.sort_by_key(|&tab| {
            let name = string::get(get_id(tab, "identifier"));
            order.iter().position(|wished| *wished == name).unwrap_or(order.len())
        });
    }
    list
}

/// Tabs and everything inside them.
pub(super) fn every_tab(tabs: &[Id]) -> Vec<Id> {
    let mut found = Vec::new();
    for &tab in tabs {
        found.push(tab);
        if is_group(tab) {
            found.extend(every_tab(&children_of(tab)));
        }
    }
    found
}

pub(super) fn find(tabs: &[Id], wished: Id) -> Id {
    if wished == 0 {
        return 0;
    }
    let wished = string::get(wished);
    every_tab(tabs)
        .into_iter()
        .find(|&tab| string::get(get_id(tab, "identifier")) == wished)
        .unwrap_or(0)
}

/// The controller showing this tab or the group it is in.
pub(super) fn owner_of(tab: Id) -> Id {
    let mut current = tab;
    while current != 0 {
        let owner = get_id(current, "owningController");
        if owner != 0 {
            return owner;
        }
        current = get_id(current, "parent");
    }
    0
}

extern "C" fn children(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&children_of(this))
}

extern "C" fn set_children(this: Id, _: Sel, list: Id) {
    adopt(this, &collections::array_items(list));
    changed(this);
}

extern "C" fn tab_for(this: Id, _: Sel, wished: Id) -> Id {
    find(&children_of(this), wished)
}

/// The child a group shows: the one selected, else the one it was told to start with, else the first.
pub(super) fn shown_child(group: Id) -> Id {
    let list = children_of(group);
    let selected = get_id(group, "selectedChild");
    if list.contains(&selected) {
        return selected;
    }
    let named = find(&list, get_id(group, "defaultChildIdentifier"));
    match named {
        0 => list.iter().copied().find(|&tab| !hidden(tab)).unwrap_or(0),
        tab => tab,
    }
}

extern "C" fn selected_child(this: Id, _: Sel) -> Id {
    shown_child(this)
}

extern "C" fn set_selected_child(this: Id, _: Sel, child: Id) {
    property_set(this, "selectedChild", child as u64);
    changed(this);
}

// ----- View controllers -----

/// Asks the app's block for a tab's controller.
fn ask_provider(tab: Id) -> Id {
    let provider = get_id(tab, "provider");
    if provider == 0 {
        return 0;
    }
    // SAFETY: a `UIViewController *(^)(UITab *)`.
    let invoke: extern "C" fn(usize, Id) -> Id =
        unsafe { std::mem::transmute((*(provider as *const BlockHeader)).invoke) };
    invoke(provider, tab)
}

/// The controller a tab shows, made when first asked for; 0 for a tab that has none.
pub(super) fn controller_of(tab: Id) -> Id {
    if tab == 0 {
        return 0;
    }
    let mut made = get_id(tab, "made");
    if made == 0 {
        made = ask_provider(tab);
        property_set_object(tab, "made", made);
    }
    if made != 0 || !is_group(tab) {
        return made;
    }
    let inside = controller_of(shown_child(tab));
    let navigation = get_id(tab, "managingNavigationController");
    if navigation == 0 {
        return inside;
    }
    if inside != 0 && runtime::send(navigation, "topViewController", &[]) != inside {
        let list = collections::array_autoreleased(&[inside]);
        runtime::send(navigation, "setViewControllers:", &[list]);
    }
    navigation
}
