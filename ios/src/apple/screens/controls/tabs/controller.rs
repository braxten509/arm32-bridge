//! `UITabBarController`: which screen shows, and where the bar, the sidebar and the accessory stand.
//!
//! Used by `super` and its parts. Uses `super::{accessory, bar, bar_drawing, minimizing, model, selecting}`,
//! `controls::{bar_items, helpers}`, `core_data::collections`, `screens::views`, `shared::{counted, object,
//! properties}` and `apple_objects::runtime`.
//!
//! It works from its `viewControllers` or, if it was given any, from its `tabs`. A phone has the bar at the
//! bottom; a wide screen has it at the top, or a sidebar beside the content.
//!
//! Main parts, in order: `register`, settings, what is shown, layout, and view controllers and tabs.

use super::selecting::{select_tab, selected_controller, selected_index, set_selected_controller, set_selected_index};
use super::{accessory, bar, bar_drawing, covered, minimizing, model, saved, sidebar};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::Rect;
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_id, new_object, new_view_named, set_frame, OBJECT_INSTANCE_SIZE,
};
use crate::apple::screens::views::{built_for_ios6, load_default_view, screen_points, uses_modern_uikit, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

pub(super) const NOT_FOUND: usize = usize::MAX;
/// `UITabBarControllerMode`.
const MODE_BAR: u64 = 1;
const MODE_SIDEBAR: u64 = 2;
/// The system from which a wide screen has its bar at the top.
const TOP_BAR_SYSTEM: u32 = 18;
const WIDE: f64 = 700.0;
const TALL: f64 = 500.0;

/// Where the tabs are offered.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Place {
    Bottom,
    Top,
    Sidebar,
}

pub(super) fn register() {
    let controller = define_class("UITabBarController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("init", init as usize),
            ("loadView", load_view as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("gamebridgeShown", shown as usize),
            ("viewControllers", view_controllers as usize),
            ("setViewControllers:", set_controllers as usize),
            ("setViewControllers:animated:", set_controllers_animated as usize),
            ("selectedViewController", selected_controller as usize),
            ("setSelectedViewController:", set_selected_controller as usize),
            ("selectedIndex", selected_index as usize),
            ("setSelectedIndex:", set_selected_index as usize),
            ("moreNavigationController", more_navigation as usize),
            ("customizableViewControllers", customizable as usize),
            ("setCustomizableViewControllers:", set_customizable as usize),
            ("tabBar", tab_bar as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("tabs", tabs as usize),
            ("setTabs:", set_tabs as usize),
            ("setTabs:animated:", set_tabs_animated as usize),
            ("selectedTab", selected_tab as usize),
            ("setSelectedTab:", set_selected_tab as usize),
            ("tabForIdentifier:", tab_for as usize),
            ("mode", mode as usize),
            ("setMode:", set_mode as usize),
            ("sidebar", side as usize),
            ("isTabBarHidden", bar_hidden as usize),
            ("setTabBarHidden:", set_bar_hidden as usize),
            ("setTabBarHidden:animated:", set_bar_hidden_animated as usize),
            ("tabBarMinimizeBehavior", minimize as usize),
            ("setTabBarMinimizeBehavior:", set_minimize as usize),
            ("bottomAccessory", bottom_accessory as usize),
            ("setBottomAccessory:", set_accessory as usize),
            ("setBottomAccessory:animated:", set_accessory_animated as usize),
            ("compactTabIdentifiers", compact as usize),
            ("setCompactTabIdentifiers:", set_compact as usize),
            ("customizationIdentifier", customization as usize),
            ("setCustomizationIdentifier:", set_customization as usize),
            ("contentLayoutGuide", content_guide as usize),
        ],
    );
}

// ----- Settings -----

extern "C" fn init(this: Id, _: Sel) -> Id {
    property_set(this, "selectedIndex", NOT_FOUND as u64);
    if uses_modern_uikit() {
        runtime::send(this, "view", &[]);
    }
    this
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

extern "C" fn customizable(this: Id, _: Sel) -> Id {
    match property_get(this, "customizableViewControllers") {
        Some(list) => list as Id,
        // Unless the app says otherwise, all of them may be rearranged.
        None => collections::array_autoreleased(&list_of(this)),
    }
}

extern "C" fn set_customizable(this: Id, _: Sel, list: Id) {
    model::keep(this, "customizableViewControllers", list, true);
}

extern "C" fn mode(this: Id, _: Sel) -> isize {
    property_get(this, "mode").unwrap_or(0) as isize
}

extern "C" fn set_mode(this: Id, _: Sel, mode: isize) {
    property_set(this, "mode", mode as u64);
    refresh(this);
}

extern "C" fn minimize(this: Id, _: Sel) -> isize {
    property_get(this, "tabBarMinimizeBehavior").unwrap_or(0) as isize
}

extern "C" fn set_minimize(this: Id, _: Sel, behavior: isize) {
    property_set(this, "tabBarMinimizeBehavior", behavior as u64);
    property_set(tab_bar_of(this), "tabMinimized", 0);
    refresh(this);
}

extern "C" fn compact(this: Id, _: Sel) -> Id {
    get_id(this, "compactTabIdentifiers")
}

extern "C" fn set_compact(this: Id, _: Sel, list: Id) {
    model::keep(this, "compactTabIdentifiers", list, true);
    refresh(this);
}

extern "C" fn customization(this: Id, _: Sel) -> Id {
    get_id(this, "customizationIdentifier")
}

extern "C" fn set_customization(this: Id, _: Sel, name: Id) {
    model::keep(this, "customizationIdentifier", name, true);
}

extern "C" fn bar_hidden(this: Id, _: Sel) -> bool {
    get_flag(this, "tabBarHidden", false)
}

extern "C" fn set_bar_hidden(this: Id, _: Sel, hidden: bool) {
    property_set(this, "tabBarHidden", hidden.into());
    layout(this);
}

extern "C" fn set_bar_hidden_animated(this: Id, selector: Sel, hidden: bool, _animated: u8) {
    set_bar_hidden(this, selector, hidden);
}

extern "C" fn side(this: Id, _: Sel) -> Id {
    sidebar::of(this)
}

extern "C" fn bottom_accessory(this: Id, _: Sel) -> Id {
    get_id(this, "bottomAccessory")
}

extern "C" fn set_accessory(this: Id, _: Sel, value: Id) {
    accessory::take_out(get_id(this, "bottomAccessory"));
    property_set_object(this, "bottomAccessory", value);
    layout(this);
}

extern "C" fn set_accessory_animated(this: Id, selector: Sel, value: Id, _animated: u8) {
    set_accessory(this, selector, value);
}

/// The area the bar leaves free is the shown screen itself.
extern "C" fn content_guide(this: Id, _: Sel) -> Id {
    let hosted = get_id(this, "hostedView");
    let view = match hosted {
        0 => runtime::send(this, "view", &[]),
        hosted => hosted,
    };
    runtime::send(view, "safeAreaLayoutGuide", &[])
}

extern "C" fn tab_bar(this: Id, _: Sel) -> Id {
    tab_bar_of(this)
}

pub(super) fn tab_bar_of(this: Id) -> Id {
    let existing = get_id(this, "tabBar");
    if existing != 0 {
        return existing;
    }
    let (width, height, _) = screen_points();
    let top = (height - bar::bar_height()).max(0.0);
    let made = new_view_named("UITabBar", Rect::new(0.0, top, width, bar::bar_height()));
    property_set(made, "owningTabBarController", this as u64);
    property_set_object(this, "tabBar", made);
    counted::release(made);
    made
}

extern "C" fn more_navigation(this: Id, _: Sel) -> Id {
    more_of(this)
}

pub(super) fn more_of(this: Id) -> Id {
    let existing = get_id(this, "moreNavigationController");
    if existing != 0 {
        return existing;
    }
    let made = new_object("UINavigationController");
    property_set_object(this, "moreNavigationController", made);
    counted::release(made);
    made
}

// ----- What is shown -----

pub(super) fn list_of(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "viewControllers"))
}

pub(super) fn tabs_of(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "tabs"))
}

fn is_wide() -> bool {
    let (width, height, _) = screen_points();
    width >= WIDE && height >= TALL
}

pub(super) fn place_of(this: Id) -> Place {
    if !is_wide() || built_for_ios6() || !built_with_sdk_at_least(TOP_BAR_SYSTEM) {
        return Place::Bottom;
    }
    match wants_sidebar(this) && !sidebar::is_hidden(this) {
        true => Place::Sidebar,
        false => Place::Top,
    }
}

/// Whether the screen and the tabs call for a sidebar, shown or hidden.
pub(super) fn wants_sidebar(this: Id) -> bool {
    if !is_wide() || built_for_ios6() || !built_with_sdk_at_least(TOP_BAR_SYSTEM) {
        return false;
    }
    let mode = property_get(this, "mode").unwrap_or(0);
    let tabs = tabs_of(this);
    let sectioned = tabs.iter().any(|&tab| model::is_group(tab));
    !tabs.is_empty() && (mode == MODE_SIDEBAR || (mode != MODE_BAR && sectioned))
}

/// The tabs the bar offers, those pinned to its end last.
pub(super) fn bar_tabs(this: Id) -> Vec<Id> {
    let tabs = tabs_of(this);
    let named = collections::array_items(get_id(this, "compactTabIdentifiers"));
    if !named.is_empty() && !is_wide() {
        return named
            .into_iter()
            .map(|name| model::find(&tabs, name))
            .filter(|&tab| tab != 0 && !model::hidden(tab))
            .collect();
    }
    let offered = |tab: &Id| {
        let placement = property_get(*tab, "preferredPlacement").unwrap_or(0);
        !model::hidden(*tab) && placement != model::SIDEBAR_ONLY && placement != model::OPTIONAL
    };
    let mut list: Vec<Id> = tabs.into_iter().filter(offered).collect();
    list.sort_by_key(|&tab| {
        let pinned = property_get(tab, "preferredPlacement") == Some(model::PINNED);
        u8::from(pinned || model::is_search(tab))
    });
    list
}

/// The bar item that stands for a tab, kept up to date with it.
fn item_for(tab: Id) -> Id {
    let mut item = get_id(tab, "barItem");
    if item == 0 {
        item = new_object("UITabBarItem");
        property_set_object(tab, "barItem", item);
        counted::release(item);
    }
    property_set(item, "tabOfItem", tab as u64);
    property_set_object(item, "title", get_id(tab, "title"));
    property_set_object(item, "image", get_id(tab, "image"));
    property_set_object(item, "badgeValue", get_id(tab, "badgeValue"));
    let enabled = get_flag(tab, "enabled", true);
    property_set(item, "enabled", enabled.into());
    item
}

/// The controller whose view is on screen.
pub(super) fn shown_controller(this: Id) -> Id {
    if get_flag(this, "showsMore", false) {
        return more_of(this);
    }
    if !tabs_of(this).is_empty() {
        return model::controller_of(get_id(this, "selectedTab"));
    }
    let index = property_get(this, "selectedIndex").unwrap_or(NOT_FOUND as u64) as usize;
    list_of(this).get(index).copied().unwrap_or(0)
}

/// The tab at the root of the selected one.
pub(super) fn root_tab(tab: Id) -> Id {
    let mut current = tab;
    while current != 0 && get_id(current, "parent") != 0 {
        current = get_id(current, "parent");
    }
    current
}

fn sync_bar(this: Id) {
    let bar = tab_bar_of(this);
    let (items, selected): (Vec<Id>, Id) = if tabs_of(this).is_empty() {
        let list = list_of(this);
        let items: Vec<Id> = list
            .iter()
            .map(|&controller| runtime::send(controller, "tabBarItem", &[]))
            .collect();
        let index = property_get(this, "selectedIndex").unwrap_or(NOT_FOUND as u64) as usize;
        let selected = items.get(index).copied().unwrap_or(0);
        (items, selected)
    } else {
        let current = root_tab(get_id(this, "selectedTab"));
        let mut selected = 0;
        let items = bar_tabs(this)
            .into_iter()
            .map(|tab| {
                let item = item_for(tab);
                if tab == current {
                    selected = item;
                }
                item
            })
            .collect();
        (items, selected)
    };
    bar::keep_items(bar, &items);
    let selected = match get_flag(this, "showsMore", false) {
        true => get_id(bar, "moreItem"),
        false => selected,
    };
    property_set(bar, "selectedItem", selected as u64);
    property_set(bar, "tabAtTop", (place_of(this) == Place::Top).into());
    bar_drawing::draw(bar);
}

/// Puts the chosen screen in the view, with the appearance calls Apple makes.
fn host(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    let selected = shown_controller(this);
    let previous = get_id(this, "hostedController");
    let old_view = get_id(this, "hostedView");
    let new_view = match selected {
        0 => 0,
        controller => runtime::send(controller, "view", &[]),
    };
    let on_screen = get_flag(this, "onScreen", false);
    let changes = previous != selected && on_screen;
    if previous != 0 && changes {
        runtime::send(previous, "viewWillDisappear:", &[0]);
    }
    if old_view != 0 && old_view != new_view && view_state(old_view).superview == container {
        runtime::send(old_view, "removeFromSuperview", &[]);
    }
    if previous != 0 && changes {
        runtime::send(previous, "viewDidDisappear:", &[0]);
    }
    property_set(this, "hostedController", selected as u64);
    property_set(this, "hostedView", new_view as u64);
    if selected != 0 && changes {
        runtime::send(selected, "viewWillAppear:", &[0]);
    }
    if new_view != 0 && view_state(new_view).superview != container {
        runtime::send(container, "insertSubview:atIndex:", &[new_view, 0]);
    }
    layout(this);
    if selected != 0 && changes {
        runtime::send(selected, "viewDidAppear:", &[0]);
    }
}

/// Draws the bar and the sidebar and shows the chosen screen.
pub(super) fn refresh(this: Id) {
    sync_bar(this);
    host(this);
}

// ----- Layout -----

pub(super) fn layout(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    let size = frame_of(container).size;
    let bar = tab_bar_of(this);
    let place = place_of(this);
    let side = sidebar::lay_out(this, container, place == Place::Sidebar);
    let hidden = get_flag(this, "tabBarHidden", false) || get_flag(bar, "hidden", false);
    let in_view = view_state(bar).superview == container;
    if place == Place::Sidebar || get_flag(this, "tabBarHidden", false) {
        if in_view {
            runtime::send(bar, "removeFromSuperview", &[]);
        }
    } else if !in_view {
        runtime::send(container, "addSubview:", &[bar]);
    }
    let minimized = get_flag(bar, "tabMinimized", false);
    let height = bar::bar_height();
    let mut content = Rect::new(side, 0.0, (size.width - side).max(0.0), size.height);
    let accessory = get_id(this, "bottomAccessory");
    // The newer looks' bar floats over the content, which runs on to the screen's lower edge.
    let floating = place == Place::Bottom && !hidden && bar_drawing::floats(bar, size.width);
    match place {
        Place::Bottom if !hidden => {
            bar_drawing::place(bar, Rect::new(0.0, (size.height - height).max(0.0), size.width, height));
            if !minimized && !floating {
                content.size.height = (size.height - height).max(0.0);
            }
        }
        Place::Top if !hidden => {
            bar_drawing::place(bar, Rect::new(0.0, 0.0, size.width, height));
            content.origin.y = height;
            content.size.height = (size.height - height).max(0.0);
        }
        _ => {}
    }
    let bottom_bar = place == Place::Bottom && !hidden;
    let taken = accessory::lay_out(accessory, container, content, bottom_bar, minimized);
    let covered = if floating { height + taken } else { 0.0 };
    if !floating {
        content.size.height = (content.size.height - taken).max(0.0);
    }
    let hosted = get_id(this, "hostedView");
    covered::say_covered(container, hosted, covered);
    if hosted != 0 && frame_of(hosted) != content {
        set_frame(hosted, content);
    }
    minimizing::watch(this);
}

extern "C" fn load_view(this: Id, _: Sel) {
    load_default_view(this);
    refresh(this);
}

extern "C" fn will_layout(this: Id, _: Sel) {
    let bar = tab_bar_of(this);
    let at_top = place_of(this) == Place::Top;
    if get_flag(bar, "tabAtTop", false) != at_top {
        sync_bar(this);
    }
    layout(this);
}

extern "C" fn shown(this: Id, _: Sel) {
    property_set(this, "onScreen", 1);
    refresh(this);
}

// ----- View controllers and tabs -----

extern "C" fn view_controllers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&list_of(this))
}

/// Makes `list` the controller's children and lets the others go.
pub(super) fn adopt(this: Id, old: &[Id], list: &[Id]) {
    for &controller in old {
        if !list.contains(&controller) {
            if get_id(controller, "tabBarController") == this {
                property_set(controller, "tabBarController", 0);
            }
            if get_id(controller, "parentController") == this {
                counted::retain(controller);
                runtime::send(controller, "willMoveToParentViewController:", &[0]);
                runtime::send(controller, "removeFromParentViewController", &[]);
                _ = counted::autorelease(controller);
            }
        }
    }
    for &controller in list {
        property_set(controller, "tabBarController", this as u64);
        if get_id(controller, "parentController") != this {
            runtime::send(this, "addChildViewController:", &[controller]);
            runtime::send(controller, "didMoveToParentViewController:", &[this]);
        }
    }
}

extern "C" fn set_controllers(this: Id, _: Sel, list: Id) {
    let list = collections::array_items(list);
    adopt(this, &list_of(this), &list);
    let array = collections::array_from(&list);
    property_set_object(this, "viewControllers", array);
    counted::release(array);
    property_set_object(this, "tabs", 0);
    property_set(this, "showsMore", 0);
    let current = property_get(this, "selectedIndex").unwrap_or(NOT_FOUND as u64) as usize;
    let next = match list.len() {
        0 => NOT_FOUND,
        count if current < count => current,
        _ => 0,
    };
    property_set(this, "selectedIndex", next as u64);
    refresh(this);
}

extern "C" fn set_controllers_animated(this: Id, selector: Sel, list: Id, _animated: u8) {
    set_controllers(this, selector, list);
}

extern "C" fn tabs(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&tabs_of(this))
}

extern "C" fn set_tabs(this: Id, _: Sel, list: Id) {
    let old_tabs = tabs_of(this);
    let list = collections::array_items(list);
    let old_controllers: Vec<Id> = model::every_tab(&old_tabs)
        .into_iter()
        .map(model::controller_of)
        .filter(|&controller| controller != 0)
        .collect();
    let new_controllers: Vec<Id> = model::every_tab(&list)
        .into_iter()
        .map(model::controller_of)
        .filter(|&controller| controller != 0)
        .collect();
    for controller in old_controllers {
        if !new_controllers.contains(&controller) {
            if get_id(this, "hostedController") == controller {
                let hosted = get_id(this, "hostedView");
                if hosted != 0 && view_state(hosted).superview == get_id(this, "view") {
                    runtime::send(hosted, "removeFromSuperview", &[]);
                }
                property_set(this, "hostedController", 0);
                property_set(this, "hostedView", 0);
            }
            if get_id(controller, "tabBarController") == this {
                property_set(controller, "tabBarController", 0);
            }
            if get_id(controller, "parentController") == this {
                counted::retain(controller);
                runtime::send(controller, "willMoveToParentViewController:", &[0]);
                runtime::send(controller, "removeFromParentViewController", &[]);
                _ = counted::autorelease(controller);
            }
        }
    }
    for &tab in &old_tabs {
        if !list.contains(&tab) {
            property_set(tab, "owningController", 0);
        }
    }
    for &tab in &list {
        property_set(tab, "owningController", this as u64);
    }
    let array = collections::array_from(&list);
    property_set_object(this, "tabs", array);
    counted::release(array);
    saved::restore(this);
    if !model::every_tab(&list).contains(&get_id(this, "selectedTab")) {
        let first = list.iter().copied().find(|&tab| !model::hidden(tab)).unwrap_or(0);
        property_set_object(this, "selectedTab", first);
    }
    refresh(this);
}

extern "C" fn set_tabs_animated(this: Id, selector: Sel, list: Id, _animated: u8) {
    set_tabs(this, selector, list);
}

extern "C" fn tab_for(this: Id, _: Sel, name: Id) -> Id {
    model::find(&tabs_of(this), name)
}

extern "C" fn selected_tab(this: Id, _: Sel) -> Id {
    get_id(this, "selectedTab")
}

extern "C" fn set_selected_tab(this: Id, _: Sel, tab: Id) {
    select_tab(this, tab);
}
