//! `NSCachedURLResponse` and per-request `NSURLCache` entry storage.
//!
//! Used by `super::url_protocol` during registration and cached-response validation so URL caching
//! stays decoupled from `NSURLProtocol` startup and redirect handling.
//!
//! Uses `crate::apple::core_data::{data, string}`, `crate::apple::shared::{counted, object,
//! properties}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: cache entry table, `register`, public `cached_response` and `cached_data`
//! accessors, and private Objective-C method handlers.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::apple::core_data::{data, string};
use crate::apple::shared::counted;
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

static URL_CACHE_ENTRIES: Mutex<Option<HashMap<(Id, String), Id>>> = Mutex::new(None);

/// Registers `NSCachedURLResponse` and entry lookup/storage methods on `NSURLCache`.
pub(super) fn register() {
    let cached = define_class("NSCachedURLResponse", "NSObject", 8);
    methods(
        cached,
        &[
            ("initWithResponse:data:", cached_init as usize),
            (
                "initWithResponse:data:userInfo:storagePolicy:",
                cached_init_full as usize,
            ),
            ("response", cached_response as usize),
            ("data", cached_data as usize),
            ("userInfo", cached_user_info as usize),
            ("storagePolicy", cached_storage_policy as usize),
            ("copyWithZone:", cached_copy as usize),
        ],
    );

    let cache = runtime::class_named("NSURLCache");
    if cache != 0 {
        methods(
            cache,
            &[
                ("cachedResponseForRequest:", cache_get as usize),
                ("storeCachedResponse:forRequest:", cache_store as usize),
                ("removeCachedResponseForRequest:", cache_remove as usize),
                ("removeAllCachedResponses", cache_remove_all as usize),
                ("currentMemoryUsage", cache_memory_usage as usize),
            ],
        );
    }
}

/// Returns the stored `NSURLResponse` of `this` cached URL response.
pub(super) extern "C" fn cached_response(this: Id, _: Sel) -> Id {
    property_get(this, "response").unwrap_or(0) as Id
}

/// Returns the stored `NSData` payload of `this` cached URL response.
pub(super) extern "C" fn cached_data(this: Id, _: Sel) -> Id {
    property_get(this, "data").unwrap_or(0) as Id
}

/// Returns the canonical URL string used as cache key for `request`, if present.
pub(super) fn request_cache_key(request: Id) -> Option<String> {
    if request == 0 {
        return None;
    }
    let url = runtime::send(request, "URL", &[]);
    if url == 0 {
        return None;
    }
    let text = string::get(runtime::send(url, "absoluteString", &[]));
    (!text.is_empty()).then_some(text)
}

extern "C" fn cached_init(this: Id, selector: Sel, response: Id, payload: Id) -> Id {
    cached_init_full(this, selector, response, payload, 0, 0)
}

extern "C" fn cached_init_full(this: Id, _: Sel, response: Id, payload: Id, user_info: Id, policy: usize) -> Id {
    property_set_object(this, "response", response);
    let copied_data = if payload == 0 {
        data::make(&[])
    } else {
        runtime::send(payload, "copy", &[])
    };
    property_set_object(this, "data", copied_data);
    if copied_data != 0 {
        counted::release(copied_data);
    }
    let copied_info = if user_info == 0 {
        0
    } else {
        runtime::send(user_info, "copy", &[])
    };
    property_set_object(this, "userInfo", copied_info);
    if copied_info != 0 {
        counted::release(copied_info);
    }
    property_set(this, "storagePolicy", policy as u64);
    this
}

extern "C" fn cached_user_info(this: Id, _: Sel) -> Id {
    property_get(this, "userInfo").unwrap_or(0) as Id
}

extern "C" fn cached_storage_policy(this: Id, _: Sel) -> usize {
    property_get(this, "storagePolicy").unwrap_or(0) as usize
}

extern "C" fn cached_copy(this: Id, _: Sel, _zone: usize) -> Id {
    counted::retain(this)
}

extern "C" fn cache_get(this: Id, _: Sel, request: Id) -> Id {
    let Some(key) = request_cache_key(request) else {
        return 0;
    };
    let found = {
        let guard = URL_CACHE_ENTRIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard
            .as_ref()
            .and_then(|table| table.get(&(this, key)).copied())
            .unwrap_or(0);
        if entry != 0 {
            counted::keep(entry);
        }
        entry
    };
    if found != 0 {
        counted::autorelease(found)
    } else {
        0
    }
}

extern "C" fn cache_store(this: Id, _: Sel, cached: Id, request: Id) {
    if cached == 0 {
        return;
    }
    let Some(key) = request_cache_key(request) else {
        return;
    };
    counted::keep(cached);
    let previous = URL_CACHE_ENTRIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert((this, key), cached);
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn cache_remove(this: Id, _: Sel, request: Id) {
    let Some(key) = request_cache_key(request) else {
        return;
    };
    let previous = URL_CACHE_ENTRIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|table| table.remove(&(this, key)));
    if let Some(old) = previous {
        counted::release(old);
    }
}

extern "C" fn cache_remove_all(this: Id, _: Sel) {
    let mut removed = Vec::new();
    if let Some(table) = URL_CACHE_ENTRIES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
    {
        table.retain(|&(owner, _), &mut entry| {
            if owner == this {
                removed.push(entry);
                false
            } else {
                true
            }
        });
    }
    for old in removed {
        counted::release(old);
    }
}

extern "C" fn cache_memory_usage(this: Id, _: Sel) -> usize {
    let entries: Vec<Id> = {
        let guard = URL_CACHE_ENTRIES
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let snapshot: Vec<Id> = guard
            .as_ref()
            .map(|table| {
                table
                    .iter()
                    .filter(|&(&(owner, _), _)| owner == this)
                    .map(|(_, &entry)| entry)
                    .collect()
            })
            .unwrap_or_default();
        for &entry in &snapshot {
            if entry != 0 {
                counted::keep(entry);
            }
        }
        snapshot
    };
    let total = entries
        .iter()
        .map(|&entry| {
            let payload = cached_data(entry, 0);
            if payload == 0 {
                0
            } else {
                runtime::send(payload, "length", &[])
            }
        })
        .sum();
    for entry in entries {
        if entry != 0 {
            counted::release(entry);
        }
    }
    total
}
