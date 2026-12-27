//! `UITabBarController`, `UITabBar`, and `UITabBarItem` with clickable bottom tabs.
//!
//! Used by `super::register` during UIKit control setup. Renders a visible bottom tab bar of
//! clickable `UIButton`s that swap hosted child controller views, run appearance callbacks, and
//! notify tab delegates.
//!
//! Uses `super::helpers`, `core_data::{collections, string}`, `graphics::geometry`,
//! `screens::views`, `shared::{counted, object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: bar geometry constants, `register`, generated properties, tab bar item
//! and layout methods, and `UITabBarController` stack/selection logic.

use super::helpers::{
    copied, frame_of, get_flag, get_id, new_object, new_view_named, pair_property, set_frame, super_init_frame, tell,
    text_of, view_class, OBJECT_INSTANCE_SIZE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::traits::{shade_color, Shade};
use crate::apple::screens::views::{load_default_view, screen_points, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{
    define_property, property_get, property_set, property_set_held, property_set_object,
};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Id, Sel};

const TAB_BAR_HEIGHT: f64 = 49.0;
const TOUCH_UP_INSIDE: usize = 1 << 6;
const NOT_FOUND: usize = usize::MAX;
const TAB_BAR_RGBA: Shade = ([0.96, 0.96, 0.97, 0.96], [0.09, 0.09, 0.09, 0.96]);
const TAB_ACTIVE_RGBA: Shade = ([0.0, 0.48, 1.0, 1.0], [0.04, 0.518, 1.0, 1.0]);
const TAB_INACTIVE_RGBA: Shade = ([0.42, 0.42, 0.46, 1.0], [0.46, 0.46, 0.46, 1.0]);

/// Registers `UITabBarItem`, `UITabBar`, and `UITabBarController`.
pub(super) fn register() {
    register_tab_bar_item();
    register_tab_bar();
    register_tab_bar_controller();
}

fn register_tab_bar_item() {
    let item = define_class("UITabBarItem", "UIBarItem", OBJECT_INSTANCE_SIZE);
    methods(
        item,
        &[
            ("initWithTitle:image:tag:", tab_item_init_title as usize),
            ("initWithTabBarSystemItem:tag:", tab_item_init_system as usize),
            ("badgeValue", tab_item_badge as usize),
            ("setBadgeValue:", tab_item_set_badge as usize),
            ("selectedImage", tab_item_selected_image as usize),
            ("setSelectedImage:", tab_item_set_selected_image as usize),
            ("finishedSelectedImage", tab_item_selected_image as usize),
            ("finishedUnselectedImage", tab_item_unselected_image as usize),
            (
                "setFinishedSelectedImage:withFinishedUnselectedImage:",
                tab_item_set_finished_images as usize,
            ),
            ("titlePositionAdjustment", tab_item_offset as usize),
            ("setTitlePositionAdjustment:", tab_item_set_offset as usize),
        ],
    );
    let _ = tab_item_set_unselected_unused;
}

fn register_tab_bar() {
    let bar = view_class("UITabBar", "UIView");
    methods(
        bar,
        &[
            ("initWithFrame:", tab_bar_init as usize),
            ("layoutSubviews", tab_bar_layout as usize),
            ("sizeThatFits:", tab_bar_size_that_fits as usize),
            ("items", tab_bar_items as usize),
            ("setItems:", tab_bar_set_items as usize),
            ("setItems:animated:", tab_bar_set_items_animated as usize),
            ("selectedItem", tab_bar_selected_item as usize),
            ("setSelectedItem:", tab_bar_set_selected_item as usize),
            ("delegate", tab_bar_delegate as usize),
            ("setDelegate:", tab_bar_set_delegate as usize),
            ("barStyle", tab_bar_style as usize),
            ("setBarStyle:", tab_bar_set_style as usize),
            ("tintColor", tab_bar_tint as usize),
            ("setTintColor:", tab_bar_set_tint as usize),
            ("barTintColor", tab_bar_bar_tint as usize),
            ("setBarTintColor:", tab_bar_set_bar_tint as usize),
            ("selectedImageTintColor", tab_bar_selected_tint as usize),
            ("setSelectedImageTintColor:", tab_bar_set_selected_tint as usize),
            ("isTranslucent", tab_bar_translucent as usize),
            ("setTranslucent:", tab_bar_set_translucent as usize),
            ("backgroundImage", tab_bar_background_image as usize),
            ("setBackgroundImage:", tab_bar_set_background_image as usize),
            ("selectionIndicatorImage", tab_bar_indicator as usize),
            ("setSelectionIndicatorImage:", tab_bar_set_indicator as usize),
            ("shadowImage", tab_bar_shadow as usize),
            ("setShadowImage:", tab_bar_set_shadow as usize),
            ("beginCustomizingItems:", stubs::ignore_object as usize),
            ("endCustomizingAnimated:", tab_bar_end_customizing as usize),
            ("isCustomizing", stubs::return_false as usize),
            ("gamebridgeTabTapped:", tab_bar_button_tapped as usize),
        ],
    );
    let _ = (tab_bar_set_items_raw, tab_bar_set_selected_raw);
}

fn register_tab_bar_controller() {
    let controller = define_class("UITabBarController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        controller,
        &[
            ("init", tab_controller_init as usize),
            ("loadView", tab_controller_load_view as usize),
            ("viewWillLayoutSubviews", tab_controller_will_layout as usize),
            ("gamebridgeShown", tab_controller_shown as usize),
            ("viewControllers", tab_controller_view_controllers as usize),
            ("setViewControllers:", tab_controller_set_controllers as usize),
            (
                "setViewControllers:animated:",
                tab_controller_set_controllers_animated as usize,
            ),
            ("selectedViewController", tab_controller_selected_controller as usize),
            (
                "setSelectedViewController:",
                tab_controller_set_selected_controller as usize,
            ),
            ("selectedIndex", tab_controller_selected_index as usize),
            ("setSelectedIndex:", tab_controller_set_selected_index as usize),
            ("moreNavigationController", tab_controller_more_nav as usize),
            ("customizableViewControllers", tab_controller_customizable as usize),
            (
                "setCustomizableViewControllers:",
                tab_controller_set_customizable as usize,
            ),
            ("tabBar", tab_controller_bar as usize),
            ("delegate", tab_controller_delegate as usize),
            ("setDelegate:", tab_controller_set_delegate as usize),
        ],
    );
}

define_property!(tab_item_badge, tab_item_set_badge, "badgeValue", copy, 0);
define_property!(
    tab_item_selected_image,
    tab_item_set_selected_image,
    "selectedImage",
    id,
    0
);
define_property!(
    tab_item_unselected_image,
    tab_item_set_unselected_unused,
    "unselectedImage",
    id,
    0
);
pair_property!(
    tab_item_offset,
    tab_item_set_offset,
    Point,
    x,
    y,
    "titleOffset.x",
    "titleOffset.y"
);
define_property!(tab_bar_items, tab_bar_set_items_raw, "items", id, 0);
define_property!(
    tab_bar_selected_item,
    tab_bar_set_selected_raw,
    "selectedItem",
    assign,
    0
);
define_property!(tab_bar_delegate, tab_bar_set_delegate, "delegate", assign, 0);
define_property!(tab_bar_style, tab_bar_set_style, "barStyle", isize, 0);
define_property!(tab_bar_tint, tab_bar_set_tint, "tintColor", id, 0);
define_property!(tab_bar_bar_tint, tab_bar_set_bar_tint, "barTintColor", id, 0);
define_property!(
    tab_bar_selected_tint,
    tab_bar_set_selected_tint,
    "selectedImageTintColor",
    id,
    0
);
define_property!(tab_bar_translucent, tab_bar_set_translucent, "translucent", bool, true);
define_property!(
    tab_bar_background_image,
    tab_bar_set_background_image,
    "backgroundImage",
    id,
    0
);
define_property!(
    tab_bar_indicator,
    tab_bar_set_indicator,
    "selectionIndicatorImage",
    id,
    0
);
define_property!(tab_bar_shadow, tab_bar_set_shadow, "shadowImage", id, 0);
define_property!(
    tab_controller_delegate,
    tab_controller_set_delegate,
    "delegate",
    assign,
    0
);
define_property!(
    tab_controller_customizable,
    tab_controller_set_customizable,
    "customizableViewControllers",
    copy,
    0
);

fn system_tab_title(system: isize) -> &'static str {
    match system {
        0 => "More",
        1 => "Favorites",
        2 => "Featured",
        3 => "Top Rated",
        4 => "Recents",
        5 => "Contacts",
        6 => "History",
        7 => "Bookmarks",
        8 => "Search",
        9 => "Downloads",
        10 => "Most Recent",
        11 => "Most Viewed",
        _ => "Tab",
    }
}

extern "C" fn tab_item_init_title(this: Id, _: Sel, title: Id, image: Id, tag: isize) -> Id {
    property_set(this, "title", copied(title) as u64);
    property_set_object(this, "image", image);
    property_set(this, "tag", tag as u64);
    property_set(this, "enabled", 1);
    this
}

extern "C" fn tab_item_init_system(this: Id, _: Sel, system: isize, tag: isize) -> Id {
    property_set(this, "title", string::make(system_tab_title(system)) as u64);
    property_set(this, "systemItem", system as u64);
    property_set(this, "tag", tag as u64);
    property_set(this, "enabled", 1);
    this
}

extern "C" fn tab_item_set_finished_images(this: Id, _: Sel, selected: Id, unselected: Id) {
    property_set_object(this, "selectedImage", selected);
    property_set_object(this, "unselectedImage", unselected);
    if get_id(this, "image") == 0 {
        property_set_object(this, "image", unselected);
    }
}

fn refresh_tab_bar(bar: Id) {
    if get_id(bar, "background") == 0 {
        let fill = get_id(bar, "barTintColor");
        property_set(
            bar,
            "background",
            if fill != 0 { fill } else { shade_color(TAB_BAR_RGBA) } as u64,
        );
    }
    for child in view_state(bar).subviews.clone() {
        if get_flag(child, "tabManaged", false) {
            runtime::send(child, "removeFromSuperview", &[]);
        }
    }
    let items = collections::array_items(get_id(bar, "items"));
    if items.is_empty() {
        return;
    }
    let size = frame_of(bar).size;
    let height = if size.height > 0.0 { size.height } else { TAB_BAR_HEIGHT };
    let slot_width = (size.width / items.len() as f64).max(1.0);
    let selected = get_id(bar, "selectedItem");
    for (index, item) in items.into_iter().enumerate() {
        let frame = Rect::new(index as f64 * slot_width, 0.0, slot_width, height);
        let button = new_view_named("UIButton", frame);
        property_set(button, "tabManaged", 1);
        property_set(button, "tabItemIndex", index as u64);
        let base_title = text_of(get_id(item, "title"));
        let badge = text_of(get_id(item, "badgeValue"));
        let title = if badge.is_empty() {
            base_title
        } else {
            format!("{base_title} ({badge})")
        };
        if !title.is_empty() {
            runtime::send(button, "setTitle:forState:", &[string::make(&title), 0]);
        }
        let active = item == selected;
        let image = if active && get_id(item, "selectedImage") != 0 {
            get_id(item, "selectedImage")
        } else {
            get_id(item, "image")
        };
        if image != 0 {
            runtime::send(button, "setImage:forState:", &[image, 0]);
        }
        let color = shade_color(if active { TAB_ACTIVE_RGBA } else { TAB_INACTIVE_RGBA });
        runtime::send(button, "setTitleColor:forState:", &[color, 0]);
        runtime::send(button, "setEnabled:", &[usize::from(get_flag(item, "enabled", true))]);
        runtime::send(
            button,
            "addTarget:action:forControlEvents:",
            &[bar, runtime::sel("gamebridgeTabTapped:"), TOUCH_UP_INSIDE],
        );
        runtime::send(bar, "addSubview:", &[button]);
        counted::release(button);
    }
}

extern "C" fn tab_bar_init(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    refresh_tab_bar(this);
    this
}

extern "C" fn tab_bar_layout(this: Id, _: Sel) {
    refresh_tab_bar(this);
}

extern "C" fn tab_bar_size_that_fits(_this: Id, _: Sel, size: Size) -> Size {
    Size {
        width: size.width,
        height: TAB_BAR_HEIGHT,
    }
}

extern "C" fn tab_bar_set_items(this: Id, _: Sel, items: Id) {
    property_set_object(this, "items", items);
    refresh_tab_bar(this);
}

extern "C" fn tab_bar_set_items_animated(this: Id, _: Sel, items: Id, _animated: u8) {
    property_set_object(this, "items", items);
    refresh_tab_bar(this);
}

extern "C" fn tab_bar_set_selected_item(this: Id, _: Sel, item: Id) {
    property_set_held(this, "selectedItem", item);
    refresh_tab_bar(this);
}

extern "C" fn tab_bar_end_customizing(_this: Id, _: Sel, _animated: u8) -> bool {
    false
}

extern "C" fn tab_bar_button_tapped(this: Id, _: Sel, sender: Id) {
    let index = property_get(sender, "tabItemIndex").unwrap_or(NOT_FOUND as u64) as usize;
    let items = collections::array_items(get_id(this, "items"));
    let Some(&item) = items.get(index) else {
        return;
    };
    let owner = get_id(this, "owningTabBarController");
    if owner != 0 {
        let controllers = tab_list(owner);
        if let Some(&target) = controllers.get(index) {
            let delegate = get_id(owner, "delegate");
            let allowed = tell(
                delegate,
                "tabBarController:shouldSelectViewController:",
                &[owner, target],
            )
            .is_none_or(|answer| answer & 0xFF != 0);
            if !allowed {
                return;
            }
            tab_select_index(owner, index);
            tell(delegate, "tabBarController:didSelectViewController:", &[owner, target]);
            return;
        }
    }
    property_set(this, "selectedItem", item as u64);
    refresh_tab_bar(this);
    tell(get_id(this, "delegate"), "tabBar:didSelectItem:", &[this, item]);
}

fn tab_list(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "viewControllers"))
}

fn tab_layout(this: Id) {
    let container = get_id(this, "view");
    if container == 0 {
        return;
    }
    let size = frame_of(container).size;
    let bar = tab_controller_bar(this, 0);
    if view_state(bar).superview != container {
        runtime::send(container, "addSubview:", &[bar]);
    }
    let bar_frame = Rect::new(0.0, (size.height - TAB_BAR_HEIGHT).max(0.0), size.width, TAB_BAR_HEIGHT);
    if frame_of(bar) != bar_frame {
        set_frame(bar, bar_frame);
        refresh_tab_bar(bar);
    }
    let hosted = get_id(this, "hostedView");
    if hosted != 0 {
        let bar_hidden = get_flag(bar, "hidden", false);
        let content_height = if bar_hidden {
            size.height
        } else {
            (size.height - TAB_BAR_HEIGHT).max(0.0)
        };
        let target = Rect::new(0.0, 0.0, size.width, content_height);
        if frame_of(hosted) != target {
            set_frame(hosted, target);
        }
    }
}

fn tab_sync_selected(this: Id) {
    let container = get_id(this, "view");
    let list = tab_list(this);
    let index = property_get(this, "selectedIndex").unwrap_or(NOT_FOUND as u64) as usize;
    let selected = list.get(index).copied().unwrap_or(0);
    let bar = tab_controller_bar(this, 0);
    let items: Vec<Id> = list
        .iter()
        .map(|&controller| runtime::send(controller, "tabBarItem", &[]))
        .collect();
    let item_array = collections::array_from(&items);
    property_set_object(bar, "items", item_array);
    counted::release(item_array);
    property_set(bar, "selectedItem", items.get(index).copied().unwrap_or(0) as u64);
    refresh_tab_bar(bar);
    if container == 0 {
        return;
    }
    let previous = get_id(this, "hostedController");
    let old_view = get_id(this, "hostedView");
    let new_view = if selected != 0 {
        runtime::send(selected, "view", &[])
    } else {
        0
    };
    let on_screen = get_flag(this, "onScreen", false);
    if previous != 0 && previous != selected && on_screen {
        runtime::send(previous, "viewWillDisappear:", &[0]);
    }
    if old_view != 0 && old_view != new_view && view_state(old_view).superview == container {
        runtime::send(old_view, "removeFromSuperview", &[]);
    }
    if previous != 0 && previous != selected && on_screen {
        runtime::send(previous, "viewDidDisappear:", &[0]);
    }
    property_set(this, "hostedController", selected as u64);
    property_set(this, "hostedView", new_view as u64);
    if selected != 0 && previous != selected && on_screen {
        runtime::send(selected, "viewWillAppear:", &[0]);
    }
    if new_view != 0 && view_state(new_view).superview != container {
        runtime::send(container, "insertSubview:atIndex:", &[new_view, 0]);
    }
    tab_layout(this);
    if selected != 0 && previous != selected && on_screen {
        runtime::send(selected, "viewDidAppear:", &[0]);
    }
}

fn tab_select_index(this: Id, index: usize) {
    if index >= tab_list(this).len() {
        return;
    }
    property_set(this, "selectedIndex", index as u64);
    tab_sync_selected(this);
}

fn tab_apply_controllers(this: Id, list: &[Id]) {
    for &controller in &tab_list(this) {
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
    let controller_array = collections::array_from(list);
    property_set_object(this, "viewControllers", controller_array);
    counted::release(controller_array);
    let current = property_get(this, "selectedIndex").unwrap_or(NOT_FOUND as u64) as usize;
    let next = if list.is_empty() {
        NOT_FOUND
    } else if current < list.len() {
        current
    } else {
        0
    };
    property_set(this, "selectedIndex", next as u64);
    tab_sync_selected(this);
}

extern "C" fn tab_controller_init(this: Id, _: Sel) -> Id {
    property_set(this, "selectedIndex", NOT_FOUND as u64);
    this
}

extern "C" fn tab_controller_load_view(this: Id, _: Sel) {
    load_default_view(this);
    tab_sync_selected(this);
}

extern "C" fn tab_controller_will_layout(this: Id, _: Sel) {
    tab_layout(this);
}

extern "C" fn tab_controller_shown(this: Id, _: Sel) {
    property_set(this, "onScreen", 1);
    tab_sync_selected(this);
}

extern "C" fn tab_controller_view_controllers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&tab_list(this))
}

extern "C" fn tab_controller_set_controllers(this: Id, _: Sel, list: Id) {
    tab_apply_controllers(this, &collections::array_items(list));
}

extern "C" fn tab_controller_set_controllers_animated(this: Id, _: Sel, list: Id, _animated: u8) {
    tab_apply_controllers(this, &collections::array_items(list));
}

extern "C" fn tab_controller_selected_index(this: Id, _: Sel) -> usize {
    property_get(this, "selectedIndex").unwrap_or(NOT_FOUND as u64) as usize
}

extern "C" fn tab_controller_set_selected_index(this: Id, _: Sel, index: usize) {
    tab_select_index(this, index);
}

extern "C" fn tab_controller_selected_controller(this: Id, _: Sel) -> Id {
    let list = tab_list(this);
    list.get(tab_controller_selected_index(this, 0)).copied().unwrap_or(0)
}

extern "C" fn tab_controller_set_selected_controller(this: Id, _: Sel, controller: Id) {
    if let Some(index) = tab_list(this).iter().position(|&item| item == controller) {
        tab_select_index(this, index);
    }
}

extern "C" fn tab_controller_more_nav(this: Id, _: Sel) -> Id {
    let existing = get_id(this, "moreNavigationController");
    if existing != 0 {
        return existing;
    }
    let created = new_object("UINavigationController");
    property_set_object(this, "moreNavigationController", created);
    created
}

extern "C" fn tab_controller_bar(this: Id, _: Sel) -> Id {
    let existing = get_id(this, "tabBar");
    if existing != 0 {
        return existing;
    }
    let (w, h, _) = screen_points();
    let bar = new_view_named(
        "UITabBar",
        Rect::new(0.0, (h - TAB_BAR_HEIGHT).max(0.0), w, TAB_BAR_HEIGHT),
    );
    property_set(bar, "owningTabBarController", this as u64);
    property_set_object(this, "tabBar", bar);
    bar
}
