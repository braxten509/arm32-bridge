//! Applies archived navigation items, bar buttons, and bar appearances.
//!
//! Used by nib loading for bars and their items.
//! Uses the shared coder and the public bar methods.
//! Main parts, in order: registration, object fields, and scalar settings.

use super::coder::{
    bool_for, double_for, get_id, integer_for, object_for, own_send, own_send_double, super_init_with_coder,
};
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) fn register() {
    for (name, decoder) in [
        ("UINavigationItem", navigation_item as usize),
        ("UIBarButtonItem", button_item as usize),
        ("UINavigationBar", navigation_bar as usize),
        ("UIToolbar", toolbar as usize),
        ("UITabBar", tab_bar as usize),
    ] {
        methods(runtime::class_named(name), &[("initWithCoder:", decoder)]);
    }
}

extern "C" fn navigation_item(this: Id, _: Sel, coder: Id) -> Id {
    objects(
        this,
        coder,
        &[
            ("UITitle", "setTitle:"),
            ("UIPrompt", "setPrompt:"),
            ("UITitleView", "setTitleView:"),
            ("UIBackBarButtonItem", "setBackBarButtonItem:"),
            ("UIBackButtonTitle", "setBackButtonTitle:"),
            ("UILeftBarButtonItem", "setLeftBarButtonItem:"),
            ("UIRightBarButtonItem", "setRightBarButtonItem:"),
            ("UILeftBarButtonItems", "setLeftBarButtonItems:"),
            ("UIRightBarButtonItems", "setRightBarButtonItems:"),
            ("UILeadingItemGroups", "setLeadingItemGroups:"),
            ("UICenterItemGroups", "setCenterItemGroups:"),
            ("UITrailingItemGroups", "setTrailingItemGroups:"),
        ],
    );
    appearances(this, coder);
    integers(
        this,
        coder,
        &[
            ("UILargeTitleDisplayMode", "setLargeTitleDisplayMode:"),
            ("UIBackButtonDisplayMode", "setBackButtonDisplayMode:"),
        ],
    );
    flags(
        this,
        coder,
        &[
            ("UIHidesBackButton", "setHidesBackButton:"),
            ("UILeftItemsSupplementBackButton", "setLeftItemsSupplementBackButton:"),
        ],
    );
    this
}

extern "C" fn button_item(this: Id, _: Sel, coder: Id) -> Id {
    let system = bool_for(coder, "UIIsSystemItem").unwrap_or(true);
    let this = match integer_for(coder, "UISystemItem").filter(|_| system) {
        Some(item) => runtime::send(
            this,
            "initWithBarButtonSystemItem:target:action:",
            &[item as usize, 0, 0],
        ),
        None => this,
    };
    objects(
        this,
        coder,
        &[
            ("UITitle", "setTitle:"),
            ("UIImage", "setImage:"),
            ("UICustomView", "setCustomView:"),
            ("UITintColor", "setTintColor:"),
            ("UIPossibleTitles", "setPossibleTitles:"),
        ],
    );
    integers(this, coder, &[("UIStyle", "setStyle:"), ("UITag", "setTag:")]);
    flags(this, coder, &[("UIEnabled", "setEnabled:")]);
    if let Some(disabled) = bool_for(coder, "UIDisabled") {
        own_send(this, "setEnabled:", &[usize::from(!disabled)]);
    }
    if let Some(width) = double_for(coder, "UIWidth") {
        own_send_double(this, "setWidth:", width);
    }
    this
}

extern "C" fn navigation_bar(this: Id, _: Sel, coder: Id) -> Id {
    decode_bar(super_init_with_coder(this, "UINavigationBar", coder), coder)
}

extern "C" fn toolbar(this: Id, _: Sel, coder: Id) -> Id {
    decode_bar(super_init_with_coder(this, "UIToolbar", coder), coder)
}

extern "C" fn tab_bar(this: Id, _: Sel, coder: Id) -> Id {
    decode_bar(super_init_with_coder(this, "UITabBar", coder), coder)
}

fn decode_bar(this: Id, coder: Id) -> Id {
    integers(
        this,
        coder,
        &[
            ("UIBarStyle", "setBarStyle:"),
            ("UIItemPositioning", "setItemPositioning:"),
        ],
    );
    flags(
        this,
        coder,
        &[
            ("UIBarTranslucence", "setTranslucent:"),
            ("UIBarPrefersLargeTitles", "setPrefersLargeTitles:"),
        ],
    );
    objects(
        this,
        coder,
        &[
            ("UIItems", "setItems:"),
            ("UITintColor", "setTintColor:"),
            ("UIBarTintColor", "setBarTintColor:"),
            ("UITitleTextAttributes", "setTitleTextAttributes:"),
            ("UILargeTitleTextAttributes", "setLargeTitleTextAttributes:"),
            ("UISelectedItem", "setSelectedItem:"),
            ("UIUnselectedItemTintColor", "setUnselectedItemTintColor:"),
        ],
    );
    appearances(this, coder);
    this
}

fn appearances(this: Id, coder: Id) {
    objects(
        this,
        coder,
        &[
            ("UIStandardAppearance", "setStandardAppearance:"),
            ("UICompactAppearance", "setCompactAppearance:"),
            ("UIScrollEdgeAppearance", "setScrollEdgeAppearance:"),
            ("UICompactScrollEdgeAppearance", "setCompactScrollEdgeAppearance:"),
        ],
    );
}

pub(super) fn apply_controller_bar(controller: Id, coder: Id, key: &str, getter: &str) {
    let Some(archived) = object_for(coder, key).filter(|&value| value != 0) else {
        return;
    };
    let current = runtime::send(controller, getter, &[]);
    for (getter, setter) in [
        ("barStyle", "setBarStyle:"),
        ("isTranslucent", "setTranslucent:"),
        ("barTintColor", "setBarTintColor:"),
        ("prefersLargeTitles", "setPrefersLargeTitles:"),
        ("titleTextAttributes", "setTitleTextAttributes:"),
        ("largeTitleTextAttributes", "setLargeTitleTextAttributes:"),
        ("standardAppearance", "setStandardAppearance:"),
        ("compactAppearance", "setCompactAppearance:"),
        ("scrollEdgeAppearance", "setScrollEdgeAppearance:"),
        ("compactScrollEdgeAppearance", "setCompactScrollEdgeAppearance:"),
    ] {
        if runtime::responds(archived, getter) {
            own_send(current, setter, &[runtime::send(archived, getter, &[])]);
        }
    }
    // Asked for its tint color, a bar without one answers that of the views around it.
    own_send(current, "setTintColor:", &[get_id(archived, "tintColor")]);
}

fn objects(this: Id, coder: Id, fields: &[(&str, &str)]) {
    for &(key, setter) in fields {
        if let Some(value) = object_for(coder, key) {
            own_send(this, setter, &[value]);
        }
    }
}

fn integers(this: Id, coder: Id, fields: &[(&str, &str)]) {
    for &(key, setter) in fields {
        if let Some(value) = integer_for(coder, key) {
            own_send(this, setter, &[value as usize]);
        }
    }
}

fn flags(this: Id, coder: Id, fields: &[(&str, &str)]) {
    for &(key, setter) in fields {
        if let Some(value) = bool_for(coder, key) {
            own_send(this, setter, &[usize::from(value)]);
        }
    }
}
