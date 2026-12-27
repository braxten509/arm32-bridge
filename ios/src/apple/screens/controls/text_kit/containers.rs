//! `NSTextContainer`: the room text goes in, and the shapes it flows around.
//!
//! Used by `super::settled` and the text view. Uses `graphics::drawing` for paths.
//!
//! Main parts, in order: `register`, making and settings, `size`, `Flow` with the free parts of lines, and the
//! container's own answer for a line.

use super::settled;
use crate::apple::core_data::collections;
use crate::apple::graphics::drawing::{path_points, Style};
use crate::apple::graphics::geometry::{Point, Rect, Size};
use crate::apple::shared::asking::ask;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const PROPOSED: &str = "lineFragmentRectForProposedRect:atIndex:writingDirection:remainingRect:";
/// A manager's look for text without a font, as `Style` in a box; set by a text view.
pub(super) const USUAL_FONT: &str = "usualFont";

pub(super) fn register() {
    methods(
        runtime::class_named("NSTextContainer"),
        &[
            ("init", init as usize),
            ("initWithSize:", init_with_size as usize),
            ("initWithContainerSize:", init_with_size as usize),
            ("size", get_size as usize),
            ("setSize:", set_size as usize),
            ("setLineFragmentPadding:", set_padding as usize),
            ("setLineBreakMode:", set_line_break as usize),
            ("setMaximumNumberOfLines:", set_lines as usize),
            ("setExclusionPaths:", set_exclusions as usize),
            ("isSimpleRectangularTextContainer", is_simple as usize),
            ("replaceLayoutManager:", replace_manager as usize),
            ("containsPoint:", contains as usize),
            (PROPOSED, line_rect as usize),
        ],
    );
}

// ----- Making and settings -----

extern "C" fn init(this: Id, _: Sel) -> Id {
    init_with_size(
        this,
        0,
        Size {
            width: 0.0,
            height: 0.0,
        },
    )
}

extern "C" fn init_with_size(this: Id, _: Sel, size: Size) -> Id {
    keep_size(this, size);
    property_set(this, "widthTracksTextView", 0);
    this
}

fn keep_size(this: Id, size: Size) {
    property_set(this, "size", size.width.to_bits());
    property_set(this, "height", size.height.to_bits());
}

extern "C" fn get_size(this: Id, _: Sel) -> Size {
    let side = |key: &'static str| property_get(this, key).map_or(0.0, f64::from_bits);
    Size {
        width: side("size"),
        height: side("height"),
    }
}

pub(super) fn size(container: Id) -> (f64, f64) {
    let size: Size = ask(container, "size");
    (size.width, size.height)
}

/// The font of text that names none, in this manager's containers.
pub(super) fn usual_look(manager: Id) -> Style {
    match property_get(manager, USUAL_FONT) {
        Some(font) if font != 0 => Style::of_font(font as Id),
        _ => Style::default(),
    }
}

/// Tells the container's manager that its lines have to be laid out again.
fn changed(this: Id) {
    let manager = runtime::send(this, "layoutManager", &[]);
    if manager != 0 {
        runtime::send(manager, "textContainerChangedGeometry:", &[this]);
    }
}

extern "C" fn set_size(this: Id, selector: Sel, size: Size) {
    let old = get_size(this, selector);
    if (old.width, old.height) != (size.width, size.height) {
        keep_size(this, size);
        changed(this);
    }
}

extern "C" fn set_padding(this: Id, _: Sel, padding: f64) {
    property_set(this, "lineFragmentPadding", padding.to_bits());
    changed(this);
}

extern "C" fn set_line_break(this: Id, _: Sel, mode: usize) {
    property_set(this, "lineBreakMode", mode as u64);
    changed(this);
}

extern "C" fn set_lines(this: Id, _: Sel, lines: usize) {
    property_set(this, "maximumNumberOfLines", lines as u64);
    changed(this);
}

extern "C" fn set_exclusions(this: Id, _: Sel, paths: Id) {
    let copy = if paths == 0 {
        0
    } else {
        collections::array_from(&collections::array_items(paths))
    };
    property_set_object(this, "exclusionPaths", copy);
    changed(this);
}

extern "C" fn is_simple(this: Id, _: Sel) -> bool {
    collections::array_items(runtime::send(this, "exclusionPaths", &[])).is_empty()
}

/// Puts another manager in place of the container's, with the same text and containers.
extern "C" fn replace_manager(this: Id, _: Sel, manager: Id) {
    let old = runtime::send(this, "layoutManager", &[]);
    if old == manager || old == 0 || manager == 0 {
        return;
    }
    let store = runtime::send(old, "textStorage", &[]);
    let containers = collections::array_items(runtime::send(old, "textContainers", &[]));
    for &container in &containers {
        runtime::send(manager, "addTextContainer:", &[container]);
    }
    for _ in &containers {
        runtime::send(old, "removeTextContainerAtIndex:", &[0]);
    }
    for &container in &containers {
        runtime::send(container, "setLayoutManager:", &[manager]);
    }
    if store != 0 {
        runtime::send(store, "addLayoutManager:", &[manager]);
        runtime::send(store, "removeLayoutManager:", &[old]);
    }
    settled::forget(manager);
}

extern "C" fn contains(this: Id, _: Sel, point: Point) -> bool {
    let (width, height) = size(this);
    let inside = point.x >= 0.0 && point.y >= 0.0 && point.x < width && point.y < height;
    let flow = Flow::of(this, width);
    let parts = flow.free_parts(point.y, f64::MIN_POSITIVE, 0);
    inside && parts.iter().any(|(left, right)| (*left..*right).contains(&point.x))
}

// ----- Free parts of lines -----

/// What text has to flow around in a container.
pub(super) struct Flow {
    container: Id,
    width: f64,
    /// Outlines, each as the points of its corners in order.
    holes: Vec<Vec<Point>>,
    /// Whether the program's own container class tells where lines go.
    own: bool,
}

impl Flow {
    pub(super) fn of(container: Id, width: f64) -> Flow {
        let paths = collections::array_items(runtime::send(container, "exclusionPaths", &[]));
        let outline = |path: Id| path_points(runtime::send(path, "CGPath", &[]));
        let imp = runtime::imp_for(container, runtime::sel(PROPOSED));
        Flow {
            container,
            width,
            holes: paths.into_iter().flat_map(outline).collect(),
            own: imp.is_some_and(|imp| imp != line_rect as usize),
        }
    }

    /// Whether lines go from edge to edge.
    pub(super) fn is_plain(&self) -> bool {
        self.holes.is_empty() && !self.own
    }

    /// The free parts of a line, from left to right, in the container's own places.
    pub(super) fn free_parts(&self, top: f64, height: f64, unit: usize) -> Vec<(f64, f64)> {
        if self.own {
            return self.asked_parts(top, height, unit);
        }
        let mut taken: Vec<(f64, f64)> = self
            .holes
            .iter()
            .filter_map(|hole| across(hole, top, top + height))
            .collect();
        taken.sort_by(|one, other| one.0.total_cmp(&other.0));
        let mut parts = Vec::new();
        let mut left = 0.0;
        for (from, to) in taken {
            if from > left {
                parts.push((left, from.min(self.width)));
            }
            left = to.max(left);
        }
        if left < self.width {
            parts.push((left, self.width));
        }
        parts
    }

    fn asked_parts(&self, top: f64, height: f64, unit: usize) -> Vec<(f64, f64)> {
        type LineRect = extern "C" fn(Id, Sel, Rect, usize, isize, *mut Rect) -> Rect;
        /// More parts than any line has.
        const MOST: usize = 64;
        let selector = runtime::sel(PROPOSED);
        let Some(imp) = runtime::imp_for(self.container, selector) else {
            return Vec::new();
        };
        let method: LineRect = unsafe { std::mem::transmute(imp) };
        let mut parts = Vec::new();
        let mut proposed = Rect::new(0.0, top, self.width, height);
        while parts.len() < MOST && proposed.size.width > 0.0 {
            let mut rest = Rect::default();
            let part = method(self.container, selector, proposed, unit, 0, &mut rest);
            if part.size.width > 0.0 {
                parts.push((part.origin.x, part.origin.x + part.size.width));
            }
            proposed = rest;
        }
        parts
    }
}

/// The left and right edge of an outline between two heights, if it reaches there.
fn across(outline: &[Point], top: f64, bottom: f64) -> Option<(f64, f64)> {
    let mut edges: Option<(f64, f64)> = None;
    let next = outline.iter().skip(1).chain(outline.first());
    for (&one, &other) in outline.iter().zip(next) {
        let (high, low) = if one.y <= other.y { (one, other) } else { (other, one) };
        if low.y <= top || high.y >= bottom {
            continue;
        }
        let at = |height: f64| match low.y - high.y {
            0.0 => high.x,
            tall => high.x + (low.x - high.x) * ((height - high.y) / tall).clamp(0.0, 1.0),
        };
        for x in [at(top.max(high.y)), at(bottom.min(low.y))] {
            let (least, most) = edges.unwrap_or((x, x));
            edges = Some((least.min(x), most.max(x)));
        }
    }
    edges
}

/// The first free part of a proposed line, and what is left of it for the next one.
extern "C" fn line_rect(this: Id, _: Sel, proposed: Rect, unit: usize, _direction: isize, rest: *mut Rect) -> Rect {
    let (width, height) = size(this);
    let flow = Flow {
        own: false,
        ..Flow::of(this, width)
    };
    let right = (proposed.origin.x + proposed.size.width).min(width);
    let clipped = |(from, to): (f64, f64)| (from.max(proposed.origin.x), to.min(right));
    let bottom = proposed.origin.y + proposed.size.height;
    let parts = flow.free_parts(proposed.origin.y, proposed.size.height, unit);
    let mut parts = parts.into_iter().map(clipped).filter(|(from, to)| to > from);
    let first = parts.next().filter(|_| height <= 0.0 || bottom <= height);
    let made = |(from, to): (f64, f64)| Rect::new(from, proposed.origin.y, to - from, proposed.size.height);
    if !rest.is_null() {
        let next = first
            .and_then(|_| parts.next())
            .map_or(Rect::default(), |(from, _)| made((from, right)));
        unsafe { *rest = next };
    }
    first.map_or(Rect::default(), made)
}
