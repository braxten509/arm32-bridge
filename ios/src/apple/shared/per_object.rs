//! What each object of a class keeps that the shared property table cannot hold.
//!
//! Used by ModelIO, GameplayKit and Metal Performance Shaders for Rust values such as pixel lists, weights
//! and settings that travel together. Uses `apple_objects::runtime` for the object pointers.
//!
//! Main parts: `PerObject`, a table from an object to one value, with reading, changing and forgetting.

use std::sync::{Mutex, PoisonError};

use rustc_hash::FxHashMap;

use crate::apple_objects::runtime::Id;

/// A table from an object to one value kept for it.
///
/// The work done under its lock may not send messages: others wait meanwhile.
pub struct PerObject<State>(Mutex<Option<FxHashMap<Id, State>>>);

impl<State: Default> Default for PerObject<State> {
    fn default() -> Self {
        Self::new()
    }
}

impl<State: Default> PerObject<State> {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// Lets `work` read or change what `object` keeps, starting with the default.
    pub fn with<Answer>(&self, object: Id, work: impl FnOnce(&mut State) -> Answer) -> Answer {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        work(all.get_or_insert_with(FxHashMap::default).entry(object).or_default())
    }

    /// Reads what `object` keeps, if anything was kept for it.
    pub fn read<Answer>(&self, object: Id, work: impl FnOnce(&State) -> Answer) -> Option<Answer> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.as_ref()?.get(&object).map(work)
    }

    /// Keeps `state` for `object` in the place of what it had.
    pub fn set(&self, object: Id, state: State) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.get_or_insert_with(FxHashMap::default).insert(object, state);
    }

    /// Keeps for `to` a copy of what `from` keeps.
    pub fn carry(&self, from: Id, to: Id)
    where
        State: Clone,
    {
        if let Some(state) = self.read(from, Clone::clone) {
            self.set(to, state);
        }
    }

    /// Takes away what an ended object kept.
    pub fn forget(&self, object: Id) -> Option<State> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.as_mut()?.remove(&object)
    }
}
