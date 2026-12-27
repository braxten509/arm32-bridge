//! CoreFoundation-style reference counting and cleanup for CoreVideo and CoreMedia objects.
//!
//! Used by `crate::apple::core_data::keychain` (via `retained` and `released`) and by `super::{pixel_buffer,
//! samples, texture_cache}` when allocating tracked objects. Uses `crate::apple_objects::runtime`
//! and cleans up entries across sibling tables when a reference count reaches zero.
//!
//! Main parts, in order: shared count map and fast-path flag, public `retained` and `released`,
//! `new_object`, and private `free`.

use super::{attachments, metal_texture_cache, pixel_buffer, samples, texture_cache};
use crate::apple_objects::runtime::{self, Id};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

static COUNTS: Mutex<Option<HashMap<Id, usize>>> = Mutex::new(None);
/// Set once any tracked object exists so `CFRetain`/`CFRelease` on other objects stay cheap.
static ANY_TRACKED: AtomicBool = AtomicBool::new(false);

/// Increments the reference count for a tracked CoreVideo or CoreMedia object (`CFRetain`).
pub fn retained(object: Id) {
    if !ANY_TRACKED.load(Ordering::Relaxed) {
        return;
    }
    if let Some(count) = COUNTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_mut()
        .and_then(|counts| counts.get_mut(&object))
    {
        *count += 1;
    }
}

/// Decrements the reference count for a tracked object and frees its backing state at zero.
pub fn released(object: Id) {
    if !ANY_TRACKED.load(Ordering::Relaxed) {
        return;
    }
    let last = {
        let mut guard = COUNTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(counts) = guard.as_mut() else { return };
        let Some(count) = counts.get_mut(&object) else { return };
        *count -= 1;
        if *count == 0 {
            counts.remove(&object);
            true
        } else {
            false
        }
    };
    if last {
        free(object);
    }
}

/// Allocates a CoreFoundation-style Objective-C instance with initial reference count 1.
pub(super) fn new_object(class: &str) -> Id {
    let object = runtime::alloc_instance(runtime::class_named(class));
    ANY_TRACKED.store(true, Ordering::Relaxed);
    COUNTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get_or_insert_with(HashMap::new)
        .insert(object, 1);
    object
}

fn free(object: Id) {
    attachments::forget(object);
    crate::apple::media::core_media::forget(object);
    if let Some(textures) = pixel_buffer::remove_buffer(object) {
        texture_cache::detach_textures(&textures);
        metal_texture_cache::detach_textures(&textures);
    }
    texture_cache::remove_texture(object);
    metal_texture_cache::remove_texture(object);
    for owned in samples::remove_sample(object) {
        if owned != 0 {
            released(owned);
        }
    }
    samples::remove_part(object);
    texture_cache::remove_cache(object);
    metal_texture_cache::remove_cache(object);
}
