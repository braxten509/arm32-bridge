//! `NSDiffableDataSourceSectionSnapshot`: the items of one section as an outline, whose parents can be closed.
//!
//! Used by `super::{register, sources, transactions}`. Uses `super::identified`, `core_data::{collections,
//! string}`, `shared` and `apple_objects::runtime`.
//!
//! The items are one list in the order of the outline, each with how deep it lies; the children of an item are the
//! deeper ones right after it.
//!
//! Main parts, in order: `Row` and `Outline`, `register`, making and copying, adding, removing, opening and
//! closing, parts as snapshots, and questions.

use super::identified::{repeated, Key, Places};
use super::{refuse, set_text, NOT_FOUND};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::object_dealloc;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CLASS: &str = "NSDiffableDataSourceSectionSnapshot";
/// Where the pointer to the values is: after the object's class pointer.
const VALUES_OFFSET: usize = 8;

#[derive(Clone, Copy, Debug)]
struct Row {
    /// Held by the snapshot.
    item: Id,
    level: usize,
    open: bool,
}

#[derive(Clone, Default)]
pub(super) struct Outline {
    rows: Vec<Row>,
    places: Option<Places>,
}

impl Outline {
    fn items(&self) -> Vec<Id> {
        self.rows.iter().map(|row| row.item).collect()
    }

    fn find(&mut self, item: Id) -> Option<usize> {
        let rows = &self.rows;
        let places = self.places.get_or_insert_with(|| {
            let items: Vec<Id> = rows.iter().map(|row| row.item).collect();
            Places::of(&items)
        });
        places.find(item)
    }

    /// Where what belongs to a row ends.
    fn end_of(&self, place: usize) -> usize {
        let level = self.rows[place].level;
        let deeper = self.rows[place + 1..].iter().take_while(|row| row.level > level);
        place + 1 + deeper.count()
    }

    fn parent_of(&self, place: usize) -> Option<usize> {
        let level = self.rows[place].level;
        (0..place).rev().find(|&other| self.rows[other].level < level)
    }

    fn put(&mut self, place: usize, rows: impl IntoIterator<Item = Row>) {
        self.places = None;
        self.rows.splice(place..place, rows);
    }

    fn is_visible(&self, place: usize) -> bool {
        let mut place = place;
        while let Some(parent) = self.parent_of(place) {
            if !self.rows[parent].open {
                return false;
            }
            place = parent;
        }
        true
    }

    /// Those that no closed parent hides.
    fn visible(&self) -> Vec<Id> {
        let mut hidden_below = usize::MAX;
        let mut visible = Vec::new();
        for row in &self.rows {
            if row.level > hidden_below {
                continue;
            }
            hidden_below = if row.open { usize::MAX } else { row.level };
            visible.push(row.item);
        }
        visible
    }
}

pub(super) fn register() {
    let class = define_class(CLASS, "NSObject", VALUES_OFFSET + 8);
    methods(
        class,
        &[
            ("copyWithZone:", copy as usize),
            ("dealloc", dealloc as usize),
            ("description", description as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("visualDescription", drawn as usize),
            ("appendItems:", append as usize),
            ("appendItems:intoParentItem:", append_into as usize),
            ("insertItems:beforeItem:", insert_before as usize),
            ("insertItems:afterItem:", insert_after as usize),
            ("deleteItems:", delete as usize),
            ("deleteAllItems", delete_all as usize),
            ("expandItems:", open as usize),
            ("collapseItems:", close as usize),
            ("replaceChildrenOfParentItem:withSnapshot:", replace_children as usize),
            ("insertSnapshot:beforeItem:", insert_snapshot_before as usize),
            ("insertSnapshot:afterItem:", insert_snapshot_after as usize),
            ("isExpanded:", is_open as usize),
            ("isVisible:", is_visible as usize),
            ("containsItem:", contains as usize),
            ("levelOfItem:", level_of as usize),
            ("indexOfItem:", index_of as usize),
            ("items", all_items as usize),
            ("expandedItems", open_items as usize),
            ("rootItems", root_items as usize),
            ("visibleItems", visible_items as usize),
            ("parentOfChildItem:", parent_of as usize),
            ("snapshotOfParentItem:", part as usize),
            ("snapshotOfParentItem:includingParentItem:", part_with_parent as usize),
        ],
    );
}

// ----- Making and copying -----

/// The values of a section snapshot. A program changes one only from one thread at a time.
fn values(object: Id) -> &'static mut Outline {
    unsafe {
        let slot = (object + VALUES_OFFSET) as *mut *mut Outline;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        &mut **slot
    }
}

/// A new object with these rows; the caller has it.
fn make(rows: &[Row]) -> Id {
    let made = runtime::send(runtime::send(runtime::class_named(CLASS), "alloc", &[]), "init", &[]);
    for row in rows {
        counted::retain(row.item);
    }
    values(made).rows = rows.to_vec();
    made
}

/// A new outline of these items without parents; the caller has it.
pub(super) fn flat(items: &[Id]) -> Id {
    let rows = items.iter().map(|&item| Row {
        item,
        level: 0,
        open: false,
    });
    make(&rows.collect::<Vec<_>>())
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    make(&values(this).rows)
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let slot = (this + VALUES_OFFSET) as *mut *mut Outline;
    unsafe {
        if !(*slot).is_null() {
            let values = Box::from_raw(*slot);
            *slot = std::ptr::null_mut();
            values.rows.iter().for_each(|row| counted::release(row.item));
        }
    }
    object_dealloc(this, selector);
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    string::hand_out(&format!("<{CLASS}: {this:#x}\ncount={}\n>", values(this).rows.len()))
}

/// The outline as text, one item in a line.
extern "C" fn drawn(this: Id, _: Sel) -> Id {
    let values = values(this);
    let mut text = format!("<{CLASS}: {this:#x}\n");
    for (place, row) in values.rows.iter().enumerate() {
        let sign = if row.open { '+' } else { '-' };
        let visible = if values.is_visible(place) { '*' } else { ' ' };
        let name = string::describe(row.item);
        text.push_str(&format!("{}{sign}{visible}{name}\n", "  ".repeat(row.level)));
    }
    text.push('>');
    string::hand_out(&text)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other || other == 0 {
        return this == other;
    }
    if runtime::send(other, "isKindOfClass:", &[runtime::class_named(CLASS)]) as u8 == 0 {
        return false;
    }
    let (first, second) = (&values(this).rows, &values(other).rows);
    let same = |one: &Row, two: &Row| (one.level, one.open) == (two.level, two.open) && Key(one.item) == Key(two.item);
    first.len() == second.len() && first.iter().zip(second).all(|(one, two)| same(one, two))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    values(this).rows.len()
}

// ----- Adding -----

fn known_with(this: Id, item: Id, message: &str) -> usize {
    values(this)
        .find(item)
        .unwrap_or_else(|| refuse(&format!("{message}: {}", string::describe(item))))
}

fn known(this: Id, item: Id) -> usize {
    known_with(this, item, "Item identifier does not exist in section snapshot")
}

/// Items that may be put in: different ones that are not there yet.
fn new_items(this: Id, items: &[Id]) {
    let mut again = repeated(items);
    again.extend(items.iter().filter(|&&item| values(this).find(item).is_some()));
    if !again.is_empty() {
        refuse(&format!(
            "Identifiers in a section snapshot must be unique. Duplicate item identifiers: {}",
            set_text(&again)
        ));
    }
}

fn add(this: Id, items: Id, place: usize, level: usize) {
    let items = collections::array_items(items);
    new_items(this, &items);
    let rows: Vec<Row> = items
        .into_iter()
        .map(|item| Row {
            item: counted::retain(item),
            level,
            open: false,
        })
        .collect();
    values(this).put(place, rows);
}

extern "C-unwind" fn append(this: Id, _: Sel, items: Id) {
    let place = values(this).rows.len();
    add(this, items, place, 0);
}

extern "C-unwind" fn append_into(this: Id, selector: Sel, items: Id, parent: Id) {
    if parent == 0 {
        return append(this, selector, items);
    }
    let parent = known_with(
        this,
        parent,
        "Parent item identifier does not exist in section snapshot",
    );
    let (place, level) = (values(this).end_of(parent), values(this).rows[parent].level + 1);
    add(this, items, place, level);
}

extern "C-unwind" fn insert_before(this: Id, _: Sel, items: Id, beside: Id) {
    let place = known_with(
        this,
        beside,
        "Item identifier to insert before does not exist in section snapshot",
    );
    let level = values(this).rows[place].level;
    add(this, items, place, level);
}

extern "C-unwind" fn insert_after(this: Id, _: Sel, items: Id, beside: Id) {
    let beside = known_with(
        this,
        beside,
        "Item identifier to insert after does not exist in section snapshot",
    );
    let (place, level) = (values(this).end_of(beside), values(this).rows[beside].level);
    add(this, items, place, level);
}

fn insert_rows(this: Id, snapshot: Id, place: usize, level: usize) {
    if snapshot == 0 {
        return;
    }
    let rows = values(snapshot).rows.clone();
    new_items(this, &rows.iter().map(|row| row.item).collect::<Vec<_>>());
    let deeper = rows.into_iter().map(|row| Row {
        item: counted::retain(row.item),
        level: row.level + level,
        open: row.open,
    });
    values(this).put(place, deeper.collect::<Vec<_>>());
}

extern "C-unwind" fn insert_snapshot_before(this: Id, _: Sel, snapshot: Id, beside: Id) {
    let place = known_with(
        this,
        beside,
        "Item identifier to insert before does not exist in section snapshot",
    );
    let level = values(this).rows[place].level;
    insert_rows(this, snapshot, place, level);
}

extern "C-unwind" fn insert_snapshot_after(this: Id, _: Sel, snapshot: Id, beside: Id) -> Id {
    let beside_place = known_with(
        this,
        beside,
        "Item identifier to insert after does not exist in section snapshot",
    );
    let level = values(this).rows[beside_place].level;
    let place = values(this).end_of(beside_place);
    let inserted = if snapshot == 0 { 0 } else { values(snapshot).rows.len() };
    insert_rows(this, snapshot, place, level);
    values(this).rows.get(place + inserted).map_or(0, |row| row.item)
}

// ----- Removing -----

fn remove(this: Id, from: usize, end: usize) {
    let values = values(this);
    values.places = None;
    for row in values.rows.drain(from..end) {
        counted::autorelease(row.item);
    }
}

/// Removes items with everything below them.
extern "C-unwind" fn delete(this: Id, _: Sel, items: Id) {
    for item in collections::array_items(items) {
        let Some(place) = values(this).find(item) else {
            refuse(&format!("Failed to find index of item {}", string::describe(item)));
        };
        let end = values(this).end_of(place);
        remove(this, place, end);
    }
}

extern "C" fn delete_all(this: Id, _: Sel) {
    let end = values(this).rows.len();
    remove(this, 0, end);
}

extern "C-unwind" fn replace_children(this: Id, _: Sel, parent: Id, snapshot: Id) {
    let place = known_with(
        this,
        parent,
        "Parent item identifier does not exist in section snapshot",
    );
    let (end, level) = (values(this).end_of(place), values(this).rows[place].level);
    remove(this, place + 1, end);
    insert_rows(this, snapshot, place + 1, level + 1);
}

// ----- Opening and closing -----

fn put_open(this: Id, items: Id, open: bool) {
    for item in collections::array_items(items) {
        if let Some(place) = values(this).find(item) {
            values(this).rows[place].open = open;
        }
    }
}

extern "C" fn open(this: Id, _: Sel, items: Id) {
    put_open(this, items, true);
}

extern "C" fn close(this: Id, _: Sel, items: Id) {
    put_open(this, items, false);
}

// ----- Parts as snapshots -----

extern "C-unwind" fn part(this: Id, selector: Sel, parent: Id) -> Id {
    part_with_parent(this, selector, parent, false)
}

extern "C-unwind" fn part_with_parent(this: Id, _: Sel, parent: Id, including: bool) -> Id {
    let place = known_with(
        this,
        parent,
        "Parent item identifier does not exist in section snapshot",
    );
    let values = values(this);
    let from = place + usize::from(!including);
    let level = values.rows[place].level + usize::from(!including);
    let rows = values.rows[from..values.end_of(place)].iter();
    let rows: Vec<Row> = rows
        .map(|row| Row {
            level: row.level - level,
            ..*row
        })
        .collect();
    counted::autorelease(make(&rows))
}

// ----- Questions -----

extern "C-unwind" fn is_open(this: Id, _: Sel, item: Id) -> bool {
    values(this).rows[known(this, item)].open
}

extern "C-unwind" fn is_visible(this: Id, _: Sel, item: Id) -> bool {
    values(this).is_visible(known(this, item))
}

extern "C" fn contains(this: Id, _: Sel, item: Id) -> bool {
    values(this).find(item).is_some()
}

extern "C-unwind" fn level_of(this: Id, _: Sel, item: Id) -> usize {
    values(this).rows[known(this, item)].level
}

extern "C" fn index_of(this: Id, _: Sel, item: Id) -> usize {
    values(this).find(item).unwrap_or(NOT_FOUND)
}

extern "C" fn all_items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&values(this).items())
}

fn chosen(this: Id, wanted: impl Fn(&Row) -> bool) -> Id {
    let rows = values(this).rows.iter().filter(|row| wanted(row));
    collections::array_autoreleased(&rows.map(|row| row.item).collect::<Vec<_>>())
}

extern "C" fn open_items(this: Id, _: Sel) -> Id {
    chosen(this, |row| row.open)
}

extern "C" fn root_items(this: Id, _: Sel) -> Id {
    chosen(this, |row| row.level == 0)
}

extern "C" fn visible_items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&values(this).visible())
}

extern "C-unwind" fn parent_of(this: Id, _: Sel, item: Id) -> Id {
    let place = known_with(this, item, "Child item identifier does not exist in section snapshot");
    let values = values(this);
    values.parent_of(place).map_or(0, |parent| values.rows[parent].item)
}

/// The items on screen, for the data source.
pub(super) fn visible_in(snapshot: Id) -> Vec<Id> {
    values(snapshot).visible()
}
