//! What ARKit's objects name without holding, such as delegates: it reads nil once it has ended.
//!
//! Used by `session`, `session_news` and the AR views. Uses `apple::shared::counted`'s weak references.
//!
//! Whoever sends such an object a message holds it meanwhile.
//!
//! Main parts, in order: the places, keeping and reading, and forgetting.

use crate::apple::shared::counted;
use crate::apple::shared::per_object::PerObject;
use crate::apple_objects::runtime::Id;

/// Each owner's weak references, by name: places that stay where they are until the owner ends.
static PLACES: PerObject<Vec<(&'static str, usize)>> = PerObject::new();

fn place_of(owner: Id, key: &'static str) -> Option<*mut Id> {
    let find = |places: &Vec<(&str, usize)>| places.iter().find(|place| place.0 == key).map(|place| place.1);
    PLACES.read(owner, find).flatten().map(|place| place as *mut Id)
}

/// Has `owner` name `object` under `key`, without holding it.
pub(super) fn keep(owner: Id, key: &'static str, object: Id) {
    if owner == 0 {
        return;
    }
    let place = place_of(owner, key).unwrap_or_else(|| {
        let made = Box::into_raw(Box::<Id>::new(0));
        PLACES.with(owner, |places| places.push((key, made as usize)));
        made
    });
    counted::store_weak(place, object);
}

/// What `owner` names under `key`, held until the caller releases it; 0 once it has ended.
pub(super) fn held(owner: Id, key: &'static str) -> Id {
    place_of(owner, key).map_or(0, |place| counted::load_weak_retained(place))
}

/// The same as a getter answers it: held by the caller only if it keeps it.
pub(super) fn read(owner: Id, key: &'static str) -> Id {
    match held(owner, key) {
        0 => 0,
        object => counted::autorelease(object),
    }
}

/// Lets go of the places of an owner that ends.
pub(super) fn forget(owner: Id) {
    for (_, place) in PLACES.forget(owner).unwrap_or_default() {
        let place = place as *mut Id;
        counted::store_weak(place, 0);
        // SAFETY: `keep` made it with `Box`, and the list that named it is gone.
        drop(unsafe { Box::from_raw(place) });
    }
}
