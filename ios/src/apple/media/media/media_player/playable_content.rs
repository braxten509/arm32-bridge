//! Playable content items and manager (`MPContentItem`, `MPPlayableContentManager`).
//!
//! Used by `super::register` so audio apps configuring CarPlay and external playable content trees
//! find every documented class and method without missing selectors.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::shared::{object, properties}`,
//! and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: singleton storage, `register`, `MPContentItem` methods,
//! `MPPlayableContentManagerContext` methods, and `MPPlayableContentManager` methods.

use std::sync::OnceLock;

use crate::apple::core_data::collections;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const OBJECT_INSTANCE_SIZE: usize = 8;

static SHARED_CONTENT_MANAGER: OnceLock<Id> = OnceLock::new();

/// Registers `MPContentItem`, `MPPlayableContentManagerContext`, and `MPPlayableContentManager`.
pub(super) fn register() {
    register_content_item();
    register_context();
    register_manager();
}

fn register_content_item() {
    let item = define_class("MPContentItem", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        item,
        &[
            ("initWithIdentifier:", item_init_with_identifier as usize),
            ("identifier", item_identifier as usize),
            ("title", item_title as usize),
            ("setTitle:", item_set_title as usize),
            ("subtitle", item_subtitle as usize),
            ("setSubtitle:", item_set_subtitle as usize),
            ("artwork", item_artwork as usize),
            ("setArtwork:", item_set_artwork as usize),
            ("isContainer", item_is_container as usize),
            ("setContainer:", item_set_container as usize),
            ("isPlayable", item_is_playable as usize),
            ("setPlayable:", item_set_playable as usize),
            ("isStreamingContent", item_is_streaming as usize),
            ("setStreamingContent:", item_set_streaming as usize),
            ("isExplicitContent", item_is_explicit as usize),
            ("setExplicitContent:", item_set_explicit as usize),
            ("playbackProgress", item_playback_progress as usize),
            ("setPlaybackProgress:", item_set_playback_progress as usize),
        ],
    );
}

fn register_context() {
    let context = define_class("MPPlayableContentManagerContext", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        context,
        &[
            ("enforcedContentItemsCount", context_enforced_count as usize),
            ("enforcedContentTreeDepth", context_enforced_depth as usize),
            ("contentLimitsEnforced", context_limits_enforced as usize),
            ("contentLimitsEnabled", context_limits_enabled as usize),
            ("endpointAvailable", context_endpoint_available as usize),
        ],
    );
}

fn register_manager() {
    let manager = define_class("MPPlayableContentManager", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(manager, &[("sharedContentManager", shared_content_manager as usize)]);
    methods(
        manager,
        &[
            ("dataSource", manager_data_source as usize),
            ("setDataSource:", manager_set_data_source as usize),
            ("delegate", manager_delegate as usize),
            ("setDelegate:", manager_set_delegate as usize),
            ("context", manager_context as usize),
            ("nowPlayingIdentifiers", manager_now_playing_identifiers as usize),
            (
                "setNowPlayingIdentifiers:",
                manager_set_now_playing_identifiers as usize,
            ),
            ("reloadData", manager_reload_data as usize),
            ("beginUpdates", manager_begin_updates as usize),
            ("endUpdates", manager_end_updates as usize),
        ],
    );
}

define_property!(item_title, item_set_title, "title", copy, 0);
define_property!(item_subtitle, item_set_subtitle, "subtitle", copy, 0);
define_property!(item_artwork, item_set_artwork, "artwork", id, 0);
define_property!(item_is_container, item_set_container, "isContainer", bool, false);
define_property!(item_is_playable, item_set_playable, "isPlayable", bool, false);
define_property!(item_is_streaming, item_set_streaming, "isStreamingContent", bool, false);
define_property!(item_is_explicit, item_set_explicit, "isExplicitContent", bool, false);
define_property!(
    item_playback_progress,
    item_set_playback_progress,
    "playbackProgress",
    f32,
    0.0
);
define_property!(manager_data_source, manager_set_data_source, "dataSource", assign, 0);
define_property!(manager_delegate, manager_set_delegate, "delegate", assign, 0);

extern "C" fn item_init_with_identifier(this: Id, _: Sel, identifier: Id) -> Id {
    let copied = if identifier != 0 {
        runtime::send(identifier, "copy", &[])
    } else {
        0
    };
    property_set_object(this, "identifier", copied);
    if copied != 0 {
        runtime::send(copied, "release", &[]);
    }
    this
}

extern "C" fn item_identifier(this: Id, _: Sel) -> Id {
    property_get(this, "identifier").unwrap_or(0) as Id
}

extern "C" fn context_enforced_count(this: Id, _: Sel) -> isize {
    property_get(this, "enforcedContentItemsCount").unwrap_or(0) as isize
}

extern "C" fn context_enforced_depth(this: Id, _: Sel) -> isize {
    property_get(this, "enforcedContentTreeDepth").unwrap_or(0) as isize
}

extern "C" fn context_limits_enforced(this: Id, _: Sel) -> bool {
    property_get(this, "contentLimitsEnforced").unwrap_or(0) != 0
}

extern "C" fn context_limits_enabled(this: Id, _: Sel) -> bool {
    property_get(this, "contentLimitsEnabled").unwrap_or(0) != 0
}

extern "C" fn context_endpoint_available(this: Id, _: Sel) -> bool {
    property_get(this, "endpointAvailable").unwrap_or(0) != 0
}

extern "C" fn shared_content_manager(_: Class, _: Sel) -> Id {
    *SHARED_CONTENT_MANAGER.get_or_init(|| {
        let manager = runtime::alloc_instance(runtime::class_named("MPPlayableContentManager"));
        let context = runtime::alloc_instance(runtime::class_named("MPPlayableContentManagerContext"));
        property_set_object(manager, "context", context);
        runtime::send(context, "release", &[]);
        manager
    })
}

extern "C" fn manager_context(this: Id, _: Sel) -> Id {
    let existing = property_get(this, "context").unwrap_or(0) as Id;
    if existing != 0 {
        return existing;
    }
    let context = runtime::alloc_instance(runtime::class_named("MPPlayableContentManagerContext"));
    property_set_object(this, "context", context);
    runtime::send(context, "release", &[]);
    context
}

extern "C" fn manager_now_playing_identifiers(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "nowPlayingIdentifiers").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn manager_set_now_playing_identifiers(this: Id, _: Sel, identifiers: Id) {
    let items = collections::array_items(identifiers);
    let stored = collections::array_from(&items);
    property_set_object(this, "nowPlayingIdentifiers", stored);
    runtime::send(stored, "release", &[]);
}

extern "C" fn manager_reload_data(this: Id, _: Sel) {
    let count = property_get(this, "reloadCount").unwrap_or(0);
    property_set(this, "reloadCount", count.saturating_add(1));
}

extern "C" fn manager_begin_updates(this: Id, _: Sel) {
    let depth = property_get(this, "updateDepth").unwrap_or(0);
    property_set(this, "updateDepth", depth.saturating_add(1));
}

extern "C" fn manager_end_updates(this: Id, _: Sel) {
    let depth = property_get(this, "updateDepth").unwrap_or(0);
    property_set(this, "updateDepth", depth.saturating_sub(1));
}
