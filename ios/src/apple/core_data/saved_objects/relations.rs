//! Relationships between managed objects: both ends always say the same.
//!
//! Used by `super::{accessors, contexts, objects}`. Uses `super::{contexts, errors, objects, shapes, state}`,
//! `core_data::collections`, `shared::object` for observers and `apple_objects::runtime`.
//!
//! Main parts, in order: `members`, `keys_of` (which objects may be linked), `link_one`, `change_many` and
//! `link_many`, the other end (`tell_other`), and `unlink_all` for an object that goes away.

use std::collections::HashSet;
use std::sync::Arc;

use super::contexts;
use super::errors::complain;
use super::objects::{self, fill, mark};
use super::shapes::{Link, Rule};
use super::state::{state, Cell, Key};
use crate::apple::core_data::{collections, string};
use crate::apple::shared::object::{did_change, will_change};
use crate::apple_objects::runtime::{self, Id};

/// The objects in a list of any kind.
pub(super) fn members(list: Id) -> Vec<Id> {
    if list == 0 {
        Vec::new()
    } else if collections::is_array(list) {
        collections::array_items(list)
    } else {
        let all = if runtime::responds(list, "allObjects") {
            runtime::send(list, "allObjects", &[])
        } else {
            runtime::send(list, "array", &[])
        };
        if all == 0 {
            Vec::new()
        } else {
            collections::array_items(all)
        }
    }
}

/// The keys of objects to be linked to `this`; `None` when that isn't allowed, which the game is told.
fn keys_of(this: Id, name: &str, link: &Link, others: &[Id]) -> Option<Vec<Key>> {
    let mut keys = Vec::new();
    for &other in others {
        let contexts = {
            let state = state();
            let own = state.objects.get(&this)?;
            let fitting = state.objects.get(&other).filter(|held| {
                let kin = own.model.shapes[link.to].kin.iter();
                kin.into_iter()
                    .any(|&kin| own.model.shapes[kin].name == held.shape().name)
            });
            fitting.map(|held| (own.context, held.context))
        };
        let Some((mine, theirs)) = contexts else {
            let kind = if link.many { "to-many" } else { "to-one" };
            complain(
                "NSInvalidArgumentException",
                format!(
                    "Unacceptable type of value for {kind} relationship: property = \"{name}\"; desired type = NSManagedObject; given type = {}; value = {}.",
                    string::describe_class_of(other),
                    string::describe(other)
                ),
            );
            return None;
        };
        if mine != theirs {
            // One that is in no context yet comes along.
            if theirs == 0 {
                contexts::take_in(mine, other);
            } else if mine == 0 {
                contexts::take_in(theirs, this);
            } else {
                complain(
                    "NSInvalidArgumentException",
                    format!(
                        "Illegal attempt to establish a relationship '{name}' between objects in different contexts"
                    ),
                );
                return None;
            }
        }
        keys.push(state().objects.get(&other)?.key);
    }
    Some(keys)
}

fn link_at(this: Id, place: usize) -> Option<(String, Link, Key, Cell)> {
    let state = state();
    let held = state.objects.get(&this)?;
    let field = &held.shape().fields[place];
    Some((
        field.name.clone(),
        field.link()?.clone(),
        held.key,
        held.values.get(place).cloned().unwrap_or(Cell::Nothing),
    ))
}

fn put(this: Id, place: usize, cell: Cell) {
    let old = {
        let mut state = state();
        let held = state.objects.get_mut(&this);
        held.map(|held| std::mem::replace(&mut held.values[place], cell))
    };
    drop(old);
    mark(this, place);
}

fn one(key: Key) -> Cell {
    if key == 0 {
        Cell::Nothing
    } else {
        Cell::One(key)
    }
}

/// Sets this end of a relationship only.
pub(super) fn link_quietly(this: Id, place: usize, value: Id) {
    let Some((name, link, ..)) = link_at(this, place) else {
        return;
    };
    let others = match (link.many, value) {
        (true, list) => members(list),
        (false, 0) => Vec::new(),
        (false, other) => vec![other],
    };
    if let Some(keys) = keys_of(this, &name, &link, &others) {
        let cell = match link.many {
            true => Cell::Many(Arc::new(keys)),
            false => one(keys.first().copied().unwrap_or(0)),
        };
        put(this, place, cell);
    }
}

/// Links to one object, or to none.
pub(super) fn link_one(this: Id, place: usize, other: Id) {
    let Some((name, link, me, now)) = link_at(this, place) else {
        return;
    };
    let new = if other == 0 {
        0
    } else {
        match keys_of(this, &name, &link, &[other]) {
            Some(keys) => keys[0],
            None => return,
        }
    };
    let old = match now {
        Cell::One(key) => key,
        _ => 0,
    };
    if old == new {
        return;
    }
    put(this, place, one(new));
    tell_other(this, &link, old, me, false);
    tell_other(this, &link, new, me, true);
}

/// Changes the list of a relationship to many; `work` gets the list and the keys of the objects `given`.
pub(super) fn change_many(this: Id, place: usize, given: &[Id], work: impl FnOnce(&mut Vec<Key>, &[Key])) {
    if !fill(this) {
        return;
    }
    let Some((name, link, ..)) = link_at(this, place) else {
        return;
    };
    let Some(given) = keys_of(this, &name, &link, given) else {
        return;
    };
    let Some((_, _, me, now)) = link_at(this, place) else {
        return;
    };
    let old = match now {
        Cell::Many(list) => list,
        _ => Arc::default(),
    };
    let mut new = old.to_vec();
    work(&mut new, &given);
    if new != *old {
        will_change(this, &name);
        put_list(this, place, &link, me, &old, new);
        did_change(this, &name);
    }
}

/// Links to just these objects.
pub(super) fn link_many(this: Id, place: usize, others: &[Id]) {
    let Some((name, link, ..)) = link_at(this, place) else {
        return;
    };
    let Some(new) = keys_of(this, &name, &link, others) else {
        return;
    };
    let Some((_, _, me, now)) = link_at(this, place) else {
        return;
    };
    let old = match now {
        Cell::Many(list) => list,
        _ => Arc::default(),
    };
    if new != *old {
        put_list(this, place, &link, me, &old, new);
    }
}

fn put_list(this: Id, place: usize, link: &Link, me: Key, old: &[Key], mut new: Vec<Key>) {
    // One more at the end is what mostly happens; it is quick for long lists too.
    if new.len() == old.len() + 1 && new.starts_with(old) && !old.contains(&new[old.len()]) {
        let added = new[old.len()];
        put(this, place, Cell::Many(Arc::new(new)));
        return tell_other(this, link, added, me, true);
    }
    let mut now = HashSet::new();
    new.retain(|&key| now.insert(key));
    let was: HashSet<Key> = old.iter().copied().collect();
    put(this, place, Cell::Many(Arc::new(new.clone())));
    for &key in old.iter().filter(|key| !now.contains(key)) {
        tell_other(this, link, key, me, false);
    }
    for key in new.into_iter().filter(|key| !was.contains(key)) {
        tell_other(this, link, key, me, true);
    }
}

/// Changes the other end of a link: the object `other` gets or loses `me`.
fn tell_other(this: Id, link: &Link, other: Key, me: Key, linked: bool) {
    let Some(name) = link.inverse.as_ref().filter(|_| other != 0) else {
        return;
    };
    let context = match state().objects.get(&this) {
        Some(held) => held.context,
        None => return,
    };
    let object = objects::object_for(context, other);
    if object == 0 || !fill(object) {
        return;
    }
    let Some(place) = state().objects.get(&object).and_then(|held| held.shape().place(name)) else {
        return;
    };
    let Some((name, back, _, now)) = link_at(object, place) else {
        return;
    };
    let new = if back.many {
        let mut list = match &now {
            Cell::Many(list) => list.to_vec(),
            _ => Vec::new(),
        };
        if linked == list.contains(&me) {
            return;
        }
        if linked {
            list.push(me);
        } else {
            list.retain(|&key| key != me);
        }
        Cell::Many(Arc::new(list))
    } else {
        match (&now, linked) {
            (Cell::One(key), true) if *key == me => return,
            // It belonged to another one, which has to let go of it.
            (Cell::One(key), true) => {
                let before = objects::object_for(context, *key);
                if before != 0 && fill(before) {
                    drop_from(before, other, &back);
                }
                Cell::One(me)
            }
            (_, true) => Cell::One(me),
            (Cell::One(key), false) if *key == me => Cell::Nothing,
            (_, false) => return,
        }
    };
    will_change(object, &name);
    put(object, place, new);
    did_change(object, &name);
}

/// Takes `key` out of the former owner's end of a link, without telling anybody else.
fn drop_from(owner: Id, key: Key, back: &Link) {
    let place = {
        let state = state();
        let Some(held) = state.objects.get(&owner) else {
            return;
        };
        back.inverse.as_ref().and_then(|name| held.shape().place(name))
    };
    let Some((place, (name, _, _, now))) = place.and_then(|place| Some((place, link_at(owner, place)?))) else {
        return;
    };
    let new = match now {
        Cell::One(old) if old == key => Cell::Nothing,
        Cell::Many(list) if list.contains(&key) => {
            Cell::Many(Arc::new(list.iter().copied().filter(|&item| item != key).collect()))
        }
        _ => return,
    };
    will_change(owner, &name);
    put(owner, place, new);
    did_change(owner, &name);
}

/// Takes a deleted object out of every other one's end, where the rule for deleting asks for it. With `leave_those` the
/// ones deleted along with it stay linked: they let go of it themselves when their turn comes.
pub(super) fn unlink_all(this: Id, leave_those: bool) {
    let count = match state().objects.get(&this) {
        Some(held) => held.shape().fields.len(),
        None => return,
    };
    for place in 0..count {
        let Some((_, link, me, now)) = link_at(this, place) else {
            continue;
        };
        let lets_go = link.rule == Rule::Nullify || (link.rule == Rule::Cascade && !leave_those);
        if !lets_go {
            continue;
        }
        let others: Vec<Key> = match now {
            Cell::One(key) => vec![key],
            Cell::Many(list) => list.to_vec(),
            _ => continue,
        };
        for other in others {
            tell_other(this, &link, other, me, false);
        }
    }
}
