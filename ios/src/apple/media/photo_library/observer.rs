//! The change observers of `PHPhotoLibrary`, with `PHChange` and its details.
//!
//! Used by `super` and by `super::editing`, which tells of the game's own changes. Uses
//! `super::{store, fetch, access}` and `photo_kit`'s `PHFetchResultChangeDetails`.
//!
//! An observer is held weakly and hears on a background thread. What changed is found by comparing the
//! library with what was seen last; a change to an asset is told with the asset's own object, which already
//! holds the new values.
//!
//! Main parts, in order: observers, telling of a change, the two questions a `PHChange` answers, and
//! `register`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use super::fetch::{self, Scope};
use super::store::{self, Item};
use super::{access, text};
use crate::apple::core_data::{collections, string};
use crate::apple::media::photo_kit::make_fetch_result;
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::{counted, done_blocks};
use crate::apple_objects::runtime::{self, Id, Sel};

const HEARS: &str = "photoLibraryDidChange:";

struct Watching {
    /// Weak places holding the observers. Boxed, because the runtime knows a weak place by its address.
    #[allow(clippy::vec_box)]
    observers: Vec<Box<Id>>,
    /// The library as it was last told.
    seen: Vec<Item>,
}

static WATCHING: Mutex<Watching> = Mutex::new(Watching {
    observers: Vec::new(),
    seen: Vec::new(),
});

fn watching() -> MutexGuard<'static, Watching> {
    WATCHING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets go of places whose observer is gone, or is `object`.
#[allow(clippy::vec_box)]
fn forget(observers: &mut Vec<Box<Id>>, object: Id) {
    observers.retain_mut(|place| {
        let keeps = **place != 0 && **place != object;
        if !keeps {
            counted::store_weak(&mut **place, 0);
        }
        keeps
    });
}

fn readable_list() -> Vec<Item> {
    if access::readable() {
        store::list()
    } else {
        Vec::new()
    }
}

extern "C" fn add_observer(_: Id, _: Sel, observer: Id) {
    if observer == 0 {
        return;
    }
    let first = {
        let mut all = watching();
        forget(&mut all.observers, observer);
        let first = all.observers.is_empty();
        let mut place = Box::new(0);
        counted::store_weak(&mut *place, observer);
        all.observers.push(place);
        first
    };
    if first {
        let seen = readable_list();
        watching().seen = seen;
        store::watch();
    }
}

extern "C" fn remove_observer(_: Id, _: Sel, observer: Id) {
    forget(&mut watching().observers, observer);
}

/// Tells the observers what differs from what they last heard. `albums` says that the game's own albums
/// changed, which the list of assets does not show.
pub(super) fn changed(albums: bool) {
    if watching().observers.is_empty() {
        return;
    }
    done_blocks::run(0, move || tell(albums));
}

fn tell(albums: bool) {
    let now = readable_list();
    let (altered, deleted, added, heard) = {
        let mut all = watching();
        let altered: Vec<&str> = now
            .iter()
            .filter(|item| all.seen.iter().any(|old| old.key == item.key && old != *item))
            .map(|item| item.key.as_str())
            .collect();
        let deleted: Vec<&str> = all
            .seen
            .iter()
            .filter(|old| !now.iter().any(|item| item.key == old.key))
            .map(|old| old.key.as_str())
            .collect();
        let added = now.iter().any(|item| !all.seen.iter().any(|old| old.key == item.key));
        let (altered, deleted) = (altered.join("\n"), deleted.join("\n"));
        all.seen.clone_from(&now);
        forget(&mut all.observers, 0);
        let heard: Vec<Id> = all
            .observers
            .iter()
            .map(|place| counted::load_weak_retained(&**place))
            .filter(|&observer| observer != 0)
            .collect();
        (altered, deleted, added, heard)
    };
    let nothing = altered.is_empty() && deleted.is_empty() && !added && !albums;
    // The asset objects take their new values before anyone is told.
    for item in &now {
        if altered.lines().any(|key| key == item.key) {
            fetch::asset(item);
        }
    }
    for observer in heard {
        if !nothing && runtime::responds(observer, HEARS) {
            let change = runtime::alloc_instance(runtime::class_named("PHChange"));
            property_set_object(change, "altered", string::hand_out(&altered));
            property_set_object(change, "deleted", string::hand_out(&deleted));
            runtime::send(observer, HEARS, &[change]);
            counted::release(change);
        }
        counted::release(observer);
    }
}

fn keys_of(change: Id, which: &'static str) -> Vec<String> {
    let keys = text(property_get(change, which).unwrap_or(0) as Id);
    keys.lines().map(str::to_string).collect()
}

fn count_of(collection: Id) -> u64 {
    property_get(collection, "estimatedAssetCount").unwrap_or(0)
}

fn object_details(after: Id, deleted: bool, content: bool) -> Id {
    let details = counted::autorelease(runtime::alloc_instance(runtime::class_named("PHObjectChangeDetails")));
    property_set_object(details, "objectBeforeChanges", after);
    property_set_object(details, "objectAfterChanges", if deleted { 0 } else { after });
    property_set(details, "assetContentChanged", u64::from(content));
    property_set(details, "objectWasDeleted", u64::from(deleted));
    details
}

/// Nil when the change left the asset or album alone.
extern "C" fn details_for_object(this: Id, _: Sel, object: Id) -> Id {
    if object == 0 {
        return 0;
    }
    if let Some(key) = fetch::key_of_object(object) {
        let deleted = keys_of(this, "deleted").contains(&key);
        let altered = keys_of(this, "altered").contains(&key);
        return if deleted || altered {
            object_details(object, deleted, altered)
        } else {
            0
        };
    }
    let name = fetch::album_name(object);
    let held = count_of(object);
    let found = fetch::plain(&Scope::AlbumsNamed(vec![name]));
    match found.first() {
        None => object_details(object, true, false),
        Some(&now) if count_of(now) != held => object_details(now, false, false),
        Some(_) => 0,
    }
}

/// Nil when the change left the result as it was.
extern "C" fn details_for_result(this: Id, _: Sel, result: Id) -> Id {
    let Some(query) = fetch::query_of(result) else {
        return 0;
    };
    let count = runtime::send(result, "count", &[]);
    let before: Vec<Id> = (0..count)
        .map(|index| runtime::send(result, "objectAtIndex:", &[index]))
        .collect();
    let counts: Vec<u64> = before.iter().map(|&object| count_of(object)).collect();
    let after = fetch::find(&query.0, &query.1);
    let altered = keys_of(this, "altered");
    let touched: Vec<Id> = after
        .iter()
        .copied()
        .filter(|&object| match fetch::key_of_object(object) {
            Some(key) => altered.contains(&key),
            None => before
                .iter()
                .position(|&old| old == object)
                .is_some_and(|index| counts[index] != count_of(object)),
        })
        .collect();
    if before == after && touched.is_empty() {
        return 0;
    }
    let new_result = make_fetch_result(after);
    fetch::remember(new_result, query);
    let touched = collections::array_autoreleased(&touched);
    runtime::send(
        runtime::class_named("PHFetchResultChangeDetails"),
        "changeDetailsFromFetchResult:toFetchResult:changedObjects:",
        &[result, new_result, touched],
    )
}

fn heard(news: &News) {
    if news.event == "changed" {
        changed(false);
    }
}

pub(super) fn register() {
    methods(
        runtime::class_named("PHPhotoLibrary"),
        &[
            ("registerChangeObserver:", add_observer as usize),
            ("unregisterChangeObserver:", remove_observer as usize),
        ],
    );
    methods(
        runtime::class_named("PHChange"),
        &[
            ("changeDetailsForObject:", details_for_object as usize),
            ("changeDetailsForFetchResult:", details_for_result as usize),
        ],
    );
    phone_services::listen(super::store::SERVICE, heard);
}
