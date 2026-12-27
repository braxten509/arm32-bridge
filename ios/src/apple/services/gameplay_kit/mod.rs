//! GameplayKit: Apple's kit for the rules of a game, apart from drawing and sound.
//!
//! Used by `crate::apple::register`. Uses `crate::apple::core_data`, `crate::apple::shared`,
//! `crate::apple_objects::runtime` and `crate::apple_system::mach`.
//!
//! Where Apple's documents leave a choice open (the exact random numbers for a seed, which of two paths
//! of the same length wins), the answers here are ours and may differ from an iPhone's.
//!
//! Main parts, in order: submodules, `register`, `PerObject` for what an object keeps, and small helpers
//! for lists and messages.

mod agents;
mod entities;
mod goals;
mod graph_nodes;
mod graphs;
mod noise;
mod noise_maps;
mod noise_recipes;
mod obstacles;
mod path_finding;
mod paths;
mod random_numbers;
mod random_sources;
mod random_spreads;
mod rule_systems;
mod saved_scenes;
mod space_trees;
mod state_machines;
mod steering;
mod strategists;

use crate::apple::core_data::collections;
use crate::apple::shared::counted;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use rustc_hash::FxHashMap;
use std::sync::Mutex;

/// Room each of our objects has after its class.
pub(super) const INSTANCE_SIZE: usize = 8;

/// Defines every class of the kit.
pub fn register() {
    random_sources::register();
    random_spreads::register();
    state_machines::register();
    entities::register();
    graph_nodes::register();
    graphs::register();
    obstacles::register();
    rule_systems::register();
    paths::register();
    goals::register();
    agents::register();
    strategists::register();
    space_trees::register();
    noise::register();
    noise_maps::register();
    saved_scenes::register();
}

/// What each object of a class keeps outside Apple's own object types.
pub(super) struct PerObject<State>(Mutex<Option<FxHashMap<Id, State>>>);

impl<State: Default> PerObject<State> {
    pub(super) const fn new() -> Self {
        PerObject(Mutex::new(None))
    }

    /// Lets `work` read or change what `object` keeps. It may not send messages: others wait meanwhile.
    pub(super) fn with<Answer>(&self, object: Id, work: impl FnOnce(&mut State) -> Answer) -> Answer {
        let mut all = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        work(all.get_or_insert_with(FxHashMap::default).entry(object).or_default())
    }

    /// Takes away what an ended object kept.
    pub(super) fn forget(&self, object: Id) -> Option<State> {
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_mut()?
            .remove(&object)
    }
}

/// The entries of the list `object` keeps under `key`.
pub(super) fn list_of(object: Id, key: &'static str) -> Vec<Id> {
    collections::array_items(kept(object, key))
}

/// Keeps a list under `key`.
pub(super) fn keep_list(object: Id, key: &'static str, list: &[Id]) {
    let array = collections::array_from(list);
    property_set_object(object, key, array);
    counted::release(array);
}

/// The array under `key` as games get it: an empty one when none was kept.
pub(super) fn array_of(object: Id, key: &'static str) -> Id {
    match kept(object, key) {
        0 => collections::array_autoreleased(&[]),
        array => array,
    }
}

/// The object kept under `key`, 0 when there is none.
pub(super) fn kept(object: Id, key: &'static str) -> Id {
    property_get(object, key).unwrap_or(0) as Id
}

/// A new object of `class` through the game's own `alloc`, ready for an initializer.
pub(super) fn allocated(class: Class) -> Id {
    runtime::send(class, "alloc", &[])
}

/// Hands over an object its maker need not let go of itself.
pub(super) fn handed_over(object: Id) -> Id {
    runtime::send(object, "autorelease", &[])
}

/// The answer of `class`'s plain maker: allocated, `init`, handed over.
pub(super) extern "C" fn make_plain(class: Class, _: Sel) -> Id {
    handed_over(runtime::send(allocated(class), "init", &[]))
}

/// Answers `this` for a copy of something that can't change.
pub(super) extern "C" fn copy_is_same(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

/// Sends a message with one `double`, such as `updateWithDeltaTime:`.
pub(super) fn send_double(receiver: Id, selector_name: &str, value: f64) {
    let selector = runtime::sel(selector_name);
    if receiver == 0 {
        return;
    }
    if let Some(implementation) = runtime::imp_to_tell(receiver, selector) {
        // SAFETY: the method was declared with one double by Apple's kit.
        let call: extern "C" fn(Id, Sel, f64) = unsafe { std::mem::transmute(implementation) };
        call(receiver, selector, value);
    }
}

/// Sends a message with one object that answers with a `float`.
pub(super) fn ask_float(receiver: Id, selector_name: &str, argument: Id) -> f32 {
    let selector = runtime::sel(selector_name);
    match runtime::imp_to_tell(receiver, selector) {
        Some(implementation) if receiver != 0 => {
            // SAFETY: the method was declared so by Apple's kit.
            let call: extern "C" fn(Id, Sel, Id) -> f32 = unsafe { std::mem::transmute(implementation) };
            call(receiver, selector, argument)
        }
        _ => 0.0,
    }
}

/// Reports whether `object` is of the class named `class_name` or one below it.
pub(super) fn is_kind(object: Id, class_name: &str) -> bool {
    object != 0 && runtime::is_kind_of(object, runtime::class_named(class_name))
}
