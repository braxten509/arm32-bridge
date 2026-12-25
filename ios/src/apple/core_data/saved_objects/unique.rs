//! Values no two objects of a store may share (a model's uniqueness constraints), looked at before a save.
//!
//! Used by `super::saving`. Uses `super::{errors, merging, saving, shapes, state}`, `core_data::collections` and
//! `shared::counted`.
//!
//! Main parts, in order: `settle`, looking for twins (`Known`), and taking the losing side out of a save.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use super::errors::{self, failure};
use super::merging::{self, Policy};
use super::saving::Going;
use super::shapes::Model;
use super::state::{state, Cell, Key};
use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::Id;

/// Finds new or changed objects with a unique value another one has already, and settles it as `policy` says.
pub(super) fn settle(going: &mut Vec<Going>, policy: Policy) -> Result<(), Id> {
    let mut known: HashMap<(Id, usize, Vec<usize>), Known> = HashMap::new();
    let mut gone: HashSet<Key> = HashSet::new();
    let stays_as_it_was = policy == Policy::StoreWins || policy == Policy::Rollback;
    for one in going.iter() {
        let is_news = one.seen.is_none() || !one.changed.is_empty();
        let Some(cells) = one.cells.as_ref().filter(|_| is_news) else {
            continue;
        };
        let Some(model) = state().objects.get(&one.object).map(|held| held.model.clone()) else {
            continue;
        };
        let shape = &model.shapes[one.shape];
        for group in &shape.unique {
            let places: Vec<usize> = group.iter().filter_map(|name| shape.place(name)).collect();
            if places.is_empty() || gone.contains(&one.key) {
                continue;
            }
            let Some(mark) = mark_of(cells, &places) else {
                continue;
            };
            let store = state().identity(one.key).store;
            let twins = known
                .entry((store, shape.root, places.clone()))
                .or_insert_with(|| Known::new(store, shape.root, &places, &model, going));
            let Some(other) = twins.other(one.key, mark, cells, &places, &gone) else {
                continue;
            };
            if policy == Policy::Error {
                let list = [merging::conflict_object(one.object, 0)];
                let list = counted::autorelease(collections::array_from(&list));
                return Err(failure(
                    errors::NOT_UNIQUE,
                    "Could not merge changes: two objects have the same unique value.",
                    &[("conflictList", list)],
                ));
            }
            gone.insert(if stays_as_it_was { one.key } else { other });
        }
    }
    take_out(going, &gone, stays_as_it_was);
    Ok(())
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
    fn new(store: Id, root: usize, places: &[usize], model: &Model, going: &[Going]) -> Self {
        let picked = |cells: &[Cell]| places.iter().map(|&place| cells[place].clone()).collect();
        let mut by_mark: HashMap<u64, Vec<(Key, Vec<Cell>)>> = HashMap::new();
        let state = state();
        let ours = |one: &&Going| model.shapes[one.shape].root == root && state.identity(one.key).store == store;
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
        let twin = alike
            .iter()
            .find(|(other, values)| *other != key && !gone.contains(other) && same(values));
        twin.map(|(other, _)| *other)
    }
}

/// New objects that lost are not saved. Saved ones that lost are deleted, or left as they are in the store.
fn take_out(going: &mut Vec<Going>, gone: &HashSet<Key>, stays_as_it_was: bool) {
    if gone.is_empty() {
        return;
    }
    let Some(object) = going.first().map(|one| one.object) else {
        return;
    };
    let there: HashSet<Key> = going.iter().map(|one| one.key).collect();
    if !stays_as_it_was {
        for one in going.iter_mut().filter(|one| gone.contains(&one.key)) {
            one.cells = None;
        }
    }
    going.retain(|one| !gone.contains(&one.key) || (one.cells.is_none() && one.seen.is_some()));
    for &key in gone.difference(&there) {
        let row = state().stored_row(key);
        going.push(Going {
            object,
            key,
            shape: row.as_ref().map_or(0, |row| row.shape),
            cells: None,
            seen: row,
            changed: Vec::new(),
        });
    }
}
