//! `NSDiffableDataSourceSnapshot`: sections and their items, named by identifiers that are all different.
//!
//! Used by `super::{register, changing, sources, transactions, reordering}`. Uses `super::identified`,
//! `core_data::{collections, string}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Snapshot`, `register`, making and copying, questions, items, sections, and what was
//! reloaded.

use super::identified::{drop_all, keep_all, repeated, Places};
use super::{refuse, set_text, NOT_FOUND};
use crate::apple::core_data::{collections, string};
use crate::apple::screens::controls::helpers::object_dealloc;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

pub(super) const CLASS: &str = "NSDiffableDataSourceSnapshot";
/// Where the pointer to the values is: after the object's class pointer.
const VALUES_OFFSET: usize = 8;

/// The object holds every identifier in it once for each list it is in.
#[derive(Clone, Default)]
pub(super) struct Snapshot {
    pub(super) sections: Vec<Id>,
    pub(super) items: Vec<Vec<Id>>,
    pub(super) reloaded_sections: Vec<Id>,
    pub(super) reloaded: Vec<Id>,
    pub(super) refilled: Vec<Id>,
    section_places: Option<Places>,
    /// Which section each item is in.
    homes: Option<Places>,
}

impl Snapshot {
    /// These sections with these items, and nothing to reload.
    pub(super) fn with(sections: &[Id], items: &[Vec<Id>]) -> Self {
        Snapshot {
            sections: sections.to_vec(),
            items: items.to_vec(),
            ..Snapshot::default()
        }
    }

    pub(super) fn section(&mut self, identifier: Id) -> Option<usize> {
        let sections = &self.sections;
        let places = self.section_places.get_or_insert_with(|| Places::of(sections));
        places.find(identifier)
    }

    pub(super) fn home(&mut self, item: Id) -> Option<usize> {
        let items = &self.items;
        let homes = self.homes.get_or_insert_with(|| {
            let mut homes = Places::default();
            for (section, items) in items.iter().enumerate() {
                items.iter().for_each(|&item| homes.add(item, section));
            }
            homes
        });
        homes.find(item)
    }

    /// Section and place of an item.
    pub(super) fn place(&mut self, item: Id) -> Option<(usize, usize)> {
        let section = self.home(item)?;
        let known = super::identified::Key(item);
        let found = self.items[section]
            .iter()
            .position(|&other| super::identified::Key(other) == known);
        found.map(|place| (section, place))
    }

    fn all_items(&self) -> Vec<Id> {
        self.items.concat()
    }

    fn lists(&self) -> impl Iterator<Item = &Vec<Id>> {
        let named = [&self.sections, &self.reloaded_sections, &self.reloaded, &self.refilled];
        self.items.iter().chain(named)
    }

    /// Takes an item out of its place; the caller has its count then.
    fn take(&mut self, item: Id) -> Option<Id> {
        let (section, place) = self.place(item)?;
        self.homes = None;
        Some(self.items[section].remove(place))
    }

    pub(super) fn counts(&self) -> Vec<usize> {
        self.items.iter().map(Vec::len).collect()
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
            ("numberOfItems", number_of_items as usize),
            ("numberOfSections", number_of_sections as usize),
            ("sectionIdentifiers", section_identifiers as usize),
            ("itemIdentifiers", item_identifiers as usize),
            ("reloadedSectionIdentifiers", reloaded_sections as usize),
            ("reloadedItemIdentifiers", reloaded_items as usize),
            ("reconfiguredItemIdentifiers", refilled_items as usize),
            ("numberOfItemsInSection:", number_in_section as usize),
            ("itemIdentifiersInSectionWithIdentifier:", items_in_section as usize),
            (
                "sectionIdentifierForSectionContainingItemIdentifier:",
                section_of_item as usize,
            ),
            ("indexOfItemIdentifier:", index_of_item as usize),
            ("indexOfSectionIdentifier:", index_of_section as usize),
            ("appendItemsWithIdentifiers:", append_items as usize),
            (
                "appendItemsWithIdentifiers:intoSectionWithIdentifier:",
                append_items_into as usize,
            ),
            (
                "insertItemsWithIdentifiers:beforeItemWithIdentifier:",
                insert_items_before as usize,
            ),
            (
                "insertItemsWithIdentifiers:afterItemWithIdentifier:",
                insert_items_after as usize,
            ),
            ("deleteItemsWithIdentifiers:", delete_items as usize),
            ("deleteAllItems", delete_all as usize),
            (
                "moveItemWithIdentifier:beforeItemWithIdentifier:",
                move_item_before as usize,
            ),
            (
                "moveItemWithIdentifier:afterItemWithIdentifier:",
                move_item_after as usize,
            ),
            ("reloadItemsWithIdentifiers:", reload_items as usize),
            ("reconfigureItemsWithIdentifiers:", refill_items as usize),
            ("appendSectionsWithIdentifiers:", append_sections as usize),
            (
                "insertSectionsWithIdentifiers:beforeSectionWithIdentifier:",
                insert_sections_before as usize,
            ),
            (
                "insertSectionsWithIdentifiers:afterSectionWithIdentifier:",
                insert_sections_after as usize,
            ),
            ("deleteSectionsWithIdentifiers:", delete_sections as usize),
            (
                "moveSectionWithIdentifier:beforeSectionWithIdentifier:",
                move_section_before as usize,
            ),
            (
                "moveSectionWithIdentifier:afterSectionWithIdentifier:",
                move_section_after as usize,
            ),
            ("reloadSectionsWithIdentifiers:", reload_sections as usize),
        ],
    );
}

// ----- Making and copying -----

/// The values of a snapshot. A program changes one only from one thread at a time.
pub(super) fn values(object: Id) -> &'static mut Snapshot {
    unsafe {
        let slot = (object + VALUES_OFFSET) as *mut *mut Snapshot;
        if (*slot).is_null() {
            *slot = Box::into_raw(Box::default());
        }
        &mut **slot
    }
}

/// A new snapshot object with a copy of these values; the caller has it.
pub(super) fn make(snapshot: &Snapshot) -> Id {
    let made = runtime::send(runtime::send(runtime::class_named(CLASS), "alloc", &[]), "init", &[]);
    snapshot.lists().for_each(|list| keep_all(list));
    *values(made) = snapshot.clone();
    made
}

extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    make(values(this))
}

extern "C" fn dealloc(this: Id, selector: Sel) {
    let slot = (this + VALUES_OFFSET) as *mut *mut Snapshot;
    unsafe {
        if !(*slot).is_null() {
            let values = Box::from_raw(*slot);
            *slot = std::ptr::null_mut();
            values.lists().for_each(|list| drop_all(list));
        }
    }
    object_dealloc(this, selector);
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let values = values(this);
    let counts: Vec<String> = values.items.iter().map(|items| items.len().to_string()).collect();
    let mut text = format!(
        "<{CLASS} {this:#x}: numberOfSections:{} numberOfItems:{}; generation=00000000-0000-0000-0000-000000000000; \
         sectionCounts=<_UIDataSourceSnapshotter: {this:#x}; {} sections with item counts: [{}] >",
        values.sections.len(),
        values.all_items().len(),
        values.sections.len(),
        counts.join(", "),
    );
    for (&section, items) in values.sections.iter().zip(&values.items) {
        let names: Vec<String> = items.iter().map(|&item| string::describe(item)).collect();
        text.push_str(&format!("\n[{}: {{{}}}]", string::describe(section), names.join(", ")));
    }
    text.push('>');
    string::hand_out(&text)
}

fn same(first: &[Id], second: &[Id]) -> bool {
    let keys = |list: &[Id]| {
        list.iter()
            .map(|&item| super::identified::Key(item))
            .collect::<Vec<_>>()
    };
    first.len() == second.len() && keys(first) == keys(second)
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other || other == 0 {
        return this == other;
    }
    let class = runtime::class_named(CLASS);
    if runtime::send(other, "isKindOfClass:", &[class]) as u8 == 0 {
        return false;
    }
    let (first, second) = (values(this), values(other));
    first.items.len() == second.items.len() && first.lists().zip(second.lists()).all(|(one, two)| same(one, two))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    let values = values(this);
    values.sections.len() ^ values.all_items().len() << 4
}

// ----- Questions -----

extern "C" fn number_of_items(this: Id, _: Sel) -> usize {
    values(this).items.iter().map(Vec::len).sum()
}

extern "C" fn number_of_sections(this: Id, _: Sel) -> usize {
    values(this).sections.len()
}

extern "C" fn section_identifiers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&values(this).sections)
}

extern "C" fn item_identifiers(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&values(this).all_items())
}

extern "C" fn reloaded_sections(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&values(this).reloaded_sections)
}

extern "C" fn reloaded_items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&values(this).reloaded)
}

extern "C" fn refilled_items(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&values(this).refilled)
}

/// The section of an identifier; a wrong one ends the program like on an iPhone.
fn known_section_query(this: Id, identifier: Id) -> usize {
    let found = values(this).section(identifier);
    found.unwrap_or_else(|| {
        refuse(
            "Section identifier was not found. You can verify the section exists by calling the \
             indexOfSectionIdentifier API (which has O(1) performance)",
        )
    })
}

fn known_section_param(this: Id, identifier: Id, parameter: &str) -> usize {
    let found = values(this).section(identifier);
    found.unwrap_or_else(|| refuse(&format!("Invalid parameter not satisfying: {parameter} != NSNotFound")))
}

fn known_item_param(this: Id, item: Id, parameter: &str) -> (usize, usize) {
    let found = values(this).place(item);
    found.unwrap_or_else(|| refuse(&format!("Invalid parameter not satisfying: {parameter} != NSNotFound")))
}

extern "C-unwind" fn number_in_section(this: Id, _: Sel, section: Id) -> usize {
    let section = known_section_query(this, section);
    values(this).items[section].len()
}

extern "C-unwind" fn items_in_section(this: Id, _: Sel, section: Id) -> Id {
    let section = known_section_query(this, section);
    collections::array_autoreleased(&values(this).items[section])
}

extern "C" fn section_of_item(this: Id, _: Sel, item: Id) -> Id {
    let values = values(this);
    values.home(item).map_or(0, |section| values.sections[section])
}

extern "C" fn index_of_item(this: Id, _: Sel, item: Id) -> usize {
    let values = values(this);
    match values.place(item) {
        Some((section, place)) => values.items[..section].iter().map(Vec::len).sum::<usize>() + place,
        None => NOT_FOUND,
    }
}

extern "C" fn index_of_section(this: Id, _: Sel, section: Id) -> usize {
    values(this).section(section).unwrap_or(NOT_FOUND)
}

// ----- Items -----

/// The identifiers of a list that may be put in: all different ones.
fn different(list: Id, what: &str) -> Vec<Id> {
    let list = collections::array_items(list);
    let again = repeated(&list);
    if !again.is_empty() {
        refuse(&format!(
            "Fatal: supplied {what} identifiers are not unique. Duplicate identifiers: {}",
            set_text(&again)
        ));
    }
    list
}

/// Takes out what is there already, as it moves to the new place, and holds what is new.
fn ready(this: Id, items: &[Id]) {
    keep_all(items);
    let values = values(this);
    for &item in items {
        if let Some(old) = values.take(item) {
            counted::autorelease(old);
        }
    }
}

extern "C-unwind" fn append_items(this: Id, _: Sel, items: Id) {
    let Some(last) = values(this).sections.len().checked_sub(1) else {
        refuse("There are currently no sections in the data source. Please add a section first.")
    };
    append(this, items, last);
}

extern "C-unwind" fn append_items_into(this: Id, _: Sel, items: Id, section: Id) {
    let section = known_section_param(this, section, "section");
    append(this, items, section);
}

fn append(this: Id, items: Id, section: usize) {
    let items = different(items, "item");
    ready(this, &items);
    let values = values(this);
    // Known places stay right when something is added at the end of a section.
    if let Some(homes) = &mut values.homes {
        items.iter().for_each(|&item| homes.add(item, section));
    }
    values.items[section].extend(items);
}

fn insert(this: Id, items: Id, beside: Id, after: usize) {
    known_item_param(this, beside, "section");
    let items = different(items, "item");
    let beside = super::identified::Key(beside);
    if items.iter().any(|&item| super::identified::Key(item) == beside) {
        let dest = string::describe(beside.0);
        let names: Vec<String> = items.iter().map(|&item| string::describe(item)).collect();
        refuse(&format!(
            "Invalid update: destination for insertion operation [{dest}] is in the insertion identifier list for \
             update: <_UIDiffableDataSourceUpdate {this:#x} - action: INS; destinationIdentifier:{dest}; \
             destIsSection: 0; identifiers: [{}]>.",
            names.join(", ")
        ));
    }
    ready(this, &items);
    let (section, place) = known_item_param(this, beside.0, "section");
    let values = values(this);
    values.homes = None;
    let place = place + after;
    values.items[section].splice(place..place, items);
}

extern "C-unwind" fn insert_items_before(this: Id, _: Sel, items: Id, beside: Id) {
    insert(this, items, beside, 0);
}

extern "C-unwind" fn insert_items_after(this: Id, _: Sel, items: Id, beside: Id) {
    insert(this, items, beside, 1);
}

extern "C" fn delete_items(this: Id, _: Sel, items: Id) {
    let values = values(this);
    for item in collections::array_items(items) {
        if let Some(gone) = values.take(item) {
            counted::autorelease(gone);
        }
    }
}

extern "C" fn delete_all(this: Id, _: Sel) {
    let values = values(this);
    let sections = std::mem::take(&mut values.sections);
    let items = std::mem::take(&mut values.items);
    values.section_places = None;
    values.homes = None;
    for section in sections {
        counted::autorelease(section);
    }
    for list in items {
        for item in list {
            counted::autorelease(item);
        }
    }
}

fn move_item(this: Id, item: Id, beside: Id, after: usize) {
    known_item_param(this, item, "fromIndex");
    known_item_param(this, beside, "toIndex");
    if super::identified::Key(item) == super::identified::Key(beside) {
        let desc = string::describe(item);
        refuse(&format!(
            "Invalid update: destination for item move is the same as the source [{desc}] for update: \
             <_UIDiffableDataSourceUpdate {this:#x} - action: MOV; destinationIdentifier:{desc}; destIsSection: 0; \
             identifiers: [{desc}]>."
        ));
    }
    let values = values(this);
    let Some(item) = values.take(item) else {
        return;
    };
    let (section, place) = known_item_param(this, beside, "toIndex");
    values.homes = None;
    values.items[section].insert(place + after, item);
}

extern "C-unwind" fn move_item_before(this: Id, _: Sel, item: Id, beside: Id) {
    move_item(this, item, beside, 0);
}

extern "C-unwind" fn move_item_after(this: Id, _: Sel, item: Id, beside: Id) {
    move_item(this, item, beside, 1);
}

// ----- Sections -----

extern "C-unwind" fn append_sections(this: Id, _: Sel, sections: Id) {
    let place = values(this).sections.len();
    add_sections(this, sections, place);
}

fn add_sections(this: Id, sections: Id, place: usize) {
    let sections = different(sections, "section");
    let there: Vec<Id> = sections
        .iter()
        .copied()
        .filter(|&section| values(this).section(section).is_some())
        .collect();
    if !there.is_empty() {
        let names: Vec<String> = there.iter().map(|&section| string::describe(section)).collect();
        let plural = if there.len() == 1 { "" } else { "s" };
        let verb = if there.len() == 1 { "exists" } else { "exist" };
        refuse(&format!(
            "Diffable data source detected an attempt to insert or append {} section identifier{plural} that already \
             {verb} in the snapshot. Identifiers in a snapshot must be unique. Section identifier{plural} that \
             already {verb}: {}",
            there.len(),
            names.join(", ")
        ));
    }
    keep_all(&sections);
    let values = values(this);
    values.section_places = None;
    if place < values.sections.len() {
        values.homes = None;
    }
    values.items.splice(place..place, vec![Vec::new(); sections.len()]);
    values.sections.splice(place..place, sections);
}

extern "C-unwind" fn insert_sections_before(this: Id, _: Sel, sections: Id, beside: Id) {
    let place = known_section_param(this, beside, "insertIndex");
    add_sections(this, sections, place);
}

extern "C-unwind" fn insert_sections_after(this: Id, _: Sel, sections: Id, beside: Id) {
    let place = known_section_param(this, beside, "insertIndex");
    add_sections(this, sections, place + 1);
}

fn take_section(this: Id, place: usize) -> (Id, Vec<Id>) {
    let values = values(this);
    values.section_places = None;
    values.homes = None;
    (values.sections.remove(place), values.items.remove(place))
}

extern "C" fn delete_sections(this: Id, _: Sel, sections: Id) {
    for section in collections::array_items(sections) {
        let Some(place) = values(this).section(section) else {
            continue;
        };
        let (section, items) = take_section(this, place);
        for gone in items.into_iter().chain([section]) {
            counted::autorelease(gone);
        }
    }
}

fn move_section(this: Id, section: Id, beside: Id, after: usize) {
    let from = known_section_param(this, section, "fromSection");
    if from == known_section_param(this, beside, "toSection") {
        let desc = string::describe(section);
        refuse(&format!(
            "Invalid update: destination for section move is the same as the source [{desc}] for update: \
             <_UIDiffableDataSourceUpdate {this:#x} - action: MOV; destinationIdentifier:{desc}; destIsSection: 0; \
             identifiers: [{desc}]>."
        ));
    }
    let (section, items) = take_section(this, from);
    let place = known_section_param(this, beside, "toSection") + after;
    let values = values(this);
    values.section_places = None;
    values.sections.insert(place, section);
    values.items.insert(place, items);
}

extern "C-unwind" fn move_section_before(this: Id, _: Sel, section: Id, beside: Id) {
    move_section(this, section, beside, 0);
}

extern "C-unwind" fn move_section_after(this: Id, _: Sel, section: Id, beside: Id) {
    move_section(this, section, beside, 1);
}

// ----- What was reloaded -----

/// Adds identifiers that are not in a list yet.
fn note(list: &mut Vec<Id>, new: &[Id]) {
    let known = Places::of(list);
    for &identifier in new {
        if known.find(identifier).is_none() {
            list.push(counted::retain(identifier));
        }
    }
}

extern "C-unwind" fn reload_items(this: Id, _: Sel, items: Id) {
    let items = different(items, "item");
    note(&mut values(this).reloaded, &items);
    for &item in &items {
        if values(this).home(item).is_none() {
            refuse(&format!(
                "Attempted to reload item identifier that does not exist in the snapshot: {}",
                string::describe(item)
            ));
        }
    }
}

extern "C-unwind" fn refill_items(this: Id, _: Sel, items: Id) {
    let items = different(items, "item");
    note(&mut values(this).refilled, &items);
    for &item in &items {
        if values(this).home(item).is_none() {
            refuse(&format!(
                "Attempted to reconfigure item identifier that does not exist in the snapshot: {}",
                string::describe(item)
            ));
        }
    }
}

extern "C-unwind" fn reload_sections(this: Id, _: Sel, sections: Id) {
    let sections = different(sections, "section");
    note(&mut values(this).reloaded_sections, &sections);
    for &section in &sections {
        if values(this).section(section).is_none() {
            refuse(&format!(
                "Attempted to reload section identifier that does not exist in the snapshot: {}",
                string::describe(section)
            ));
        }
    }
}

/// Once shown, nothing is to be reloaded any more.
pub(super) fn forget_reloaded(snapshot: &mut Snapshot) {
    for list in [
        &mut snapshot.reloaded_sections,
        &mut snapshot.reloaded,
        &mut snapshot.refilled,
    ] {
        drop_all(&std::mem::take(list));
    }
}
