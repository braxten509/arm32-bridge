//! What happens to objects that somebody else saved too, by the context's merge policy.
//!
//! Used by `super::{saving, unique}`. Uses `super::{merging, saving, shapes, state}`.
//!
//! The rules are those measured on Apple's system. One that was deleted there is gone here too, unless this side
//! overwrites; one that is deleted here is deleted, unless this side rolls back.
//!
//! Main parts, in order: `Settled` (what the save has to do to the objects afterwards), `settle`, and `Hand`, which
//! changes the values that are on their way to a store.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use super::merging::Policy;
use super::saving::Going;
use super::shapes::{Model, Sort};
use super::state::{state, Cell, Key};
use crate::apple_objects::runtime::Id;

/// What settling did to objects, besides changing what is saved.
#[derive(Default)]
pub(super) struct Settled {
    /// Fields that get the value that was saved.
    pub(super) overruled: HashMap<Key, BTreeSet<usize>>,
    /// Objects that are again as the store has them.
    pub(super) back: Vec<Key>,
    /// Objects that are no more, without having been deleted by this save.
    pub(super) gone: Vec<Key>,
    /// Saved objects that had to make room.
    pub(super) deleted: Vec<Key>,
}

/// Brings objects somebody else saved meanwhile in line with the store; false if the policy forbids it.
pub(super) fn settle(going: &mut Vec<Going>, keys: &[Key], policy: Policy, settled: &mut Settled) -> bool {
    let mut open: HashSet<Key> = keys.iter().copied().collect();
    // Deleted on both sides: that is no conflict.
    going.retain(|one| {
        let is_over = one.cells.is_none() && open.contains(&one.key) && state().stored_row(one.key).is_none();
        if is_over {
            open.remove(&one.key);
        }
        !is_over
    });
    if policy == Policy::Error {
        return open.is_empty();
    }
    let mut dropped: HashSet<Key> = HashSet::new();
    for one in going.iter_mut().filter(|one| open.contains(&one.key)) {
        let there = state().stored_row(one.key);
        let Some(there) = there else {
            if policy != Policy::Overwrite {
                crate::log!("Core Data: object {} was deleted by somebody else", one.key);
                settled.gone.push(one.key);
                dropped.insert(one.key);
            }
            one.seen = None;
            continue;
        };
        if policy == Policy::Rollback {
            settled.back.push(one.key);
            dropped.insert(one.key);
            continue;
        }
        for (place, cell) in one.cells.iter_mut().flatten().enumerate() {
            let mine = one.changed.contains(&place);
            let seen = one.seen.as_ref();
            let theirs = seen.is_none_or(|seen| seen.cells[place] != there.cells[place]);
            let is_theirs = match policy {
                Policy::ObjectWins => !mine,
                Policy::StoreWins => !mine || theirs,
                Policy::Overwrite | Policy::Error | Policy::Rollback => false,
            };
            if is_theirs {
                *cell = there.cells[place].clone();
                settled.overruled.entry(one.key).or_default().insert(place);
            }
        }
        one.seen = Some(there);
    }
    going.retain(|one| !dropped.contains(&one.key));
    true
}

/// Changes values on their way to a store, also of objects that weren't part of the save so far.
pub(super) struct Hand<'all> {
    pub(super) model: &'all Model,
    pub(super) going: &'all mut Vec<Going>,
    settled: &'all mut Settled,
    context: Id,
    /// Where each object is in `going`.
    at: HashMap<Key, usize>,
    has_one_way_links: bool,
}

impl<'all> Hand<'all> {
    pub(super) fn new(
        context: Id,
        model: &'all Model,
        going: &'all mut Vec<Going>,
        settled: &'all mut Settled,
    ) -> Hand<'all> {
        let at = going.iter().enumerate().map(|(at, one)| (one.key, at)).collect();
        let mut fields = model.shapes.iter().flat_map(|shape| &shape.fields);
        Hand {
            has_one_way_links: fields.any(|field| field.link().is_some_and(|link| link.inverse.is_none())),
            model,
            going,
            settled,
            context,
            at,
        }
    }

    /// Where an object's values are, which are taken from its store if it wasn't to be saved.
    fn place_of(&mut self, key: Key) -> Option<usize> {
        if let Some(&at) = self.at.get(&key) {
            return Some(at).filter(|&at| self.going[at].cells.is_some());
        }
        let state = state();
        let row = state.stored_row(key)?;
        let known = state.contexts.get(&self.context);
        let object = known.and_then(|known| known.registered.get(&key).copied());
        self.at.insert(key, self.going.len());
        self.going.push(Going {
            object: object.unwrap_or(0),
            key,
            shape: row.shape,
            cells: Some(row.cells.clone()),
            seen: Some(row),
            changed: Vec::new(),
        });
        Some(self.going.len() - 1)
    }

    fn change(&mut self, key: Key, place: usize, change: impl FnOnce(&Cell) -> Cell) {
        let Some(at) = self.place_of(key) else {
            return;
        };
        let one = &mut self.going[at];
        let Some(cell) = one.cells.as_mut().and_then(|cells| cells.get_mut(place)) else {
            return;
        };
        let new = change(cell);
        if new != *cell {
            *cell = new;
            if !one.changed.contains(&place) {
                one.changed.push(place);
            }
            self.settled.overruled.entry(key).or_default().insert(place);
        }
    }

    /// The place of a relationship's other end in the object at that end.
    fn way_back(&mut self, other: Key, inverse: Option<&String>) -> Option<usize> {
        self.field_of(other, inverse?)
    }

    /// The place of a field in an object of whatever kind.
    fn field_of(&mut self, key: Key, name: &str) -> Option<usize> {
        let at = self.place_of(key)?;
        self.model.shapes[self.going[at].shape].place(name)
    }

    /// Has everything that names `from` name `to` instead, or nothing. With `with_single` also the one object that
    /// `from` itself names goes over; its lists always do.
    pub(super) fn pass_on_links(&mut self, from: Key, to: Option<Key>, with_single: bool) {
        let Some(at) = self.place_of(from) else {
            return;
        };
        let model = self.model;
        let cells = self.going[at].cells.clone().unwrap_or_default();
        for (field, cell) in model.shapes[self.going[at].shape].fields.iter().zip(cells) {
            let Some(link) = field.link() else {
                continue;
            };
            let others = match cell {
                Cell::One(key) => vec![key],
                Cell::Many(list) => list.to_vec(),
                _ => continue,
            };
            let heir = to.filter(|_| link.many || with_single);
            for other in others.into_iter().filter(|&other| other != from) {
                if let Some(back) = self.way_back(other, link.inverse.as_ref()) {
                    self.change(other, back, |cell| replaced(cell, from, heir));
                }
                // The heir may be of another kind, with its fields in other places.
                if let Some((heir, place)) = heir.and_then(|heir| Some((heir, self.field_of(heir, &field.name)?))) {
                    self.change(heir, place, |cell| added(cell, other, link.many));
                }
            }
        }
        if self.has_one_way_links {
            for at in 0..self.going.len() {
                let count = self.going[at].cells.as_ref().map_or(0, Vec::len);
                for place in 0..count {
                    self.change(self.going[at].key, place, |cell| replaced(cell, from, to));
                }
            }
        }
    }

    /// Gives `to` all the values of `from` it has fields for, and what is linked to it.
    pub(super) fn pass_on_everything(&mut self, from: Key, to: Key) {
        let (Some(source), Some(target)) = (self.place_of(from), self.place_of(to)) else {
            return;
        };
        let model = self.model;
        let values = self.going[source].cells.clone().unwrap_or_default();
        let before = self.going[target].cells.clone().unwrap_or_default();
        let source = &model.shapes[self.going[source].shape];
        let fields = model.shapes[self.going[target].shape].fields.iter().enumerate();
        for ((place, field), before) in fields.zip(before) {
            let Some(value) = source.place(&field.name).and_then(|place| values.get(place)) else {
                continue;
            };
            match &field.sort {
                Sort::Attribute { .. } => self.change(to, place, |_| value.clone()),
                Sort::Link(link) if !link.many => {
                    if let Cell::One(other) = before {
                        if let Some(back) = self.way_back(other, link.inverse.as_ref()) {
                            self.change(other, back, |cell| replaced(cell, to, None));
                        }
                    }
                    self.change(to, place, |_| Cell::Nothing);
                }
                _ => {}
            }
        }
        self.pass_on_links(from, Some(to), true);
    }

    /// Takes a new object out of the save.
    pub(super) fn drop_new(&mut self, key: Key) {
        if let Some(&at) = self.at.get(&key) {
            self.going[at].cells = None;
            self.settled.gone.push(key);
        }
    }

    /// Leaves a saved object as its store has it.
    pub(super) fn put_back(&mut self, key: Key) {
        if let Some(&at) = self.at.get(&key) {
            self.going[at].cells = None;
            self.going[at].seen = None;
            self.settled.back.push(key);
        }
    }

    /// Deletes a saved object.
    pub(super) fn delete(&mut self, key: Key) {
        if let Some(at) = self.place_of(key) {
            self.going[at].cells = None;
            self.settled.deleted.push(key);
        }
    }

    /// Ends the changes: what isn't to be saved after all is no longer on its way.
    pub(super) fn finish(self) {
        self.going.retain(|one| one.cells.is_some() || one.seen.is_some());
        let settled = self.settled;
        for key in settled.gone.iter().chain(&settled.back).chain(&settled.deleted) {
            settled.overruled.remove(key);
        }
    }
}

/// A link that names `to`, or nothing, where it named `from`.
fn replaced(cell: &Cell, from: Key, to: Option<Key>) -> Cell {
    match cell {
        Cell::One(key) if *key == from => to.map_or(Cell::Nothing, Cell::One),
        Cell::Many(list) if list.contains(&from) => {
            let mut new: Vec<Key> = Vec::with_capacity(list.len());
            let has_heir = to.is_some_and(|to| list.contains(&to));
            for &key in list.iter() {
                match to {
                    Some(to) if key == from && !has_heir => new.push(to),
                    _ if key == from => {}
                    _ => new.push(key),
                }
            }
            if new.is_empty() {
                Cell::Nothing
            } else {
                Cell::Many(Arc::new(new))
            }
        }
        _ => cell.clone(),
    }
}

/// A link with one more object, or to just this one.
fn added(cell: &Cell, key: Key, many: bool) -> Cell {
    match cell {
        _ if !many => Cell::One(key),
        Cell::Many(list) if list.contains(&key) => cell.clone(),
        Cell::Many(list) => Cell::Many(Arc::new(list.iter().copied().chain([key]).collect())),
        _ => Cell::Many(Arc::new(vec![key])),
    }
}
