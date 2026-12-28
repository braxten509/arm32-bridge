//! Self-sizing, standard cell layout, margins, and separator insets for `UITableViewCell`.
//!
//! Used by `super`, `super::cells`, `super::headings`, and `controls::modern::control_settings`.
//! Uses `super::{cells, editing}`, `crate::apple::screens::{controls, views}`,
//! `crate::apple::graphics::geometry`, `crate::apple::shared::{object, properties}`, and
//! `crate::apple_objects::runtime`.
//!
//! Main parts, in order: constants, registration, table/cell margin and separator helpers,
//! self-sizing entry points (`measure_cell_height` and `UITableViewCell` fitting methods),
//! and standard cell measurement and layout (`layout_standard_parts`).

use super::cells::{accessory_taken_width, table_of};
use super::{editing, frame_of, get_id, set_frame, usual_row_height};
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::screens::controls::{self, configurations, Insets};
use crate::apple::screens::views::{
    built_for_ios6, image_points, image_view_shown, screen_points, view_state, window_of,
};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};
use crate::loader::linked_sdk::built_with_sdk_at_least;

const CELL_STYLE_VALUE1: u64 = 1;
const CELL_STYLE_VALUE2: u64 = 2;
const CELL_STYLE_SUBTITLE: u64 = 3;
/// Room offered to a cell whose rules give no height: when it grows with it, the rules leave the height open.
const OPEN_HEIGHT_PROBE: f64 = 1000.0;
const INDENTATION: f64 = 10.0;
const REQUIRED_PRIORITY: f32 = 1000.0;
const FITTING_PRIORITY: f32 = 50.0;
/// Side margin threshold width: 16 pt at or below 320 pt, 20 pt above.
const WIDE_TABLE_THRESHOLD: f64 = 320.0;
const NARROW_SIDE_MARGIN: f64 = 16.0;
const WIDE_SIDE_MARGIN: f64 = 20.0;
/// With the looks of iOS 26 a row's words and line start at least this far in.
const NEWER_LEAST_TEXT_INSET: f64 = 16.0;
const NEWER_INSET_TEXT_INSET: f64 = 20.0;
const PRE_SDK11_CELL_MARGIN: f64 = 15.0;
const LEGACY_CELL_MARGIN: f64 = 10.0;
/// Gap between a cell's image view and its text labels on modern iOS.
const IMAGE_TO_TEXT_GAP: f64 = 16.0;
/// Fixed width of `textLabel` in `UITableViewCellStyleValue2`.
const VALUE2_TITLE_WIDTH: f64 = 91.0;
/// Gap between `textLabel` and `detailTextLabel` in value1 and value2 cells.
const VALUE_LABEL_GAP: f64 = 6.0;
/// Top inset for `textLabel` in `UITableViewCellStyleValue1`.
const VALUE1_TOP_INSET: f64 = 12.0;
/// Top inset for single-line and multi-line `UITableViewCellStyleValue2` cells.
const VALUE2_SINGLE_TOP: f64 = 15.0;
const VALUE2_MULTI_TOP: f64 = 10.0;
const VALUE2_VERTICAL_PADDING: f64 = 18.0;
/// Vertical geometry for `UITableViewCellStyleSubtitle` cells.
const SUBTITLE_TOP_INSET: f64 = 9.0;
const SUBTITLE_LABEL_GAP: f64 = 3.0;
const SUBTITLE_BOTTOM_INSET: f64 = 10.0;
/// Above and below a row's two lines with the looks of iOS 26.
const NEWER_SUBTITLE_INSET: f64 = 15.0;
/// Minimum vertical padding added around standard single/multi-line default and value1 text.
const STANDARD_VERTICAL_PADDING: f64 = 22.0;

/// Registers `UITableViewCell` self-sizing and `separatorInset` methods.
pub(super) fn register() {
    methods(
        runtime::class_named("UITableView"),
        &[("sizeThatFits:", table_that_fits as usize)],
    );
    let cell = runtime::class_named("UITableViewCell");
    methods(
        cell,
        &[
            ("systemLayoutSizeFittingSize:", cell_fitting as usize),
            (
                "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:",
                cell_fitting_with as usize,
            ),
        ],
    );
}

/// A table fits in the width it is offered and the height of all its rows.
extern "C" fn table_that_fits(this: Id, _: Sel, room: Size) -> Size {
    super::ensure_rows(this);
    let content: Size = ask(this, "contentSize");
    Size {
        width: room.width,
        height: content.height,
    }
}

/// Returns the `UITableViewStyle` raw value (0 plain, 1 grouped, 2 inset grouped).
pub(super) fn table_style(table: Id) -> u64 {
    if table == 0 {
        0
    } else {
        property_get(table, "style").unwrap_or(0)
    }
}

/// Reports whether `table` is grouped or inset grouped.
pub(super) fn is_grouped(table: Id) -> bool {
    table_style(table) != 0
}

/// Reports whether `table` uses `UITableViewStyleInsetGrouped`.
pub(super) fn is_inset_grouped(table: Id) -> bool {
    table_style(table) == 2
}

/// Reports whether modern table/cell side margins apply (SDK 11 or later, not iOS 6).
pub(super) fn modern_table_margins() -> bool {
    !built_for_ios6() && built_with_sdk_at_least(11)
}

/// Default horizontal margin for a table or cell of `width` points.
pub(super) fn default_side_margin(width: f64) -> f64 {
    if built_for_ios6() {
        LEGACY_CELL_MARGIN
    } else if !built_with_sdk_at_least(11) {
        PRE_SDK11_CELL_MARGIN
    } else if width > WIDE_TABLE_THRESHOLD {
        WIDE_SIDE_MARGIN
    } else {
        NARROW_SIDE_MARGIN
    }
}

/// Width of each cell inside `table` (inset by the table's horizontal margins in inset grouped style).
pub(super) fn cell_frame_width(table: Id, table_width: f64) -> f64 {
    if is_inset_grouped(table) {
        let margins = controls::margins_of(table);
        (table_width - margins.left - margins.right).max(0.0)
    } else {
        table_width
    }
}

/// Horizontal offset of the inset group container in `table`, or `0.0` for plain/grouped tables.
pub(super) fn inset_left(table: Id) -> f64 {
    if is_inset_grouped(table) {
        controls::margins_of(table).left
    } else {
        0.0
    }
}

/// Separator thickness added during self-sizing (`1 / scale` when separators are enabled on iOS 7+).
pub(super) fn separator_height_for_sizing(table: Id) -> f64 {
    if built_for_ios6() {
        return 0.0;
    }
    if table != 0 && property_get(table, "separatorStyle").unwrap_or(1) == 0 {
        return 0.0;
    }
    // From iOS 26 on a row grows by a whole point for its line.
    if newer_looks() {
        return 1.0;
    }
    1.0 / screen_points().2.max(1.0)
}

/// Rounds `value` to the nearest display pixel.
pub(super) fn round_pixel(value: f64) -> f64 {
    let scale = screen_points().2.max(1.0);
    (value * scale).round() / scale
}

/// Effective `separatorInset` of a `UITableView`.
pub(crate) fn table_separator_inset(table: Id) -> Insets {
    if let Some(pointer) = property_get(table, "separatorInset") {
        // SAFETY: `insets_property!` stores a leaked pointer to `Insets`.
        return unsafe { *(pointer as *const Insets) };
    }
    if !modern_table_margins() {
        return Insets::default();
    }
    if newer_looks() && is_inset_grouped(table) {
        return Insets {
            left: NEWER_INSET_TEXT_INSET,
            ..Insets::default()
        };
    }
    let left = if property_get(table, "ownLayoutMargins").unwrap_or(0) != 0 || newer_looks() {
        controls::margins_of(table).left
    } else {
        default_side_margin(frame_of(table).size.width)
    };
    Insets {
        left,
        ..Insets::default()
    }
}

/// Effective `separatorInset` of a `UITableViewCell`.
pub(crate) fn cell_separator_inset(cell: Id) -> Insets {
    if let Some(pointer) = property_get(cell, "separatorInset") {
        // SAFETY: `insets_property!` stores a leaked pointer to `Insets`.
        return unsafe { *(pointer as *const Insets) };
    }
    let table = table_of(cell);
    if table != 0 && property_get(table, "separatorInset").is_some() {
        return table_separator_inset(table);
    }
    if !modern_table_margins() {
        return Insets::default();
    }
    if newer_looks() {
        let margins = controls::margins_of(cell);
        // A row outside a table starts its line at its margin.
        let least = if table != 0 { NEWER_LEAST_TEXT_INSET } else { 0.0 };
        return Insets {
            left: margins.left.max(least),
            right: margins.right,
            ..Insets::default()
        };
    }
    let inherits_explicit_table =
        table != 0 && !is_inset_grouped(table) && property_get(table, "ownLayoutMargins").unwrap_or(0) != 0;
    let left = if property_get(cell, "ownLayoutMargins").unwrap_or(0) != 0 || inherits_explicit_table {
        controls::margins_of(cell).left
    } else {
        default_side_margin(frame_of(cell).size.width)
    };
    Insets {
        left,
        ..Insets::default()
    }
}

/// Horizontal `(left, right)` insets for standard cell labels and image layout.
fn cell_text_horizontal_insets(cell: Id, content_view: Id) -> (f64, f64) {
    if built_for_ios6() {
        return (LEGACY_CELL_MARGIN, LEGACY_CELL_MARGIN);
    }
    let own_separator =
        property_get(cell, "separatorInset").map(|pointer| unsafe { (*(pointer as *const Insets)).left });
    if !built_with_sdk_at_least(11) {
        return (own_separator.unwrap_or(PRE_SDK11_CELL_MARGIN), PRE_SDK11_CELL_MARGIN);
    }
    let margins = if content_view != 0 {
        controls::margins_of(content_view)
    } else {
        controls::margins_of(cell)
    };
    if let Some(left) = own_separator {
        return (left, margins.right);
    }
    if property_get(cell, "ownLayoutMargins").unwrap_or(0) != 0 {
        return (margins.left, margins.right);
    }
    if newer_looks() {
        return (margins.left.max(NEWER_LEAST_TEXT_INSET), margins.right);
    }
    let table = table_of(cell);
    let outside_window_plain = table != 0
        && !is_inset_grouped(table)
        && property_get(table, "ownLayoutMargins").unwrap_or(0) == 0
        && window_of(table) == 0;
    if outside_window_plain {
        let side = default_side_margin(frame_of(cell).size.width);
        let has_accessory = content_view != 0 && frame_of(content_view).size.width + 0.5 < frame_of(cell).size.width;
        return (side, if has_accessory { margins.right } else { side });
    }
    (margins.left, margins.right)
}

/// Measures `cell` at `cell_width` through Objective-C `systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:`.
pub(super) fn measure_cell_height(cell: Id, cell_width: f64) -> f64 {
    let selector = runtime::sel("systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:");
    let Some(implementation) = runtime::imp_for(cell, selector) else {
        return usual_row_height();
    };
    let function: extern "C" fn(Id, Sel, Size, f32, f32) -> Size = unsafe { std::mem::transmute(implementation) };
    let fitted = function(
        cell,
        selector,
        Size {
            width: cell_width,
            height: 0.0,
        },
        REQUIRED_PRIORITY,
        FITTING_PRIORITY,
    );
    if fitted.height.is_finite() && fitted.height >= 0.0 {
        fitted.height
    } else {
        usual_row_height()
    }
}

/// Lays out the image view and standard text labels inside `content_view` of `cell`.
pub(super) fn layout_standard_parts(cell: Id, content_view: Id, size: Size) {
    if get_id(cell, "contentConfiguration") != 0 {
        return;
    }
    let (base_left, base_right) = cell_text_horizontal_insets(cell, content_view);
    let level = property_get(cell, "indentationLevel").unwrap_or(0) as i64 as f64;
    let indent_width = property_get(cell, "indentationWidth").map_or(INDENTATION, f64::from_bits);
    let mut left = base_left + level * indent_width;
    let right = (size.width - base_right).max(left);

    let image_view = get_id(cell, "imageView");
    if image_view != 0 && get_id(image_view, "image") != 0 {
        let picture = image_points(image_view_shown(image_view));
        let (width, height) = fit_cell_image(picture, size.height);
        let top = round_pixel((size.height - height) / 2.0);
        set_frame(image_view, Rect::new(left, top, width, height));
        let gap = if built_for_ios6() {
            LEGACY_CELL_MARGIN
        } else {
            IMAGE_TO_TEXT_GAP
        };
        left += width + gap;
    }

    let text = get_id(cell, "textLabel");
    let detail = get_id(cell, "detailTextLabel");
    let room = (right - left).max(0.0);
    match property_get(cell, "cellStyle").unwrap_or(0) {
        CELL_STYLE_VALUE1 if text != 0 && detail != 0 => {
            layout_value1_labels(text, detail, left, right, room, size.height);
        }
        CELL_STYLE_VALUE2 if text != 0 && detail != 0 => {
            layout_value2_labels(text, detail, left, right, size.height);
        }
        CELL_STYLE_SUBTITLE if text != 0 && detail != 0 => {
            layout_subtitle_labels(text, detail, left, room, size.height);
        }
        _ if text != 0 => set_frame(text, Rect::new(left, 0.0, room, size.height)),
        _ => {}
    }
}

// ----- Self-sizing implementation -----

extern "C" fn cell_fitting(this: Id, selector: Sel, target: Size) -> Size {
    cell_fitting_with(this, selector, target, FITTING_PRIORITY, FITTING_PRIORITY)
}

extern "C" fn cell_fitting_with(this: Id, _: Sel, target: Size, across: f32, down: f32) -> Size {
    configurations::settle(this);
    let table = table_of(this);
    let separator = if down >= REQUIRED_PRIORITY {
        0.0
    } else {
        separator_height_for_sizing(table)
    };
    let cell_width = if target.width > 0.0 {
        target.width
    } else {
        frame_of(this).size.width
    };
    let cell_frame = frame_of(this);
    if (cell_frame.size.width - cell_width).abs() > 1e-4 {
        set_frame(
            this,
            Rect::new(
                cell_frame.origin.x,
                cell_frame.origin.y,
                cell_width,
                cell_frame.size.height,
            ),
        );
    }

    let edit_left = editing::control_taken_width(this);
    let accessory_right = accessory_taken_width(this, cell_width);
    let content_width = (cell_width - edit_left - accessory_right).max(0.0);
    let content = runtime::send(this, "contentView", &[]);
    if content != 0 {
        let content_frame = frame_of(content);
        if (content_frame.origin.x - edit_left).abs() > 1e-4 || (content_frame.size.width - content_width).abs() > 1e-4
        {
            set_frame(
                content,
                Rect::new(edit_left, 0.0, content_width, content_frame.size.height),
            );
        }
    }

    let measured = if get_id(this, "contentConfiguration") != 0 && content != 0 {
        let inner = send_fitting(
            content,
            Size {
                width: content_width,
                height: target.height,
            },
            across,
            down,
        );
        Size {
            width: cell_width,
            height: round_pixel(inner.height + separator),
        }
    } else if content != 0 && (controls::has_rules_in_subtree(content) || has_own_cell_rules(this)) {
        let fitted = |height: f64| {
            let room = Size {
                width: content_width,
                height,
            };
            controls::told_size(content, room, [f64::from(across), f64::from(down)]).map(|size| size.height)
        };
        let inner = fitted(target.height).unwrap_or(0.0);
        let height = if inner <= 0.0 && (separator <= 0.0 || fitted(OPEN_HEIGHT_PROBE) != Some(0.0)) {
            usual_row_height() - separator
        } else {
            round_pixel(inner + separator)
        };
        Size {
            width: cell_width,
            height,
        }
    } else if overrides_size_that_fits(this) {
        let fitted = send_size_that_fits(
            this,
            Size {
                width: cell_width,
                height: target.height,
            },
        );
        Size {
            width: fitted.width,
            height: round_pixel(fitted.height + separator),
        }
    } else {
        let height = standard_cell_height(this, content, content_width, separator);
        Size {
            width: cell_width,
            height,
        }
    };

    Size {
        width: if across >= REQUIRED_PRIORITY {
            target.width
        } else {
            measured.width
        },
        height: if down >= REQUIRED_PRIORITY {
            target.height
        } else {
            measured.height
        },
    }
}

fn has_own_cell_rules(cell: Id) -> bool {
    view_state(cell).automatic.has_rules()
}

fn overrides_size_that_fits(cell: Id) -> bool {
    let selector = runtime::sel("sizeThatFits:");
    let view_class = runtime::class_named("UIView");
    let cell_imp = runtime::imp_for(cell, selector);
    let view_imp = runtime::lock().lookup(view_class, selector);
    cell_imp.is_some() && cell_imp != view_imp
}

fn send_size_that_fits(view: Id, room: Size) -> Size {
    let selector = runtime::sel("sizeThatFits:");
    let Some(implementation) = runtime::imp_for(view, selector) else {
        return Size::default();
    };
    let function: extern "C" fn(Id, Sel, Size) -> Size = unsafe { std::mem::transmute(implementation) };
    function(view, selector, room)
}

fn send_fitting(view: Id, room: Size, across: f32, down: f32) -> Size {
    let selector = runtime::sel("systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:");
    let Some(implementation) = runtime::imp_for(view, selector) else {
        return send_size_that_fits(view, room);
    };
    let function: extern "C" fn(Id, Sel, Size, f32, f32) -> Size = unsafe { std::mem::transmute(implementation) };
    function(view, selector, room, across, down)
}

/// Computes the aspect-fitted image view size for a standard cell of height `row_height`.
fn fit_cell_image(picture: Size, row_height: f64) -> (f64, f64) {
    if built_for_ios6() {
        return (picture.width.min(row_height), picture.height.min(row_height));
    }
    let limit = (row_height - 1.0).max(0.0);
    if picture.height <= 0.0 || picture.width <= 0.0 || limit <= 0.0 {
        return (0.0, 0.0);
    }
    if picture.height <= limit && picture.width <= limit {
        return (picture.width, picture.height);
    }
    let ratio = (limit / picture.height).min(1.0);
    (round_pixel(picture.width * ratio), round_pixel(picture.height * ratio))
}

/// Measures a label in `room_width`, returning `(width, height)`.
fn measure_label(label: Id, room_width: f64) -> Size {
    if label == 0 {
        return Size::default();
    }
    let text = get_id(label, "text");
    let attributed = get_id(label, "attributedText");
    if text == 0 && attributed == 0 {
        return Size::default();
    }
    let measured = send_size_that_fits(
        label,
        Size {
            width: room_width.max(0.0),
            height: f64::MAX,
        },
    );
    Size {
        width: measured.width.min(room_width.max(0.0)),
        height: measured.height,
    }
}

/// Single-line height of `label`'s font.
fn single_line_height(label: Id) -> f64 {
    if label == 0 {
        return 0.0;
    }
    let font = runtime::send(label, "font", &[]);
    let raw = controls::text_size("Xg", font, f64::INFINITY, 1).height;
    let scale = screen_points().2.max(1.0);
    (raw * scale).ceil() / scale
}

/// Computes the self-sizing height of a standard `UITableViewCell`.
fn standard_cell_height(cell: Id, content_view: Id, content_width: f64, separator: f64) -> f64 {
    let (base_left, base_right) = cell_text_horizontal_insets(cell, content_view);
    let level = property_get(cell, "indentationLevel").unwrap_or(0) as i64 as f64;
    let indent = property_get(cell, "indentationWidth").map_or(INDENTATION, f64::from_bits);
    let mut left = base_left + level * indent;
    let right = (content_width - base_right).max(left);
    let image_view = get_id(cell, "imageView");
    if image_view != 0 && get_id(image_view, "image") != 0 {
        let picture = image_points(image_view_shown(image_view));
        let (width, _) = fit_cell_image(picture, usual_row_height());
        left += width + IMAGE_TO_TEXT_GAP;
    }
    let room = (right - left).max(0.0);
    let text = get_id(cell, "textLabel");
    let detail = get_id(cell, "detailTextLabel");
    match property_get(cell, "cellStyle").unwrap_or(0) {
        CELL_STYLE_VALUE1 => {
            let (text_size, detail_size) = value1_sizes(text, detail, room);
            let tallest = text_size.height.max(detail_size.height);
            let line = single_line_height(text).max(single_line_height(detail));
            if tallest <= 0.0 {
                return usual_row_height();
            }
            (tallest + line.max(STANDARD_VERTICAL_PADDING))
                .ceil()
                .max(usual_row_height())
        }
        CELL_STYLE_VALUE2 => {
            let text_size = measure_label(text, VALUE2_TITLE_WIDTH);
            let detail_room = (room - VALUE2_TITLE_WIDTH - VALUE_LABEL_GAP).max(0.0);
            let detail_size = measure_label(detail, detail_room);
            let tallest = text_size.height.max(detail_size.height);
            if tallest <= 0.0 {
                return usual_row_height();
            }
            (tallest + VALUE2_VERTICAL_PADDING).ceil().max(usual_row_height())
        }
        CELL_STYLE_SUBTITLE => {
            let text_size = measure_label(text, room);
            let detail_size = measure_label(detail, room);
            let gap = if text_size.height > 0.0 && detail_size.height > 0.0 {
                SUBTITLE_LABEL_GAP
            } else {
                0.0
            };
            let total = text_size.height + gap + detail_size.height;
            if total <= 0.0 {
                return usual_row_height();
            }
            let (above, below) = subtitle_insets();
            let height = above + total + below + separator;
            height.round().max(usual_row_height())
        }
        _ => {
            let text_size = measure_label(text, room);
            if text_size.height <= 0.0 {
                return usual_row_height();
            }
            let line = single_line_height(text);
            (text_size.height + line.max(STANDARD_VERTICAL_PADDING))
                .ceil()
                .max(usual_row_height())
        }
    }
}

/// Computes the widths and heights for `UITableViewCellStyleValue1` labels in `room`.
fn value1_sizes(text: Id, detail: Id, room: f64) -> (Size, Size) {
    let text_single = if text == 0 {
        Size::default()
    } else {
        send_size_that_fits(
            text,
            Size {
                width: f64::MAX,
                height: f64::MAX,
            },
        )
    };
    let detail_single = if detail == 0 {
        Size::default()
    } else {
        send_size_that_fits(
            detail,
            Size {
                width: f64::MAX,
                height: f64::MAX,
            },
        )
    };
    if text_single.width + VALUE_LABEL_GAP + detail_single.width <= room {
        let text_measured = measure_label(text, text_single.width);
        let detail_measured = measure_label(detail, detail_single.width);
        return (text_measured, detail_measured);
    }
    let text_width = text_single.width.min(room);
    let text_measured = measure_label(text, text_width);
    let detail_room = (room - text_width - VALUE_LABEL_GAP).max(0.0);
    let detail_measured = if detail_room > 0.0 {
        measure_label(detail, detail_room)
    } else {
        Size {
            width: 0.0,
            height: single_line_height(detail),
        }
    };
    (text_measured, detail_measured)
}

fn layout_value1_labels(text: Id, detail: Id, left: f64, right: f64, room: f64, height: f64) {
    if built_for_ios6() {
        let detail_width = measure_label(detail, room).width;
        set_frame(detail, Rect::new(right - detail_width, 0.0, detail_width, height));
        set_frame(
            text,
            Rect::new(left, 0.0, (room - detail_width - LEGACY_CELL_MARGIN).max(0.0), height),
        );
        return;
    }
    let (text_size, detail_size) = value1_sizes(text, detail, room);
    let top = VALUE1_TOP_INSET.min((height - text_size.height).max(0.0));
    set_frame(text, Rect::new(left, top, text_size.width, text_size.height));
    set_frame(
        detail,
        Rect::new(right - detail_size.width, top, detail_size.width, detail_size.height),
    );
}

fn layout_value2_labels(text: Id, detail: Id, left: f64, right: f64, height: f64) {
    let detail_left = left + VALUE2_TITLE_WIDTH + VALUE_LABEL_GAP;
    let detail_room = (right - detail_left).max(0.0);
    let text_size = measure_label(text, VALUE2_TITLE_WIDTH);
    let detail_size = measure_label(detail, detail_room);
    let tallest = text_size.height.max(detail_size.height);
    let top = if height <= usual_row_height() && tallest <= 20.0 {
        VALUE2_SINGLE_TOP
    } else {
        VALUE2_MULTI_TOP
    };
    set_frame(text, Rect::new(left, top, VALUE2_TITLE_WIDTH, text_size.height));
    set_frame(
        detail,
        Rect::new(detail_left, top, detail_size.width, detail_size.height),
    );
}

/// The room above and below a row's two lines.
fn subtitle_insets() -> (f64, f64) {
    if newer_looks() {
        (NEWER_SUBTITLE_INSET, NEWER_SUBTITLE_INSET)
    } else {
        (SUBTITLE_TOP_INSET, SUBTITLE_BOTTOM_INSET)
    }
}

fn layout_subtitle_labels(text: Id, detail: Id, left: f64, room: f64, height: f64) {
    if built_for_ios6() {
        let (text_height, detail_height) = (single_line_height(text), single_line_height(detail));
        let top = ((height - text_height - detail_height) / 2.0).max(0.0).round();
        set_frame(text, Rect::new(left, top, room, text_height));
        set_frame(detail, Rect::new(left, top + text_height, room, detail_height));
        return;
    }
    let text_size = measure_label(text, room);
    let detail_size = measure_label(detail, room);
    let (top, _) = subtitle_insets();
    set_frame(text, Rect::new(left, top, text_size.width, text_size.height));
    let detail_top = top + text_size.height + SUBTITLE_LABEL_GAP;
    set_frame(
        detail,
        Rect::new(left, detail_top, detail_size.width, detail_size.height),
    );
}
