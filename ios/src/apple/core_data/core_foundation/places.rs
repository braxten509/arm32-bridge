//! Finds an entry of a C dictionary or set that has functions of its own for its keys (or none at all).
//!
//! Used by `super::{dictionaries, sets}`. Uses `super::callbacks`.
//!
//! Without a function to compare keys, equal keys are the same number, and a table says where each one is. A
//! game's own function can only be asked entry by entry.
//!
//! Main parts, in order: `Keyed`, `Found` and `Search`, and `Places` with its changes.

use std::collections::HashMap;

/// Compares two keys.
pub(super) type Equal = extern "C" fn(usize, usize) -> bool;

/// An entry with a key; a set's entries are keys themselves.
pub(super) trait Keyed: Copy {
    fn key(&self) -> usize;
}

impl Keyed for usize {
    fn key(&self) -> usize {
        *self
    }
}

impl Keyed for (usize, usize) {
    fn key(&self) -> usize {
        self.0
    }
}

#[derive(Clone)]
pub(super) struct Places<E> {
    entries: Vec<E>,
    equal: Option<Equal>,
    /// Where each key is; empty when a function compares them.
    places: HashMap<usize, usize>,
}

/// An entry that was found: where it was then, and its stored key.
#[derive(Clone, Copy)]
pub(super) struct Found {
    place: usize,
    key: usize,
}

/// A search that goes on once the lock on the entries is free, as it may call a game's function.
pub(super) enum Search {
    Done(Option<Found>),
    Ask(Equal, Vec<usize>),
}

impl Search {
    pub(super) fn found(self, key: usize) -> Option<Found> {
        match self {
            Search::Done(found) => found,
            Search::Ask(equal, keys) => {
                let place = keys.iter().position(|&stored| equal(stored, key))?;
                Some(Found {
                    place,
                    key: keys[place],
                })
            }
        }
    }
}

impl<E: Keyed> Places<E> {
    pub(super) fn new(equal: Option<Equal>) -> Self {
        Places {
            entries: Vec::new(),
            equal,
            places: HashMap::new(),
        }
    }

    pub(super) fn all(&self) -> &[E] {
        &self.entries
    }

    pub(super) fn search(&self, key: usize) -> Search {
        match self.equal {
            None => Search::Done(self.places.get(&key).map(|&place| Found { place, key })),
            Some(equal) => Search::Ask(equal, self.entries.iter().map(Keyed::key).collect()),
        }
    }

    /// Where a found entry is now: a game's function that ran since then may have moved it, or taken it out.
    fn place_now(&self, found: Found) -> Option<usize> {
        let is_there = |entry: &E| entry.key() == found.key;
        match self.entries.get(found.place).is_some_and(is_there) {
            true => Some(found.place),
            false => self.entries.iter().position(is_there),
        }
    }

    pub(super) fn get(&self, found: Found) -> Option<E> {
        self.entries.get(self.place_now(found)?).copied()
    }

    /// Adds an entry whose key wasn't found. One that a game's function added since then is given back.
    pub(super) fn push(&mut self, entry: E) -> Option<E> {
        if let Some(&place) = self.places.get(&entry.key()) {
            return Some(std::mem::replace(&mut self.entries[place], entry));
        }
        if self.equal.is_none() {
            self.places.insert(entry.key(), self.entries.len());
        }
        self.entries.push(entry);
        None
    }

    /// Takes an entry out; the last one takes its place.
    pub(super) fn remove(&mut self, found: Found) -> Option<E> {
        let place = self.place_now(found)?;
        let removed = self.entries.swap_remove(place);
        self.places.remove(&removed.key());
        if let Some(moved) = self.entries.get(place).filter(|_| self.equal.is_none()) {
            self.places.insert(moved.key(), place);
        }
        Some(removed)
    }

    /// Puts an entry with an equal key in place of another one, which is given back.
    pub(super) fn replace(&mut self, found: Found, entry: E) -> Option<E> {
        let place = self.place_now(found)?;
        if self.equal.is_none() {
            self.places.remove(&found.key);
            self.places.insert(entry.key(), place);
        }
        Some(std::mem::replace(&mut self.entries[place], entry))
    }

    pub(super) fn take_all(&mut self) -> Vec<E> {
        self.places.clear();
        std::mem::take(&mut self.entries)
    }
}
