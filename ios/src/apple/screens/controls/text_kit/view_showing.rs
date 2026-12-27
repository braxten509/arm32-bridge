//! What a text view shows: its text in tiles, the caret, the selection, and how big all of it is.
//!
//! Used by `super::view`. Uses `super::{manager_drawing, view_places}`, `screens::controls::{helpers, scroll}` and
//! `graphics::geometry`.
//!
//! Main parts, in order: `register`, sizes, `lay` with the tiles, a tile's drawing, caret and selection, and scrolling.
//!
//! Only tiles near the seen part exist, so a long text costs no more than a short one.

use std::ops::Range as Units;

use super::manager_answers::used;
use super::manager_drawing::draw;
use super::view::parts;
use super::view_places::Shown;
use crate::apple::core_data::collections;
use crate::apple::core_data::string::Range;
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::screens::controls::auto_layout::own_size_changed;
use crate::apple::screens::controls::find;
use crate::apple::screens::controls::helpers::{
    get_flag, get_float, get_id, new_view_named, set_float, set_frame, view_class, Insets,
};
use crate::apple::screens::controls::{scroll, tint_of};
use crate::apple::screens::typing;
use crate::apple::screens::views::{screen_points, view_state};
use crate::apple::shared::asking::ask;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const TILE_CLASS: &str = "_UITextTileView";
const TILE_HEIGHT: f64 = 256.0;
/// Letters may reach this far out of their line into another tile.
const OVERHANG: f64 = 24.0;
/// How many tiles beyond the seen ones are kept ready on each side.
const SPARE_TILES: isize = 1;
const DIRTY: &str = "textIsOutdated";
const HOLDER: &str = "textHolder";
const MARKS: &str = "selectionHolder";
const COMPOSED: &str = "markedUnderlineHolder";
const CARET: &str = "caretView";
const MARK_ALPHA: f64 = 0.2;

pub(super) fn register(class: Class) {
    methods(
        class,
        &[
            ("_textLayoutChanged", layout_changed as usize),
            ("layoutSubviews", lay as usize),
            ("contentSize", content_size as usize),
            ("sizeThatFits:", size_that_fits as usize),
            ("intrinsicContentSize", own_size as usize),
            ("setScrollEnabled:", set_scroll_enabled as usize),
            ("setTextContainerInset:", set_container_inset as usize),
            ("scrollRangeToVisible:", scroll_range as usize),
        ],
    );
    let tile = view_class(TILE_CLASS, "UIView");
    methods(tile, &[("drawRect:", draw_tile as usize)]);
}

/// Everything is measured and drawn again at the next layout.
pub(super) fn again(view: Id) {
    property_set(view, DIRTY, 1);
    runtime::send(view, "setNeedsLayout", &[]);
}

extern "C" fn layout_changed(this: Id, _: Sel) {
    again(this);
}

// ----- Sizes -----

fn insets(view: Id) -> Insets {
    ask(view, "textContainerInset")
}

extern "C" fn set_container_inset(this: Id, _: Sel, insets: Insets) {
    let kept = Box::into_raw(Box::new(insets));
    if let Some(old) = property_get(this, "textContainerInset").filter(|&old| old != 0) {
        drop(unsafe { Box::from_raw(old as *mut Insets) });
    }
    property_set(this, "textContainerInset", kept as u64);
    again(this);
    own_size_changed(this);
}

/// Gives the container the view's width, where it goes by that.
pub(super) fn follow_width(view: Id) {
    let container = parts(view).container;
    if property_get(container, "widthTracksTextView") == Some(1) {
        let (bounds, insets) = (view_state(view).frame.size, insets(view));
        let width = (bounds.width - insets.left - insets.right).max(0.0);
        let size: Size = ask(container, "size");
        if size.width != width {
            set_size(
                container,
                Size {
                    width,
                    height: size.height,
                },
            );
        }
    }
}

/// Gives the container the view's width, and the view the size of its text.
fn measure(view: Id) {
    follow_width(view);
    let (bounds, insets) = (view_state(view).frame.size, insets(view));
    let laid = Shown::of(view).filled().map_or(0.0, |filled| filled.laid.height());
    let size = match get_flag(view, "scrollEnabled", true) {
        true => Size {
            width: bounds.width,
            height: whole(laid + insets.top + insets.bottom),
        },
        false => bounds,
    };
    let kept = (
        get_float(view, "contentSize.w", 0.0),
        get_float(view, "contentSize.h", 0.0),
    );
    if kept != (size.width, size.height) {
        scroll::scroll_resize_content(view, runtime::sel("setContentSize:"), size);
    }
}

fn set_size(container: Id, size: Size) {
    let selector = runtime::sel("setSize:");
    if let Some(imp) = runtime::imp_for(container, selector) {
        let method: extern "C" fn(Id, Sel, Size) = unsafe { std::mem::transmute(imp) };
        method(container, selector, size);
    }
}

/// Up to whole points; sums of heights may be a hair more than they should be.
fn whole(side: f64) -> f64 {
    (side - 1e-6).ceil()
}

extern "C" fn content_size(this: Id, _: Sel) -> Size {
    measure(this);
    Size {
        width: get_float(this, "contentSize.w", 0.0),
        height: get_float(this, "contentSize.h", 0.0),
    }
}

/// The size of the text in a room, which the view's own container is not changed for.
extern "C" fn size_that_fits(this: Id, _: Sel, room: Size) -> Size {
    let parts = parts(this);
    let insets = insets(this);
    let old: Size = ask(parts.container, "size");
    let was_dirty = property_get(this, DIRTY).unwrap_or(1);
    let width = match room.width {
        width if width > insets.left + insets.right => width - insets.left - insets.right,
        _ => 0.0,
    };
    set_size(parts.container, Size { width, height: 0.0 });
    let used = Shown::of(this).filled().map(used).unwrap_or_default();
    set_size(parts.container, old);
    property_set(this, DIRTY, was_dirty);
    let scale = screen_points().2.max(1.0);
    let up = |side: f64| ((side * scale - 1e-6).ceil()) / scale;
    Size {
        width: up(used.size.width + insets.left + insets.right),
        height: up(used.size.height + insets.top + insets.bottom),
    }
}

/// A text view that scrolls takes any size; one that does not asks for all of its text on long lines.
extern "C" fn own_size(this: Id, selector: Sel) -> Size {
    /// `UIViewNoIntrinsicMetric`
    const NO_SIZE: f64 = -1.0;
    if get_flag(this, "scrollEnabled", true) {
        return Size {
            width: NO_SIZE,
            height: NO_SIZE,
        };
    }
    let room = Size {
        width: f64::MAX,
        height: 0.0,
    };
    let size = size_that_fits(this, selector, room);
    Size {
        width: size.width,
        height: whole(size.height),
    }
}

extern "C" fn set_scroll_enabled(this: Id, _: Sel, scrolls: bool) {
    property_set(this, "scrollEnabled", u64::from(scrolls));
    again(this);
    own_size_changed(this);
}

// ----- Tiles -----

/// A view of the text view's own, made when first needed; the topmost of them comes last.
fn part(view: Id, key: &'static str, class: &str, at_back: bool) -> Id {
    let known = get_id(view, key);
    if known != 0 {
        return known;
    }
    let made = new_view_named(class, Rect::default());
    runtime::send(made, "setUserInteractionEnabled:", &[0]);
    property_set_object(view, key, made);
    if at_back {
        runtime::send(view, "insertSubview:atIndex:", &[made, 0]);
    } else {
        runtime::send(view, "addSubview:", &[made]);
    }
    counted::release(made);
    made
}

extern "C" fn lay(this: Id, _: Sel) {
    super::text_kit_two_fragments::sync_attachment_views(this);
    measure(this);
    let dirty = property_get(this, DIRTY).unwrap_or(1) != 0;
    property_set(this, DIRTY, 0);
    let (insets, shown) = (insets(this), Shown::of(this));
    let (height, width) = match shown.filled() {
        Some(filled) => (filled.laid.height(), filled.width),
        None => (0.0, 0.0),
    };
    let width = if width.is_finite() {
        width.min(view_state(this).frame.size.width)
    } else {
        0.0
    };
    let holder = part(this, HOLDER, "UIView", true);
    set_frame(holder, Rect::new(insets.left, insets.top, width, height));
    let state = view_state(this);
    let top = state.bounds_origin.y - insets.top;
    let first = (top / TILE_HEIGHT).floor() as isize - SPARE_TILES;
    let last = ((top + state.frame.size.height) / TILE_HEIGHT).floor() as isize + SPARE_TILES;
    let count = (height / TILE_HEIGHT).ceil() as isize;
    let wanted = first.max(0)..(last + 1).min(count);
    let mut there = Vec::new();
    for tile in collections::array_items(runtime::send(holder, "subviews", &[])) {
        let at = runtime::send(tile, "tag", &[]) as isize;
        if !wanted.contains(&at) {
            runtime::send(tile, "removeFromSuperview", &[]);
            continue;
        }
        there.push(at);
        set_frame(tile, tile_frame(at, width));
        if dirty {
            runtime::send(tile, "setNeedsDisplay", &[]);
        }
    }
    for at in wanted.filter(|at| !there.contains(at)) {
        let tile = new_view_named(TILE_CLASS, tile_frame(at, width));
        runtime::send(tile, "setTag:", &[at as usize]);
        runtime::send(tile, "setOpaque:", &[0]);
        property_set(tile, "textView", this as u64);
        runtime::send(holder, "addSubview:", &[tile]);
        counted::release(tile);
    }
    show_selection(this, &shown, dirty);
    show_marked_underline(this, &shown, dirty);
    if dirty {
        find::redraw(this);
    }
}

fn tile_frame(at: isize, width: f64) -> Rect {
    Rect::new(0.0, at as f64 * TILE_HEIGHT, width, TILE_HEIGHT)
}

extern "C" fn draw_tile(this: Id, _: Sel, _rect: Rect) {
    let view = property_get(this, "textView").unwrap_or(0) as Id;
    let holder = view_state(this).superview;
    if view == 0 || holder == 0 || get_id(view, HOLDER) != holder {
        return;
    }
    let top = view_state(this).frame.origin.y;
    let (from, to) = (top - OVERHANG, top + TILE_HEIGHT + OVERHANG);
    let shown = Shown::of(view);
    let Some(filled) = shown.filled() else {
        return;
    };
    let lines = filled.text_lines().iter();
    let seen = lines.filter(|line| line.row.0 < to && line.row.0 + line.row.1 > from);
    let units: Option<Units<usize>> = seen
        .map(|line| line.units.clone())
        .reduce(|one, other| one.start.min(other.start)..one.end.max(other.end));
    if let Some(units) = units {
        draw(parts(view).manager, units, Point { x: 0.0, y: -top });
    }
}

// ----- Caret and selection -----

fn tint(view: Id, alpha: f64) -> Id {
    let color = tint_of(view);
    let selector = runtime::sel("colorWithAlphaComponent:");
    match runtime::imp_for(color, selector) {
        Some(imp) => {
            let method: extern "C" fn(Id, Sel, f64) -> Id = unsafe { std::mem::transmute(imp) };
            method(color, selector, alpha)
        }
        None => color,
    }
}

fn show_selection(view: Id, shown: &Shown, dirty: bool) {
    let editing = typing::is_edited(view);
    let count = shown.settled.count();
    let selected = typing::selection(view, &shown.settled.rich.units);
    let selected = selected.start.min(count)..selected.end.min(count);
    let caret = get_id(view, CARET);
    if editing && selected.is_empty() {
        let caret = part(view, CARET, "UIView", false);
        set_frame(caret, shown.caret(selected.start));
        runtime::send(caret, "setBackgroundColor:", &[tint(view, 1.0)]);
        runtime::send(caret, "setHidden:", &[0]);
    } else if caret != 0 {
        runtime::send(caret, "setHidden:", &[1]);
    }
    let marks = get_id(view, MARKS);
    // A view that is only read shows what the player marked in it, too.
    let marked = if editing || get_flag(view, "marksText", false) {
        selected
    } else {
        0..0
    };
    let kept = (get_float(view, "marks.from", 0.0), get_float(view, "marks.to", 0.0));
    let wanted = (marked.start as f64, marked.end as f64);
    if (marks == 0 && marked.is_empty()) || (kept == wanted && !dirty && marks != 0) {
        return;
    }
    set_float(view, "marks.from", wanted.0);
    set_float(view, "marks.to", wanted.1);
    let marks = part(view, MARKS, "UIView", true);
    for old in collections::array_items(runtime::send(marks, "subviews", &[])) {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    for made in shown.selection(marked) {
        let mark = new_view_named("UIView", made);
        runtime::send(mark, "setBackgroundColor:", &[tint(view, MARK_ALPHA)]);
        runtime::send(marks, "addSubview:", &[mark]);
        counted::release(mark);
    }
}

/// Draws composition underlining separately so unmarking never strips the text's own underlines.
fn show_marked_underline(view: Id, shown: &Shown, dirty: bool) {
    let count = shown.settled.count();
    let composed = crate::apple::screens::controls::text_protocol::marked_range_units(view)
        .map(|range| range.start.min(count)..range.end.min(count))
        .filter(|range| !range.is_empty());
    let holder = get_id(view, COMPOSED);
    let wanted = composed
        .as_ref()
        .map_or((0.0, 0.0), |range| (range.start as f64, range.end as f64));
    let kept = (
        get_float(view, "composed.from", 0.0),
        get_float(view, "composed.to", 0.0),
    );
    if (holder == 0 && composed.is_none()) || (kept == wanted && !dirty && holder != 0) {
        return;
    }
    set_float(view, "composed.from", wanted.0);
    set_float(view, "composed.to", wanted.1);
    let holder = part(view, COMPOSED, "UIView", false);
    for old in collections::array_items(runtime::send(holder, "subviews", &[])) {
        runtime::send(old, "removeFromSuperview", &[]);
    }
    let Some(range) = composed else {
        return;
    };
    let line_color = tint(view, 0.7);
    for piece in shown.selection(range) {
        let underline = Rect::new(
            piece.origin.x,
            piece.origin.y + piece.size.height - 1.5,
            piece.size.width,
            1.5,
        );
        let bar = new_view_named("UIView", underline);
        runtime::send(bar, "setBackgroundColor:", &[line_color]);
        runtime::send(holder, "addSubview:", &[bar]);
        counted::release(bar);
    }
}

// ----- Scrolling -----

extern "C" fn scroll_range(this: Id, _: Sel, range: Range) {
    show_range(this, range.location..range.location.saturating_add(range.length));
}

/// Scrolls just far enough to show these letters.
pub(super) fn show_range(view: Id, units: Units<usize>) {
    measure(view);
    let shown = Shown::of(view);
    let count = shown.settled.count();
    let units = units.start.min(count)..units.end.min(count);
    let place = match units.is_empty() {
        true => Some(shown.caret(units.start)),
        false => {
            let filled = shown.filled();
            let lines = filled.iter().flat_map(|filled| filled.text_lines());
            let rows = lines.filter(|line| line.units.start < units.end && line.units.end > units.start);
            let rows = rows.map(|line| (line.top, line.top + line.height));
            let rows = rows.reduce(|one, other| (one.0.min(other.0), one.1.max(other.1)));
            rows.map(|(top, bottom)| Rect::new(0.0, shown.corner.y + top, 1.0, bottom - top))
        }
    };
    let selector = runtime::sel("scrollRectToVisible:animated:");
    if let (Some(place), Some(imp)) = (place, runtime::imp_for(view, selector)) {
        let method: extern "C" fn(Id, Sel, Rect, u8) = unsafe { std::mem::transmute(imp) };
        method(
            view,
            selector,
            Rect::new(0.0, place.origin.y, 1.0, place.size.height),
            0,
        );
    }
}
