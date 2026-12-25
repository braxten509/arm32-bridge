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

/// The key an address such as `x-coredata://STORE/Person/p7` stands for.
pub(super) fn key_at(text: &str) -> Option<Key> {
    let mut parts = text.strip_prefix(SCHEME)?.split('/');
    let (uuid, entity, number) = (parts.next()?, parts.next()?, parts.next()?);
    let number: i64 = number.strip_prefix('p')?.parse().ok()?;
    let state = state();
    let store = state.stores.values().find(|store| store.uuid == uuid)?;
    let root = store.model.shapes[store.model.named(entity)?].root;
    store.rows.get(&(root, number)).map(|(key, _)| *key)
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
    let key = key_of(this);
    if key == 0 {
        return 0;
    }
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
    let state = state();
    if key == 0 || temporary {
        return format!("{SCHEME}/{entity}/t{key}");
    }
    let identity = state.identity(key);
    let uuid = state.stores.get(&identity.store).map_or("", |store| &store.uuid);
    format!("{SCHEME}{uuid}/{entity}/p{}", identity.number)
}

extern "C" fn address(this: Id, _: Sel) -> Id {
    let text = counted::autorelease(string::make(&address_text(this)));
    runtime::send(runtime::class_named("NSURL"), "URLWithString:", &[text])
}

extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other || (key_of(this) != 0 && key_of(this) == super::objects::key_of_either(other))
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    key_of(this) as usize
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    counted::autorelease(string::make(&format!("{this:#x} <{}>", address_text(this))))
}
