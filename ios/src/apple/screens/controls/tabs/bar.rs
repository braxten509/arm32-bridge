//! `UITabBar` and `UITabBarItem`: the items, the selection and the taps.
//!
//! Used by `super` and `super::controller`. Uses `super::{bar_drawing, controller, customizing}`,
//! `controls::helpers`, `core_data::collections`, `shared::{counted, object, properties, stubs}` and
//! `apple_objects::runtime`.
//!
//! A bar of its own only tells its delegate about a tap; a controller's bar hands the tap to the
//! controller, which switches the screen.
//!
//! Main parts, in order: `register`, item methods, bar properties, and taps.

use super::{bar_drawing, controller, customizing, selecting};
use crate::apple::core_data::collections;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::helpers::{
    copied, get_float, get_id, pair_property, set_float, super_init_frame, tell, view_class, OBJECT_INSTANCE_SIZE,
};
use crate::apple::screens::touch;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const OLDER_BAR_HEIGHT: f64 = 49.0;
/// With the looks of iOS 26, whose bar floats above the screen's lower edge.
const NEWER_BAR_HEIGHT: f64 = 83.0;

/// How high a tab bar is.
pub(super) fn bar_height() -> f64 {
    if newer_looks() {
        NEWER_BAR_HEIGHT
    } else {
        OLDER_BAR_HEIGHT
    }
}

/// Generates the getter and setter of an object, copied where Apple copies, drawing the bar again.
macro_rules! object {
    ($get:ident, $set:ident, $key:literal, $copies:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> Id {
            get_id(this, $key)
        }
        extern "C" fn $set(this: Id, _: Sel, value: Id) {
            super::model::keep(this, $key, value, $copies);
            redraw(this);
        }
    };
}

/// Generates the getter and setter of a whole number or a yes-or-no.
macro_rules! whole {
    ($get:ident, $set:ident, $key:literal, $usual:literal) => {
        extern "C" fn $get(this: Id, _: Sel) -> isize {
            property_get(this, $key).map_or($usual, |value| value as isize)
        }
        extern "C" fn $set(this: Id, _: Sel, value: isize) {
            property_set(this, $key, value as u64);
            redraw(this);
        }
    };
}

/// Draws a bar again, or the bar an item is shown in.
fn redraw(this: Id) {
    let class = runtime::class_named("UITabBar");
    if runtime::send(this, "isKindOfClass:", &[class]) & 0xFF != 0 {
        bar_drawing::draw(this);
        return;
    }
    let bar = get_id(this, "owningTabBar");
    if bar != 0 {
        bar_drawing::draw(bar);
    }
}

extern "C" fn tint_changed(this: Id, _: Sel) {
    redraw(this);
}

object!(badge, set_badge, "badgeValue", true);
object!(selected_image, set_selected_image, "selectedImage", false);
object!(badge_color, set_badge_color, "badgeColor", false);
object!(bar_tint, set_bar_tint, "barTintColor", false);
object!(unselected_tint, set_unselected_tint, "unselectedItemTintColor", false);
object!(selected_tint, set_selected_tint, "selectedImageTintColor", false);
object!(background, set_background, "backgroundImage", false);
object!(indicator, set_indicator, "selectionIndicatorImage", false);
object!(shadow, set_shadow, "shadowImage", false);
whole!(style, set_style, "barStyle", 0);
whole!(positioning, set_positioning, "itemPositioning", 0);

extern "C" fn translucent(this: Id, _: Sel) -> bool {
    property_get(this, "translucent").is_none_or(|value| value != 0)
}

extern "C" fn set_translucent(this: Id, _: Sel, value: u8) {
    property_set(this, "translucent", u64::from(value != 0));
    redraw(this);
}

extern "C" fn item_width(this: Id, _: Sel) -> f64 {
    get_float(this, "itemWidth", 0.0)
}

extern "C" fn set_item_width(this: Id, _: Sel, width: f64) {
    set_float(this, "itemWidth", width);
    bar_drawing::draw(this);
}

extern "C" fn item_spacing(this: Id, _: Sel) -> f64 {
    get_float(this, "itemSpacing", 0.0)
}

extern "C" fn set_item_spacing(this: Id, _: Sel, spacing: f64) {
    set_float(this, "itemSpacing", spacing);
    bar_drawing::draw(this);
}

pair_property!(
    title_offset,
    set_title_offset,
    Point,
    x,
    y,
    "titleOffset.x",
    "titleOffset.y"
);

pub(super) fn register() {
    let item = define_class("UITabBarItem", "UIBarItem", OBJECT_INSTANCE_SIZE);
    methods(
        item,
        &[
            ("initWithTitle:image:tag:", init_titled as usize),
            ("initWithTitle:image:selectedImage:", init_selected as usize),
            ("initWithTabBarSystemItem:tag:", init_system as usize),
            ("badgeValue", badge as usize),
            ("setBadgeValue:", set_badge as usize),
            ("badgeColor", badge_color as usize),
            ("setBadgeColor:", set_badge_color as usize),
            ("setBadgeTextAttributes:forState:", set_badge_attributes as usize),
            ("badgeTextAttributesForState:", badge_attributes as usize),
            ("selectedImage", selected_image as usize),
            ("setSelectedImage:", set_selected_image as usize),
            ("finishedSelectedImage", selected_image as usize),
            ("finishedUnselectedImage", unselected_image as usize),
            (
                "setFinishedSelectedImage:withFinishedUnselectedImage:",
                set_finished as usize,
            ),
            ("titlePositionAdjustment", title_offset as usize),
            ("setTitlePositionAdjustment:", set_title_offset as usize),
        ],
    );
    let bar = view_class("UITabBar", "UIView");
    methods(
        bar,
        &[
            ("initWithFrame:", init_bar as usize),
            ("layoutSubviews", layout as usize),
            ("pointInside:withEvent:", point_inside as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("items", items as usize),
            ("setItems:", set_items as usize),
            ("setItems:animated:", set_items_animated as usize),
            ("selectedItem", selected_item as usize),
            ("setSelectedItem:", set_selected_item as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("barStyle", style as usize),
            ("setBarStyle:", set_style as usize),
            ("tintColorDidChange", tint_changed as usize),
            ("barTintColor", bar_tint as usize),
            ("setBarTintColor:", set_bar_tint as usize),
            ("unselectedItemTintColor", unselected_tint as usize),
            ("setUnselectedItemTintColor:", set_unselected_tint as usize),
            ("selectedImageTintColor", selected_tint as usize),
            ("setSelectedImageTintColor:", set_selected_tint as usize),
            ("isTranslucent", translucent as usize),
            ("setTranslucent:", set_translucent as usize),
            ("backgroundImage", background as usize),
            ("setBackgroundImage:", set_background as usize),
            ("selectionIndicatorImage", indicator as usize),
            ("setSelectionIndicatorImage:", set_indicator as usize),
            ("shadowImage", shadow as usize),
            ("setShadowImage:", set_shadow as usize),
            ("itemPositioning", positioning as usize),
            ("setItemPositioning:", set_positioning as usize),
            ("itemWidth", item_width as usize),
            ("setItemWidth:", set_item_width as usize),
            ("itemSpacing", item_spacing as usize),
            ("setItemSpacing:", set_item_spacing as usize),
            ("beginCustomizingItems:", customizing::begin as usize),
            ("endCustomizingAnimated:", customizing::end as usize),
            ("isCustomizing", customizing::is_customizing as usize),
            ("gamebridgeTabTapped:", tapped as usize),
        ],
    );
}

// ----- Items -----

extern "C" fn init_titled(this: Id, _: Sel, title: Id, image: Id, tag: isize) -> Id {
    property_set(this, "title", copied(title) as u64);
    property_set_object(this, "image", image);
    property_set(this, "tag", tag as u64);
    this
}

extern "C" fn init_selected(this: Id, _: Sel, title: Id, image: Id, selected: Id) -> Id {
    property_set(this, "title", copied(title) as u64);
    property_set_object(this, "image", image);
    property_set_object(this, "selectedImage", selected);
    this
}

/// The titles and pictures of `UITabBarSystemItem`, in its order.
const SYSTEM_ITEMS: [(&str, &str); 12] = [
    ("More", "ellipsis"),
    ("Favorites", "star.fill"),
    ("Featured", "star.fill"),
    ("Top Rated", "star.fill"),
    ("Recents", "clock"),
    ("Contacts", "person"),
    ("History", "clock"),
    ("Bookmarks", "book"),
    ("Search", "magnifyingglass"),
    ("Downloads", "arrow.down"),
    ("Most Recent", "clock"),
    ("Most Viewed", "list.number"),
];

extern "C" fn init_system(this: Id, _: Sel, system: isize, tag: isize) -> Id {
    let index = usize::try_from(system).unwrap_or(0);
    let (title, picture) = SYSTEM_ITEMS.get(index).copied().unwrap_or(SYSTEM_ITEMS[0]);
    property_set(this, "title", crate::apple::core_data::string::make(title) as u64);
    let name = crate::apple::core_data::string::hand_out(picture);
    let image = runtime::send(runtime::class_named("UIImage"), "systemImageNamed:", &[name]);
    property_set_object(this, "image", image);
    property_set(this, "tag", tag as u64);
    this
}

extern "C" fn unselected_image(this: Id, _: Sel) -> Id {
    get_id(this, "image")
}

extern "C" fn set_finished(this: Id, _: Sel, selected: Id, unselected: Id) {
    property_set_object(this, "selectedImage", selected);
    property_set_object(this, "image", unselected);
    redraw(this);
}

fn badge_key(state: usize) -> &'static str {
    match state {
        0 => "badgeTextAttributes",
        4 => "badgeTextAttributes.selected",
        _ => "badgeTextAttributes.other",
    }
}

extern "C" fn set_badge_attributes(this: Id, _: Sel, attributes: Id, state: usize) {
    super::model::keep(this, badge_key(state), attributes, true);
    redraw(this);
}

extern "C" fn badge_attributes(this: Id, _: Sel, state: usize) -> Id {
    get_id(this, badge_key(state))
}

// ----- The bar -----

extern "C" fn init_bar(this: Id, _: Sel, frame: Rect) -> Id {
    super_init_frame(this, "UIView", frame);
    bar_drawing::draw(this);
    this
}

extern "C" fn layout(this: Id, _: Sel) {
    bar_drawing::draw(this);
}

extern "C" fn point_inside(this: Id, _: Sel, point: Point, _event: Id) -> bool {
    touch::view_point_inside(this, point) && bar_drawing::takes_touch(this, point)
}

extern "C" fn size_that_fits(_this: Id, _: Sel, size: Size) -> Size {
    Size {
        width: size.width,
        height: bar_height(),
    }
}

pub(super) fn items_of(bar: Id) -> Vec<Id> {
    collections::array_items(get_id(bar, "items"))
}

extern "C" fn items(this: Id, _: Sel) -> Id {
    get_id(this, "items")
}

pub(super) fn keep_items(bar: Id, list: &[Id]) {
    for &item in list {
        property_set(item, "owningTabBar", bar as u64);
    }
    let array = collections::array_from(list);
    property_set_object(bar, "items", array);
    crate::apple::shared::counted::release(array);
}

extern "C" fn set_items(this: Id, _: Sel, list: Id) {
    keep_items(this, &collections::array_items(list));
    bar_drawing::draw(this);
}

extern "C" fn set_items_animated(this: Id, selector: Sel, list: Id, _animated: u8) {
    set_items(this, selector, list);
}

extern "C" fn selected_item(this: Id, _: Sel) -> Id {
    get_id(this, "selectedItem")
}

extern "C" fn set_selected_item(this: Id, _: Sel, item: Id) {
    property_set(this, "selectedItem", item as u64);
    bar_drawing::draw(this);
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    property_set(this, "delegate", delegate as u64);
}

// ----- Taps -----

extern "C" fn tapped(this: Id, _: Sel, sender: Id) {
    let Some(index) = property_get(sender, "tabItemIndex") else {
        return;
    };
    let shown = bar_drawing::shown_items(this);
    let Some(&item) = shown.get(index as usize) else {
        return;
    };
    if customizing::is_customizing(this, 0) {
        customizing::slot_tapped(this, index as usize);
        return;
    }
    // A minimized bar only grows again.
    if property_get(this, "tabMinimized").is_some_and(|value| value != 0) {
        property_set(this, "tabMinimized", 0);
        let owner = get_id(this, "owningTabBarController");
        if owner != 0 {
            controller::refresh(owner);
        }
        return;
    }
    let owner = get_id(this, "owningTabBarController");
    if owner != 0 {
        selecting::tapped(owner, item);
    } else {
        property_set(this, "selectedItem", item as u64);
        bar_drawing::draw(this);
    }
    tell(get_id(this, "delegate"), "tabBar:didSelectItem:", &[this, item]);
}
