//! vImage's reference-counted objects: the Rust state behind each handle a program holds.
//!
//! Used by `super::{converter, core_video, tables, matrix_transform}`. Uses `apple::shared::counted` for
//! reference counts, so `CFRetain` and `CFRelease` work, and `apple_objects::runtime`.
//!
//! Main parts, in order: the table of states, class setup, making and reading handles, and retain and
//! release.

use crate::apple::shared::counted;
use crate::apple::shared::object::define_class;
use crate::apple_objects::runtime::{self, Id};
use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

type State = Arc<dyn Any + Send + Sync>;

static STATES: Mutex<Option<HashMap<Id, State>>> = Mutex::new(None);

fn states() -> MutexGuard<'static, Option<HashMap<Id, State>>> {
    STATES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Defines a counted class whose objects `make` creates.
pub(super) fn add_class(name: &str) {
    counted::count_class(define_class(name, "NSObject", 8));
}

/// A new object of `class` holding `state`, with one reference for the caller.
pub(super) fn make<T: Any + Send + Sync>(class: &str, state: T) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    states()
        .get_or_insert_with(HashMap::new)
        .insert(object, Arc::new(state));
    counted::track_and_free(object, |gone| {
        // Dropped after the lock is let go, so a state may own further handles.
        let state = states().as_mut().and_then(|states| states.remove(&gone));
        drop(state);
    });
    object
}

pub(super) fn state<T: Any + Send + Sync>(object: Id) -> Option<Arc<T>> {
    let state = states().as_ref()?.get(&object)?.clone();
    state.downcast::<T>().ok()
}

pub(super) extern "C" fn retain(object: Id) -> Id {
    counted::retain(object)
}

pub(super) extern "C" fn release(object: Id) {
    counted::release(object);
}
