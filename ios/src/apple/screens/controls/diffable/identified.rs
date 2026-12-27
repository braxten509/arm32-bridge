//! Lists of a program's identifiers, told apart by `hash` and `isEqual:`, and what stays in place between two.
//!
//! Used by `super::{snapshot, section_snapshot, changing}`. Uses `shared::counted` and `apple_objects::runtime`.
//!
//! Main parts, in order: `Key`, asking a list, `Places`, and what stays.

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id};

/// An identifier as a program compares it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Key(pub(super) Id);

impl Hash for Key {
    fn hash<State: Hasher>(&self, state: &mut State) {
        state.write_usize(runtime::send(self.0, "hash", &[]));
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 || runtime::send(self.0, "isEqual:", &[other.0]) as u8 != 0
    }
}

impl Eq for Key {}

/// Those that come a second time in a list.
pub(super) fn repeated(list: &[Id]) -> Vec<Id> {
    let mut seen = HashSet::new();
    let again = list.iter().filter(|&&identifier| !seen.insert(Key(identifier)));
    again.copied().collect()
}

pub(super) fn keep_all(list: &[Id]) {
    for &identifier in list {
        counted::retain(identifier);
    }
}

pub(super) fn drop_all(list: &[Id]) {
    for &identifier in list {
        counted::release(identifier);
    }
}

/// Where each identifier of a list is.
#[derive(Clone, Default)]
pub(super) struct Places(HashMap<Key, usize>);

impl Places {
    pub(super) fn of(list: &[Id]) -> Self {
        let places = list.iter().enumerate();
        Places(places.map(|(place, &identifier)| (Key(identifier), place)).collect())
    }

    pub(super) fn find(&self, identifier: Id) -> Option<usize> {
        match identifier {
            0 => None,
            identifier => self.0.get(&Key(identifier)).copied(),
        }
    }

    pub(super) fn add(&mut self, identifier: Id, place: usize) {
        self.0.insert(Key(identifier), place);
    }
}

/// Which numbers of a list are part of its longest rising run; the others are what was moved.
pub(super) fn staying(numbers: &[usize]) -> Vec<bool> {
    // For each length the place of the smallest number a run of that length can end with.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; numbers.len()];
    for (place, number) in numbers.iter().enumerate() {
        let length = ends.partition_point(|&end| numbers[end] < *number);
        before[place] = length.checked_sub(1).map(|shorter| ends[shorter]);
        match ends.get_mut(length) {
            Some(end) => *end = place,
            None => ends.push(place),
        }
    }
    let mut stays = vec![false; numbers.len()];
    let mut next = ends.last().copied();
    while let Some(place) = next {
        stays[place] = true;
        next = before[place];
    }
    stays
}
