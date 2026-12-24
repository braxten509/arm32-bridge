//! Thread-safe `NSCache` stand-in backed by dictionary pair storage without automatic eviction.
//!
//! Used by `super::register` to define `NSCache`. Uses a single reentrant lock so a key's
//! `-isEqual:` implementation can safely inspect a cache on the same thread.
//!
//! Uses `super::dictionary` storage helpers, `crate::apple::shared::{object, stored_settings}`,
//! `crate::apple_objects::runtime`, and `crate::apple_system::libc::parking::Reentrant`.
//!
//! Main parts, in order: reentrant lock static, `register`, lock helper, and `NSCache` methods.

use super::dictionary::{
    dictionary_init, dictionary_object_for_key, dictionary_remove, dictionary_remove_all, store_pair,
};
use super::COLLECTION_INSTANCE_SIZE;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::stored_settings::{stored_settings, Setting};
use crate::apple_objects::runtime::{Id, Sel};
use crate::apple_system::libc::parking::Reentrant;

/// Reentrant lock guarding all `NSCache` operations across threads.
static CACHE_LOCK: Reentrant = Reentrant::new();

pub(super) fn register() {
    // `NSCache` keeps entries like a dictionary without evicting on its own.
    let cache = define_class("NSCache", "NSObject", COLLECTION_INSTANCE_SIZE);
    methods(
        cache,
        &[
            ("init", dictionary_init as usize),
            ("objectForKey:", cache_object_for_key as usize),
            ("setObject:forKey:", cache_set as usize),
            ("setObject:forKey:cost:", cache_set_with_cost as usize),
            ("removeObjectForKey:", cache_remove as usize),
            ("removeAllObjects", cache_remove_all as usize),
        ],
    );
    stored_settings(
        cache,
        &[
            ("name", Setting::Copied),
            ("delegate", Setting::Weak),
            ("countLimit", Setting::Integer(0)),
            ("totalCostLimit", Setting::Integer(0)),
            ("evictsObjectsWithDiscardedContent", Setting::Flag(true)),
        ],
    );
}

fn with_cache<T>(work: impl FnOnce() -> T) -> T {
    CACHE_LOCK.enter();
    let result = work();
    CACHE_LOCK.exit();
    result
}

extern "C" fn cache_object_for_key(this: Id, selector: Sel, key: Id) -> Id {
    with_cache(|| dictionary_object_for_key(this, selector, key))
}

extern "C" fn cache_set(this: Id, _: Sel, value: Id, key: Id) {
    with_cache(|| store_pair(this, value, key))
}

extern "C" fn cache_set_with_cost(this: Id, selector: Sel, value: Id, key: Id, _cost: usize) {
    cache_set(this, selector, value, key)
}

extern "C" fn cache_remove(this: Id, selector: Sel, key: Id) {
    with_cache(|| dictionary_remove(this, selector, key))
}

extern "C" fn cache_remove_all(this: Id, selector: Sel) {
    with_cache(|| dictionary_remove_all(this, selector))
}
