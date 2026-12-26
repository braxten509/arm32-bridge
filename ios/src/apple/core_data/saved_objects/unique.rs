//! Values no two objects of a store may share (a model's uniqueness constraints), looked at before a save.
//!
//! Used by `super::saving`. Uses `super::{errors, merging, saving, settling, shapes, state}`,
//! `core_data::collections` and `shared::counted`.
//!
//! Main parts, in order: `settle`, an entity's `rules`, and looking for twins (`Known`).

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use super::errors::{self, failure};
use super::merging::{self, Policy};
use super::saving::Going;
use super::settling::{Hand, Settled};
use super::shapes::Model;
use super::state::{state, Cell, Key};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Finds new or changed objects with a unique value another one has already, and settles it as `policy` says.
pub(super) fn settle(
    context: Id,
    model: &Model,
    going: &mut Vec<Going>,
    policy: Policy,
    settled: &mut Settled,
) -> Result<(), Id> {
    if model.shapes.iter().all(|shape| shape.unique.is_empty()) {
        return Ok(());
    }
    let mut known: HashMap<(Id, usize, Vec<usize>), Known> = HashMap::new();
    let mut gone: HashSet<Key> = HashSet::new();
    let count = going.len();
    let mut hand = Hand::new(context, model, going, settled);
    for index in 0..count {
        for (owner, places) in rules(model, hand.going[index].shape) {
            let one = &hand.going[index];
            let is_news = one.seen.is_none() || !one.changed.is_empty();
            let Some(cells) = one.cells.as_ref().filter(|_| is_news && !gone.contains(&one.key)) else {
                break;
            };
            let Some(mark) = mark_of(cells, &places) else {
                continue;
            };
            let store = state().identity(one.key).store;
            let twins = known
                .entry((store, owner, places.clone()))
                .or_insert_with(|| Known::new(store, owner, &places, model, &hand.going[..]));
            let Some(other) = twins.other(one.key, mark, cells, &places, &gone) else {
                continue;
            };
            let (key, is_new) = (one.key, one.seen.is_none());
            let is_other_new = state().stored_row(other).is_none();
            gone.insert(match policy {
                Policy::Error => return Err(twins_problem(one.object)),
                Policy::StoreWins | Policy::Rollback if is_other_new && !is_new => {
                    lose(&mut hand, other, key, policy, true);
                    other
                }
                Policy::StoreWins | Policy::Rollback => {
                    lose(&mut hand, key, other, policy, is_new);
                    key
                }
                // A new object only brings the one that is there up to date.
                Policy::ObjectWins if is_new && !is_other_new => {
                    hand.pass_on_everything(key, other);
                    hand.drop_new(key);
                    key
                }
                Policy::ObjectWins | Policy::Overwrite if is_other_new => {
                    // Both are new, or this one was there: the later one's values count.
                    if is_new {
                        hand.pass_on_links(key, Some(other), false);
                        hand.drop_new(key);
                        key
                    } else {
                        hand.pass_on_everything(other, key);
                        hand.drop_new(other);
                        other
                    }
                }
                Policy::ObjectWins | Policy::Overwrite => {
                    hand.pass_on_links(other, Some(key), false);
                    hand.delete(other);
                    other
                }
            });
        }
    }
    hand.finish();
    Ok(())
}

/// `loser` isn't saved. What names it names `winner` instead, or nothing after a rollback.
fn lose(hand: &mut Hand, loser: Key, winner: Key, policy: Policy, is_new: bool) {
    if is_new {
        hand.pass_on_links(loser, Some(winner).filter(|_| policy == Policy::StoreWins), false);
        hand.drop_new(loser);
    } else {
        hand.put_back(loser);
    }
}

fn twins_problem(object: Id) -> Id {
    let list = [merging::conflict_object(object, 0)];
    let list = counted::autorelease(collections::array_from(&list));
    failure(
        errors::NOT_UNIQUE,
        "Could not merge changes: two objects have the same unique value.",
        &[("conflictList", list)],
    )
}

/// The rules an entity's objects have to keep, its parents' too: whose rule it is, and the places of its fields.
fn rules(model: &Model, shape: usize) -> Vec<(usize, Vec<usize>)> {
    let mut rules = Vec::new();
    let mut current = Some(shape);
    while let Some(owner) = current {
        for group in &model.shapes[owner].unique {
            let places: Vec<usize> = group
                .iter()
                .filter_map(|name| model.shapes[shape].place(name))
                .collect();
            if !places.is_empty() && !rules.contains(&(owner, places.clone())) {
                rules.push((owner, places));
            }
        }
        current = model.shapes[owner].parent;
    }
    rules
}

/// A number that is the same for the same values; none if one of them is missing, as nothing is never a twin.
fn mark_of(cells: &[Cell], places: &[usize]) -> Option<u64> {
    let mut mark = DefaultHasher::new();
    for &place in places {
        match cells.get(place)? {
            Cell::Nothing => return None,
            Cell::Whole(value) => value.hash(&mut mark),
            // Zero and minus zero are the same.
            Cell::Real(value) => (value + 0.0).to_bits().hash(&mut mark),
            Cell::Text(text) => text.hash(&mut mark),
            Cell::Bytes(bytes) => bytes.hash(&mut mark),
            Cell::One(key) => key.hash(&mut mark),
            Cell::Object(_) | Cell::Many(_) => {}
        }
    }
    Some(mark.finish())
}

/// The objects that have the same values as one of a save's, by those values.
struct Known {
    by_mark: HashMap<u64, Vec<(Key, Vec<Cell>)>>,
}

impl Known {
    /// `owner` is the entity whose rule it is; only its objects and those of entities below it count.
    fn new(store: Id, owner: usize, places: &[usize], model: &Model, going: &[Going]) -> Self {
        let picked = |cells: &[Cell]| places.iter().map(|&place| cells[place].clone()).collect();
        let mut by_mark: HashMap<u64, Vec<(Key, Vec<Cell>)>> = HashMap::new();
        let state = state();
        let (root, kin) = (model.shapes[owner].root, &model.shapes[owner].kin);
        let ours = |one: &&Going| kin.contains(&one.shape) && state.identity(one.key).store == store;
        for one in going.iter().filter(ours) {
            let mark = one
                .cells
                .as_ref()
                .and_then(|cells| Some((mark_of(cells, places)?, cells)));
            if let Some((mark, cells)) = mark {
                by_mark.entry(mark).or_default().push((one.key, picked(cells)));
            }
        }
        // A row that is saved now counts with its new values only.
        let pending: HashSet<Key> = going.iter().map(|one| one.key).collect();
        if let Some(store) = state.stores.get(&store) {
            for (key, row) in store
                .rows
                .range((root, i64::MIN)..=(root, i64::MAX))
                .map(|(_, row)| row)
                .filter(|(_, row)| kin.contains(&row.shape))
            {
                let mark = mark_of(&row.cells, places);
                let alike = mark.and_then(|mark| by_mark.get_mut(&mark));
                if let Some(alike) = alike.filter(|_| !pending.contains(key)) {
                    alike.push((*key, picked(&row.cells)));
                }
            }
        }
        Known { by_mark }
    }

    /// Another object with the same values that is to stay.
    fn other(&self, key: Key, mark: u64, cells: &[Cell], places: &[usize], gone: &HashSet<Key>) -> Option<Key> {
        let same = |values: &[Cell]| places.iter().zip(values).all(|(&place, value)| cells[place] == *value);
        let alike = self.by_mark.get(&mark)?;
        // Saved ones come last in the list, and count first.
        let twin = alike
            .iter()
            .rfind(|(other, values)| *other != key && !gone.contains(other) && same(values));
        twin.map(|(other, _)| *other)
    }
}
