//! Finds an entry of a C dictionary or set that has functions of its own for its keys (or none at all).
//!
//! Used by `super::{dictionaries, sets}`. Uses `super::callbacks`.
//!
//! Without a function to compare keys, equal keys are the same number, and a table says where each one is. A
//! game's own function can only be asked entry by entry.
//!
//! Main parts, in order: `Keyed` and `Places` with its changes and `Search`.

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

/// A search that goes on once the lock on the entries is free, as it may call a game's function.
pub(super) enum Search {
    Done(Option<usize>),
    Ask(Equal, Vec<usize>),
}

impl Search {
    pub(super) fn place(self, key: usize) -> Option<usize> {
        match self {
            Search::Done(place) => place,
            Search::Ask(equal, keys) => keys.into_iter().position(|stored| equal(stored, key)),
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
            None => Search::Done(self.places.get(&key).copied()),
            Some(equal) => Search::Ask(equal, self.entries.iter().map(Keyed::key).collect()),
        }
    }

    pub(super) fn push(&mut self, entry: E) {
        if self.equal.is_none() {
            self.places.insert(entry.key(), self.entries.len());
        }
        self.entries.push(entry);
    }

    /// Takes an entry out; the last one takes its place.
    pub(super) fn remove(&mut self, place: usize) -> Option<E> {
        if place >= self.entries.len() {
            return None;
        }
        let removed = self.entries.swap_remove(place);
        self.places.remove(&removed.key());
        if let Some(moved) = self.entries.get(place).filter(|_| self.equal.is_none()) {
            self.places.insert(moved.key(), place);
        }
        Some(removed)
    }

    /// Puts an entry with an equal key in place of another one, which is given back.
    pub(super) fn replace(&mut self, place: usize, entry: E) -> Option<E> {
        let old = self.entries.get_mut(place)?;
        Some(std::mem::replace(old, entry))
    }

    pub(super) fn take_all(&mut self) -> Vec<E> {
        self.places.clear();
        std::mem::take(&mut self.entries)
    }
}
