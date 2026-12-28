//! `UIToolbar`, `UINavigationBar`, `UIBarItem`, `UIBarButtonItem`, and `UINavigationItem`.
//!
//! Used by `super::register` during UIKit control setup and by `navigation` when creating and
//! refreshing navigation bars, toolbars, and controller navigation items.
//!
//! Uses `super::{accessibility, bar_layout, helpers}`, `core_data::collections`, `graphics::geometry`,
//! `shared::{counted, object, properties}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: re-exported `BAR_HEIGHT` and `refresh_bar`, `register`, generated
//! properties, bar push/pop handlers, bar item handlers, and `UINavigationItem` handlers.

use super::bar_layout::{apply_bar_background, BAR_PICTURE, BAR_SHADOW};
pub(super) use super::bar_layout::{navigation_height, refresh_bar, BAR_HEIGHT};
use super::helpers::{class_is, copied, get_id, super_init_frame, view_class, OBJECT_INSTANCE_SIZE};
use super::tint::{self, tint_of};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_set, property_set_held, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Registers `UIToolbar`, `UINavigationBar`, `UIBarItem`, `UIBarButtonItem`, and `UINavigationItem`.
pub(super) fn register() {
    let bar_common: &[(&str, usize)] = &[
        ("initWithFrame:", bar_init_with_frame as usize),
        ("layoutSubviews", bar_layout_subviews as usize),
        ("items", bar_items as usize),
        ("setItems:", bar_set_items as usize),
        ("setItems:animated:", bar_set_items_animated as usize),
        ("barStyle", bar_style as usize),
        ("setBarStyle:", bar_set_style as usize),
        ("tintColor", bar_tint as usize),
        ("setTintColor:", bar_set_tint as usize),
        ("tintColorDidChange", bar_layout_subviews as usize),
        ("barTintColor", bar_bar_tint as usize),
        ("setBarTintColor:", bar_set_bar_tint as usize),
        ("isTranslucent", bar_translucent as usize),
        ("setTranslucent:", bar_set_translucent as usize),
        ("delegate", bar_delegate as usize),
        ("setDelegate:", bar_set_delegate as usize),
        ("sizeThatFits:", bar_size_that_fits as usize),
        ("setShadowImage:", bar_set_shadow as usize),
    ];
    let toolbar = view_class("UIToolbar", "UIView");
    methods(toolbar, bar_common);
    methods(
        toolbar,
        &[
            (
                "setBackgroundImage:forToolbarPosition:barMetrics:",
                bar_set_background_at as usize,
            ),
            ("setShadowImage:forToolbarPosition:", bar_set_shadow_at as usize),
        ],
    );
    let nav_bar_class = view_class("UINavigationBar", "UIView");
    methods(nav_bar_class, bar_common);
    methods(
        nav_bar_class,
        &[
            ("topItem", bar_top_item as usize),
            ("backItem", bar_back_item as usize),
            ("titleTextAttributes", bar_title_attributes as usize),
            ("setTitleTextAttributes:", bar_set_title_attributes as usize),
            ("setBackgroundImage:forBarMetrics:", bar_set_background as usize),
            (
                "setBackgroundImage:forBarPosition:barMetrics:",
                bar_set_background_at as usize,
            ),
            ("pushNavigationItem:animated:", bar_push_item as usize),
            ("popNavigationItemAnimated:", bar_pop_item as usize),
            ("gamebridgeBackTapped:", bar_back_tapped as usize),
        ],
    );

    let bar_item = define_class("UIBarItem", "NSObject", OBJECT_INSTANCE_SIZE);
    super::accessibility::add_identifier(bar_item);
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
            ("setTitleTextAttributes:forState:", item_set_title_attributes as usize),
            ("titleTextAttributesForState:", item_title_attributes as usize),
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
    let _ = (item_set_action_unused, bar_set_items_raw);

    let nav_item = define_class("UINavigationItem", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        nav_item,
        &[
            ("initWithTitle:", navigation_item_init_title as usize),
            ("title", item_title as usize),
            ("setTitle:", nav_item_set_title as usize),
            ("rightBarButtonItem", nav_item_right as usize),
            ("setRightBarButtonItem:", nav_item_set_right as usize),
            ("setRightBarButtonItem:animated:", nav_item_set_right_animated as usize),
            ("leftBarButtonItem", nav_item_left as usize),
            ("setLeftBarButtonItem:", nav_item_set_left as usize),
            ("setLeftBarButtonItem:animated:", nav_item_set_left_animated as usize),
            ("rightBarButtonItems", nav_item_right_items as usize),
            ("setRightBarButtonItems:", nav_item_set_right_items as usize),
            (
                "setRightBarButtonItems:animated:",
                nav_item_set_right_items_animated as usize,
            ),
            (
                "setLeftBarButtonItems:animated:",
                nav_item_set_left_items_animated as usize,
            ),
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
    let _ = (
        nav_item_set_right_raw,
        nav_item_set_left_raw,
        nav_item_set_hides_back_raw,
        nav_item_set_title_view_raw,
    );
}

define_property!(bar_items, bar_set_items_raw, "items", id, 0);
define_property!(bar_style, bar_set_style_raw, "barStyle", isize, 0);
define_property!(bar_bar_tint, bar_set_bar_tint_raw, "barTintColor", id, 0);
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
define_property!(nav_item_right, nav_item_set_right_raw, "rightBarButtonItem", id, 0);
define_property!(nav_item_left, nav_item_set_left_raw, "leftBarButtonItem", id, 0);
define_property!(nav_item_back, nav_item_set_back, "backBarButtonItem", id, 0);
define_property!(
    nav_item_hides_back,
    nav_item_set_hides_back_raw,
    "hidesBackButton",
    bool,
    false
);
define_property!(nav_item_title_view, nav_item_set_title_view_raw, "titleView", id, 0);
define_property!(nav_item_prompt, nav_item_set_prompt, "prompt", id, 0);

fn refresh_owning_bar(item: Id) {
    let bar = get_id(item, "owningBar");
    if bar != 0 {
        refresh_bar(bar);
    }
}

extern "C" fn bar_init_with_frame(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    apply_bar_background(this);
    this
}

extern "C" fn bar_layout_subviews(this: Id, _: Sel) {
    refresh_bar(this);
}

/// A bar's own tint color or that of the view it is in; before iOS 7 it colored the bar itself.
extern "C" fn bar_tint(this: Id, _: Sel) -> Id {
    if built_for_ios6() {
        get_id(this, "tintColor")
    } else {
        tint_of(this)
    }
}

extern "C" fn bar_set_tint(this: Id, selector: Sel, color: Id) {
    tint::set_tint(this, selector, color);
}

extern "C" fn bar_set_items(this: Id, _: Sel, items: Id) {
    property_set_held(this, "items", items);
    refresh_bar(this);
}

extern "C" fn bar_set_items_animated(this: Id, _: Sel, items: Id, _animated: u8) {
    property_set_held(this, "items", items);
    refresh_bar(this);
}

extern "C" fn bar_set_style(this: Id, selector: Sel, style: isize) {
    bar_set_style_raw(this, selector, style);
    refresh_bar(this);
}

extern "C" fn bar_set_bar_tint(this: Id, selector: Sel, color: Id) {
    bar_set_bar_tint_raw(this, selector, color);
    refresh_bar(this);
}

/// A toolbar is always as wide as the view around it; a navigation bar only when no width is offered.
extern "C" fn bar_size_that_fits(this: Id, _: Sel, size: Size) -> Size {
    let usable = |width: f64| if width.is_finite() { width.max(0.0) } else { 0.0 };
    let offered = usable(size.width);
    let parent = view_state(this).superview;
    let around = if parent == 0 {
        0.0
    } else {
        usable(view_state(parent).frame.size.width)
    };
    let takes_all = offered == 0.0 || class_is(this, "UIToolbar");
    Size {
        width: if takes_all && around > 0.0 { around } else { offered },
        height: if class_is(this, "UIToolbar") {
            BAR_HEIGHT
        } else {
            navigation_height()
        } + super::bar_items::large_titles::full_extra(this),
    }
}

extern "C" fn bar_top_item(this: Id, _: Sel) -> Id {
    collections::array_items(get_id(this, "items"))
        .last()
        .copied()
        .unwrap_or(0)
}

extern "C" fn bar_back_item(this: Id, _: Sel) -> Id {
    let items = collections::array_items(get_id(this, "items"));
    items.len().checked_sub(2).map(|index| items[index]).unwrap_or(0)
}

extern "C" fn bar_push_item(this: Id, _: Sel, item: Id, _animated: u8) {
    if item == 0 {
        return;
    }
    let mut items = collections::array_items(get_id(this, "items"));
    items.push(item);
    property_set(this, "items", collections::array_from(&items) as u64);
    refresh_bar(this);
}

extern "C" fn bar_pop_item(this: Id, _: Sel, _animated: u8) -> Id {
    let mut items = collections::array_items(get_id(this, "items"));
    let popped = items.pop().unwrap_or(0);
    if popped != 0 {
        counted::keep(popped);
        property_set(this, "items", collections::array_from(&items) as u64);
        refresh_bar(this);
        counted::autorelease(popped)
    } else {
        0
    }
}

extern "C" fn bar_back_tapped(this: Id, _: Sel, _sender: Id) {
    let controller = get_id(this, "owningNavigationController");
    if controller != 0 {
        runtime::send(controller, "popViewControllerAnimated:", &[1]);
    } else {
        bar_pop_item(this, 0, 1);
    }
}

/// A bar's own picture; those for lower bars and bars with prompts (`metrics` other than 0) aren't used.
extern "C" fn bar_set_background(this: Id, _: Sel, image: Id, metrics: isize) {
    if metrics == 0 {
        property_set_object(this, BAR_PICTURE, image);
        refresh_bar(this);
    }
}

extern "C" fn bar_set_background_at(this: Id, selector: Sel, image: Id, _position: isize, metrics: isize) {
    bar_set_background(this, selector, image, metrics);
}

extern "C" fn bar_set_shadow(this: Id, _: Sel, image: Id) {
    property_set_object(this, BAR_SHADOW, image);
    refresh_bar(this);
}

extern "C" fn bar_set_shadow_at(this: Id, selector: Sel, image: Id, _position: isize) {
    bar_set_shadow(this, selector, image);
}

/// The looks of an item's title; those for other states than the usual one aren't used.
extern "C" fn item_set_title_attributes(this: Id, _: Sel, attributes: Id, state: usize) {
    if state == 0 {
        property_set_object(this, "titleTextAttributes", attributes);
    }
}

extern "C" fn item_title_attributes(this: Id, _: Sel, state: usize) -> Id {
    if state == 0 {
        get_id(this, "titleTextAttributes")
    } else {
        0
    }
}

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
    property_set_held(this, "image", image);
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
    property_set_held(this, "customView", view);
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

extern "C" fn nav_item_set_title(this: Id, _: Sel, title: Id) {
    property_set(this, "title", copied(title) as u64);
    refresh_owning_bar(this);
}

/// The newer groups of a side go when the older list of that side is set.
fn forget_groups(navigation: Id, side: &'static str) {
    let key = match side {
        "rightBarButtonItem" => super::bar_items::groups::TRAILING,
        _ => super::bar_items::groups::LEADING,
    };
    property_set_object(navigation, key, 0);
}

extern "C" fn nav_item_set_right(this: Id, _: Sel, item: Id) {
    forget_groups(this, "rightBarButtonItem");
    property_set_held(this, "rightBarButtonItem", item);
    refresh_owning_bar(this);
}

extern "C" fn nav_item_set_right_animated(this: Id, _: Sel, item: Id, _animated: u8) {
    forget_groups(this, "rightBarButtonItem");
    property_set_held(this, "rightBarButtonItem", item);
    refresh_owning_bar(this);
}

extern "C" fn nav_item_set_left(this: Id, _: Sel, item: Id) {
    forget_groups(this, "leftBarButtonItem");
    property_set_held(this, "leftBarButtonItem", item);
    refresh_owning_bar(this);
}

extern "C" fn nav_item_set_left_animated(this: Id, _: Sel, item: Id, _animated: u8) {
    forget_groups(this, "leftBarButtonItem");
    property_set_held(this, "leftBarButtonItem", item);
    refresh_owning_bar(this);
}

extern "C" fn nav_item_set_hides_back(this: Id, _: Sel, hides: u8) {
    property_set(this, "hidesBackButton", (hides != 0) as u64);
    refresh_owning_bar(this);
}

extern "C" fn nav_item_set_hides_back_animated(this: Id, _: Sel, hides: u8, _animated: u8) {
    property_set(this, "hidesBackButton", (hides != 0) as u64);
    refresh_owning_bar(this);
}

extern "C" fn nav_item_set_title_view(this: Id, _: Sel, view: Id) {
    property_set_held(this, "titleView", view);
    refresh_owning_bar(this);
}

extern "C" fn nav_item_right_items(this: Id, _: Sel) -> Id {
    side_items(this, "rightBarButtonItem", "rightBarButtonItems")
}

extern "C" fn nav_item_left_items(this: Id, _: Sel) -> Id {
    side_items(this, "leftBarButtonItem", "leftBarButtonItems")
}

/// The items at one side: all that were given, as long as the first of them is still the one item set.
pub(super) fn side_items(navigation: Id, one: &'static str, many: &'static str) -> Id {
    let item = get_id(navigation, one);
    let all = get_id(navigation, many);
    if item != 0 && collections::array_items(all).first() == Some(&item) {
        return all;
    }
    collections::array_from(&[item][..usize::from(item != 0)])
}

fn set_side_items(navigation: Id, one: &'static str, many: &'static str, items: Id) {
    forget_groups(navigation, one);
    let first = collections::array_items(items).first().copied().unwrap_or(0);
    property_set_object(navigation, many, items);
    property_set_held(navigation, one, first);
    refresh_owning_bar(navigation);
}

extern "C" fn nav_item_set_right_items(this: Id, _: Sel, items: Id) {
    set_side_items(this, "rightBarButtonItem", "rightBarButtonItems", items);
}

extern "C" fn nav_item_set_left_items(this: Id, _: Sel, items: Id) {
    set_side_items(this, "leftBarButtonItem", "leftBarButtonItems", items);
}

extern "C" fn nav_item_set_right_items_animated(this: Id, selector: Sel, items: Id, _animated: u8) {
    nav_item_set_right_items(this, selector, items);
}

extern "C" fn nav_item_set_left_items_animated(this: Id, selector: Sel, items: Id, _animated: u8) {
    nav_item_set_left_items(this, selector, items);
}
