//! Section header/footer display, floating behavior, and `UITableView` geometry queries.
//!
//! Used by `super`, `super::display`, and `super::changes`. Uses `super::{band_sizing, geometry,
//! headings, reuse, sizing}`, `crate::apple::screens::{controls, views}`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! In a plain table the heading of the section at the edge stays on show while its rows scroll by.
//!
//! Main parts, in order: counts and inset helper, showing and recycling section bands (`show`,
//! `release_bands`), and the `UITableView` geometry and heading query methods.

pub(super) use super::band_sizing::Edge;
use super::band_sizing::{measure_visible_band, title_of, view_of};
use super::geometry::{self, BandState, SectionPlan, SectionSnapshot};
use super::reuse::{from_nib, put_aside_as, take_waiting};
use super::sizing::is_grouped;
use super::{ensure_rows, frame_of, get_id, headings, is_turn, parts_of, path_of, rows_of, set_frame, string, tell};
use crate::apple::core_data::collections;
use crate::apple::graphics::geometry::{Point, Rect};
use crate::apple::screens::controls::{self, Insets};
use crate::apple::screens::views::view_state;
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Prefix for reusable section header/footer views in the shared reuse map.
const WAITING: &str = "headerFooter:";

/// How many sections a loaded table has.
pub(super) fn count(table: Id) -> usize {
    geometry::with_plan(table, |plan| plan.sections.len()).unwrap_or(0)
}

/// How many rows a section of a loaded table has.
pub(super) fn rows_in(table: Id, section: usize) -> usize {
    geometry::with_plan(table, |plan| {
        plan.sections
            .get(section)
            .map_or(0, |section_plan| section_plan.rows.len())
    })
    .unwrap_or(0)
}

/// The room a table keeps at its edges, including navigation bars and refresh controls.
pub(super) fn inset_of(table: Id) -> Insets {
    controls::insets_around(table)
}

/// Shows the headings within the table's bounds, measures unmeasured ones, and releases the rest.
///
/// Returns `true` if any band changed height so the caller can reposition rows and contentSize.
pub(super) fn show(table: Id, raised: bool, turn: u64) -> bool {
    let state = view_state(table);
    let (top, bottom) = (state.bounds_origin.y, state.bounds_origin.y + state.frame.size.height);
    let table_width = state.frame.size.width;
    let inset = inset_of(table);
    let floats = !is_grouped(table);
    let mut height_changed = false;

    for mut section in sections_near(table, top, bottom) {
        let index = section.index;
        for edge in [Edge::Header, Edge::Footer] {
            if !is_turn(table, turn) {
                return height_changed;
            }
            if let Some(fresh) = section_at(table, index) {
                section = fresh;
            }
            let band = section.band(edge.is_footer());
            let place = band_place(&section, edge, band.height, floats, top, bottom, inset);
            if band.height > 0.0 && place + band.height > top && place < bottom {
                if !band.measured {
                    let delta = measure_visible_band(table, index, edge, table_width, turn);
                    if !is_turn(table, turn) {
                        return height_changed;
                    }
                    if delta != 0.0 {
                        height_changed = true;
                    }
                    if let Some(fresh) = section_at(table, index) {
                        section = fresh;
                    }
                }
                let updated = section.band(edge.is_footer());
                let updated_place = band_place(&section, edge, updated.height, floats, top, bottom, inset);
                if updated.height > 0.0 && updated_place + updated.height > top && updated_place < bottom {
                    appear(
                        table,
                        index,
                        edge,
                        updated,
                        &Showing {
                            place: updated_place,
                            raised,
                            turn,
                        },
                    );
                }
            } else if band.on_show {
                geometry::with_plan(table, |plan| {
                    plan.set_band_shown(index, edge.is_footer(), false);
                    if let Some(section_plan) = plan.sections.get_mut(index) {
                        let stored = section_plan.band_mut(edge.is_footer());
                        (stored.view, stored.asked) = (0, false);
                    }
                });
                put_away(table, index, edge, band);
            }
        }
    }
    height_changed
}

/// Takes all headings away from `sections`, before a table is laid out anew.
pub(super) fn release_bands(table: Id, sections: Vec<SectionPlan>) {
    for (index, section) in sections.into_iter().enumerate() {
        for (edge, band) in [(Edge::Header, section.header), (Edge::Footer, section.footer)] {
            put_away(table, index, edge, band);
        }
    }
}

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

/// Where a row lies, on show or not; `None` when there is no such row.
pub(super) fn place_of(table: Id, path: Id) -> Option<Rect> {
    if path == 0 {
        return None;
    }
    ensure_rows(table);
    let (section, row) = parts_of(path);
    let width = frame_of(table).size.width;
    if super::automatic_without_estimate(table) {
        let (rows_top, total) = geometry::with_plan(table, |plan| {
            let snapshot = plan.snapshot(section)?;
            let count = plan.sections.get(section)?.rows.len();
            Some((snapshot.rows_top(), count))
        })
        .flatten()?;
        if row >= total {
            return None;
        }
        return Some(Rect::new(
            0.0,
            rows_top + row as f64 * super::DEFAULT_ROW_HEIGHT,
            width,
            super::DEFAULT_ROW_HEIGHT,
        ));
    }
    let (top, height) = geometry::with_plan(table, |plan| plan.row_top_and_height(section, row)).flatten()?;
    Some(Rect::new(0.0, top, width, height))
}

/// How much of the table's top the heading over a row covers while the table is scrolled to it.
pub(super) fn covered_above(table: Id, section: usize) -> f64 {
    if is_grouped(table) {
        return 0.0;
    }
    section_at(table, section).map_or(0.0, |section_plan| section_plan.header.height)
}

/// The cells on show with where they lie.
pub(super) fn cells_on_show(table: Id) -> Vec<(Id, (usize, usize), Rect)> {
    let rows = rows_of(table).into_iter();
    rows.map(|(cell, place)| (cell, place, frame_of(cell))).collect()
}

// ----- Private helpers -----

fn band_place(
    section: &SectionSnapshot,
    edge: Edge,
    height: f64,
    floats: bool,
    top: f64,
    bottom: f64,
    inset: Insets,
) -> f64 {
    let band_top = if edge == Edge::Header {
        section.header_top()
    } else {
        section.footer_top()
    };
    match edge {
        _ if !floats => band_top,
        Edge::Header => (top + inset.top).min(section.end() - height).max(band_top),
        Edge::Footer => (bottom - inset.bottom - height).max(section.rows_top()).min(band_top),
    }
}

fn sections_near(table: Id, top: f64, bottom: f64) -> Vec<SectionSnapshot> {
    geometry::with_plan(table, |plan| plan.sections_near(top, bottom)).unwrap_or_default()
}

fn section_at(table: Id, index: usize) -> Option<SectionSnapshot> {
    geometry::with_plan(table, |plan| plan.snapshot(index)).flatten()
}

fn update_band(table: Id, section: usize, edge: Edge, update: impl FnOnce(&mut BandState)) {
    geometry::with_plan(table, |plan| {
        if let Some(section_plan) = plan.sections.get_mut(section) {
            update(section_plan.band_mut(edge.is_footer()));
        }
    });
}

struct Showing {
    place: f64,
    raised: bool,
    turn: u64,
}

fn appear(table: Id, index: usize, edge: Edge, band: BandState, showing: &Showing) {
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
        if title == 0 || string::get(title).is_empty() {
            update_band(table, index, edge, |stored| stored.asked = true);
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
        geometry::with_plan(table, |plan| {
            plan.set_band_shown(index, edge.is_footer(), true);
            if let Some(section_plan) = plan.sections.get_mut(index) {
                let stored = section_plan.band_mut(edge.is_footer());
                (stored.view, stored.asked) = (view, true);
            }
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

fn put_away(table: Id, index: usize, edge: Edge, band: BandState) {
    if band.view == 0 {
        return;
    }
    runtime::send(band.view, "removeFromSuperview", &[]);
    if band.on_show {
        tell(
            get_id(table, "delegate"),
            edge.words().ended,
            &[table, band.view, index],
        );
    }
    put_aside_as(table, band.view, WAITING);
    counted::autorelease(band.view);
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
    let band = section_at(table, section).map(|section_plan| section_plan.band(edge.is_footer()));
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

fn rect_in(table: Id, section: usize, pick: fn(&SectionSnapshot) -> (f64, f64)) -> Rect {
    ensure_rows(table);
    let width = frame_of(table).size.width;
    let known = section_at(table, section);
    known
        .as_ref()
        .map(pick)
        .map_or(Rect::default(), |(top, end)| Rect::new(0.0, top, width, end - top))
}

extern "C" fn section_rect(this: Id, _: Sel, section: usize) -> Rect {
    rect_in(this, section, |section_plan| {
        (section_plan.section_top, section_plan.end())
    })
}

extern "C" fn header_rect(this: Id, _: Sel, section: usize) -> Rect {
    rect_in(this, section, |section_plan| {
        let top = section_plan.header_top();
        (top, top + section_plan.header.height)
    })
}

extern "C" fn footer_rect(this: Id, _: Sel, section: usize) -> Rect {
    rect_in(this, section, |section_plan| {
        (section_plan.footer_top(), section_plan.end())
    })
}

extern "C" fn row_rect(this: Id, _: Sel, path: Id) -> Rect {
    place_of(this, path).unwrap_or_default()
}

extern "C" fn path_at(this: Id, _: Sel, point: Point) -> Id {
    ensure_rows(this);
    if point.x < 0.0 || point.x >= frame_of(this).size.width {
        return 0;
    }
    geometry::with_plan(this, |plan| plan.row_at_y(point.y))
        .flatten()
        .map_or(0, |(section, row)| path_of(section, row))
}

extern "C" fn paths_in(this: Id, _: Sel, wanted: Rect) -> Id {
    ensure_rows(this);
    if wanted.origin.x >= frame_of(this).size.width || wanted.origin.x + wanted.size.width <= 0.0 {
        return collections::array_autoreleased(&[]);
    }
    let end = wanted.origin.y + wanted.size.height;
    let rows = geometry::with_plan(this, |plan| plan.rows_in_range(wanted.origin.y, end)).unwrap_or_default();
    let paths: Vec<Id> = rows
        .into_iter()
        .map(|(section, row, _, _)| path_of(section, row))
        .collect();
    collections::array_autoreleased(&paths)
}
