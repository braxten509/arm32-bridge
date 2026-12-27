//! Sections of a diffable data source that are outlines: their parents open and close.
//!
//! Used by `super::{register, sources, reordering}` and `collections` for the cells of a list. Uses
//! `super::{section_snapshot, sources}`, `shared` and `apple_objects::runtime`.
//!
//! Main parts, in order: the table, `register`, keeping outlines, applying one, opening and closing by a person,
//! and what a cell shows of it.

use super::section_snapshot::{flat, visible_in};
use super::snapshot::{values, Snapshot};
use super::sources::{self, current, plain, Way, COLLECTION};
use super::{agrees, answer_of};
use crate::apple::core_data::collections;
use crate::apple::screens::controls::helpers::get_id;
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::Copied;
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_set_object;
use crate::apple_objects::runtime::{self, Id, Sel};

/// A dictionary from section identifiers to their outlines.
const OUTLINES: &str = "sectionOutlines";

const CLASSES: &[Described] = &[Described {
    name: "UICollectionViewDiffableDataSourceSectionSnapshotHandlers",
    properties: &[
        ("shouldExpandItemHandler", Copied),
        ("willExpandItemHandler", Copied),
        ("shouldCollapseItemHandler", Copied),
        ("willCollapseItemHandler", Copied),
        ("snapshotForExpandingParentItemHandler", Copied),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named(COLLECTION),
        &[
            ("applySnapshot:toSection:animatingDifferences:", apply as usize),
            (
                "applySnapshot:toSection:animatingDifferences:completion:",
                apply_then as usize,
            ),
            ("snapshotForSection:", for_section as usize),
        ],
    );
}

// ----- Keeping outlines -----

fn outline(this: Id, section: Id) -> Id {
    match get_id(this, OUTLINES) {
        0 => 0,
        outlines => runtime::send(outlines, "objectForKey:", &[section]),
    }
}

/// Keeps a section's outline, or forgets it for 0.
fn keep(this: Id, section: Id, outline: Id) {
    if get_id(this, OUTLINES) == 0 {
        // Identifiers need not be copyable, as the keys of a dictionary are.
        let map = runtime::send(runtime::class_named("NSMapTable"), "strongToStrongObjectsMapTable", &[]);
        property_set_object(this, OUTLINES, map);
    }
    let outlines = get_id(this, OUTLINES);
    if outline == 0 {
        runtime::send(outlines, "removeObjectForKey:", &[section]);
    } else {
        runtime::send(outlines, "setObject:forKey:", &[outline, section]);
    }
}

fn is_same(first: &[Id], second: &[Id]) -> bool {
    let equal = |(&one, &two): (&Id, &Id)| super::identified::Key(one) == super::identified::Key(two);
    first.len() == second.len() && first.iter().zip(second).all(equal)
}

/// Keeps or trims the outlines of sections when a new flat snapshot is applied.
pub(super) fn follow(this: Id, new: &mut Snapshot) {
    let outlines = get_id(this, OUTLINES);
    if outlines == 0 {
        return;
    }
    let keys = runtime::send(runtime::send(outlines, "keyEnumerator", &[]), "allObjects", &[]);
    for section in collections::array_items(keys) {
        let Some(place) = new.section(section) else {
            keep(this, section, 0);
            continue;
        };
        let items = &new.items[place];
        let old = outline(this, section);
        let shown = visible_in(old);
        if is_same(items, &shown) {
            continue;
        }
        // If the new items are a subsequence of the visible outline items, delete only the removed ones.
        let mut cursor = 0;
        let mut removed = Vec::new();
        for &shown_item in &shown {
            if cursor < items.len() && super::identified::Key(items[cursor]) == super::identified::Key(shown_item) {
                cursor += 1;
            } else {
                removed.push(shown_item);
            }
        }
        if cursor == items.len() {
            let trimmed = counted::autorelease(runtime::send(old, "copy", &[]));
            let list = collections::array_autoreleased(&highest(old, &removed));
            runtime::send(trimmed, "deleteItems:", &[list]);
            if is_same(&visible_in(trimmed), items) {
                keep(this, section, trimmed);
                continue;
            }
        }
        keep(this, section, 0);
    }
}

/// Those of `items` that lie in none of the others: an item goes away with all that lie in it.
fn highest(outline: Id, items: &[Id]) -> Vec<Id> {
    let is_inside = |item: Id| {
        let above =
            |inner: &Id| Some(runtime::send(outline, "parentOfChildItem:", &[*inner])).filter(|&parent| parent != 0);
        let mut parents = std::iter::successors(above(&item), above);
        parents.any(|parent| {
            let same = |other: &Id| super::identified::Key(*other) == super::identified::Key(parent);
            items.iter().any(same)
        })
    };
    items.iter().copied().filter(|&item| !is_inside(item)).collect()
}

/// A person moved an item from one section to another or inside one.
pub(super) fn moved(this: Id, item: Id, sections: [usize; 2]) {
    for place in sections {
        let section = current(this).sections[place];
        let old = outline(this, section);
        if old == 0 {
            continue;
        }
        let new = counted::autorelease(runtime::send(old, "copy", &[]));
        let list = collections::array_autoreleased(&[item]);
        let mut parent = 0;
        if runtime::send(new, "containsItem:", &[item]) as u8 != 0 {
            parent = runtime::send(new, "parentOfChildItem:", &[item]);
            runtime::send(new, "deleteItems:", &[list]);
        }
        let items = &current(this).items[place];
        if let Some(at) = items.iter().position(|&other| other == item) {
            match (at.checked_sub(1).map(|before| items[before]), items.get(at + 1)) {
                (Some(before), _) if before == parent => {
                    match items.get(at + 1) {
                        Some(&next) => runtime::send(new, "insertItems:beforeItem:", &[list, next]),
                        None => runtime::send(new, "appendItems:intoParentItem:", &[list, parent]),
                    };
                }
                (Some(before), _) => {
                    runtime::send(new, "insertItems:afterItem:", &[list, before]);
                }
                (None, Some(&next)) => {
                    runtime::send(new, "insertItems:beforeItem:", &[list, next]);
                }
                (None, None) => {
                    runtime::send(new, "appendItems:", &[list]);
                }
            }
        }
        // What the outline would hide or show differently is no outline any more.
        let fits = is_same(&visible_in(new), items);
        keep(this, section, if fits { new } else { 0 });
    }
}

// ----- Applying one -----

extern "C-unwind" fn apply(this: Id, selector: Sel, new: Id, section: Id, animated: bool) {
    apply_then(this, selector, new, section, animated, 0);
}

extern "C-unwind" fn apply_then(this: Id, _: Sel, new: Id, section: Id, animated: bool, done: usize) {
    let outline = counted::autorelease(runtime::send(new, "copy", &[]));
    put(this, outline, section, animated, done);
}

fn put(this: Id, outline: Id, section: Id, animated: bool, done: usize) {
    let (mut sections, mut items) = (current(this).sections.clone(), current(this).items.clone());
    let place = current(this).section(section).unwrap_or(sections.len());
    if place == sections.len() {
        sections.push(section);
        items.push(Vec::new());
    }
    items[place] = visible_in(outline);
    // An item the outline takes from another section leaves that one.
    for (other, items) in items.iter_mut().enumerate() {
        if other != place {
            items.retain(|&item| runtime::send(outline, "containsItem:", &[item]) as u8 == 0);
        }
    }
    let new = plain(&sections, &items);
    keep(this, section, outline);
    follow(this, values(new));
    sources::show(this, new, Way::of(animated), done);
}

extern "C" fn for_section(this: Id, _: Sel, section: Id) -> Id {
    let made = match outline(this, section) {
        0 => {
            let place = current(this).section(section);
            flat(place.map_or(&[], |place| &current(this).items[place]))
        }
        outline => runtime::send(outline, "copy", &[]),
    };
    counted::autorelease(made)
}

// ----- Opening and closing by a person -----

/// The data source, item, section and outline a cell at a path shows; nothing where there is no outline.
fn at(view: Id, path: Id) -> Option<(Id, Id, Id, Id)> {
    let source = runtime::send(view, "dataSource", &[]);
    let class = runtime::class_named(COLLECTION);
    if source == 0 || path == 0 || runtime::send(source, "isKindOfClass:", &[class]) as u8 == 0 {
        return None;
    }
    let item = sources::item_at(source, path);
    let section = current(source)
        .sections
        .get(runtime::send(path, "section", &[]))
        .copied()?;
    let outline = outline(source, section);
    (item != 0 && outline != 0).then_some((source, item, section, outline))
}

/// Opens or closes the parent at a path, if the program lets a person do it.
pub(in crate::apple::screens::controls) fn toggle(view: Id, path: Id) {
    let Some((source, item, section, outline)) = at(view, path) else {
        return;
    };
    let opens = runtime::send(outline, "isExpanded:", &[item]) as u8 == 0;
    let handlers = runtime::send(source, "sectionSnapshotHandlers", &[]);
    let handler = |name: &'static str| if handlers == 0 { 0 } else { get_id(handlers, name) };
    let (should, will, message) = if opens {
        ("shouldExpandItemHandler", "willExpandItemHandler", "expandItems:")
    } else {
        ("shouldCollapseItemHandler", "willCollapseItemHandler", "collapseItems:")
    };
    if !agrees(handler(should), [item, 0, 0], true) {
        return;
    }
    if handler(will) != 0 {
        answer_of(handler(will), [item, 0, 0]);
    }
    let new = counted::autorelease(runtime::send(outline, "copy", &[]));
    let fill = handler("snapshotForExpandingParentItemHandler");
    if opens && fill != 0 {
        let children = runtime::send(new, "snapshotOfParentItem:includingParentItem:", &[item, 0]);
        let filled = answer_of(fill, [item, children, 0]);
        if filled != 0 {
            runtime::send(new, "replaceChildrenOfParentItem:withSnapshot:", &[item, filled]);
        }
    }
    runtime::send(new, message, &[collections::array_autoreleased(&[item])]);
    put(source, new, section, true, 0);
}

// ----- What a cell shows of it -----

/// How an item stands in its outline.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(in crate::apple::screens::controls) struct Standing {
    pub(in crate::apple::screens::controls) level: usize,
    pub(in crate::apple::screens::controls) open: bool,
}

pub(in crate::apple::screens::controls) fn level_at(view: Id, path: Id) -> Standing {
    let standing = at(view, path).map(|(_, item, _, outline)| Standing {
        level: runtime::send(outline, "levelOfItem:", &[item]),
        open: runtime::send(outline, "isExpanded:", &[item]) as u8 != 0,
    });
    standing.unwrap_or_default()
}
