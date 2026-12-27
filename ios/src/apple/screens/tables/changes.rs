//! Rows and sections that come, go or move while a table is on show, and scrolling to a row.
//!
//! Used by `super`. Uses `super::sections`, `crate::apple::graphics`, `crate::apple::screens::controls` and
//! `crate::apple_objects::runtime`.
//!
//! Between `beginUpdates` and `endUpdates` changes are gathered and then made at once. Rows and sections that go
//! or are read again are counted as they were before, new ones as they are after. Cells of rows that stay keep
//! their place in the game's hands and glide to where they belong.
//!
//! Main parts, in order: `Changes` and where a row ends up (`Changes::after`), `register` with the methods, making
//! the changes (`make`), and `scroll_to`.

use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

use super::sections::{cells_on_show, covered_above, inset_of, place_of};
use super::{end_showing, flag, frame_of, lay_out, parts_of, path_of, rows_of, set_rows};
use crate::apple::core_data::collections;
use crate::apple::graphics::animation::Value;
use crate::apple::graphics::geometry::Point;
use crate::apple::screens::controls;
use crate::apple::screens::controls::drag_and_drop::extra_rows;
use crate::apple::screens::views::may_animate;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set;
use crate::apple_objects::runtime::{self, Id, Sel};

/// `UITableViewRowAnimationNone`.
const NO_ANIMATION: isize = 5;
/// `UITableViewScrollPosition`.
pub(super) const NO_POSITION: isize = 0;
const AT_TOP: isize = 1;
const IN_MIDDLE: isize = 2;
/// `NSNotFound`, which ends the walk through a set of numbers.
const NOT_FOUND: usize = isize::MAX as usize;
/// The same in a 32-bit game's own set.
const SMALL_NOT_FOUND: usize = i32::MAX as usize;

type Place = (usize, usize);

#[derive(Default)]
struct Changes {
    /// How many `beginUpdates` are still open.
    open: usize,
    gone_rows: Vec<Place>,
    new_rows: Vec<Place>,
    read_again: Vec<Place>,
    moved_rows: Vec<(Place, Place)>,
    gone_sections: Vec<usize>,
    new_sections: Vec<usize>,
    sections_again: Vec<usize>,
    moved_sections: Vec<(usize, usize)>,
    /// Whether anything asked for the changes to be seen at once.
    at_once: bool,
}

/// Where the thing at `place` is once those in `gone` left and those in `new` came.
fn shifted(place: usize, gone: &[usize], new: &[usize]) -> usize {
    // Naming a row twice changes nothing.
    let once = |places: &[usize]| places.iter().copied().collect::<BTreeSet<usize>>();
    let mut at = place - once(gone).range(..place).count();
    for other in once(new) {
        if other <= at {
            at += 1;
        }
    }
    at
}

impl Changes {
    fn section_after(&self, section: usize) -> Option<usize> {
        if let Some(&(_, to)) = self.moved_sections.iter().find(|(from, _)| *from == section) {
            return Some(to);
        }
        if self.gone_sections.contains(&section) {
            return None;
        }
        let gone: Vec<usize> = self
            .moved_sections
            .iter()
            .map(|moved| moved.0)
            .chain(self.gone_sections.iter().copied())
            .collect();
        let new: Vec<usize> = self
            .moved_sections
            .iter()
            .map(|moved| moved.1)
            .chain(self.new_sections.iter().copied())
            .collect();
        Some(shifted(section, &gone, &new))
    }

    /// Where a row is afterwards; `None` when it is gone.
    fn after(&self, (section, row): Place) -> Option<Place> {
        if let Some(&(_, to)) = self.moved_rows.iter().find(|(from, _)| *from == (section, row)) {
            return Some(to);
        }
        if self.gone_rows.contains(&(section, row)) {
            return None;
        }
        let to = self.section_after(section)?;
        let rows_in = |section: usize, places: &mut dyn Iterator<Item = Place>| -> Vec<usize> {
            places.filter(|place| place.0 == section).map(|place| place.1).collect()
        };
        let left = self.moved_rows.iter().map(|moved| moved.0);
        let came = self.moved_rows.iter().map(|moved| moved.1);
        let gone = rows_in(section, &mut left.chain(self.gone_rows.iter().copied()));
        let new = rows_in(to, &mut came.chain(self.new_rows.iter().copied()));
        Some((to, shifted(row, &gone, &new)))
    }

    fn is_read_again(&self, place: Place) -> bool {
        self.read_again.contains(&place) || self.sections_again.contains(&place.0)
    }
}

/// The changes each table has gathered.
static GATHERED: Mutex<Option<HashMap<Id, Changes>>> = Mutex::new(None);

fn with_gathered<Answer>(work: impl FnOnce(&mut HashMap<Id, Changes>) -> Answer) -> Answer {
    let mut gathered = GATHERED.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    work(gathered.get_or_insert_with(HashMap::new))
}

/// Forgets the changes of a table that is no more.
pub(super) fn forget_table(table: Id) {
    with_gathered(|gathered| gathered.remove(&table));
}

pub(super) fn register() {
    methods(
        runtime::class_named("UITableView"),
        &[
            ("beginUpdates", begin as usize),
            ("endUpdates", end as usize),
            ("insertRowsAtIndexPaths:withRowAnimation:", insert_rows as usize),
            ("deleteRowsAtIndexPaths:withRowAnimation:", delete_rows as usize),
            ("reloadRowsAtIndexPaths:withRowAnimation:", reload_rows as usize),
            ("reconfigureRowsAtIndexPaths:", refill_rows as usize),
            ("moveRowAtIndexPath:toIndexPath:", move_row as usize),
            ("insertSections:withRowAnimation:", insert_sections as usize),
            ("deleteSections:withRowAnimation:", delete_sections as usize),
            ("reloadSections:withRowAnimation:", reload_sections as usize),
            ("moveSection:toSection:", move_section as usize),
            (
                "scrollToRowAtIndexPath:atScrollPosition:animated:",
                scroll_to_row as usize,
            ),
            (
                "scrollToNearestSelectedRowAtScrollPosition:animated:",
                scroll_to_selected as usize,
            ),
        ],
    );
}

extern "C" fn begin(this: Id, _: Sel) {
    with_gathered(|gathered| gathered.entry(this).or_default().open += 1);
}

extern "C" fn end(this: Id, _: Sel) {
    let done = with_gathered(|gathered| {
        let changes = gathered.get_mut(&this)?;
        changes.open = changes.open.saturating_sub(1);
        (changes.open == 0).then(|| gathered.remove(&this)).flatten()
    });
    if let Some(changes) = done {
        make(this, &with_extra_rows(this, changes));
    }
}

/// The changes with the places on screen instead of the data source's, and those of rows only the table knows.
fn with_extra_rows(table: Id, mut changes: Changes) -> Changes {
    use extra_rows::Change;
    let new = std::mem::take(&mut changes.new_rows).into_iter().map(Change::Insert);
    let gone = std::mem::take(&mut changes.gone_rows).into_iter().map(Change::Delete);
    let moved = std::mem::take(&mut changes.moved_rows).into_iter();
    let told: Vec<Change> = new
        .chain(gone)
        .chain(moved.map(|(from, to)| Change::Move(from, to)))
        .collect();
    for place in &mut changes.read_again {
        *place = extra_rows::shown_before(table, *place);
    }
    for change in extra_rows::made(table, &told) {
        match change {
            Change::Insert(new) => changes.new_rows.push(new),
            Change::Delete(gone) => changes.gone_rows.push(gone),
            Change::Move(from, to) => changes.moved_rows.push((from, to)),
        }
    }
    changes
}

/// Adds a change to those gathered, or makes it right away.
fn gather(table: Id, animation: isize, add: impl FnOnce(&mut Changes)) {
    begin(table, 0);
    with_gathered(|gathered| {
        let changes = gathered.entry(table).or_default();
        changes.at_once |= animation == NO_ANIMATION;
        add(changes);
    });
    end(table, 0);
}

fn places_in(paths: Id) -> Vec<Place> {
    let paths = collections::array_items(paths).into_iter();
    paths.filter(|&path| path != 0).map(parts_of).collect()
}

fn numbers_in(set: Id) -> Vec<usize> {
    let next = |after: Option<usize>| match after {
        _ if set == 0 => NOT_FOUND,
        None => runtime::send(set, "firstIndex", &[]),
        Some(number) => runtime::send(set, "indexGreaterThanIndex:", &[number]),
    };
    let known = |number: usize| (number != NOT_FOUND && number != SMALL_NOT_FOUND).then_some(number);
    let after = |&last: &usize| known(next(Some(last))).filter(|&number| number > last);
    std::iter::successors(known(next(None)), after).collect()
}

extern "C" fn insert_rows(this: Id, _: Sel, paths: Id, animation: isize) {
    let places = places_in(paths);
    gather(this, animation, |changes| changes.new_rows.extend(places));
}

extern "C" fn delete_rows(this: Id, _: Sel, paths: Id, animation: isize) {
    let places = places_in(paths);
    gather(this, animation, |changes| changes.gone_rows.extend(places));
}

extern "C" fn reload_rows(this: Id, _: Sel, paths: Id, animation: isize) {
    let places = places_in(paths);
    gather(this, animation, |changes| changes.read_again.extend(places));
}

/// Fills the cells of these rows again where they are, then gives each the height it needs now.
extern "C" fn refill_rows(this: Id, _: Sel, paths: Id) {
    for place in places_in(paths) {
        super::reuse::fill_again(this, extra_rows::shown_before(this, place));
    }
    super::lay_out_again(this);
}

extern "C" fn move_row(this: Id, _: Sel, from: Id, to: Id) {
    if from == 0 || to == 0 {
        return;
    }
    let places = (parts_of(from), parts_of(to));
    gather(this, 0, |changes| changes.moved_rows.push(places));
}

extern "C" fn insert_sections(this: Id, _: Sel, set: Id, animation: isize) {
    let numbers = numbers_in(set);
    gather(this, animation, |changes| changes.new_sections.extend(numbers));
}

extern "C" fn delete_sections(this: Id, _: Sel, set: Id, animation: isize) {
    let numbers = numbers_in(set);
    gather(this, animation, |changes| changes.gone_sections.extend(numbers));
}

extern "C" fn reload_sections(this: Id, _: Sel, set: Id, animation: isize) {
    let numbers = numbers_in(set);
    gather(this, animation, |changes| changes.sections_again.extend(numbers));
}

extern "C" fn move_section(this: Id, _: Sel, from: usize, to: usize) {
    gather(this, 0, |changes| changes.moved_sections.push((from, to)));
}

/// Lays the table out with its changes: cells of rows that stay are kept, the others are asked for.
fn make(table: Id, changes: &Changes) {
    if !flag(table, "rowsLoaded", false) || flag(table, "needsReload", false) {
        // All will be asked for anyway.
        property_set(table, "needsReload", 1);
        runtime::send(table, "setNeedsLayout", &[]);
        return;
    }
    let mut kept = Vec::new();
    let mut staying = Vec::new();
    let mut leaving = Vec::new();
    let mut from = HashMap::new();
    for (cell, path, frame) in cells_on_show(table) {
        let place = parts_of(path);
        match changes.after(place) {
            Some(after) if !changes.is_read_again(place) => {
                kept.push((cell, after));
                staying.push((cell, path));
                from.insert(cell, middle(frame));
            }
            _ => leaving.push((cell, path)),
        }
    }
    let selected: Vec<Place> = controls::selected(table).into_iter().map(parts_of).collect();
    controls::clear_selection(table);
    for place in selected {
        if let Some((section, row)) = changes.after(place).filter(|_| !changes.is_read_again(place)) {
            controls::select_path(table, path_of(section, row));
        }
    }
    set_rows(table, staying);
    end_showing(table, &leaving);
    if flag(table, "needsReload", false) {
        // The game asked for all rows anew meanwhile.
        return;
    }
    lay_out(table, &kept);
    if changes.at_once || !may_animate() {
        return;
    }
    for (cell, _) in rows_of(table) {
        match from.get(&cell) {
            Some(&before) if before != middle(frame_of(cell)) => {
                controls::slide(cell, "position", Value::Point(before))
            }
            Some(_) => {}
            None => controls::slide(cell, "opacity", Value::Number(0.0)),
        }
    }
}

fn middle(frame: crate::apple::graphics::geometry::Rect) -> Point {
    Point {
        x: frame.origin.x + frame.size.width / 2.0,
        y: frame.origin.y + frame.size.height / 2.0,
    }
}

// ----- scrolling -----

/// Scrolls until a row is where `position` says; with none given, no further than needed to see it.
pub(super) fn scroll_to(table: Id, path: Id, position: isize, animated: bool) {
    let Some(row) = place_of(table, path) else {
        return;
    };
    let state = frame_of(table).size.height;
    let covered = covered_above(table, path);
    let now = controls::content_offset_of(table);
    let inset = inset_of(table);
    let top = row.origin.y - covered - inset.top;
    let bottom = row.origin.y + row.size.height - state + inset.bottom;
    let y = match position {
        AT_TOP => top,
        IN_MIDDLE => (top + bottom) / 2.0,
        NO_POSITION if top < now.y => top,
        NO_POSITION if bottom > now.y => bottom,
        NO_POSITION => return,
        _ => bottom,
    };
    let target = controls::clamp_content_offset(table, Point { x: now.x, y });
    controls::scroll_to_offset(table, target, animated);
}

extern "C" fn scroll_to_row(this: Id, _: Sel, path: Id, position: isize, animated: u8) {
    scroll_to(this, path, position, animated != 0);
}

extern "C" fn scroll_to_selected(this: Id, _: Sel, position: isize, animated: u8) {
    if let Some(&path) = controls::selected(this).first() {
        scroll_to(this, path, position, animated != 0);
    }
}
