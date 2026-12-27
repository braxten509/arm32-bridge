//! `UIViewController` navigation item, title, toolbar items, popover size, and appearance-state flags.
//!
//! Used by `super::navigation::register` to install the navigation-related category methods on
//! `UIViewController`. Uses `super::helpers`, `graphics::geometry`, `shared::{object, properties}`,
//! and `apple_objects::runtime`.
//!
//! Main parts, in order: `register_controller_extensions`, property definitions, appearance-state
//! flag getters, and navigation-item/title/toolbar Objective-C methods.

use super::helpers::{copied, get_flag, get_id, new_object, pair_property};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_held};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `UIViewController` navigation, toolbar, popover, and transition-state methods.
pub(super) fn register_controller_extensions() {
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
            ("contentSizeForViewInPopover", controller_popover_size as usize),
            ("setContentSizeForViewInPopover:", controller_set_popover_size as usize),
            ("preferredContentSize", controller_popover_size as usize),
            ("setPreferredContentSize:", controller_set_popover_size as usize),
            ("isBeingPresented", being_presented as usize),
            ("isBeingDismissed", being_dismissed as usize),
            ("isMovingToParentViewController", moving_in as usize),
            ("isMovingFromParentViewController", moving_out as usize),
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
pair_property!(
    controller_popover_size,
    controller_set_popover_size,
    Size,
    width,
    height,
    "popoverSize.w",
    "popoverSize.h"
);

// Why a screen comes or goes, for the four appearance calls; `views` clears them after the last one.
extern "C" fn being_presented(this: Id, _: Sel) -> bool {
    get_flag(this, "beingPresented", false)
}

extern "C" fn being_dismissed(this: Id, _: Sel) -> bool {
    get_flag(this, "beingDismissed", false)
}

extern "C" fn moving_in(this: Id, _: Sel) -> bool {
    get_flag(this, "movingIn", false)
}

extern "C" fn moving_out(this: Id, _: Sel) -> bool {
    get_flag(this, "movingOut", false)
}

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
    property_set_held(this, "title", title);
    if let Some(item) = property_get(this, "navigationItem") {
        runtime::send(item as Id, "setTitle:", &[title]);
    }
}

extern "C" fn controller_set_toolbar_items_animated(this: Id, _: Sel, items: Id, _animated: u8) {
    property_set_held(this, "toolbarItems", items);
}
