//! A list of objects in the order they came, each once, that stays quick with many thousands.
//!
//! Used by `super::state` for what a context changed and has yet to announce. Uses `apple_objects::runtime`.
//!
//! Main parts, in order: `InOrder`, its changes, its questions, and walking through it.

use std::collections::{btree_map, BTreeMap, HashMap};

use crate::apple_objects::runtime::Id;

/// Each object has a ticket; a later one has a higher ticket.
#[derive(Default, Clone)]
pub(super) struct InOrder {
    tickets: HashMap<Id, u64>,
    objects: BTreeMap<u64, Id>,
    next: u64,
}

impl InOrder {
    /// Adds an object at the end, unless it is there already.
    pub(super) fn add(&mut self, object: Id) {
        if self.tickets.contains_key(&object) {
            return;
        }
        self.tickets.insert(object, self.next);
        self.objects.insert(self.next, object);
        self.next += 1;
    }

    /// Takes an object out; whether it was there.
    pub(super) fn remove(&mut self, object: Id) -> bool {
        let ticket = self.tickets.remove(&object);
        ticket.is_some_and(|ticket| self.objects.remove(&ticket).is_some())
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(super) fn contains(&self, object: Id) -> bool {
        self.tickets.contains_key(&object)
    }

    pub(super) fn iter(&self) -> btree_map::Values<'_, u64, Id> {
        self.objects.values()
    }

    pub(super) fn to_list(&self) -> Vec<Id> {
        self.iter().copied().collect()
    }
}

impl<'all> IntoIterator for &'all InOrder {
    type Item = &'all Id;
    type IntoIter = btree_map::Values<'all, u64, Id>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}
