//! Where `UISplitViewController`'s columns go on wide and narrow screens, with its buttons and gestures.
//!
//! Used by `super::split`. Uses `super::{abandon, adopt, split}`,
//! `controls::helpers`, `core_data`, `screens::views`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: width and mode, column widths, laying out, the delegate's news, bar buttons, and
//! taps.

use super::split::{
    choose_mode, original, shell, side_mode, style, wanted_mode, AUTOMATIC_DIMENSION, CLASSIC, COMPACT, INSPECTOR,
    ONE_BESIDE, ONE_OVER, PRIMARY, SECONDARY, SECONDARY_ONLY, SUPPLEMENTARY, TRIPLE, TWO_BESIDE, TWO_DISPLACE,
    TWO_OVER,
};
use super::{abandon, adopt};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Rect;
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::helpers::{
    class_is, frame_of, get_id, new_view_named, reads_leftwards, set_frame, tell,
};
use crate::apple::screens::views::{view_state, window_of};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// Below this width columns show one at a time.
const NARROW: f64 = 600.0;
const WIDE: f64 = 1300.0;
const COLUMN: f64 = 320.0;
const INSPECTOR_WIDTH: f64 = 270.0;
pub(super) const LINE: f64 = 0.5;
pub(super) const DIM_ALPHA: f64 = 0.2;
/// `UISplitViewControllerSplitBehavior`.
pub(super) const TILE: usize = 1;
const OVERLAY: usize = 2;
const DISPLACE: usize = 3;

// ----- Width and mode -----

pub(super) fn size_of_screen(split: Id) -> Rect {
    if runtime::send(split, "isViewLoaded", &[]) & 0xFF != 0 {
        return frame_of(runtime::send(split, "view", &[]));
    }
    let screen = runtime::send(runtime::class_named("UIScreen"), "mainScreen", &[]);
    ask(screen, "bounds")
}

pub(super) fn is_narrow(split: Id) -> bool {
    size_of_screen(split).size.width < NARROW
}

fn is_landscape(split: Id) -> bool {
    let size = size_of_screen(split).size;
    size.width > size.height
}

pub(super) fn behavior(split: Id) -> usize {
    match runtime::send(split, "preferredSplitBehavior", &[]) {
        0 if is_landscape(split) => TILE,
        0 => OVERLAY,
        wanted => wanted,
    }
}

/// The display mode in force on a wide screen.
pub(super) fn mode(split: Id) -> usize {
    let chosen = match wanted_mode(split, 0) {
        0 => property_get(split, "userMode").unwrap_or(0) as usize,
        wanted => wanted,
    };
    let triple = style(split, 0) == TRIPLE;
    let chosen = if chosen != 0 {
        chosen
    } else if !is_landscape(split) {
        SECONDARY_ONLY
    } else if triple && size_of_screen(split).size.width >= WIDE {
        TWO_BESIDE
    } else {
        ONE_BESIDE
    };
    match (chosen, behavior(split)) {
        (ONE_BESIDE, OVERLAY) => ONE_OVER,
        (TWO_BESIDE, OVERLAY) => TWO_OVER,
        (TWO_BESIDE, DISPLACE) => TWO_DISPLACE,
        _ => chosen,
    }
}

/// The column shown on a narrow screen.
fn top_column(split: Id) -> usize {
    if let Some(chosen) = property_get(split, "top").filter(|&chosen| chosen != 0) {
        return chosen as usize - 1;
    }
    if original(split, COMPACT) != 0 {
        return COMPACT;
    }
    if style(split, 0) == CLASSIC && original(split, PRIMARY) != 0 {
        return PRIMARY;
    }
    if original(split, SECONDARY) == 0 {
        return PRIMARY;
    }
    SECONDARY
}

/// The columns beside the secondary one in the mode, from the leading edge.
pub(super) fn side_columns(split: Id) -> Vec<usize> {
    let triple = style(split, 0) == TRIPLE;
    match mode(split) {
        SECONDARY_ONLY => Vec::new(),
        ONE_BESIDE | ONE_OVER if triple => vec![SUPPLEMENTARY],
        ONE_BESIDE | ONE_OVER => vec![PRIMARY],
        _ if triple => vec![PRIMARY, SUPPLEMENTARY],
        _ => vec![PRIMARY],
    }
}

pub(super) fn shows(split: Id, column: usize) -> bool {
    if is_narrow(split) {
        return top_column(split) == column;
    }
    match column {
        SECONDARY => true,
        INSPECTOR => property_get(split, "inspectorShown") == Some(1),
        _ => side_columns(split).contains(&column),
    }
}

// ----- Column widths -----

/// A width from what the program asked: its points, or else its share of the whole, within its limits.
fn width_of(split: Id, total: f64, names: [&str; 4], usual: f64) -> f64 {
    let [preferred, fraction, minimum, maximum] = names.map(|name| {
        if name.is_empty() {
            AUTOMATIC_DIMENSION
        } else {
            ask_width(split, name)
        }
    });
    let mut width = if preferred > 0.0 {
        preferred
    } else if fraction > 0.0 {
        total * fraction
    } else {
        usual
    };
    if maximum > 0.0 {
        width = width.min(maximum);
    }
    if minimum > 0.0 {
        width = width.max(minimum);
    }
    width.min(total)
}

fn ask_width(split: Id, name: &str) -> f64 {
    ask(split, name)
}

pub(super) fn column_width(split: Id, column: usize) -> f64 {
    let total = size_of_screen(split).size.width;
    match column {
        SUPPLEMENTARY => width_of(
            split,
            total,
            [
                "preferredSupplementaryColumnWidth",
                "preferredSupplementaryColumnWidthFraction",
                "minimumSupplementaryColumnWidth",
                "maximumSupplementaryColumnWidth",
            ],
            COLUMN,
        ),
        INSPECTOR => width_of(
            split,
            total,
            [
                "preferredInspectorColumnWidth",
                "preferredInspectorColumnWidthFraction",
                "minimumInspectorColumnWidth",
                "maximumInspectorColumnWidth",
            ],
            INSPECTOR_WIDTH,
        ),
        _ => width_of(
            split,
            total,
            [
                "preferredPrimaryColumnWidth",
                "preferredPrimaryColumnWidthFraction",
                "minimumPrimaryColumnWidth",
                "maximumPrimaryColumnWidth",
            ],
            COLUMN,
        ),
    }
}

pub(super) extern "C" fn primary_width(this: Id, _: Sel) -> f64 {
    column_width(this, PRIMARY)
}

pub(super) extern "C" fn supplementary_width(this: Id, _: Sel) -> f64 {
    column_width(this, SUPPLEMENTARY)
}

// ----- Laying out -----

/// The swipe that opens and closes side columns.
pub(super) fn prepare(split: Id) {
    let view = runtime::send(split, "view", &[]);
    let made = runtime::send(runtime::class_named("UIPanGestureRecognizer"), "alloc", &[]);
    let action = runtime::sel("gamebridgeSplitPan:") as usize;
    let pan = runtime::send(made, "initWithTarget:action:", &[split, action]);
    runtime::send(view, "addGestureRecognizer:", &[pan]);
    counted::release(pan);
}

/// Collapses a classic split controller onto its primary column when its view joins a narrow window.
pub(super) fn view_joined_window(view: Id) {
    let split = property_get(view, "viewController").unwrap_or(0) as Id;
    if split == 0 || !class_is(split, super::split::CLASS) || !is_narrow(split) {
        return;
    }
    report_collapse(split, true);
    if style(split, 0) != CLASSIC || top_column(split) != PRIMARY {
        return;
    }
    let secondary = shell(split, SECONDARY);
    if secondary != 0 && runtime::send(secondary, "parentViewController", &[]) == split {
        if property_get(secondary, "appearing") == Some(1) {
            property_set(secondary, "appearing", 0);
            property_set(secondary, "appeared", 1);
        }
        runtime::send(secondary, "willMoveToParentViewController:", &[0]);
        runtime::send(secondary, "removeFromParentViewController", &[]);
    }
    let primary = shell(split, PRIMARY);
    if primary != 0 && runtime::send(primary, "isViewLoaded", &[]) & 0xFF == 0 {
        runtime::send(primary, "view", &[]);
    }
}

pub(super) fn place(split: Id, column: usize, frame: Rect) {
    place_column(split, column, frame, false);
}

fn place_column(split: Id, column: usize, frame: Rect, at_back: bool) {
    let controller = shell(split, column);
    if controller == 0 {
        return;
    }
    adopt(split, controller);
    let view = runtime::send(controller, "view", &[]);
    let whole = size_of_screen(split).size.width;
    let trailing = runtime::send(split, "primaryEdge", &[]) == 1;
    let inner = runtime::send(split, "view", &[]);
    let mirrored = trailing != reads_leftwards(inner);
    let frame = if mirrored {
        Rect::new(
            whole - frame.origin.x - frame.size.width,
            frame.origin.y,
            frame.size.width,
            frame.size.height,
        )
    } else {
        frame
    };
    set_frame(view, frame);
    if view_state(view).superview != inner {
        if at_back {
            runtime::send(inner, "insertSubview:atIndex:", &[view, 0]);
        } else {
            runtime::send(inner, "addSubview:", &[view]);
        }
    } else if !at_back {
        runtime::send(inner, "bringSubviewToFront:", &[view]);
    }
}

/// A plain view of one color, kept under `key` and put on top; hidden by `clear`.
pub(super) fn strip(split: Id, key: &'static str, color: &str, frame: Rect) -> Id {
    let mut known = get_id(split, key);
    if known == 0 {
        known = new_view_named("UIView", frame);
        let class = runtime::class_named("UIColor");
        let shade = runtime::send(class, color, &[]);
        runtime::send(known, "setBackgroundColor:", &[shade]);
        property_set_object(split, key, known);
        counted::release(known);
    }
    set_frame(known, frame);
    runtime::send(runtime::send(split, "view", &[]), "addSubview:", &[known]);
    known
}

fn clear_except(split: Id, keep: &[usize]) {
    for column in [PRIMARY, SUPPLEMENTARY, SECONDARY, COMPACT, INSPECTOR] {
        if keep.contains(&column) {
            continue;
        }
        let controller = shell(split, column);
        if controller != 0 && runtime::send(controller, "isViewLoaded", &[]) & 0xFF != 0 {
            runtime::send(runtime::send(controller, "view", &[]), "removeFromSuperview", &[]);
        }
    }
    for key in ["firstLine", "secondLine", "dimming", "inspectorLine"] {
        let view = get_id(split, key);
        if view != 0 {
            runtime::send(view, "removeFromSuperview", &[]);
        }
    }
}

pub(super) fn lay_out(split: Id) {
    // A finger has the columns; they are laid out again once it lets go.
    if property_get(split, "dragKind").unwrap_or(0) != 0 {
        return;
    }
    let size = size_of_screen(split).size;
    let in_window = window_of(runtime::send(split, "view", &[])) != 0;
    let narrow = in_window && is_narrow(split);
    if in_window {
        report_collapse(split, narrow);
    }
    if narrow {
        let mut top = top_column(split);
        if shell(split, top) == 0 {
            top = PRIMARY;
        }
        clear_except(split, &[top]);
        // The compact column stands alone; the others are not on screen.
        for column in [PRIMARY, SUPPLEMENTARY, SECONDARY, COMPACT] {
            if column != top && original(split, COMPACT) != 0 {
                abandon(split, shell(split, column));
            }
        }
        place(split, top, Rect::new(0.0, 0.0, size.width, size.height));
        return refresh_buttons(split);
    }
    if original(split, COMPACT) != 0 {
        abandon(split, shell(split, COMPACT));
    }
    if in_window {
        report_mode(split);
    }
    let mode = mode(split);
    let mut columns = side_columns(split);
    if !in_window && shell(split, PRIMARY) != 0 && !columns.contains(&PRIMARY) {
        columns.insert(0, PRIMARY);
    }
    let widths: Vec<f64> = columns.iter().map(|&column| column_width(split, column)).collect();
    let taken: f64 = widths.iter().sum();
    let inspector = if shows(split, INSPECTOR) && shell(split, INSPECTOR) != 0 {
        column_width(split, INSPECTOR)
    } else {
        0.0
    };
    let beside = matches!(mode, ONE_BESIDE | TWO_BESIDE | SECONDARY_ONLY);
    let start = if beside && !columns.is_empty() { taken } else { 0.0 };
    // A displaced secondary column keeps its width and slides partly off.
    let pushed = if mode == TWO_DISPLACE { taken } else { start };
    let wide = if mode == TWO_DISPLACE {
        size.width - inspector
    } else {
        size.width - start - inspector
    };
    let main_column = if shell(split, SECONDARY) == 0 && columns.is_empty() && shell(split, PRIMARY) != 0 {
        PRIMARY
    } else {
        SECONDARY
    };
    let mut keep = vec![main_column];
    keep.extend(&columns);
    if inspector > 0.0 {
        keep.push(INSPECTOR);
    }
    clear_except(split, &keep);
    place(split, main_column, Rect::new(pushed, 0.0, wide.max(0.0), size.height));
    if in_window && matches!(mode, ONE_OVER | TWO_OVER) {
        let dim = strip(
            split,
            "dimming",
            "blackColor",
            Rect::new(0.0, 0.0, size.width, size.height),
        );
        send_struct(dim, "setAlpha:", DIM_ALPHA);
        if property_get(dim, "tapAdded") != Some(1) {
            property_set(dim, "tapAdded", 1);
            let made = runtime::send(runtime::class_named("UITapGestureRecognizer"), "alloc", &[]);
            let action = runtime::sel("gamebridgeSplitDismiss:") as usize;
            let tap = runtime::send(made, "initWithTarget:action:", &[split, action]);
            runtime::send(dim, "addGestureRecognizer:", &[tap]);
            counted::release(tap);
        }
    }
    let mut left = 0.0;
    for (place_in_row, (&column, &width)) in columns.iter().zip(&widths).enumerate() {
        place_column(split, column, Rect::new(left, 0.0, width, size.height), !in_window);
        left += width;
        let key = if place_in_row == 0 { "firstLine" } else { "secondLine" };
        if in_window {
            strip(
                split,
                key,
                "separatorColor",
                Rect::new(left - LINE, 0.0, LINE, size.height),
            );
        }
    }
    if inspector > 0.0 {
        let left = size.width - inspector;
        place(split, INSPECTOR, Rect::new(left, 0.0, inspector, size.height));
        strip(
            split,
            "inspectorLine",
            "separatorColor",
            Rect::new(left, 0.0, LINE, size.height),
        );
    }
    refresh_buttons(split);
}

// ----- The delegate's news -----

fn report_collapse(split: Id, narrow: bool) {
    // 1 while wide, 2 while narrow.
    let now = if narrow { 2 } else { 1 };
    let before = property_get(split, "shape").unwrap_or(0);
    if before == now {
        return;
    }
    property_set(split, "shape", now);
    let delegate = get_id(split, "delegate");
    if narrow {
        collapse(split, delegate);
        if before != 0 {
            tell(delegate, "splitViewControllerDidCollapse:", &[split]);
        }
    } else if before != 0 {
        property_set(split, "top", 0);
        let message = "splitViewController:displayModeForExpandingToProposedDisplayMode:";
        if let Some(wanted) = tell(delegate, message, &[split, mode(split)]) {
            property_set(split, "userMode", wanted as u64);
        }
        tell(delegate, "splitViewControllerDidExpand:", &[split]);
    }
}

/// Lets the delegate say which column a narrow screen starts with.
fn collapse(split: Id, delegate: Id) {
    let proposed = top_column(split);
    if style(split, 0) != CLASSIC {
        let message = "splitViewController:topColumnForCollapsingToProposedTopColumn:";
        if let Some(column) = tell(delegate, message, &[split, proposed]) {
            property_set(split, "top", column as u64 + 1);
        }
        return;
    }
    let message = "splitViewController:collapseSecondaryViewController:ontoPrimaryViewController:";
    let arguments = [split, original(split, SECONDARY), original(split, PRIMARY)];
    if tell(delegate, message, &arguments).is_some_and(|handled| handled & 0xFF != 0) {
        property_set(split, "top", PRIMARY as u64 + 1);
    }
}

/// Tells the delegate about a new display mode and the columns it brings and takes.
fn report_mode(split: Id) {
    let now = mode(split) as u64;
    let before = property_get(split, "reportedMode").unwrap_or(0);
    if before == now {
        return;
    }
    property_set(split, "reportedMode", now);
    let delegate = get_id(split, "delegate");
    tell(
        delegate,
        "splitViewController:willChangeToDisplayMode:",
        &[split, now as usize],
    );
    let shown: usize = side_columns(split).iter().map(|&column| 1 << column).sum();
    let had = property_get(split, "reportedColumns").unwrap_or(0) as usize;
    property_set(split, "reportedColumns", shown as u64);
    for column in [PRIMARY, SUPPLEMENTARY] {
        let bit = 1 << column;
        let message = match (had & bit != 0, shown & bit != 0) {
            (false, true) => "splitViewController:willShowColumn:",
            (true, false) => "splitViewController:willHideColumn:",
            _ => continue,
        };
        tell(delegate, message, &[split, column]);
    }
}

// ----- Bar buttons -----

fn bar_button(split: Id, key: &'static str, symbol: &str, action: &str) -> Id {
    let known = get_id(split, key);
    if known != 0 {
        return known;
    }
    let images = runtime::class_named("UIImage");
    let picture = runtime::send(images, "systemImageNamed:", &[string::hand_out(symbol)]);
    let made = runtime::send(runtime::class_named("UIBarButtonItem"), "alloc", &[]);
    let arguments = [picture, 0, split, runtime::sel(action) as usize];
    let item = runtime::send(made, "initWithImage:style:target:action:", &arguments);
    property_set_object(split, key, item);
    counted::release(item);
    item
}

pub(super) extern "C" fn button_item(this: Id, _: Sel) -> Id {
    bar_button(this, "toggleItem", "sidebar.left", "gamebridgeSplitToggle:")
}

/// The navigation item at the top of a column, or 0.
fn item_of(split: Id, column: usize) -> Id {
    let controller = shell(split, column);
    if !class_is(controller, "UINavigationController") {
        return 0;
    }
    match runtime::send(controller, "topViewController", &[]) {
        0 => 0,
        top => runtime::send(top, "navigationItem", &[]),
    }
}

/// Puts `button` first on the leading side of an item, or takes it off.
fn set_button(item: Id, button: Id, wanted: bool) {
    if item == 0 || button == 0 {
        return;
    }
    let mut items = collections::array_items(runtime::send(item, "leftBarButtonItems", &[]));
    if items.contains(&button) == wanted {
        return;
    }
    items.retain(|&other| other != button);
    if wanted {
        items.insert(0, button);
        runtime::send(item, "setLeftItemsSupplementBackButton:", &[1]);
    }
    let list = collections::array_autoreleased(&items);
    runtime::send(item, "setLeftBarButtonItems:", &[list]);
}

/// The toggle shows where columns are hidden; a back button where a narrow screen covers one.
fn refresh_buttons(split: Id) {
    let narrow = is_narrow(split);
    let back = bar_button(split, "backItem", "chevron.backward", "gamebridgeSplitBack:");
    for column in [PRIMARY, SUPPLEMENTARY, SECONDARY] {
        let covered = narrow && column != PRIMARY && top_column(split) == column;
        set_button(item_of(split, column), back, covered);
    }
    // `UISplitViewControllerDisplayModeButtonVisibilityNever` and `Always`.
    let visibility = runtime::send(split, "displayModeButtonVisibility", &[]);
    let has_gesture = runtime::send(split, "presentsWithGesture", &[]) != 0;
    let hidden = side_columns(split).is_empty();
    let always = visibility == 2 || runtime::send(split, "showsSecondaryOnlyButton", &[]) != 0;
    let wanted = !narrow && style(split, 0) != CLASSIC && visibility != 1 && (always || hidden && has_gesture);
    let toggle = button_item(split, 0);
    set_button(item_of(split, SECONDARY), toggle, wanted);
}

pub(super) extern "C" fn toggle(this: Id, _: Sel, _sender: Id) {
    let columns = if side_columns(this).is_empty() {
        if style(this, 0) == TRIPLE && size_of_screen(this).size.width >= WIDE {
            2
        } else {
            1
        }
    } else {
        0
    };
    choose_mode(this, side_mode(this, columns));
}

pub(super) extern "C" fn back(this: Id, _: Sel, _sender: Id) {
    let mut column = top_column(this).saturating_sub(1);
    if column == SUPPLEMENTARY && shell(this, SUPPLEMENTARY) == 0 {
        column = PRIMARY;
    }
    property_set(this, "top", column as u64 + 1);
    lay_out(this);
}

// ----- Gestures -----

pub(super) extern "C" fn dismiss(this: Id, _: Sel, _tap: Id) {
    choose_mode(this, SECONDARY_ONLY);
}
