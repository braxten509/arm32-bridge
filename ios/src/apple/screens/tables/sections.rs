//! The headings above and below a table's sections: where they lie, and the views on show for them.
//!
//! Used by `super` and `super::changes`. Uses `super::headings`, `crate::apple::screens::views`,
//! `crate::apple::shared::{counted, object, properties}` and `crate::apple_objects::runtime`.
//!
//! In a plain table the heading of the section at the edge stays on show while its rows scroll by.
//!
//! Main parts, in order: `Edge`, `Band` and `Section`, measuring (`Band::measured`), showing (`show` and
//! `forget`), and the methods of `UITableView` that ask for places and headings.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Mutex;

use super::reuse::{from_nib, put_aside_as, take_waiting};
use super::{
    ask_f64, ensure_rows, frame_of, get_id, headings, is_turn, parts_of, place_at, places_between, rows_of, set_frame,
    string, tell,
};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::{self, Insets};
use crate::apple::screens::views::{built_for_ios6, view_state};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// What stands before the identifier of a heading that waits to be used again.
const WAITING: &str = "headerFooter:";
/// How high headings are that the game doesn't tell the height of, since iOS 7 and before.
const PLAIN_HEIGHT: [f64; 2] = [28.0, 22.0];
const GROUPED_TITLE_HEIGHT: [f64; 2] = [38.0, 46.0];
const GROUPED_GAP: [f64; 2] = [17.5, 10.0];

/// Above or below a section's rows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edge {
    Header,
    Footer,
}

/// What a table asks and tells about the headings of one edge.
struct Words {
    height: &'static str,
    title: &'static str,
    view: &'static str,
    will_show: &'static str,
    ended: &'static str,
    usual_height: &'static str,
}

const HEADER: Words = Words {
    height: "tableView:heightForHeaderInSection:",
    title: "tableView:titleForHeaderInSection:",
    view: "tableView:viewForHeaderInSection:",
    will_show: "tableView:willDisplayHeaderView:forSection:",
    ended: "tableView:didEndDisplayingHeaderView:forSection:",
    usual_height: "sectionHeaderHeight",
};
const FOOTER: Words = Words {
    height: "tableView:heightForFooterInSection:",
    title: "tableView:titleForFooterInSection:",
    view: "tableView:viewForFooterInSection:",
    will_show: "tableView:willDisplayFooterView:forSection:",
    ended: "tableView:didEndDisplayingFooterView:forSection:",
    usual_height: "sectionFooterHeight",
};

impl Edge {
    fn words(self) -> &'static Words {
        match self {
            Edge::Header => &HEADER,
            Edge::Footer => &FOOTER,
        }
    }
}

/// The place of a heading, and its view once it was asked for.
#[derive(Clone, Copy, Default)]
pub(super) struct Band {
    top: f64,
    pub(super) height: f64,
    /// Held while it is here.
    view: Id,
    /// Whether the game's view is known, even when there is none.
    asked: bool,
    on_show: bool,
}

#[derive(Clone)]
pub(super) struct Section {
    pub(super) header: Band,
    pub(super) footer: Band,
    /// Its rows among those of the whole table.
    pub(super) rows: Range<usize>,
}

impl Section {
    fn band(&mut self, edge: Edge) -> &mut Band {
        match edge {
            Edge::Header => &mut self.header,
            Edge::Footer => &mut self.footer,
        }
    }

    fn end(&self) -> f64 {
        self.footer.top + self.footer.height
    }
}

/// Each table's sections, top to bottom.
static SECTIONS: Mutex<Option<HashMap<Id, Vec<Section>>>> = Mutex::new(None);

/// The sections with something between two heights or with a heading on show, each with its number.
fn sections_near(table: Id, top: f64, bottom: f64) -> Vec<(usize, Section)> {
    let known = SECTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(sections) = known.as_ref().and_then(|known| known.get(&table)) else {
        return Vec::new();
    };
    let is_near = |section: &Section| {
        let is_here = section.end() >= top && section.header.top <= bottom;
        is_here || section.header.on_show || section.footer.on_show
    };
    let numbered = sections.iter().enumerate();
    numbered
        .filter(|(_, section)| is_near(section))
        .map(|(index, section)| (index, section.clone()))
        .collect()
}

/// One section, and how many there are.
fn section_at(table: Id, index: usize) -> (Option<Section>, usize) {
    let known = SECTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sections = known.as_ref().and_then(|known| known.get(&table));
    sections.map_or((None, 0), |sections| (sections.get(index).cloned(), sections.len()))
}

/// How many sections a loaded table has.
pub(super) fn count(table: Id) -> usize {
    section_at(table, 0).1
}

/// How many rows a section of a loaded table has.
pub(super) fn rows_in(table: Id, section: usize) -> usize {
    section_at(table, section).0.map_or(0, |section| section.rows.len())
}

/// The views these sections hold.
pub(super) fn held_by(sections: &[Section]) -> Vec<Id> {
    let views = sections
        .iter()
        .flat_map(|section| [section.header.view, section.footer.view]);
    views.filter(|&view| view != 0).collect()
}

/// Forgets a table that is no more, and hands over what was held for it.
pub(super) fn forget_table(table: Id) -> Vec<Id> {
    let mut known = SECTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sections = known.as_mut().and_then(|known| known.remove(&table));
    held_by(&sections.unwrap_or_default())
}

pub(super) fn keep(table: Id, sections: Vec<Section>) {
    let mut known = SECTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    known.get_or_insert_with(HashMap::new).insert(table, sections);
}

fn change(table: Id, section: usize, edge: Edge, change: impl FnOnce(&mut Band)) {
    let mut known = SECTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sections = known.as_mut().and_then(|known| known.get_mut(&table));
    if let Some(section) = sections.and_then(|sections| sections.get_mut(section)) {
        change(section.band(edge));
    }
}

fn is_grouped(table: Id) -> bool {
    property_get(table, "style").unwrap_or(0) != 0
}

fn title_of(table: Id, section: usize, edge: Edge) -> Id {
    tell(get_id(table, "dataSource"), edge.words().title, &[table, section]).unwrap_or(0)
}

/// The view a game has for a heading, held; 0 for none.
fn view_of(table: Id, section: usize, edge: Edge) -> Id {
    match tell(get_id(table, "delegate"), edge.words().view, &[table, section]) {
        None | Some(0) => 0,
        Some(view) => counted::retain(view),
    }
}

impl Band {
    /// How high a heading that starts at `top` is, by what the game says about it.
    pub(super) fn measured(table: Id, section: usize, edge: Edge, top: f64) -> Band {
        let mut band = Band { top, ..Band::default() };
        let words = edge.words();
        let told = ask_f64(get_id(table, "delegate"), words.height, table, section);
        // A negative height stands for the usual one.
        if let Some(height) = told.filter(|&height| height >= 0.0) {
            band.height = height;
            return band;
        }
        // A title tells enough; the view is made once it is needed.
        let has_heading = title_of(table, section, edge) != 0 || {
            band.view = view_of(table, section, edge);
            band.asked = true;
            band.view != 0
        };
        let usual = property_get(table, words.usual_height)
            .map(f64::from_bits)
            .filter(|&height| height >= 0.0);
        let age = usize::from(built_for_ios6());
        band.height = match (is_grouped(table), has_heading) {
            (false, false) => 0.0,
            (false, true) => usual.unwrap_or(PLAIN_HEIGHT[age]),
            (true, false) => usual.unwrap_or(GROUPED_GAP[age]),
            (true, true) => usual.unwrap_or(0.0).max(GROUPED_TITLE_HEIGHT[age]),
        };
        band
    }
}

// ----- on show -----

/// The room a table keeps at its edges, as under bars.
pub(super) fn inset_of(table: Id) -> Insets {
    match property_get(table, "contentInset") {
        // SAFETY: the property holds a pointer to insets that are kept.
        Some(pointer) => unsafe { *(pointer as *const Insets) },
        None => Insets::default(),
    }
}

/// Shows the headings within the table's bounds and lets go of the others. `raised` brings them before new cells.
/// Stops when the game has the table laid out again meanwhile, which ends the `turn`.
pub(super) fn show(table: Id, raised: bool, turn: u64) {
    let state = view_state(table);
    let (top, bottom) = (state.bounds_origin.y, state.bounds_origin.y + state.frame.size.height);
    let inset = inset_of(table);
    let floats = !is_grouped(table);
    for (index, section) in sections_near(table, top, bottom) {
        for (edge, band) in [(Edge::Header, section.header), (Edge::Footer, section.footer)] {
            if !is_turn(table, turn) {
                return;
            }
            let place = match edge {
                _ if !floats => band.top,
                Edge::Header => (top + inset.top).min(section.end() - band.height).max(band.top),
                Edge::Footer => (bottom - inset.bottom - band.height)
                    .max(section.header.top + section.header.height)
                    .min(band.top),
            };
            if band.height > 0.0 && place + band.height > top && place < bottom {
                appear(table, index, edge, band, &Showing { place, raised, turn });
            } else if band.on_show {
                change(table, index, edge, |band| {
                    (band.view, band.asked, band.on_show) = (0, false, false)
                });
                put_away(table, index, edge, band);
            }
        }
    }
}

/// Where a heading is to be shown, whether before the cells, and in which turn of work.
struct Showing {
    place: f64,
    raised: bool,
    turn: u64,
}

fn appear(table: Id, index: usize, edge: Edge, band: Band, showing: &Showing) {
    let is_over = |view: Id| {
        let is_over = !is_turn(table, showing.turn);
        if is_over && !band.asked {
            counted::autorelease(view);
        }
        is_over
    };
    let mut view = band.view;
    if !band.asked {
        view = view_of(table, index, edge);
    }
    if is_over(view) {
        return;
    }
    let is_ours = view == 0;
    if view == 0 && !band.on_show {
        let title = title_of(table, index, edge);
        if is_over(0) {
            return;
        }
        if title == 0 {
            change(table, index, edge, |band| band.asked = true);
            return;
        }
        view = headings::titled(title);
    }
    if view == 0 {
        return;
    }
    let frame = Rect::new(0.0, showing.place, frame_of(table).size.width, band.height);
    if frame_of(view) != frame {
        set_frame(view, frame);
    }
    if !band.on_show {
        change(table, index, edge, |band| {
            (band.view, band.asked, band.on_show) = (view, true, true)
        });
        let title = title_of(table, index, edge);
        if !is_turn(table, showing.turn) {
            return;
        }
        headings::dress(view, title, is_grouped(table), edge, is_ours);
        runtime::send(table, "addSubview:", &[view]);
        tell(get_id(table, "delegate"), edge.words().will_show, &[table, view, index]);
    } else if showing.raised {
        runtime::send(table, "bringSubviewToFront:", &[view]);
    }
}

/// Lets go of a view that was held here; it waits to be used again when the game gave it a name.
fn put_away(table: Id, index: usize, edge: Edge, band: Band) {
    if band.view == 0 {
        return;
    }
    put_aside_as(table, band.view, WAITING);
    if band.on_show {
        tell(
            get_id(table, "delegate"),
            edge.words().ended,
            &[table, band.view, index],
        );
    }
    counted::autorelease(band.view);
}

/// Takes all headings away, before the table is laid out anew.
pub(super) fn forget(table: Id) {
    let mut known = SECTIONS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let sections = known.as_mut().and_then(|known| known.remove(&table));
    drop(known);
    for (index, section) in sections.unwrap_or_default().into_iter().enumerate() {
        for (edge, band) in [(Edge::Header, section.header), (Edge::Footer, section.footer)] {
            put_away(table, index, edge, band);
        }
    }
}

// ----- what games ask -----

pub(super) fn register() {
    methods(
        runtime::class_named("UITableView"),
        &[
            (
                "registerNib:forHeaderFooterViewReuseIdentifier:",
                register_heading_nib as usize,
            ),
            (
                "dequeueReusableHeaderFooterViewWithIdentifier:",
                dequeue_heading as usize,
            ),
            ("headerViewForSection:", header_view as usize),
            ("footerViewForSection:", footer_view as usize),
            ("rectForSection:", section_rect as usize),
            ("rectForHeaderInSection:", header_rect as usize),
            ("rectForFooterInSection:", footer_rect as usize),
            ("rectForRowAtIndexPath:", row_rect as usize),
            ("indexPathForRowAtPoint:", path_at as usize),
            ("indexPathsForRowsInRect:", paths_in as usize),
        ],
    );
}

extern "C" fn register_heading_nib(this: Id, _: Sel, nib: Id, identifier: Id) {
    if identifier != 0 {
        super::reuse::register_nib(this, &format!("{WAITING}{}", string::get(identifier)), nib, 0);
    }
}

extern "C" fn dequeue_heading(this: Id, _: Sel, identifier: Id) -> Id {
    if identifier == 0 {
        return 0;
    }
    let key = format!("{WAITING}{}", string::get(identifier));
    let waiting = take_waiting(this, &key);
    if waiting != 0 {
        return waiting;
    }
    let made = from_nib(this, &key, "UIView");
    if made != 0 {
        headings::name(made, identifier);
        return made;
    }
    let Some(class) = controls::registered_class(this, &key) else {
        return 0;
    };
    let empty = runtime::send(class, "alloc", &[]);
    counted::autorelease(if runtime::responds(empty, "initWithReuseIdentifier:") {
        runtime::send(empty, "initWithReuseIdentifier:", &[identifier])
    } else {
        runtime::send(empty, "init", &[])
    })
}

fn heading_on_show(table: Id, section: usize, edge: Edge) -> Id {
    ensure_rows(table);
    let band = section_at(table, section).0.map(|mut section| *section.band(edge));
    match band {
        Some(band) if band.on_show && headings::is_heading(band.view) => band.view,
        _ => 0,
    }
}

extern "C" fn header_view(this: Id, _: Sel, section: usize) -> Id {
    heading_on_show(this, section, Edge::Header)
}

extern "C" fn footer_view(this: Id, _: Sel, section: usize) -> Id {
    heading_on_show(this, section, Edge::Footer)
}

/// From the top of a section to an end of it that `pick` tells.
fn rect_in(table: Id, section: usize, pick: fn(&Section) -> (f64, f64)) -> Rect {
    ensure_rows(table);
    let width = frame_of(table).size.width;
    let known = section_at(table, section).0;
    known
        .as_ref()
        .map(pick)
        .map_or(Rect::default(), |(top, end)| Rect::new(0.0, top, width, end - top))
}

extern "C" fn section_rect(this: Id, _: Sel, section: usize) -> Rect {
    rect_in(this, section, |section| (section.header.top, section.end()))
}

extern "C" fn header_rect(this: Id, _: Sel, section: usize) -> Rect {
    rect_in(this, section, |section| {
        (section.header.top, section.header.top + section.header.height)
    })
}

extern "C" fn footer_rect(this: Id, _: Sel, section: usize) -> Rect {
    rect_in(this, section, |section| (section.footer.top, section.end()))
}

/// Where a row lies, on show or not; `None` when there is no such row.
pub(super) fn place_of(table: Id, path: Id) -> Option<Rect> {
    if path == 0 {
        return None;
    }
    ensure_rows(table);
    let (section, row) = parts_of(path);
    let rows = section_at(table, section).0?.rows;
    let (_, top, height) = place_at(table, rows.clone().nth(row)?)?;
    Some(Rect::new(0.0, top, frame_of(table).size.width, height))
}

/// How much of the table's top the heading over a row covers while the table is scrolled to it.
pub(super) fn covered_above(table: Id, path: Id) -> f64 {
    if is_grouped(table) {
        return 0.0;
    }
    let (section, _) = parts_of(path);
    section_at(table, section)
        .0
        .map_or(0.0, |section| section.header.height)
}

extern "C" fn row_rect(this: Id, _: Sel, path: Id) -> Rect {
    place_of(this, path).unwrap_or_default()
}

extern "C" fn path_at(this: Id, _: Sel, point: Point) -> Id {
    ensure_rows(this);
    let within = point.x >= 0.0 && point.x < frame_of(this).size.width;
    let mut rows = places_between(this, point.y, point.y + 1.0)
        .into_iter()
        .filter(|_| within);
    rows.find(|&(_, top, height)| point.y >= top && point.y < top + height)
        .map_or(0, |(path, _, _)| path)
}

extern "C" fn paths_in(this: Id, _: Sel, wanted: Rect) -> Id {
    ensure_rows(this);
    let within = wanted.origin.x < frame_of(this).size.width && wanted.origin.x + wanted.size.width > 0.0;
    let end = wanted.origin.y + wanted.size.height;
    let paths: Vec<Id> = places_between(this, wanted.origin.y, end)
        .into_iter()
        .filter(|_| within)
        .map(|(path, _, _)| path)
        .collect();
    collections::array_autoreleased(&paths)
}

/// The cells on show with where they lie.
pub(super) fn cells_on_show(table: Id) -> Vec<(Id, Id, Rect)> {
    let rows = rows_of(table).into_iter();
    rows.map(|(cell, path)| (cell, path, frame_of(cell))).collect()
}
