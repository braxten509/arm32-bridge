//! `NSManagedObjectID`: the name of a new or saved object.
//!
//! Used by `super::{contexts, coordinators, fetching, objects, saving}`. Uses `super::state`,
//! `core_data::string`, `shared::{counted, object}` and `apple_objects::runtime`.
//!
//! Main parts, in order: `register`, `name_of` and `key_of`, `key_at` (from an address), and the methods.

use super::state::{state, Key};
use crate::apple::core_data::string;
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASS: &str = "NSManagedObjectID";
const SIZE: usize = 16;
const SCHEME: &str = "x-coredata://";

pub(super) fn register() {
    let class = define_class(CLASS, "NSObject", SIZE);
    methods(
        class,
        &[
            ("entity", entity as usize),
            ("persistentStore", persistent_store as usize),
            ("isTemporaryID", is_temporary as usize),
            ("URIRepresentation", address as usize),
            ("copyWithZone:", itself as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
        ],
    );
}

/// The `NSManagedObjectID` for a key, made when first asked for. It stays for good.
pub(super) fn name_of(key: Key) -> Id {
    if key == 0 {
        return 0;
    }
    let known = state().identity(key).object;
    if known != 0 {
        return known;
    }
    let made = runtime::alloc_instance(runtime::class_named(CLASS));
    counted::keep(made);
    let mut state = state();
    let identity = state.identity_mut(key);
    if identity.object == 0 {
        identity.object = made;
    }
    let object = identity.object;
    state.keys.insert(object, key);
    object
}

/// The key of an `NSManagedObjectID`; 0 for anything else.
pub(super) fn key_of(object: Id) -> Key {
    state().keys.get(&object).copied().unwrap_or(0)
}

/// The key an address such as `x-coredata://STORE/Person/p7` stands for, in one of the coordinator's stores if it can
/// be, as the same file may be open more than once.
pub(super) fn key_at(coordinator: Id, text: &str) -> Option<Key> {
    let mut parts = text.strip_prefix(SCHEME)?.split('/');
    let (uuid, entity, suffix) = (parts.next()?, parts.next()?, parts.next()?);
    let raw_value = suffix.strip_prefix('p')?;
    if let Ok(number) = raw_value.parse::<i64>() {
        let state = state();
        let own = state.coordinators.get(&coordinator).map(|known| &known.stores);
        let own = own.into_iter().flatten().filter_map(|store| state.stores.get(store));
        if let Some(store) = own.chain(state.stores.values()).find(|store| store.uuid == uuid) {
            let shape = &store.model.shapes[store.model.named(entity)?];
            let (key, row) = store.rows.get(&(shape.root, number))?;
            return shape.kin.contains(&row.shape).then_some(*key);
        }
    }
    custom_key_at(coordinator, uuid, entity, raw_value)
}

/// Finds a custom store object ID whose store UUID, entity name, and reference description match.
fn custom_key_at(coordinator: Id, uuid: &str, entity_name: &str, raw_value: &str) -> Option<Key> {
    let candidates: Vec<(Key, super::state::Kept)> = {
        let state = state();
        let own = state.coordinators.get(&coordinator).map(|known| &known.stores);
        let own = own
            .into_iter()
            .flatten()
            .filter_map(|store| state.custom_stores.get(store));
        let store = own
            .chain(state.custom_stores.values())
            .find(|store| store.uuid == uuid)?;
        let shape_place = store.model.named(entity_name)?;
        let shape = &store.model.shapes[shape_place];
        store
            .reference_keys
            .iter()
            .filter_map(|(entity, _, reference, key)| {
                let place = store.model.place_of(*entity)?;
                if !shape.kin.contains(&place) {
                    return None;
                }
                counted::keep(reference.0);
                Some((*key, super::state::Kept(reference.0)))
            })
            .collect()
    };
    for (key, reference) in candidates {
        if string::describe(reference.0) == raw_value {
            return Some(key);
        }
    }
    None
}

extern "C" fn itself(this: Id, _: Sel, _zone: usize) -> Id {
    counted::keep(this);
    this
}

extern "C" fn entity(this: Id, _: Sel) -> Id {
    let key = key_of(this);
    if key == 0 {
        return 0;
    }
    state().identity(key).entity
}

extern "C" fn persistent_store(this: Id, _: Sel) -> Id {
    if is_temporary(this, 0 as Sel) {
        return 0;
    }
    // Looked up first: it takes the same lock.
    let key = key_of(this);
    state().identity(key).store
}

extern "C" fn is_temporary(this: Id, _: Sel) -> bool {
    let key = key_of(this);
    let state = state();
    // The first name of an object that has been saved since stays a temporary one.
    key == 0 || state.identity(key).store == 0 || state.identity(key).object != this
}

fn address_text(this: Id) -> String {
    let key = key_of(this);
    let temporary = is_temporary(this, 0 as Sel);
    let entity = string::get(runtime::send(entity(this, 0 as Sel), "name", &[]));
    if key == 0 || temporary {
        return format!("{SCHEME}/{entity}/t{key}");
    }
    let (uuid, number, reference) = {
        let state = state();
        let identity = state.identity(key);
        let uuid = state
            .stores
            .get(&identity.store)
            .map(|store| store.uuid.clone())
            .or_else(|| state.custom_stores.get(&identity.store).map(|store| store.uuid.clone()))
            .unwrap_or_default();
        (uuid, identity.number, identity.reference.clone())
    };
    match reference {
        Some(kept) => format!("{SCHEME}{uuid}/{entity}/p{}", string::describe(kept.0)),
        None => format!("{SCHEME}{uuid}/{entity}/p{number}"),
    }
}

extern "C" fn address(this: Id, _: Sel) -> Id {
    let text = counted::autorelease(string::make(&address_text(this)));
    runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text])
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    // A new object's first name isn't the one it gets when it is saved.
    let is_same = |other: Id| key_of(this) != 0 && key_of(this) == super::objects::key_of_either(other);
    this == other || (super::fetching::is_searching() && is_same(other))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    // Of its two names, the first one an object had has another hash.
    let key = key_of(this) as usize;
    key * 2 + usize::from(is_temporary(this, 0 as Sel))
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    counted::autorelease(string::make(&format!("{this:#x} <{}>", address_text(this))))
}
