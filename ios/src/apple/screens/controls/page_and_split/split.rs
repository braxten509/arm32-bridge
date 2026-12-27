//! `UISplitViewController`'s columns, settings, showing and hiding, and what it asks its delegate.
//!
//! Used by `super` and `super::split_layout`. Uses `super::{abandon, split_drag, split_layout}`, `controls::helpers`,
//! `core_data`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! The column styles wrap each controller in a navigation controller, as Apple does. The older style keeps
//! the two controllers it is given.
//!
//! Main parts, in order: names and numbers, `register`, columns, settings, showing and hiding, and passing
//! controllers on.

use super::{abandon, split_drag, split_layout};
use crate::apple::core_data::collections;
use crate::apple::screens::controls::helpers::{class_is, get_id, tell, OBJECT_INSTANCE_SIZE};
use crate::apple::screens::views::load_default_view;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CLASS: &str = "UISplitViewController";
/// `UISplitViewControllerColumn`.
pub(super) const PRIMARY: usize = 0;
pub(super) const SUPPLEMENTARY: usize = 1;
pub(super) const SECONDARY: usize = 2;
pub(super) const COMPACT: usize = 3;
pub(super) const INSPECTOR: usize = 4;
/// `UISplitViewControllerStyle`.
pub(super) const CLASSIC: usize = 0;
pub(super) const TRIPLE: usize = 2;
/// `UISplitViewControllerDisplayMode`.
pub(super) const SECONDARY_ONLY: usize = 1;
pub(super) const ONE_BESIDE: usize = 2;
pub(super) const ONE_OVER: usize = 3;
pub(super) const TWO_BESIDE: usize = 4;
pub(super) const TWO_OVER: usize = 5;
pub(super) const TWO_DISPLACE: usize = 6;
/// `UISplitViewControllerAutomaticDimension`, the lowest `float`.
pub(super) const AUTOMATIC_DIMENSION: f64 = -(f32::MAX as f64);
const ORIGINALS: [&str; 5] = ["column0", "column1", "column2", "column3", "column4"];
const SHELLS: [&str; 5] = ["shell0", "shell1", "shell2", "shell3", "shell4"];

/// A getter and setter for a width, automatic until the program sets one.
macro_rules! widths {
    ($($get:ident, $set:ident, $key:literal;)*) => {
        $(
            extern "C" fn $get(this: Id, _: Sel) -> f64 {
                property_get(this, $key).map_or(AUTOMATIC_DIMENSION, f64::from_bits)
            }

            extern "C" fn $set(this: Id, _: Sel, value: f64) {
                property_set(this, $key, value.to_bits());
                relayout(this);
            }
        )*
    };
}

/// A getter and setter for a whole number with the value it has at first.
macro_rules! numbers {
    ($($get:ident, $set:ident, $key:literal, $usual:literal;)*) => {
        $(
            extern "C" fn $get(this: Id, _: Sel) -> usize {
                property_get(this, $key).map_or($usual, |value| value as usize)
            }

            extern "C" fn $set(this: Id, _: Sel, value: usize) {
                property_set(this, $key, value as u64);
                relayout(this);
            }
        )*
    };
}

widths! {
    primary_fraction, set_primary_fraction, "preferredPrimaryColumnWidthFraction";
    primary_preferred, set_primary_preferred, "preferredPrimaryColumnWidth";
    primary_minimum, set_primary_minimum, "minimumPrimaryColumnWidth";
    primary_maximum, set_primary_maximum, "maximumPrimaryColumnWidth";
    supplementary_fraction, set_supplementary_fraction, "preferredSupplementaryColumnWidthFraction";
    supplementary_preferred, set_supplementary_preferred, "preferredSupplementaryColumnWidth";
    supplementary_minimum, set_supplementary_minimum, "minimumSupplementaryColumnWidth";
    supplementary_maximum, set_supplementary_maximum, "maximumSupplementaryColumnWidth";
    secondary_preferred, set_secondary_preferred, "preferredSecondaryColumnWidth";
    secondary_fraction, set_secondary_fraction, "preferredSecondaryColumnWidthFraction";
    secondary_minimum, set_secondary_minimum, "minimumSecondaryColumnWidth";
    inspector_fraction, set_inspector_fraction, "preferredInspectorColumnWidthFraction";
    inspector_preferred, set_inspector_preferred, "preferredInspectorColumnWidth";
    inspector_minimum, set_inspector_minimum, "minimumInspectorColumnWidth";
    inspector_maximum, set_inspector_maximum, "maximumInspectorColumnWidth";
}

numbers! {
    split_behavior_wanted, set_split_behavior_wanted, "preferredSplitBehavior", 0;
    primary_edge, set_primary_edge, "primaryEdge", 0;
    background_style, set_background_style, "primaryBackgroundStyle", 0;
    button_visibility, set_button_visibility, "displayModeButtonVisibility", 0;
    presents, set_presents, "presentsWithGesture", 1;
    secondary_button, set_secondary_button, "showsSecondaryOnlyButton", 0;
}

pub(super) fn register() {
    let split = define_class(CLASS, "UIViewController", OBJECT_INSTANCE_SIZE);
    methods(
        split,
        &[
            ("initWithStyle:", init_with_style as usize),
            ("style", style as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("viewControllers", view_controllers as usize),
            ("setViewControllers:", set_view_controllers as usize),
            ("setViewController:forColumn:", set_column as usize),
            ("viewControllerForColumn:", column as usize),
            ("showColumn:", show_column as usize),
            ("hideColumn:", hide_column as usize),
            ("isShowingColumn:", is_showing as usize),
            ("isCollapsed", is_collapsed as usize),
            ("preferredDisplayMode", wanted_mode as usize),
            ("setPreferredDisplayMode:", set_wanted_mode as usize),
            ("displayMode", display_mode as usize),
            ("splitBehavior", split_behavior as usize),
            ("preferredSplitBehavior", split_behavior_wanted as usize),
            ("setPreferredSplitBehavior:", set_split_behavior_wanted as usize),
            ("primaryEdge", primary_edge as usize),
            ("setPrimaryEdge:", set_primary_edge as usize),
            ("primaryBackgroundStyle", background_style as usize),
            ("setPrimaryBackgroundStyle:", set_background_style as usize),
            ("displayModeButtonVisibility", button_visibility as usize),
            ("setDisplayModeButtonVisibility:", set_button_visibility as usize),
            ("presentsWithGesture", presents as usize),
            ("setPresentsWithGesture:", set_presents as usize),
            ("showsSecondaryOnlyButton", secondary_button as usize),
            ("setShowsSecondaryOnlyButton:", set_secondary_button as usize),
            ("displayModeButtonItem", split_layout::button_item as usize),
            ("primaryColumnWidth", split_layout::primary_width as usize),
            ("supplementaryColumnWidth", split_layout::supplementary_width as usize),
            ("preferredPrimaryColumnWidthFraction", primary_fraction as usize),
            ("setPreferredPrimaryColumnWidthFraction:", set_primary_fraction as usize),
            ("preferredPrimaryColumnWidth", primary_preferred as usize),
            ("setPreferredPrimaryColumnWidth:", set_primary_preferred as usize),
            ("minimumPrimaryColumnWidth", primary_minimum as usize),
            ("setMinimumPrimaryColumnWidth:", set_primary_minimum as usize),
            ("maximumPrimaryColumnWidth", primary_maximum as usize),
            ("setMaximumPrimaryColumnWidth:", set_primary_maximum as usize),
            (
                "preferredSupplementaryColumnWidthFraction",
                supplementary_fraction as usize,
            ),
            (
                "setPreferredSupplementaryColumnWidthFraction:",
                set_supplementary_fraction as usize,
            ),
            ("preferredSupplementaryColumnWidth", supplementary_preferred as usize),
            (
                "setPreferredSupplementaryColumnWidth:",
                set_supplementary_preferred as usize,
            ),
            ("minimumSupplementaryColumnWidth", supplementary_minimum as usize),
            (
                "setMinimumSupplementaryColumnWidth:",
                set_supplementary_minimum as usize,
            ),
            ("maximumSupplementaryColumnWidth", supplementary_maximum as usize),
            (
                "setMaximumSupplementaryColumnWidth:",
                set_supplementary_maximum as usize,
            ),
            ("preferredSecondaryColumnWidth", secondary_preferred as usize),
            ("setPreferredSecondaryColumnWidth:", set_secondary_preferred as usize),
            ("preferredSecondaryColumnWidthFraction", secondary_fraction as usize),
            (
                "setPreferredSecondaryColumnWidthFraction:",
                set_secondary_fraction as usize,
            ),
            ("minimumSecondaryColumnWidth", secondary_minimum as usize),
            ("setMinimumSecondaryColumnWidth:", set_secondary_minimum as usize),
            ("preferredInspectorColumnWidthFraction", inspector_fraction as usize),
            (
                "setPreferredInspectorColumnWidthFraction:",
                set_inspector_fraction as usize,
            ),
            ("preferredInspectorColumnWidth", inspector_preferred as usize),
            ("setPreferredInspectorColumnWidth:", set_inspector_preferred as usize),
            ("minimumInspectorColumnWidth", inspector_minimum as usize),
            ("setMinimumInspectorColumnWidth:", set_inspector_minimum as usize),
            ("maximumInspectorColumnWidth", inspector_maximum as usize),
            ("setMaximumInspectorColumnWidth:", set_inspector_maximum as usize),
            ("showViewController:sender:", show_controller as usize),
            ("showDetailViewController:sender:", show_detail as usize),
            ("loadView", load as usize),
            ("viewWillLayoutSubviews", will_layout as usize),
            ("gamebridgeSplitToggle:", split_layout::toggle as usize),
            ("gamebridgeSplitBack:", split_layout::back as usize),
            ("gamebridgeSplitDismiss:", split_layout::dismiss as usize),
            ("gamebridgeSplitPan:", split_drag::panned as usize),
        ],
    );
    methods(
        runtime::class_named("UIViewController"),
        &[("splitViewController", split_around as usize)],
    );
}

/// The split controller a controller is inside of, however deep.
extern "C" fn split_around(this: Id, _: Sel) -> Id {
    let mut around = runtime::send(this, "parentViewController", &[]);
    while around != 0 {
        if class_is(around, CLASS) {
            return around;
        }
        around = runtime::send(around, "parentViewController", &[]);
    }
    0
}

pub(super) fn relayout(split: Id) {
    if runtime::send(split, "isViewLoaded", &[]) & 0xFF != 0 {
        split_layout::lay_out(split);
    }
}

extern "C" fn load(this: Id, _: Sel) {
    load_default_view(this);
    split_layout::prepare(this);
    split_layout::lay_out(this);
}

extern "C" fn will_layout(this: Id, _: Sel) {
    split_layout::lay_out(this);
}

// ----- Columns -----

extern "C" fn init_with_style(this: Id, _: Sel, style: usize) -> Id {
    property_set(this, "style", style as u64);
    this
}

pub(super) extern "C" fn style(this: Id, _: Sel) -> usize {
    property_get(this, "style").map_or(CLASSIC, |value| value as usize)
}

pub(super) fn original(split: Id, column: usize) -> Id {
    ORIGINALS.get(column).map_or(0, |&key| get_id(split, key))
}

/// The controller that is put on screen for a column.
pub(super) fn shell(split: Id, column: usize) -> Id {
    SHELLS.get(column).map_or(0, |&key| get_id(split, key))
}

fn put(split: Id, column: usize, controller: Id) {
    let (Some(&key), Some(&shell_key)) = (ORIGINALS.get(column), SHELLS.get(column)) else {
        return;
    };
    if get_id(split, key) == controller {
        return;
    }
    let old = get_id(split, shell_key);
    if old != 0 {
        abandon(split, old);
        property_set_object(split, shell_key, 0);
    }
    property_set_object(split, key, controller);
    if controller == 0 {
        return;
    }
    let wraps = style(split, 0) != CLASSIC && !class_is(controller, "UINavigationController");
    let shell = if wraps {
        let class = runtime::class_named("UINavigationController");
        let made = runtime::send(class, "alloc", &[]);
        runtime::send(made, "initWithRootViewController:", &[controller])
    } else {
        counted::retain(controller);
        controller
    };
    property_set_object(split, shell_key, shell);
    counted::release(shell);
}

extern "C" fn set_column(this: Id, _: Sel, controller: Id, column: usize) {
    put(this, column, controller);
    relayout(this);
}

extern "C" fn column(this: Id, _: Sel, column: usize) -> Id {
    original(this, column)
}

extern "C" fn view_controllers(this: Id, _: Sel) -> Id {
    let columns = [PRIMARY, SUPPLEMENTARY, SECONDARY];
    let list: Vec<Id> = columns
        .iter()
        .map(|&column| original(this, column))
        .filter(|&controller| controller != 0)
        .collect();
    collections::array_autoreleased(&list)
}

extern "C" fn set_view_controllers(this: Id, _: Sel, list: Id) {
    let items = collections::array_items(list);
    let columns: &[usize] = if style(this, 0) == TRIPLE {
        &[PRIMARY, SUPPLEMENTARY, SECONDARY]
    } else {
        &[PRIMARY, SECONDARY]
    };
    for (place, &column) in columns.iter().enumerate() {
        put(this, column, items.get(place).copied().unwrap_or(0));
    }
    relayout(this);
}

// ----- Settings -----

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    get_id(this, "delegate")
}

extern "C" fn set_delegate(this: Id, _: Sel, value: Id) {
    property_set(this, "delegate", value as u64);
}

pub(super) extern "C" fn wanted_mode(this: Id, _: Sel) -> usize {
    property_get(this, "preferredDisplayMode").unwrap_or(0) as usize
}

extern "C" fn set_wanted_mode(this: Id, _: Sel, mode: usize) {
    property_set(this, "preferredDisplayMode", mode as u64);
    // What the program asks for replaces what the user chose with the button.
    property_set(this, "userMode", 0);
    relayout(this);
}

extern "C" fn display_mode(this: Id, _: Sel) -> usize {
    split_layout::mode(this)
}

extern "C" fn split_behavior(this: Id, _: Sel) -> usize {
    split_layout::behavior(this)
}

pub(super) extern "C" fn is_collapsed(this: Id, _: Sel) -> bool {
    split_layout::is_narrow(this)
}

// ----- Showing and hiding -----

/// Remembers what the user or the program chose to see on a wide screen.
pub(super) fn choose_mode(split: Id, mode: usize) {
    property_set(split, "userMode", mode as u64);
    if wanted_mode(split, 0) != 0 {
        property_set(split, "preferredDisplayMode", mode as u64);
    }
    relayout(split);
}

/// The mode that shows one or two side columns in the way the screen allows.
pub(super) fn side_mode(split: Id, columns: usize) -> usize {
    let over = split_layout::behavior(split) != 1;
    match (columns, over) {
        (0, _) => SECONDARY_ONLY,
        (1, false) => ONE_BESIDE,
        (1, true) => ONE_OVER,
        (_, false) => TWO_BESIDE,
        (_, true) => TWO_OVER,
    }
}

extern "C" fn show_column(this: Id, _: Sel, column: usize) {
    if split_layout::is_narrow(this) {
        property_set(this, "top", column as u64 + 1);
        return relayout(this);
    }
    let triple = style(this, 0) == TRIPLE;
    match column {
        PRIMARY => choose_mode(this, side_mode(this, if triple { 2 } else { 1 })),
        SUPPLEMENTARY => {
            if !split_layout::shows(this, SUPPLEMENTARY) {
                choose_mode(this, side_mode(this, 1));
            }
        }
        SECONDARY => {
            let mode = split_layout::mode(this);
            if matches!(mode, ONE_OVER | TWO_OVER) {
                choose_mode(this, SECONDARY_ONLY);
            }
        }
        INSPECTOR => {
            property_set(this, "inspectorShown", 1);
            relayout(this);
        }
        _ => {}
    }
}

extern "C" fn hide_column(this: Id, _: Sel, column: usize) {
    if split_layout::is_narrow(this) {
        property_set(this, "top", column.clamp(PRIMARY + 1, SECONDARY) as u64);
        return relayout(this);
    }
    let triple = style(this, 0) == TRIPLE;
    match column {
        PRIMARY => choose_mode(this, side_mode(this, usize::from(triple))),
        SUPPLEMENTARY => choose_mode(this, SECONDARY_ONLY),
        INSPECTOR => {
            property_set(this, "inspectorShown", 0);
            relayout(this);
        }
        _ => {}
    }
}

extern "C" fn is_showing(this: Id, _: Sel, column: usize) -> bool {
    split_layout::shows(this, column)
}

// ----- Passing controllers on -----

fn delegate_takes(split: Id, message: &str, controller: Id, sender: Id) -> bool {
    let delegate = get_id(split, "delegate");
    tell(delegate, message, &[split, controller, sender]).is_some_and(|answer| answer & 0xFF != 0)
}

extern "C" fn show_controller(this: Id, _: Sel, controller: Id, sender: Id) {
    if delegate_takes(
        this,
        "splitViewController:showViewController:sender:",
        controller,
        sender,
    ) {
        return;
    }
    let column = if style(this, 0) == CLASSIC { PRIMARY } else { SECONDARY };
    let around = shell(this, column);
    if class_is(around, "UINavigationController") && !class_is(controller, "UINavigationController") {
        runtime::send(around, "pushViewController:animated:", &[controller, 1]);
    } else {
        put(this, column, controller);
    }
    relayout(this);
}

extern "C" fn show_detail(this: Id, _: Sel, controller: Id, sender: Id) {
    let message = "splitViewController:showDetailViewController:sender:";
    if delegate_takes(this, message, controller, sender) {
        return;
    }
    let narrow = split_layout::is_narrow(this);
    let primary = shell(this, PRIMARY);
    if narrow
        && style(this, 0) == CLASSIC
        && !class_is(controller, "UINavigationController")
        && class_is(primary, "UINavigationController")
    {
        runtime::send(primary, "pushViewController:animated:", &[controller, 1]);
        property_set(this, "top", PRIMARY as u64 + 1);
        return relayout(this);
    }
    put(this, SECONDARY, controller);
    if narrow {
        property_set(this, "top", SECONDARY as u64 + 1);
    }
    relayout(this);
}
