//! `UICollectionViewListCell` itself: its settings, and where its contents and accessories lie.
//!
//! Used by `super::register` and `controls::collections`. Uses `super::{accessories, views}`,
//! `controls::{configurations, diffable, helpers}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, settings, `stands`, laying out, sizes, and where the text and the separator
//! begin.

use super::accessories::of_side;
use super::views::{self, Made, Marks, BETWEEN};
use crate::apple::core_data::collections;
use crate::apple::core_data::system_version::newer_looks;
use crate::apple::graphics::geometry::{Rect, Size};
use crate::apple::graphics::layers::send_struct;
use crate::apple::screens::controls::auto_layout::{has_own_margins, set_usual_margins};
use crate::apple::screens::controls::collections::{path_id, row_place, swipe_provider, text_moved};
use crate::apple::screens::controls::helpers::{
    frame_of, get_flag, get_float, get_id, reads_leftwards, set_frame, side_room, view_class, Insets,
};
use crate::apple::screens::controls::{configurations, diffable, swipe_actions};
use crate::apple::screens::tables::usual_row_height;
use crate::apple::screens::views::screen_points;
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::described::add_properties;
use crate::apple::shared::described::Kind::{Flag, Real};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "UICollectionViewListCell";
const ACCESSORIES: &str = "accessories";
/// The views of the accessories on show.
const SHOWN: &str = "accessoryViews";
/// Set while the cell is being laid out.
const LAYING: &str = "isBeingLaidOut";
const LEVEL: &str = "indentationLevel";
/// Set when the program chose the level itself instead of the outline the row is in.
const OWN_LEVEL: &str = "ownIndentationLevel";
/// Between two accessories at the leading side.
const BETWEEN_LEADING: f64 = 16.0;
/// How far a sidebar's rows keep their contents from the sides.
const SIDEBAR_SIDE: f64 = 8.0;
/// The margins of the contents above and below, and next to accessories at either side.
const ABOVE_CONTENTS: f64 = 11.0;
const NEWER_ABOVE_CONTENTS: f64 = 15.0;
const BESIDE_LEADING: f64 = 16.0;
const BESIDE_TRAILING: f64 = 8.0;

pub(super) fn register() {
    let class = view_class(CLASS, "UICollectionViewCell");
    add_properties(
        class,
        &[("indentationWidth", Real(10.0)), ("indentsAccessories", Flag(true))],
    );
    methods(
        class,
        &[
            ("accessories", all as usize),
            ("setAccessories:", set_all as usize),
            ("indentationLevel", level as usize),
            ("setIndentationLevel:", set_level as usize),
            ("setIndentationWidth:", set_width as usize),
            ("setIndentsAccessories:", set_indents as usize),
            ("separatorLayoutGuide", separator_guide as usize),
            ("layoutSubviews", lay_out as usize),
            (
                "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:",
                fitting as usize,
            ),
        ],
    );
}

// ----- Settings -----

extern "C" fn all(this: Id, _: Sel) -> Id {
    match get_id(this, ACCESSORIES) {
        0 => collections::array_autoreleased(&[]),
        list => list,
    }
}

extern "C" fn set_all(this: Id, _: Sel, list: Id) {
    // Each accessory is a value: what the program changes later does not change the cell.
    let items = if list == 0 {
        Vec::new()
    } else {
        collections::array_items(list)
    };
    let copies = items
        .iter()
        .map(|&item| counted::autorelease(runtime::send(item, "copy", &[])));
    let copies = collections::array_autoreleased(&copies.collect::<Vec<_>>());
    property_set_object(this, ACCESSORIES, copies);
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn level(this: Id, _: Sel) -> isize {
    property_get(this, LEVEL).unwrap_or(0) as isize
}

extern "C" fn set_level(this: Id, _: Sel, level: isize) {
    property_set(this, OWN_LEVEL, 1);
    put_level(this, level as u64);
}

fn put_level(this: Id, level: u64) {
    if property_get(this, LEVEL).unwrap_or(0) != level {
        property_set(this, LEVEL, level);
        runtime::send(this, "setNeedsLayout", &[]);
    }
}

extern "C" fn set_width(this: Id, _: Sel, width: f64) {
    property_set(this, "indentationWidth", width.to_bits());
    runtime::send(this, "setNeedsLayout", &[]);
}

extern "C" fn set_indents(this: Id, _: Sel, value: bool) {
    property_set(this, "indentsAccessories", value.into());
    runtime::send(this, "setNeedsLayout", &[]);
}

/// Tells a cell its place in an outline: how deep it lies and whether it is open.
pub(in crate::apple::screens::controls) fn stands(cell: Id, view: Id, path: &[usize]) {
    if !runtime::is_kind_of(cell, runtime::class_named(CLASS)) {
        return;
    }
    if let Some(place) = row_place(view, path) {
        configurations::stands_in_list(cell, place);
    }
    let path = path_id(path);
    if [true, false].iter().any(|&side| swipe_provider(view, path, side) != 0) {
        swipe_actions::watch(view);
    }
    take_margins(cell, frame_of(cell).size.width);
    let standing = diffable::level_at(view, path);
    if !get_flag(cell, OWN_LEVEL, false) {
        put_level(cell, standing.level as u64);
    }
    if get_flag(cell, "expanded", false) != standing.open {
        property_set(cell, "expanded", standing.open.into());
        configurations::need_update(cell);
        runtime::send(cell, "setNeedsLayout", &[]);
    }
}

// ----- Laying out -----

/// Whether the list the cell is in is being edited.
fn is_editing(this: Id) -> bool {
    let class = runtime::class_named("UICollectionView");
    let mut view = runtime::send(this, "superview", &[]);
    while view != 0 && !runtime::is_kind_of(view, class) {
        view = runtime::send(view, "superview", &[]);
    }
    view != 0 && get_flag(view, "editing", false)
}

/// Both sides with their views, and the room left for the contents.
struct Sides {
    leading: Vec<Made>,
    trailing: Vec<Made>,
    left: f64,
    right: f64,
}

/// How far the outline the row is in moves its contents.
fn indentation(this: Id) -> f64 {
    // Only the levels of an outline are wider in a sidebar, not one the program gave.
    let usual = if configurations::is_in_sidebar(this) && !get_flag(this, OWN_LEVEL, false) {
        20.0
    } else {
        10.0
    };
    level(this, 0) as f64 * get_float(this, "indentationWidth", usual)
}

/// Gives the cell the margins of a row this wide.
fn take_margins(this: Id, width: f64) {
    let side = if configurations::is_in_sidebar(this) {
        SIDEBAR_SIDE
    } else {
        side_room(width)
    };
    set_usual_margins(this, sided(this, 0.0, side + indentation(this), side));
}

/// Gives the contents their margins; they are smaller next to accessories.
fn take_content_margins(this: Id, has_leading: bool, has_trailing: bool) {
    let in_sidebar = configurations::is_in_sidebar(this);
    let [before, behind] = margins(this);
    let leading = if has_leading && !in_sidebar {
        BESIDE_LEADING
    } else {
        before
    };
    let trailing = if has_trailing { BESIDE_TRAILING } else { behind };
    let content = runtime::send(this, "contentView", &[]);
    let above = if newer_looks() {
        NEWER_ABOVE_CONTENTS
    } else {
        ABOVE_CONTENTS
    };
    set_usual_margins(content, sided(this, above, leading, trailing));
}

fn sided(this: Id, down: f64, leading: f64, trailing: f64) -> Insets {
    let [left, right] = if reads_leftwards(this) {
        [trailing, leading]
    } else {
        [leading, trailing]
    };
    Insets {
        top: down,
        left,
        bottom: down,
        right,
    }
}

/// The room before the first and behind the last accessory, without the indentation.
fn margins(this: Id) -> [f64; 2] {
    let margins: Insets = ask(this, "layoutMargins");
    let [before, behind] = if reads_leftwards(this) {
        [margins.right, margins.left]
    } else {
        [margins.left, margins.right]
    };
    let within = if has_own_margins(this) { 0.0 } else { indentation(this) };
    [before - within, behind]
}

fn sides(this: Id, width: f64) -> Sides {
    let old = match get_id(this, SHOWN) {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let list = collections::array_items(all(this, 0));
    let marks = Marks {
        is_chosen: get_flag(this, "selected", false),
        is_open: get_flag(this, "expanded", false),
        has_before: false,
        in_sidebar: configurations::is_in_sidebar(this),
    };
    let editing = is_editing(this);
    let made = |is_leading: bool| -> Vec<Made> {
        let side = of_side(&list, is_leading, editing).into_iter().enumerate();
        side.map(|(index, (kind, accessory))| {
            let item_marks = Marks {
                has_before: !is_leading && index > 0,
                ..marks
            };
            views::make(this, kind, accessory, item_marks, &old)
        })
        .collect()
    };
    let (leading, trailing) = (made(true), made(false));
    let [before, behind] = margins(this);
    take_content_margins(this, !leading.is_empty(), !trailing.is_empty());
    let room = |side: &[Made], between: f64| {
        let taken = side.iter().map(|made| made.line_room + made.room + between);
        taken.sum::<f64>() - between
    };
    let indentation = indentation(this);
    let left = indentation
        + if leading.is_empty() {
            0.0
        } else {
            before + room(&leading, BETWEEN_LEADING)
        };
    let right = if trailing.is_empty() {
        0.0
    } else {
        behind + room(&trailing, BETWEEN)
    };
    Sides {
        leading,
        trailing,
        left,
        right: (width - right).max(left),
    }
}

extern "C" fn lay_out(this: Id, _: Sel) {
    configurations::settle(this);
    let size = frame_of(this).size;
    take_margins(this, size.width);
    let sides = sides(this, size.width);
    let turned = reads_leftwards(this);
    let put = |view: Id, mut place: Rect| {
        if turned {
            place.origin.x = size.width - place.origin.x - place.size.width;
        }
        set_frame(view, place);
    };
    keep_shown(this, &sides);
    let indentation = indentation(this);
    let [before, _] = margins(this);
    let indents = get_flag(this, "indentsAccessories", true);
    let mut start = before + if indents { indentation } else { 0.0 };
    for made in &sides.leading {
        put(made.view, middle(made, start, size.height));
        start += made.room + BETWEEN_LEADING;
    }
    let mut start = sides.right;
    for made in &sides.trailing {
        start += made.line_room;
        put(made.view, middle(made, start, size.height));
        start += made.room + BETWEEN;
    }
    let content = runtime::send(this, "contentView", &[]);
    put(
        content,
        Rect::new(sides.left, 0.0, sides.right - sides.left, size.height),
    );
    for key in ["backgroundView", "selectedBackgroundView"] {
        let view = get_id(this, key);
        if view != 0 {
            set_frame(view, Rect::new(0.0, 0.0, size.width, size.height));
        }
    }
    tell_separators(this, content);
}

/// The lines above and below follow the text when it begins somewhere else than last time.
fn tell_separators(this: Id, content: Id) {
    property_set(this, LAYING, 1);
    runtime::send(content, "layoutIfNeeded", &[]);
    tell_text_start(this);
    property_set(this, LAYING, 0);
}

/// The contents `content` were laid out by themselves, as new ones are when the row keeps its size.
pub(in crate::apple::screens::controls) fn contents_laid(content: Id) {
    let cell = runtime::send(content, "superview", &[]);
    let is_row = cell != 0 && runtime::is_kind_of(cell, runtime::class_named(CLASS));
    if is_row && !get_flag(cell, LAYING, false) {
        property_set(cell, LAYING, 1);
        tell_text_start(cell);
        property_set(cell, LAYING, 0);
    }
}

fn tell_text_start(this: Id) {
    const START: &str = "lastTextStart";
    let start = text_start(this).unwrap_or(-1.0).to_bits();
    if property_get(this, START) != Some(start) {
        // As long as the list does not know the row or has no line for it, it is told again next time.
        if views::place_of(this).is_some_and(|(view, path)| text_moved(view, this, path)) {
            property_set(this, START, start);
        }
    }
}

/// Where a view lies in its room: in the middle, even if it is wider than the room.
fn middle(made: &Made, start: f64, height: f64) -> Rect {
    /// Keeps a value that is whole but for a rounding error whole.
    const NEARLY: f64 = 1e-6;
    let scale = screen_points().2.max(1.0);
    let left = start + (made.room - made.size.width) / 2.0;
    if made.is_high {
        return Rect::new(left, 0.0, made.size.width, height);
    }
    let top = if made.rounds_up {
        ((height - made.size.height) / 2.0 * scale + 0.5 + NEARLY).floor()
    } else {
        let center = (height / 2.0 * scale + NEARLY).floor();
        (center - made.size.height / 2.0 * scale + NEARLY).floor()
    };
    let top = top / scale;
    Rect::new(left, top, made.size.width, made.size.height)
}

/// Takes away the views nothing stands for any more, and puts in the new ones.
fn keep_shown(this: Id, sides: &Sides) {
    // Those before the contents are put in from the inner one to the outer one.
    let new: Vec<Id> = sides
        .leading
        .iter()
        .rev()
        .chain(&sides.trailing)
        .map(|made| made.view)
        .collect();
    let old = match get_id(this, SHOWN) {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    for &view in old.iter().filter(|view| !new.contains(view)) {
        if runtime::send(view, "superview", &[]) == this {
            runtime::send(view, "removeFromSuperview", &[]);
        }
    }
    for &view in &new {
        if runtime::send(view, "superview", &[]) != this {
            runtime::send(this, "addSubview:", &[view]);
        }
    }
    property_set_object(this, SHOWN, collections::array_autoreleased(&new));
}

// ----- Sizes -----

/// The height the contents need in the room the accessories leave.
extern "C" fn fitting(this: Id, _: Sel, wanted: Size, across: f32, down: f32) -> Size {
    const REQUIRED: f32 = 1000.0;
    configurations::update_if_needed(this);
    take_margins(this, wanted.width);
    let sides = sides(this, wanted.width);
    let content = runtime::send(this, "contentView", &[]);
    let message = "systemLayoutSizeFittingSize:withHorizontalFittingPriority:verticalFittingPriority:";
    let selector = runtime::sel(message);
    let taken = wanted.width - (sides.right - sides.left);
    let inner = Size {
        width: sides.right - sides.left,
        height: wanted.height,
    };
    let mut size = inner;
    if let Some(function) = runtime::imp_for(content, selector) {
        let fit: extern "C" fn(Id, Sel, Size, f32, f32) -> Size = unsafe { std::mem::transmute(function) };
        size = fit(content, selector, inner, across, down);
    }
    let highest = sides.leading.iter().chain(&sides.trailing);
    let highest = highest.map(|made| made.size.height).fold(0.0, f64::max);
    Size {
        width: if across >= REQUIRED {
            wanted.width
        } else {
            size.width + taken
        },
        height: if down >= REQUIRED {
            wanted.height
        } else {
            size.height.max(highest).max(usual_row_height())
        },
    }
}

// ----- Where the text and the separator begin -----

/// How far from the cell's side its text begins, if it has any.
pub(in crate::apple::screens::controls) fn text_start(cell: Id) -> Option<f64> {
    if !runtime::is_kind_of(cell, runtime::class_named(CLASS)) {
        return None;
    }
    let content = get_id(cell, "contentView");
    if content == 0 || !runtime::responds(content, "textLayoutGuide") {
        return None;
    }
    if !get_flag(cell, LAYING, false) {
        runtime::send(cell, "layoutIfNeeded", &[]);
    }
    let label = get_id(content, "firstLabel");
    (label != 0).then(|| {
        if reads_leftwards(cell) {
            let end = frame_of(label);
            let whole = frame_of(cell).size.width;
            whole - frame_of(content).origin.x - end.origin.x - end.size.width
        } else {
            frame_of(content).origin.x + frame_of(label).origin.x
        }
    })
}

/// A guide the separator below the row follows: from the text to the end, until the program ties it to something.
extern "C" fn separator_guide(this: Id, _: Sel) -> Id {
    const KEY: &str = "separatorLayoutGuide";
    if get_id(this, KEY) == 0 {
        let made = runtime::send(runtime::class_named("UILayoutGuide"), "new", &[]);
        runtime::send(this, "addLayoutGuide:", &[made]);
        property_set_object(this, KEY, made);
        counted::release(made);
        let content = runtime::send(this, "contentView", &[]);
        let text = if runtime::responds(content, "textLayoutGuide") {
            runtime::send(content, "textLayoutGuide", &[])
        } else {
            0
        };
        let from = if text == 0 { this } else { text };
        for (anchor, other) in [
            ("leadingAnchor", from),
            ("trailingAnchor", this),
            ("bottomAnchor", this),
        ] {
            let [one, two] = [made, other].map(|item| runtime::send(item, anchor, &[]));
            let rule = runtime::send(one, "constraintEqualToAnchor:", &[two]);
            // Weaker than what a program says about it.
            send_struct(rule, "setPriority:", 250.0f32);
            runtime::send(rule, "setActive:", &[1]);
        }
        let thickness = 1.0 / screen_points().2.max(1.0);
        let height_anchor = runtime::send(made, "heightAnchor", &[]);
        let selector = runtime::sel("constraintEqualToConstant:");
        if let Some(function) = runtime::imp_for(height_anchor, selector) {
            let make_rule: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(function) };
            let rule = make_rule(height_anchor, selector, thickness);
            send_struct(rule, "setPriority:", 250.0f32);
            runtime::send(rule, "setActive:", &[1]);
        }
    }
    get_id(this, KEY)
}
