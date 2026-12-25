//! Additional iOS 6.1 selectors for `UIViewController` and `UITableView`.
//!
//! Used by `super::view_extras::register` so `view_extras.rs` stays well under the file line
//! limit while closing remaining appearance-transition, editing, rotation, restoration, and table
//! geometry selector gaps without overwriting existing methods.
//!
//! Uses `super::{helpers, tables, view_extras}`, `core_data::collections`, `graphics::geometry`,
//! `shared::{properties, stubs}`, and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, generated properties, `UIViewController` handlers, and
//! `UITableView` handlers.

use super::helpers::{class_is, get_id, new_object, tell, text_of};
use super::tables;
use super::view_extras::{add_missing_methods, restoration_identifier, set_restoration_identifier};
use crate::apple::core_data::string;
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// `UIBarButtonSystemItemEdit`.
const EDIT_ITEM: usize = 2;

/// Attaches remaining missing iOS 6.1 selectors onto `UIViewController` and `UITableView`.
pub(super) fn register() {
    register_controller_extras();
    register_table_extras();
}

fn register_controller_extras() {
    let controller = runtime::class_named("UIViewController");
    add_missing_methods(
        controller,
        &[
            (
                "beginAppearanceTransition:animated:",
                controller_begin_appearance as usize,
            ),
            ("endAppearanceTransition", controller_end_appearance as usize),
            (
                "automaticallyForwardAppearanceAndRotationMethodsToChildViewControllers",
                stubs::return_true as usize,
            ),
            (
                "shouldAutomaticallyForwardAppearanceMethods",
                stubs::return_true as usize,
            ),
            ("shouldAutomaticallyForwardRotationMethods", stubs::return_true as usize),
            ("isEditing", controller_editing as usize),
            ("setEditing:", controller_set_editing as usize),
            ("setEditing:animated:", controller_set_editing_animated as usize),
            ("editButtonItem", controller_edit_button as usize),
            ("gamebridgeToggleEditing", controller_toggle_editing as usize),
            ("definesPresentationContext", controller_defines_context as usize),
            (
                "setDefinesPresentationContext:",
                controller_set_defines_context as usize,
            ),
            (
                "providesPresentationContextTransitionStyle",
                controller_provides_style as usize,
            ),
            (
                "setProvidesPresentationContextTransitionStyle:",
                controller_set_provides_style as usize,
            ),
            ("disablesAutomaticKeyboardDismissal", stubs::return_false as usize),
            ("isModalInPopover", controller_modal_in_popover as usize),
            ("setModalInPopover:", controller_set_modal_in_popover as usize),
            ("restorationIdentifier", restoration_identifier as usize),
            ("setRestorationIdentifier:", set_restoration_identifier as usize),
            ("restorationClass", controller_restoration_class as usize),
            ("setRestorationClass:", controller_set_restoration_class as usize),
            ("encodeRestorableStateWithCoder:", stubs::ignore_object as usize),
            ("decodeRestorableStateWithCoder:", stubs::ignore_object as usize),
            ("tabBarController", controller_tab_bar_controller as usize),
            ("tabBarItem", controller_tab_bar_item as usize),
            ("setTabBarItem:", controller_set_tab_bar_item as usize),
            ("splitViewController", controller_split_controller as usize),
            ("searchDisplayController", stubs::return_nil as usize),
            (
                "preferredInterfaceOrientationForPresentation",
                controller_preferred_orientation as usize,
            ),
            ("rotatingHeaderView", stubs::return_nil as usize),
            ("rotatingFooterView", stubs::return_nil as usize),
            (
                "willRotateToInterfaceOrientation:duration:",
                ignore_integer_double as usize,
            ),
            (
                "willAnimateRotationToInterfaceOrientation:duration:",
                ignore_integer_double as usize,
            ),
            ("didRotateFromInterfaceOrientation:", stubs::ignore_integer as usize),
            (
                "willAnimateFirstHalfOfRotationToInterfaceOrientation:duration:",
                ignore_integer_double as usize,
            ),
            (
                "didAnimateFirstHalfOfRotationToInterfaceOrientation:",
                stubs::ignore_integer as usize,
            ),
            (
                "willAnimateSecondHalfOfRotationFromInterfaceOrientation:duration:",
                ignore_integer_double as usize,
            ),
            ("updateViewConstraints", update_view_rules as usize),
            ("viewWillUnload", stubs::return_nothing as usize),
            ("viewDidUnload", stubs::return_nothing as usize),
            (
                "canPerformUnwindSegueAction:fromViewController:withSender:",
                return_false_three as usize,
            ),
            (
                "viewControllerForUnwindSegueAction:fromViewController:withSender:",
                return_nil_three as usize,
            ),
            (
                "segueForUnwindingToViewController:fromViewController:identifier:",
                return_nil_three as usize,
            ),
        ],
    );
    let _ = (
        controller_set_tab_bar_unused,
        controller_set_split_unused,
        controller_set_tab_item_raw,
    );
}

fn register_table_extras() {
    let table = runtime::class_named("UITableView");
    add_missing_methods(
        table,
        &[
            ("allowsSelectionDuringEditing", table_select_editing as usize),
            ("setAllowsSelectionDuringEditing:", table_set_select_editing as usize),
            ("allowsMultipleSelectionDuringEditing", table_multi_editing as usize),
            (
                "setAllowsMultipleSelectionDuringEditing:",
                table_set_multi_editing as usize,
            ),
            ("sectionIndexColor", table_index_color as usize),
            ("setSectionIndexColor:", table_set_index_color as usize),
            ("sectionIndexTrackingBackgroundColor", table_index_background as usize),
            (
                "setSectionIndexTrackingBackgroundColor:",
                table_set_index_background as usize,
            ),
            ("sectionIndexMinimumDisplayRowCount", table_index_minimum_rows as usize),
            (
                "setSectionIndexMinimumDisplayRowCount:",
                table_set_index_minimum_rows as usize,
            ),
            ("reloadSectionIndexTitles", stubs::return_nothing as usize),
            (
                "registerClass:forHeaderFooterViewReuseIdentifier:",
                table_register_header_footer_class as usize,
            ),
        ],
    );
}

define_property!(controller_editing, keep_controller_editing, "editing", bool, false);
define_property!(
    controller_defines_context,
    controller_set_defines_context,
    "definesPresentationContext",
    bool,
    false
);
define_property!(
    controller_provides_style,
    controller_set_provides_style,
    "providesPresentationStyle",
    bool,
    false
);
define_property!(
    controller_modal_in_popover,
    controller_set_modal_in_popover,
    "modalInPopover",
    bool,
    false
);
define_property!(
    controller_restoration_class,
    controller_set_restoration_class,
    "restorationClass",
    assign,
    0
);
define_property!(
    controller_tab_bar_controller,
    controller_set_tab_bar_unused,
    "tabBarController",
    assign,
    0
);
define_property!(
    controller_tab_bar_item_raw,
    controller_set_tab_item_raw,
    "tabBarItem",
    id,
    0
);
define_property!(
    controller_split_controller,
    controller_set_split_unused,
    "splitViewController",
    assign,
    0
);
define_property!(
    table_select_editing,
    table_set_select_editing,
    "allowsSelectionDuringEditing",
    bool,
    false
);
define_property!(
    table_multi_editing,
    table_set_multi_editing,
    "allowsMultipleSelectionDuringEditing",
    bool,
    false
);
define_property!(table_index_color, table_set_index_color, "sectionIndexColor", id, 0);
define_property!(
    table_index_background,
    table_set_index_background,
    "sectionIndexTrackingBackgroundColor",
    id,
    0
);
define_property!(
    table_index_minimum_rows,
    table_set_index_minimum_rows,
    "sectionIndexMinimumDisplayRowCount",
    isize,
    0
);

extern "C" fn controller_begin_appearance(this: Id, _: Sel, appearing: u8, animated: u8) {
    let flag = usize::from(animated != 0);
    property_set(this, "pendingAppearance", if appearing != 0 { 1 } else { 2 });
    property_set(this, "pendingAppearanceAnimated", flag as u64);
    let selector = if appearing != 0 {
        "viewWillAppear:"
    } else {
        "viewWillDisappear:"
    };
    tell(this, selector, &[flag]);
}

extern "C" fn controller_end_appearance(this: Id, _: Sel) {
    let state = property_get(this, "pendingAppearance").unwrap_or(0);
    let animated = property_get(this, "pendingAppearanceAnimated").unwrap_or(0) as usize;
    property_set(this, "pendingAppearance", 0);
    match state {
        1 => {
            tell(this, "viewDidAppear:", &[animated]);
        }
        2 => {
            tell(this, "viewDidDisappear:", &[animated]);
        }
        _ => {}
    }
}

extern "C" fn controller_set_editing(this: Id, _: Sel, editing: u8) {
    let _ = keep_controller_editing;
    runtime::send(this, "setEditing:animated:", &[usize::from(editing != 0), 0]);
}

extern "C" fn controller_set_editing_animated(this: Id, _: Sel, editing: u8, animated: u8) {
    property_set(this, "editing", u64::from(editing != 0));
    let button = get_id(this, "editButtonItem");
    if button != 0 {
        let title = string::make(if editing != 0 { "Done" } else { "Edit" });
        runtime::send(button, "setTitle:", &[title]);
    }
    let view = get_id(this, "view");
    if class_is(view, "UITableView") && class_is(this, "UITableViewController") {
        runtime::send(
            view,
            "setEditing:animated:",
            &[usize::from(editing), usize::from(animated)],
        );
    }
}

extern "C" fn controller_edit_button(this: Id, _: Sel) -> Id {
    let existing = get_id(this, "editButtonItem");
    if existing != 0 {
        return existing;
    }
    let item = runtime::send(
        runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]),
        "initWithBarButtonSystemItem:target:action:",
        &[EDIT_ITEM, this, runtime::sel("gamebridgeToggleEditing")],
    );
    property_set_object(this, "editButtonItem", item);
    if property_get(this, "editing").unwrap_or(0) != 0 {
        runtime::send(item, "setTitle:", &[string::make("Done")]);
    }
    item
}

/// The "Edit" button of a screen turns into "Done" and back.
extern "C" fn controller_toggle_editing(this: Id, _: Sel) {
    let editing = property_get(this, "editing").unwrap_or(0) == 0;
    runtime::send(this, "setEditing:animated:", &[usize::from(editing), 1]);
}

extern "C" fn controller_tab_bar_item(this: Id, _: Sel) -> Id {
    let existing = controller_tab_bar_item_raw(this, 0);
    if existing != 0 {
        return existing;
    }
    let item = new_object("UITabBarItem");
    let title = get_id(this, "title");
    if title != 0 {
        property_set_object(item, "title", title);
    }
    property_set_object(this, "tabBarItem", item);
    item
}

extern "C" fn controller_set_tab_bar_item(this: Id, _: Sel, item: Id) {
    property_set_object(this, "tabBarItem", item);
}

extern "C" fn controller_preferred_orientation(this: Id, _: Sel) -> isize {
    runtime::send(this, "interfaceOrientation", &[]) as isize
}

extern "C" fn table_register_header_footer_class(this: Id, _: Sel, class: Class, identifier: Id) {
    tables::register_class(this, format!("headerFooter:{}", text_of(identifier)), class);
}

extern "C" fn ignore_integer_double(_this: Id, _: Sel, _first: isize, _second: f64) {}

extern "C" fn return_false_three(_this: Id, _: Sel, _first: Id, _second: Id, _third: Id) -> bool {
    false
}

extern "C" fn return_nil_three(_this: Id, _: Sel, _first: Id, _second: Id, _third: Id) -> Id {
    0
}

/// A controller passes the question for layout rules on to its view.
extern "C" fn update_view_rules(this: Id, _: Sel) {
    let view = runtime::send(this, "view", &[]);
    runtime::send(view, "updateConstraints", &[]);
}
