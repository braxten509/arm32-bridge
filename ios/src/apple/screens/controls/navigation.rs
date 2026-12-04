//! `UIViewController` navigation/toolbar extensions and `UINavigationController` stack management.
//!
//! Used by `super::register` during UIKit control setup and by `screens::views` when presenting
//! or setting root navigation controllers (`gamebridgeShown`).
//!
//! Uses `super::{bars, helpers}`, `core_data::{collections, string}`, `graphics::geometry`,
//! `screens::views`, `shared::{counted, object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `UIViewController` extra property/method handlers, and
//! `UINavigationController` stack push/pop/bar/delegate handlers.

use super::bars::BAR_HEIGHT;
use super::helpers::{
    copied, get_flag, get_id, later, new_object, new_view, new_view_named, pair_property, tell, OBJECT_INSTANCE_SIZE,
};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views::screen_points;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// Registers `UIViewController` extras and the `UINavigationController` class.
pub(super) fn register() {
    let controller = runtime::class_named("UIViewController");
    methods(
        controller,
        &[
            ("navigationItem", controller_navigation_item as usize),
            ("title", controller_title as usize),
            ("setTitle:", controller_set_title as usize),
            ("toolbarItems", controller_toolbar_items as usize),
            ("setToolbarItems:", controller_set_toolbar_items as usize),
            (
                "setToolbarItems:animated:",
                controller_set_toolbar_items_animated as usize,
            ),
            ("hidesBottomBarWhenPushed", controller_hides_bottom_bar as usize),
            ("setHidesBottomBarWhenPushed:", controller_set_hides_bottom_bar as usize),
            ("modalPresentationStyle", controller_modal_style as usize),
            ("setModalPresentationStyle:", controller_set_modal_style as usize),
            ("contentSizeForViewInPopover", controller_popover_size as usize),
            ("setContentSizeForViewInPopover:", controller_set_popover_size as usize),
            ("preferredContentSize", controller_popover_size as usize),
            ("setPreferredContentSize:", controller_set_popover_size as usize),
            ("isBeingPresented", stubs::return_false as usize),
            ("isBeingDismissed", stubs::return_false as usize),
            ("isMovingToParentViewController", stubs::return_false as usize),
            ("isMovingFromParentViewController", stubs::return_false as usize),
        ],
    );

    let nav = define_class("UINavigationController", "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        nav,
        &[
            ("init", nav_init as usize),
            ("gamebridgeShown", nav_shown as usize),
            ("initWithRootViewController:", nav_init_with_root as usize),
            (
                "initWithNavigationBarClass:toolbarClass:",
                nav_init_with_classes as usize,
            ),
            ("viewControllers", nav_view_controllers as usize),
            ("setViewControllers:", nav_set_view_controllers as usize),
            (
                "setViewControllers:animated:",
                nav_set_view_controllers_animated as usize,
            ),
            ("pushViewController:animated:", nav_push as usize),
            ("popViewControllerAnimated:", nav_pop as usize),
            ("popToRootViewControllerAnimated:", nav_pop_to_root as usize),
            ("popToViewController:animated:", nav_pop_to_controller as usize),
            ("topViewController", nav_top as usize),
            ("visibleViewController", nav_visible as usize),
            ("navigationBar", nav_bar as usize),
            ("toolbar", nav_toolbar as usize),
            ("isNavigationBarHidden", nav_bar_hidden as usize),
            ("setNavigationBarHidden:", nav_set_bar_hidden as usize),
            ("setNavigationBarHidden:animated:", nav_set_bar_hidden_animated as usize),
            ("isToolbarHidden", nav_toolbar_hidden as usize),
            ("setToolbarHidden:", nav_set_toolbar_hidden as usize),
            ("setToolbarHidden:animated:", nav_set_toolbar_hidden_animated as usize),
            ("delegate", nav_delegate as usize),
            ("setDelegate:", nav_set_delegate as usize),
        ],
    );
}

define_property!(
    controller_toolbar_items,
    controller_set_toolbar_items,
    "toolbarItems",
    id,
    0
);
define_property!(
    controller_hides_bottom_bar,
    controller_set_hides_bottom_bar,
    "hidesBottomBarWhenPushed",
    bool,
    false
);
define_property!(
    controller_modal_style,
    controller_set_modal_style,
    "modalPresentationStyle",
    isize,
    0
);
pair_property!(
    controller_popover_size,
    controller_set_popover_size,
    Size,
    width,
    height,
    "popoverSize.w",
    "popoverSize.h"
);
define_property!(nav_bar_hidden, nav_set_bar_hidden, "navigationBarHidden", bool, false);
define_property!(nav_toolbar_hidden, nav_set_toolbar_hidden, "toolbarHidden", bool, true);
define_property!(nav_delegate, nav_set_delegate, "delegate", assign, 0);

extern "C" fn controller_navigation_item(this: Id, _: Sel) -> Id {
    if let Some(item) = property_get(this, "navigationItem") {
        return item as Id;
    }
    let item = new_object("UINavigationItem");
    property_set(item, "title", get_id(this, "title") as u64);
    property_set(this, "navigationItem", item as u64);
    item
}

extern "C" fn controller_title(this: Id, _: Sel) -> Id {
    get_id(this, "title")
}

extern "C" fn controller_set_title(this: Id, _: Sel, title: Id) {
    let title = copied(title);
    property_set(this, "title", title as u64);
    if let Some(item) = property_get(this, "navigationItem") {
        property_set(item as Id, "title", title as u64);
    }
}

extern "C" fn controller_set_toolbar_items_animated(this: Id, _: Sel, items: Id, _animated: u8) {
    property_set(this, "toolbarItems", items as u64);
}

fn nav_stack(this: Id) -> Vec<Id> {
    collections::array_items(get_id(this, "viewControllers"))
}

/// Sends paired `willShowViewController:animated:` and deferred `didShowViewController:animated:` messages.
fn nav_tell_shown(this: Id, top: Id, animated: bool) {
    let delegate = get_id(this, "delegate");
    if delegate == 0 || top == 0 {
        return;
    }
    let arguments = [this, top, animated as usize];
    tell(
        delegate,
        "navigationController:willShowViewController:animated:",
        &arguments,
    );
    later(move || {
        tell(
            delegate,
            "navigationController:didShowViewController:animated:",
            &arguments,
        );
    });
}

/// Announces the top controller when the navigation controller first appears on screen.
extern "C" fn nav_shown(this: Id, _: Sel) {
    if !get_flag(this, "onScreen", false) {
        property_set(this, "onScreen", 1);
        nav_tell_shown(this, nav_stack(this).last().copied().unwrap_or(0), false);
    }
}

/// Replaces the navigation stack, updating `navigationController` back-links and notifying the delegate.
fn nav_set_stack(this: Id, list: &[Id], animated: bool) {
    let old = nav_stack(this);
    for &controller in old.iter().filter(|controller| !list.contains(controller)) {
        if get_id(controller, "navigationController") == this {
            property_set(controller, "navigationController", 0);
        }
    }
    for &controller in list {
        property_set(controller, "navigationController", this as u64);
    }
    property_set(this, "viewControllers", collections::array_from(list) as u64);
    // Autorelease old stack members so a popped controller stays alive for its caller.
    old.iter().for_each(|&controller| _ = counted::autorelease(controller));
    let top = list.last().copied().unwrap_or(0);
    if get_flag(this, "onScreen", false) && old.last().copied().unwrap_or(0) != top {
        nav_tell_shown(this, top, animated);
    }
}

extern "C" fn nav_init(this: Id, _: Sel) -> Id {
    nav_set_stack(this, &[], false);
    this
}

extern "C" fn nav_init_with_root(this: Id, _: Sel, root: Id) -> Id {
    nav_set_stack(this, &[root][..usize::from(root != 0)], false);
    this
}

extern "C" fn nav_init_with_classes(this: Id, _: Sel, bar: Class, toolbar: Class) -> Id {
    nav_set_stack(this, &[], false);
    if bar != 0 {
        property_set(this, "navigationBar", new_view(bar, Rect::default()) as u64);
    }
    if toolbar != 0 {
        property_set(this, "toolbar", new_view(toolbar, Rect::default()) as u64);
    }
    this
}

extern "C" fn nav_view_controllers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&nav_stack(this))
}

extern "C" fn nav_set_view_controllers(this: Id, _: Sel, list: Id) {
    nav_set_stack(this, &collections::array_items(list), false);
}

extern "C" fn nav_set_view_controllers_animated(this: Id, _: Sel, list: Id, animated: u8) {
    nav_set_stack(this, &collections::array_items(list), animated != 0);
}

extern "C" fn nav_push(this: Id, _: Sel, controller: Id, animated: u8) {
    if controller == 0 {
        return;
    }
    let mut stack = nav_stack(this);
    stack.push(controller);
    nav_set_stack(this, &stack, animated != 0);
    crate::log!(
        "navigation controller {this:#x} shows {} (not drawn yet)",
        string::describe_class_of(controller)
    );
}

extern "C" fn nav_pop(this: Id, _: Sel, animated: u8) -> Id {
    let mut stack = nav_stack(this);
    if stack.len() < 2 {
        return 0;
    }
    let popped = stack.pop().unwrap_or(0);
    nav_set_stack(this, &stack, animated != 0);
    popped
}

fn nav_pop_to(this: Id, keep: usize, animated: u8) -> Id {
    let mut stack = nav_stack(this);
    if keep >= stack.len() {
        return collections::array_from(&[]);
    }
    let popped = stack.split_off(keep);
    nav_set_stack(this, &stack, animated != 0);
    collections::array_autoreleased(&popped)
}

extern "C" fn nav_pop_to_root(this: Id, _: Sel, animated: u8) -> Id {
    nav_pop_to(this, 1, animated)
}

extern "C" fn nav_pop_to_controller(this: Id, _: Sel, controller: Id, animated: u8) -> Id {
    match nav_stack(this).iter().position(|&item| item == controller) {
        Some(index) => nav_pop_to(this, index + 1, animated),
        None => 0,
    }
}

extern "C" fn nav_top(this: Id, _: Sel) -> Id {
    nav_stack(this).last().copied().unwrap_or(0)
}

extern "C" fn nav_visible(this: Id, _: Sel) -> Id {
    match get_id(this, "presented") {
        0 => nav_stack(this).last().copied().unwrap_or(0),
        shown => shown,
    }
}

extern "C" fn nav_bar(this: Id, _: Sel) -> Id {
    if let Some(bar) = property_get(this, "navigationBar") {
        return bar as Id;
    }
    let (w, _, _) = screen_points();
    let bar = new_view_named("UINavigationBar", Rect::new(0.0, 0.0, w, BAR_HEIGHT));
    property_set(this, "navigationBar", bar as u64);
    bar
}

extern "C" fn nav_toolbar(this: Id, _: Sel) -> Id {
    if let Some(bar) = property_get(this, "toolbar") {
        return bar as Id;
    }
    let (w, h, _) = screen_points();
    let bar = new_view_named("UIToolbar", Rect::new(0.0, h - BAR_HEIGHT, w, BAR_HEIGHT));
    property_set(this, "toolbar", bar as u64);
    bar
}

extern "C" fn nav_set_bar_hidden_animated(this: Id, _: Sel, hidden: u8, _animated: u8) {
    property_set(this, "navigationBarHidden", (hidden != 0) as u64);
}

extern "C" fn nav_set_toolbar_hidden_animated(this: Id, _: Sel, hidden: u8, _animated: u8) {
    property_set(this, "toolbarHidden", (hidden != 0) as u64);
}
