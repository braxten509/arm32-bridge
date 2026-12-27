//! What a layout manager has laid out: the lines in each of its containers, kept until something changes.
//!
//! Used by the other files of this folder. Uses `graphics::drawing` and `core_data::collections`.
//!
//! Main parts, in order: `Filled` and `Settled`, `settled` and `forget`, laying out, and what the delegate changes.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use super::containers;
use super::manager::VIEW;
use super::view_found::with_found;
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::drawing::{lay_out, Heights, Laid, Line, Rich, Room, Style};
use crate::apple::graphics::geometry::Rect;
use crate::apple::shared::asking::ask;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Wider or higher than this is as good as endless.
const ENDLESS: f64 = 1e7;
/// From this `NSLineBreakMode` on a line is cut with "…".
const FIRST_CUTTING: isize = 3;

/// The lines in one container; they are measured from inside its padding.
#[derive(Clone)]
pub(super) struct Filled {
    pub(super) container: Id,
    pub(super) laid: Laid,
    pub(super) padding: f64,
    pub(super) width: f64,
    pub(super) units: Range<usize>,
}

/// A text laid out in all containers.
#[derive(Clone)]
pub(super) struct Settled {
    pub(super) rich: Arc<Rich>,
    pub(super) filled: Vec<Filled>,
}

static KEPT: Mutex<Option<HashMap<Id, Arc<Settled>>>> = Mutex::new(None);

impl Filled {
    /// The lines that show text, without the empty one after a last line end.
    pub(super) fn text_lines(&self) -> &[Line] {
        let lines = &self.laid.lines;
        &lines[..lines.len() - usize::from(self.laid.ends_empty)]
    }

    /// The room a line was given, with the space around its paragraph.
    pub(super) fn line_rect(&self, line: &Line) -> Rect {
        let (left, right) = self.span(line);
        Rect::new(left, line.row.0, right - left, line.row.1)
    }

    /// The left and right edge of a line's room in the container.
    pub(super) fn span(&self, line: &Line) -> (f64, f64) {
        let (left, right) = line.span;
        let right = if right.is_finite() {
            right + 2.0 * self.padding
        } else {
            self.width
        };
        (left, right)
    }

    /// What of its room a line uses, padding included.
    pub(super) fn used_rect(&self, line: &Line) -> Rect {
        let width = line.width + 2.0 * self.padding;
        Rect::new(line.left, line.top, width, line.height)
    }
}

impl Settled {
    pub(super) fn count(&self) -> usize {
        self.rich.units.len()
    }

    /// The first letter without a place, or the text's length.
    pub(super) fn first_left_out(&self) -> usize {
        self.filled.last().map_or(0, |filled| filled.units.end)
    }

    pub(super) fn of(&self, container: Id) -> Option<&Filled> {
        self.filled.iter().find(|filled| filled.container == container)
    }

    /// The container and line that show a letter.
    pub(super) fn line_of(&self, unit: usize) -> Option<(&Filled, &Line)> {
        let filled = self.filled.iter().find(|filled| filled.units.contains(&unit))?;
        let line = filled.text_lines().iter().find(|line| line.units.contains(&unit))?;
        Some((filled, line))
    }

    /// The empty line after a last line end, and its container.
    pub(super) fn extra(&self) -> Option<(&Filled, &Line)> {
        let filled = self.filled.iter().find(|filled| filled.laid.ends_empty)?;
        Some((filled, filled.laid.lines.last()?))
    }
}

/// The lines of a manager's text, laid out now if they are not known.
pub(super) fn settled(manager: Id) -> Arc<Settled> {
    if let Some(known) = kept(manager) {
        return known;
    }
    let made = Arc::new(lay(manager));
    keep(manager, made.clone());
    tell_done(manager, &made);
    made
}

pub(super) fn kept(manager: Id) -> Option<Arc<Settled>> {
    let kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    kept.as_ref()?.get(&manager).cloned()
}

pub(super) fn keep(manager: Id, settled: Arc<Settled>) {
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    kept.get_or_insert_with(HashMap::new).insert(manager, settled);
}

/// Forgets a manager's lines; whether there were any.
pub(super) fn forget(manager: Id) -> bool {
    let mut kept = KEPT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    kept.as_mut().is_some_and(|kept| kept.remove(&manager).is_some())
}

fn lay(manager: Id) -> Settled {
    let store = runtime::send(manager, "textStorage", &[]);
    let rich = match store {
        0 => Rich::of_units(Vec::new(), Style::default()),
        store => with_links(manager, Rich::of_attributed(store, containers::usual_look(manager))),
    };
    let mut settled = Settled {
        rich: Arc::new(rich),
        filled: Vec::new(),
    };
    let gaps = property_get(manager, "usesFontLeading").is_none_or(|uses| uses != 0);
    for container in collections::array_items(runtime::send(manager, "textContainers", &[])) {
        let from = settled.first_left_out();
        let done = !settled.filled.is_empty() && from >= settled.count();
        let filled = fill(manager, container, &settled.rich, from, gaps, done);
        settled.filled.push(filled);
    }
    settled
}

/// Links look as the text view that shows them wants.
fn with_links(manager: Id, rich: Rich) -> Rich {
    let view = property_get(manager, VIEW).unwrap_or(0) as Id;
    let rich = if view == 0 { rich } else { with_found(view, rich) };
    if view == 0 || !rich.runs.iter().any(|(_, style)| style.link) {
        return rich;
    }
    let look = runtime::send(view, "linkTextAttributes", &[]);
    rich.changed(|style| {
        if style.link {
            let wanted = Style::of_attributes(look, style);
            (style.color, style.background) = (wanted.color, wanted.background);
            (style.underline, style.strike) = (wanted.underline, wanted.strike);
        }
    })
}

/// Lays the text from letter `from` on out in one container; nothing if the text is `done`.
fn fill(manager: Id, container: Id, rich: &Rich, from: usize, gaps: bool, done: bool) -> Filled {
    let (width, height) = containers::size(container);
    let padding: f64 = ask(container, "lineFragmentPadding");
    let mode = runtime::send(container, "lineBreakMode", &[]) as isize;
    let open = |side: f64| {
        if side > 0.0 && side < ENDLESS {
            side
        } else {
            f64::INFINITY
        }
    };
    let flow = containers::Flow::of(container, width);
    let free = |top: f64, height: f64, unit: usize| {
        let parts = flow.free_parts(top, height, unit);
        parts
            .into_iter()
            .map(|(left, right)| (left, right - 2.0 * padding))
            .collect()
    };
    let adjust = |line: &mut Line| delegate_adjusts(manager, container, padding, line);
    let delegate = runtime::send(manager, "delegate", &[]);
    let room = Room {
        height: open(height),
        lines: runtime::send(container, "maximumNumberOfLines", &[]),
        cuts_last: (mode >= FIRST_CUTTING).then_some(mode),
        from,
        heights: Heights::All { gaps },
        free: if flow.is_plain() { None } else { Some(&free) },
        adjust: if delegate == 0 { None } else { Some(&adjust) },
        ..Room::wide((open(width) - 2.0 * padding).max(0.0))
    };
    let laid = if done { Laid::default() } else { lay_out(rich, &room) };
    let end = laid.lines.last().map_or(from, |line| line.units.end);
    Filled {
        container,
        laid,
        padding,
        width,
        units: from..end,
    }
}

// ----- What the delegate changes -----

fn answers(delegate: Id, name: &str) -> Option<(usize, Sel)> {
    let selector = runtime::sel(name);
    runtime::responds(delegate, name)
        .then(|| runtime::imp_to_tell(delegate, selector))?
        .map(|imp| (imp, selector))
}

fn delegate_adjusts(manager: Id, container: Id, padding: f64, line: &mut Line) {
    type Spacing = extern "C" fn(Id, Sel, Id, usize, Rect) -> f64;
    type Placing = extern "C" fn(Id, Sel, Id, *mut Rect, *mut Rect, *mut f64, Id, string::Range) -> bool;
    let delegate = runtime::send(manager, "delegate", &[]);
    let (left, right) = line.span;
    let rect = |line: &Line| Rect::new(left, line.row.0, right - left + 2.0 * padding, line.row.1);
    let space = |name: &str, unit: usize| {
        answers(delegate, name).map(|(imp, selector)| {
            let method: Spacing = unsafe { std::mem::transmute(imp) };
            method(delegate, selector, manager, unit, rect(line))
        })
    };
    let last = line.units.end.saturating_sub(1).max(line.units.start);
    let above = space(
        "layoutManager:paragraphSpacingBeforeGlyphAtIndex:withProposedLineFragmentRect:",
        line.units.start,
    );
    let between = space(
        "layoutManager:lineSpacingAfterGlyphAtIndex:withProposedLineFragmentRect:",
        last,
    );
    let below = space(
        "layoutManager:paragraphSpacingAfterGlyphAtIndex:withProposedLineFragmentRect:",
        last,
    );
    if let Some(above) = above {
        let more = above - (line.top - line.row.0);
        line.top += more;
        line.baseline += more;
        line.row.1 += more;
    }
    if let Some(between) = between {
        let more = between - line.spacing;
        line.spacing = between;
        line.height += more;
        line.after += more;
        line.row.1 += more;
    }
    if let Some(below) = below {
        let more = below - (line.after - line.spacing);
        line.after += more;
        line.row.1 += more;
    }
    let name = "layoutManager:shouldSetLineFragmentRect:lineFragmentUsedRect:baselineOffset:inTextContainer:\
                forGlyphRange:";
    if let Some((imp, selector)) = answers(delegate, name) {
        let method: Placing = unsafe { std::mem::transmute(imp) };
        let mut whole = rect(line);
        let mut used = Rect::new(line.left, line.top, line.width + 2.0 * padding, line.height);
        let mut offset = line.baseline - line.row.0;
        let range = string::Range {
            location: line.units.start,
            length: line.units.len(),
        };
        if method(
            delegate,
            selector,
            manager,
            &mut whole,
            &mut used,
            &mut offset,
            container,
            range,
        ) {
            place(line, whole, used, padding);
            line.baseline = whole.origin.y + offset;
        }
    }
}

/// Puts a line where these rectangles, padding included, say.
pub(super) fn place(line: &mut Line, whole: Rect, used: Rect, padding: f64) {
    let right = used.origin.x - line.left;
    line.baseline += whole.origin.y - line.row.0;
    line.row = (whole.origin.y, whole.size.height);
    line.span = (whole.origin.x, whole.origin.x + whole.size.width - 2.0 * padding);
    (line.top, line.height) = (used.origin.y, used.size.height);
    (line.left, line.width) = (used.origin.x, used.size.width - 2.0 * padding);
    for piece in &mut line.pieces {
        piece.left += right;
    }
}

fn tell_done(manager: Id, settled: &Settled) {
    let delegate = runtime::send(manager, "delegate", &[]);
    let name = "layoutManager:didCompleteLayoutForTextContainer:atEnd:";
    if delegate == 0 || !runtime::responds(delegate, name) {
        return;
    }
    for filled in settled.filled.iter().filter(|filled| !filled.laid.lines.is_empty()) {
        let ended = filled.units.end >= settled.count();
        runtime::send(delegate, name, &[manager, filled.container, usize::from(ended)]);
    }
    if settled.first_left_out() < settled.count() {
        runtime::send(delegate, name, &[manager, 0, 0]);
    }
}
