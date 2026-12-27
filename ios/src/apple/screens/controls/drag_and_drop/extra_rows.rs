//! Rows a list shows that its data source does not know.
//!
//! They are the gap below a dragged thing, and placeholders for data that is still on its way.
//!
//! Used by `super::{landing, lists}`, `controls::collections` and `screens::tables`. Uses `shared::counted`.
//!
//! An extra row stands before a row of the data source. A list adds them to the counts it asks for. When rows come
//! or go, `made` turns the program's paths into those on screen and adds the extra rows that came or went.
//!
//! Main parts, in order: `Place`, `Row` and `Extras`, putting in and taking out, counts and places, and changes.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// A section, and a row in it.
pub(in crate::apple::screens) type Place = (usize, usize);

/// What an extra row looks like.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::apple::screens) enum Look {
    /// Empty, to show where a dragged thing would land.
    Gap,
    /// A cell made under an identifier (held), which a block (held, or 0) then fills.
    Cell { identifier: Id, fill: usize },
}

/// An extra row, before the row of the data source at `before`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(in crate::apple::screens) struct Row {
    pub(in crate::apple::screens) number: usize,
    pub(in crate::apple::screens) before: Place,
    pub(in crate::apple::screens) look: Look,
    /// 0 for what the list's own rows have.
    pub(in crate::apple::screens) height: f64,
}

/// The extra rows of a list, each in the order they stand there.
#[derive(Clone, Default, PartialEq, Debug)]
struct Extras {
    now: Vec<Row>,
    /// Those the list shows, until its next change.
    shown: Vec<Row>,
}

/// A change of a list, with places as the data source or as the list has them.
#[derive(Clone, PartialEq, Debug)]
pub(in crate::apple::screens) enum Change {
    Insert(Place),
    Delete(Place),
    Move(Place, Place),
}

static ALL: Mutex<Option<HashMap<Id, Extras>>> = Mutex::new(None);
/// How many lists have extra rows, so that the others need no lock.
static LISTS: AtomicUsize = AtomicUsize::new(0);

fn with<Answer>(action: impl FnOnce(&mut HashMap<Id, Extras>) -> Answer) -> Answer {
    let mut all = ALL.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let all = all.get_or_insert_with(HashMap::new);
    let answer = action(all);
    all.retain(|_, extras| *extras != Extras::default());
    LISTS.store(all.len(), Ordering::Release);
    answer
}

fn of(list: Id) -> Extras {
    if LISTS.load(Ordering::Acquire) == 0 {
        return Extras::default();
    }
    with(|all| all.get(&list).cloned().unwrap_or_default())
}

// ----- Putting in and taking out -----

/// Puts an extra row in; the list has to be told that something changed. Answers its number.
pub(super) fn add(list: Id, before: Place, look: Look, height: f64) -> usize {
    static NUMBER: AtomicUsize = AtomicUsize::new(1);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    if let Look::Cell { identifier, fill } = look {
        counted::retain(identifier);
        counted::retain(fill);
    }
    let row = Row {
        number,
        before,
        look,
        height,
    };
    with(|all| {
        let now = &mut all.entry(list).or_default().now;
        let at = now.partition_point(|other| other.before <= before);
        now.insert(at, row);
    });
    number
}

/// Takes an extra row out; the list has to be told. `None` when it is gone already.
pub(super) fn remove(list: Id, number: usize) -> Option<Row> {
    let row = with(|all| {
        let now = &mut all.get_mut(&list)?.now;
        let at = now.iter().position(|row| row.number == number)?;
        Some(now.remove(at))
    })?;
    if let Look::Cell { identifier, fill } = row.look {
        counted::autorelease(identifier);
        counted::autorelease(fill);
    }
    Some(row)
}

/// Lets go of all extra rows, as reading a list anew does.
pub(in crate::apple::screens) fn forget(list: Id) {
    for row in of(list).now {
        remove(list, row.number);
    }
    if LISTS.load(Ordering::Acquire) != 0 {
        with(|all| all.remove(&list));
    }
}

/// Whether the list does not show yet what it has now.
pub(super) fn is_due(list: Id) -> bool {
    let extras = of(list);
    extras.now != extras.shown
}

// ----- Counts and places -----

/// How many extra rows a section has.
pub(in crate::apple::screens) fn count(list: Id, section: usize) -> usize {
    of(list).now.iter().filter(|row| row.before.0 == section).count()
}

/// Where the row of the data source at a place shows.
fn shown_among(rows: &[Row], place: Place) -> Place {
    let above = rows
        .iter()
        .filter(|row| row.before.0 == place.0 && row.before.1 <= place.1);
    (place.0, place.1 + above.count())
}

/// Where the extra row number `at` in the list of them shows.
fn place_among(rows: &[Row], at: usize) -> Place {
    let before = rows[at].before;
    let above = rows[..at].iter().filter(|row| row.before.0 == before.0);
    (before.0, before.1 + above.count())
}

pub(in crate::apple::screens) fn shown(list: Id, place: Place) -> Place {
    shown_among(&of(list).now, place)
}

/// Where an extra row shows.
pub(super) fn place_of(list: Id, number: usize) -> Option<Place> {
    let rows = of(list).now;
    let at = rows.iter().position(|row| row.number == number)?;
    Some(place_among(&rows, at))
}

/// What shows at a place: a row of the data source, by where that has it, or an extra one.
pub(in crate::apple::screens) fn standing_at(list: Id, place: Place) -> Result<Place, Row> {
    let rows = of(list).now;
    for at in 0..rows.len() {
        if place_among(&rows, at) == place {
            return Err(rows[at]);
        }
    }
    let above = (0..rows.len()).map(|at| place_among(&rows, at));
    let above = above.filter(|extra| extra.0 == place.0 && extra.1 < place.1).count();
    Ok((place.0, place.1 - above))
}

// ----- Changes -----

/// Where a row of the data source stands once others came and went.
fn moved(before: Place, changes: &[Change]) -> Place {
    let (section, mut row) = before;
    let mut came = Vec::new();
    for change in changes {
        let (gone, new) = match *change {
            Change::Insert(new) => (None, Some(new)),
            Change::Delete(gone) => (Some(gone), None),
            Change::Move(gone, new) => (Some(gone), Some(new)),
        };
        if gone.is_some_and(|gone| gone.0 == section && gone.1 < before.1) {
            row -= 1;
        }
        came.extend(new.filter(|new| new.0 == section));
    }
    came.sort_unstable();
    for new in came {
        if new.1 < row {
            row += 1;
        }
    }
    (section, row)
}

/// A list is about to make these changes, with places as the data source has them: the same with places on screen,
/// and the extra rows that come and go. From now on the list shows what it has.
pub(in crate::apple::screens) fn made(list: Id, changes: &[Change]) -> Vec<Change> {
    if LISTS.load(Ordering::Acquire) == 0 {
        return changes.to_vec();
    }
    with(|all| {
        let Some(extras) = all.get_mut(&list) else {
            return changes.to_vec();
        };
        let old = std::mem::take(&mut extras.shown);
        let now = &mut extras.now;
        for row in now
            .iter_mut()
            .filter(|row| old.iter().any(|other| other.number == row.number))
        {
            row.before = moved(row.before, changes);
        }
        let shown = changes.iter().map(|change| match *change {
            Change::Insert(new) => Change::Insert(shown_among(now, new)),
            Change::Delete(gone) => Change::Delete(shown_among(&old, gone)),
            Change::Move(gone, new) => Change::Move(shown_among(&old, gone), shown_among(now, new)),
        });
        let mut shown: Vec<Change> = shown.collect();
        let is_in = |rows: &[Row], number: usize| rows.iter().any(|row| row.number == number);
        let gone = (0..old.len()).filter(|&at| !is_in(now, old[at].number));
        shown.extend(gone.map(|at| Change::Delete(place_among(&old, at))));
        let new = (0..now.len()).filter(|&at| !is_in(&old, now[at].number));
        shown.extend(new.map(|at| Change::Insert(place_among(now, at))));
        extras.shown = extras.now.clone();
        shown
    })
}

/// Where a row that is only filled or read again shows, before the change that does it.
pub(in crate::apple::screens) fn shown_before(list: Id, place: Place) -> Place {
    shown_among(&of(list).shown, place)
}
