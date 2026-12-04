//! `UIToolbar`, `UINavigationBar`, `UIBarItem`, `UIBarButtonItem`, and `UINavigationItem`.
//!
//! Used by `super::register` during UIKit control setup and by `navigation` when creating
//! navigation bars, toolbars, and controller navigation items.
//!
//! Uses `super::helpers`, `core_data::collections`, `graphics::geometry`,
//! `shared::{object, properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: bar height constant, `register`, bar property/method handlers, bar
//! item initializers and properties, and `UINavigationItem` item-list handlers.

use super::helpers::{
    copied, get_id, ignore_object_integer, mark_not_drawn, super_init_frame, view_class, OBJECT_INSTANCE_SIZE,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{Id, Sel};

pub(super) const BAR_HEIGHT: f64 = 44.0;

/// Registers `UIToolbar`, `UINavigationBar`, `UIBarItem`, `UIBarButtonItem`, and `UINavigationItem`.
pub(super) fn register() {
    let bar_common: &[(&str, usize)] = &[
        ("initWithFrame:", bar_init_with_frame as usize),
        ("items", bar_items as usize),
        ("setItems:", bar_set_items as usize),
        ("setItems:animated:", bar_set_items_animated as usize),
        ("barStyle", bar_style as usize),
        ("setBarStyle:", bar_set_style as usize),
        ("tintColor", bar_tint as usize),
        ("setTintColor:", bar_set_tint as usize),
        ("barTintColor", bar_bar_tint as usize),
        ("setBarTintColor:", bar_set_bar_tint as usize),
        ("isTranslucent", bar_translucent as usize),
        ("setTranslucent:", bar_set_translucent as usize),
        ("delegate", bar_delegate as usize),
        ("setDelegate:", bar_set_delegate as usize),
        ("sizeThatFits:", bar_size_that_fits as usize),
        ("setShadowImage:", stubs::ignore_object as usize),
    ];
    let toolbar = view_class("UIToolbar", "UIView");
    methods(toolbar, bar_common);
    methods(
        toolbar,
        &[
            (
                "setBackgroundImage:forToolbarPosition:barMetrics:",
                bar_ignore_image_position_metrics as usize,
            ),
            ("setShadowImage:forToolbarPosition:", ignore_object_integer as usize),
        ],
    );
    let nav_bar_class = view_class("UINavigationBar", "UIView");
    methods(nav_bar_class, bar_common);
    methods(
        nav_bar_class,
        &[
            ("topItem", bar_top_item as usize),
            ("titleTextAttributes", bar_title_attributes as usize),
            ("setTitleTextAttributes:", bar_set_title_attributes as usize),
            ("setBackgroundImage:forBarMetrics:", bar_ignore_image_metrics as usize),
            ("pushNavigationItem:animated:", ignore_object_bool as usize),
        ],
    );

    let bar_item = define_class("UIBarItem", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        bar_item,
        &[
            ("init", item_init as usize),
            ("title", item_title as usize),
            ("setTitle:", item_set_title as usize),
            ("image", item_image as usize),
            ("setImage:", item_set_image as usize),
            ("isEnabled", item_enabled as usize),
            ("setEnabled:", item_set_enabled as usize),
            ("tag", view_tag_like as usize),
            ("setTag:", view_set_tag_like as usize),
            ("setTitleTextAttributes:forState:", ignore_object_integer as usize),
        ],
    );
    let button_item = define_class("UIBarButtonItem", "UIBarItem", OBJECT_INSTANCE_SIZE);
    methods(
        button_item,
        &[
            ("initWithTitle:style:target:action:", item_init_title as usize),
            ("initWithImage:style:target:action:", item_init_image as usize),
            ("initWithBarButtonSystemItem:target:action:", item_init_system as usize),
            ("initWithCustomView:", item_init_custom as usize),
            ("style", item_style as usize),
            ("setStyle:", item_set_style as usize),
            ("target", item_target as usize),
            ("setTarget:", item_set_target as usize),
            ("action", item_action as usize),
            ("setAction:", item_set_action as usize),
            ("width", item_width as usize),
            ("setWidth:", item_set_width as usize),
            ("customView", item_custom_view as usize),
            ("setCustomView:", item_set_custom_view as usize),
            ("tintColor", item_tint as usize),
            ("setTintColor:", item_set_tint as usize),
            ("possibleTitles", item_possible_titles as usize),
            ("setPossibleTitles:", item_set_possible_titles as usize),
            (
                "setBackgroundImage:forState:barMetrics:",
                ignore_object_two_integers as usize,
            ),
        ],
    );
    let _ = item_set_action_unused;

    let nav_item = define_class("UINavigationItem", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        nav_item,
        &[
            ("initWithTitle:", navigation_item_init_title as usize),
            ("title", item_title as usize),
            ("setTitle:", item_set_title as usize),
            ("rightBarButtonItem", nav_item_right as usize),
            ("setRightBarButtonItem:", nav_item_set_right as usize),
            ("setRightBarButtonItem:animated:", nav_item_set_right_animated as usize),
            ("leftBarButtonItem", nav_item_left as usize),
            ("setLeftBarButtonItem:", nav_item_set_left as usize),
            ("setLeftBarButtonItem:animated:", nav_item_set_left_animated as usize),
            ("rightBarButtonItems", nav_item_right_items as usize),
            ("setRightBarButtonItems:", nav_item_set_right_items as usize),
            ("leftBarButtonItems", nav_item_left_items as usize),
            ("setLeftBarButtonItems:", nav_item_set_left_items as usize),
            ("backBarButtonItem", nav_item_back as usize),
            ("setBackBarButtonItem:", nav_item_set_back as usize),
            ("hidesBackButton", nav_item_hides_back as usize),
            ("setHidesBackButton:", nav_item_set_hides_back as usize),
            (
                "setHidesBackButton:animated:",
                nav_item_set_hides_back_animated as usize,
            ),
            ("titleView", nav_item_title_view as usize),
            ("setTitleView:", nav_item_set_title_view as usize),
            ("prompt", nav_item_prompt as usize),
            ("setPrompt:", nav_item_set_prompt as usize),
        ],
    );
}

define_property!(bar_items, bar_set_items, "items", id, 0);
define_property!(bar_style, bar_set_style, "barStyle", isize, 0);
define_property!(bar_tint, bar_set_tint, "tintColor", id, 0);
define_property!(bar_bar_tint, bar_set_bar_tint, "barTintColor", id, 0);
define_property!(bar_translucent, bar_set_translucent, "translucent", bool, true);
define_property!(bar_delegate, bar_set_delegate, "delegate", assign, 0);
define_property!(
    bar_title_attributes,
    bar_set_title_attributes,
    "titleTextAttributes",
    id,
    0
);
define_property!(item_title, item_set_title, "title", id, 0);
define_property!(item_image, item_set_image, "image", id, 0);
define_property!(item_style, item_set_style, "style", isize, 0);
define_property!(item_target, item_set_target, "target", assign, 0);
define_property!(item_action, item_set_action_unused, "action", isize, 0);
define_property!(item_width, item_set_width, "width", f64, 0.0);
define_property!(item_custom_view, item_set_custom_view, "customView", id, 0);
define_property!(item_enabled, item_set_enabled, "enabled", bool, true);
define_property!(item_tint, item_set_tint, "tintColor", id, 0);
define_property!(item_possible_titles, item_set_possible_titles, "possibleTitles", id, 0);
define_property!(view_tag_like, view_set_tag_like, "tag", isize, 0);
define_property!(nav_item_right, nav_item_set_right, "rightBarButtonItem", id, 0);
define_property!(nav_item_left, nav_item_set_left, "leftBarButtonItem", id, 0);
define_property!(nav_item_back, nav_item_set_back, "backBarButtonItem", id, 0);
define_property!(
    nav_item_hides_back,
    nav_item_set_hides_back,
    "hidesBackButton",
    bool,
    false
);
define_property!(nav_item_title_view, nav_item_set_title_view, "titleView", id, 0);
define_property!(nav_item_prompt, nav_item_set_prompt, "prompt", id, 0);

extern "C" fn bar_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    mark_not_drawn(this);
    this
}

extern "C" fn bar_set_items_animated(this: Id, _: Sel, items: Id, _animated: u8) {
    property_set(this, "items", items as u64);
}

extern "C" fn bar_size_that_fits(_this: Id, _: Sel, size: Size) -> Size {
    Size {
        width: size.width,
        height: BAR_HEIGHT,
    }
}

extern "C" fn bar_top_item(this: Id, _: Sel) -> Id {
    collections::array_items(get_id(this, "items"))
        .last()
        .copied()
        .unwrap_or(0)
}

extern "C" fn bar_ignore_image_metrics(_this: Id, _: Sel, _image: Id, _metrics: isize) {}

extern "C" fn bar_ignore_image_position_metrics(_this: Id, _: Sel, _image: Id, _position: isize, _metrics: isize) {}

extern "C" fn ignore_object_bool(_this: Id, _: Sel, _value: Id, _flag: u8) {}

extern "C" fn ignore_object_two_integers(_this: Id, _: Sel, _value: Id, _first: isize, _second: isize) {}

extern "C" fn item_init(this: Id, _: Sel) -> Id {
    property_set(this, "enabled", 1);
    this
}

extern "C" fn item_init_title(this: Id, _: Sel, title: Id, style: isize, target: Id, action: Sel) -> Id {
    property_set(this, "title", copied(title) as u64);
    property_set(this, "style", style as u64);
    property_set(this, "target", target as u64);
    property_set(this, "action", action as u64);
    property_set(this, "enabled", 1);
    this
}

extern "C" fn item_init_image(this: Id, _: Sel, image: Id, style: isize, target: Id, action: Sel) -> Id {
    property_set(this, "image", image as u64);
    property_set(this, "style", style as u64);
    property_set(this, "target", target as u64);
    property_set(this, "action", action as u64);
    property_set(this, "enabled", 1);
    this
}

extern "C" fn item_init_system(this: Id, _: Sel, system: isize, target: Id, action: Sel) -> Id {
    property_set(this, "systemItem", system as u64);
    property_set(this, "target", target as u64);
    property_set(this, "action", action as u64);
    property_set(this, "enabled", 1);
    this
}

extern "C" fn item_init_custom(this: Id, _: Sel, view: Id) -> Id {
    property_set(this, "customView", view as u64);
    property_set(this, "enabled", 1);
    this
}

extern "C" fn item_set_action(this: Id, _: Sel, action: Sel) {
    property_set(this, "action", action as u64);
}

extern "C" fn navigation_item_init_title(this: Id, _: Sel, title: Id) -> Id {
    property_set(this, "title", copied(title) as u64);
    this
}

extern "C" fn nav_item_set_right_animated(this: Id, _: Sel, item: Id, _animated: u8) {
    property_set(this, "rightBarButtonItem", item as u64);
}

extern "C" fn nav_item_set_left_animated(this: Id, _: Sel, item: Id, _animated: u8) {
    property_set(this, "leftBarButtonItem", item as u64);
}

extern "C" fn nav_item_set_hides_back_animated(this: Id, _: Sel, hides: u8, _animated: u8) {
    property_set(this, "hidesBackButton", (hides != 0) as u64);
}

extern "C" fn nav_item_right_items(this: Id, _: Sel) -> Id {
    let item = get_id(this, "rightBarButtonItem");
    collections::array_from(&[item][..usize::from(item != 0)])
}

extern "C" fn nav_item_left_items(this: Id, _: Sel) -> Id {
    let item = get_id(this, "leftBarButtonItem");
    collections::array_from(&[item][..usize::from(item != 0)])
}

extern "C" fn nav_item_set_right_items(this: Id, _: Sel, items: Id) {
    property_set(
        this,
        "rightBarButtonItem",
        collections::array_items(items).first().copied().unwrap_or(0) as u64,
    );
}

extern "C" fn nav_item_set_left_items(this: Id, _: Sel, items: Id) {
    property_set(
        this,
        "leftBarButtonItem",
        collections::array_items(items).first().copied().unwrap_or(0) as u64,
    );
}
