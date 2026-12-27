//! Music player queue descriptors, queue snapshots, mutable queues, and application queue player.
//!
//! Used by `super::register` to implement `MPMusicPlayerQueueDescriptor` and its three subclasses,
//! `MPMusicPlayerPlayParameters`, `MPMusicPlayerControllerQueue`,
//! `MPMusicPlayerControllerMutableQueue`, `MPMusicPlayerApplicationController`, and modern queue
//! methods on `MPMusicPlayerController`.
//!
//! Uses `crate::apple::core_data::collections`, `crate::apple::shared::{counted, done_blocks,
//! object, properties}`, `crate::apple_objects::runtime`, and `crate::apple_system::mach`.
//!
//! Main parts, in order: playback constants and singleton storage, `register`, descriptor classes,
//! queue snapshot and mutable queue classes, and `MPMusicPlayerController` queue extensions.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::apple::core_data::{collections, string};
use crate::apple::shared::counted;
use crate::apple::shared::done_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::{block_copy, block_release, BlockHeader};

const OBJECT_INSTANCE_SIZE: usize = 8;
const NOT_FOUND: usize = isize::MAX as usize;
const PLAYBACK_STOPPED: u64 = 0;
const PLAYBACK_SEEKING_FORWARD: u64 = 4;
const PLAYBACK_SEEKING_BACKWARD: u64 = 5;

static APPLICATION_MUSIC_PLAYER: OnceLock<Id> = OnceLock::new();
static APPLICATION_QUEUE_PLAYER: OnceLock<Id> = OnceLock::new();
static SYSTEM_MUSIC_PLAYER: OnceLock<Id> = OnceLock::new();
static DESCRIPTOR_BOUNDS: Mutex<Option<HashMap<(Id, Id), (Option<f64>, Option<f64>)>>> = Mutex::new(None);

/// Registers music player queue descriptor, queue, and controller extension classes.
pub(super) fn register() {
    register_descriptors();
    register_queues();
    register_controller_extensions();
}

fn register_descriptors() {
    let _base = define_class("MPMusicPlayerQueueDescriptor", "NSObject", OBJECT_INSTANCE_SIZE);

    let media_descriptor = define_class(
        "MPMusicPlayerMediaItemQueueDescriptor",
        "MPMusicPlayerQueueDescriptor",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        media_descriptor,
        &[
            ("initWithQuery:", media_descriptor_init_query as usize),
            ("initWithItemCollection:", media_descriptor_init_collection as usize),
            ("query", media_descriptor_query as usize),
            ("itemCollection", media_descriptor_collection as usize),
            ("startItem", media_descriptor_start_item as usize),
            ("setStartItem:", media_descriptor_set_start_item as usize),
            ("setStartTime:forItem:", descriptor_set_start_time as usize),
            ("setEndTime:forItem:", descriptor_set_end_time as usize),
        ],
    );

    let store_descriptor = define_class(
        "MPMusicPlayerStoreQueueDescriptor",
        "MPMusicPlayerQueueDescriptor",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        store_descriptor,
        &[
            ("initWithStoreIDs:", store_descriptor_init as usize),
            ("storeIDs", store_descriptor_ids as usize),
            ("setStoreIDs:", store_descriptor_set_ids as usize),
            ("startItemID", store_descriptor_start_id as usize),
            ("setStartItemID:", store_descriptor_set_start_id as usize),
            ("setStartTime:forItemWithStoreID:", descriptor_set_start_time as usize),
            ("setEndTime:forItemWithStoreID:", descriptor_set_end_time as usize),
        ],
    );

    let play_parameters = define_class("MPMusicPlayerPlayParameters", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(
        play_parameters,
        &[
            ("initWithDictionary:", play_parameters_init as usize),
            ("dictionary", play_parameters_dictionary as usize),
        ],
    );

    let parameters_descriptor = define_class(
        "MPMusicPlayerPlayParametersQueueDescriptor",
        "MPMusicPlayerQueueDescriptor",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        parameters_descriptor,
        &[
            ("initWithPlayParametersQueue:", parameters_descriptor_init as usize),
            ("playParametersQueue", parameters_descriptor_queue as usize),
            ("setPlayParametersQueue:", parameters_descriptor_set_queue as usize),
            ("startItemPlayParameters", parameters_descriptor_start as usize),
            ("setStartItemPlayParameters:", parameters_descriptor_set_start as usize),
            (
                "setStartTime:forItemWithPlayParameters:",
                descriptor_set_start_time as usize,
            ),
            (
                "setEndTime:forItemWithPlayParameters:",
                descriptor_set_end_time as usize,
            ),
        ],
    );
}

fn register_queues() {
    let queue = define_class("MPMusicPlayerControllerQueue", "NSObject", OBJECT_INSTANCE_SIZE);
    methods(queue, &[("items", queue_items_getter as usize)]);

    let mutable_queue = define_class(
        "MPMusicPlayerControllerMutableQueue",
        "MPMusicPlayerControllerQueue",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        mutable_queue,
        &[
            ("insertQueueDescriptor:afterItem:", mutable_queue_insert as usize),
            ("removeItem:", mutable_queue_remove as usize),
        ],
    );

    let application_controller = define_class(
        "MPMusicPlayerApplicationController",
        "MPMusicPlayerController",
        OBJECT_INSTANCE_SIZE,
    );
    methods(
        application_controller,
        &[(
            "performQueueTransaction:completionHandler:",
            application_perform_transaction as usize,
        )],
    );

    let _system_controller = define_class(
        "MPMusicPlayerSystemController",
        "MPMusicPlayerController",
        OBJECT_INSTANCE_SIZE,
    );
}

fn register_controller_extensions() {
    let controller = runtime::class_named("MPMusicPlayerController");
    if controller == 0 {
        return;
    }
    class_methods(
        controller,
        &[
            ("applicationMusicPlayer", application_music_player as usize),
            ("applicationQueuePlayer", application_queue_player as usize),
            ("iPodMusicPlayer", system_music_player as usize),
            ("systemMusicPlayer", system_music_player as usize),
        ],
    );
    methods(
        controller,
        &[
            ("setQueueWithDescriptor:", controller_set_queue_descriptor as usize),
            ("setQueueWithStoreIDs:", controller_set_queue_store_ids as usize),
            ("prependQueueDescriptor:", controller_prepend_descriptor as usize),
            ("appendQueueDescriptor:", controller_append_descriptor as usize),
            (
                "prepareToPlayWithCompletionHandler:",
                controller_prepare_with_completion as usize,
            ),
            (
                "openToPlayQueueDescriptor:",
                controller_open_to_play_descriptor as usize,
            ),
            ("beginSeekingForward", controller_begin_seeking_forward as usize),
            ("beginSeekingBackward", controller_begin_seeking_backward as usize),
            ("endSeeking", controller_end_seeking as usize),
        ],
    );
}

define_property!(
    media_descriptor_start_item,
    media_descriptor_set_start_item,
    "startItem",
    id,
    0
);
define_property!(
    store_descriptor_start_id,
    store_descriptor_set_start_id,
    "startItemID",
    copy,
    0
);
define_property!(
    parameters_descriptor_start,
    parameters_descriptor_set_start,
    "startItemPlayParameters",
    id,
    0
);

fn descriptor_items(descriptor: Id) -> Vec<Id> {
    if descriptor == 0 {
        return Vec::new();
    }
    if runtime::responds(descriptor, "itemCollection") {
        let collection = runtime::send(descriptor, "itemCollection", &[]);
        if collection != 0 {
            return collections::array_items(runtime::send(collection, "items", &[]));
        }
    }
    if runtime::responds(descriptor, "query") {
        let query = runtime::send(descriptor, "query", &[]);
        if query != 0 {
            return collections::array_items(runtime::send(query, "items", &[]));
        }
    }
    Vec::new()
}

fn current_queue_items(controller: Id) -> Vec<Id> {
    collections::array_items(property_get(controller, "queueItems").unwrap_or(0) as Id)
}

fn update_controller_queue(controller: Id, items: &[Id], start_item: Id) {
    let stored = collections::array_from(items);
    property_set_object(controller, "queueItems", stored);
    counted::release(stored);
    let index = if start_item != 0 {
        items.iter().position(|&item| item == start_item).unwrap_or(0)
    } else {
        0
    };
    if let Some(&selected) = items.get(index) {
        property_set(controller, "nowPlayingIndex", index as u64);
        property_set_object(controller, "nowPlayingItem", selected);
    } else {
        property_set(controller, "nowPlayingIndex", NOT_FOUND as u64);
        property_set_object(controller, "nowPlayingItem", 0);
    }
}

extern "C" fn media_descriptor_init_query(this: Id, _: Sel, query: Id) -> Id {
    property_set_object(this, "query", query);
    this
}

extern "C" fn media_descriptor_init_collection(this: Id, _: Sel, collection: Id) -> Id {
    property_set_object(this, "itemCollection", collection);
    this
}

extern "C" fn media_descriptor_query(this: Id, _: Sel) -> Id {
    property_get(this, "query").unwrap_or(0) as Id
}

extern "C" fn media_descriptor_collection(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "itemCollection").unwrap_or(0) as Id;
    if stored != 0 {
        return stored;
    }
    if property_get(this, "query").unwrap_or(0) != 0 {
        let empty = collections::array_from(&[]);
        let created = runtime::send(
            runtime::class_named("MPMediaItemCollection"),
            "collectionWithItems:",
            &[empty],
        );
        counted::release(empty);
        property_set_object(this, "itemCollection", created);
        return created;
    }
    0
}

extern "C" fn descriptor_set_start_time(this: Id, _: Sel, start_time: f64, key: Id) {
    if key == 0 {
        return;
    }
    let mut guard = DESCRIPTOR_BOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard
        .get_or_insert_with(HashMap::new)
        .entry((this, key))
        .or_insert((None, None));
    entry.0 = Some(start_time);
}

extern "C" fn descriptor_set_end_time(this: Id, _: Sel, end_time: f64, key: Id) {
    if key == 0 {
        return;
    }
    let mut guard = DESCRIPTOR_BOUNDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = guard
        .get_or_insert_with(HashMap::new)
        .entry((this, key))
        .or_insert((None, None));
    entry.1 = Some(end_time);
}

extern "C" fn store_descriptor_init(this: Id, _: Sel, store_ids: Id) -> Id {
    store_descriptor_set_ids(this, 0, store_ids);
    this
}

extern "C" fn store_descriptor_ids(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "storeIDs").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn store_descriptor_set_ids(this: Id, _: Sel, store_ids: Id) {
    let items = collections::array_items(store_ids);
    let stored = collections::array_from(&items);
    property_set_object(this, "storeIDs", stored);
    counted::release(stored);
}

extern "C" fn play_parameters_init(this: Id, _: Sel, dictionary: Id) -> Id {
    if dictionary == 0 {
        return 0;
    }
    let has_id = runtime::send(dictionary, "objectForKey:", &[string::make("id")]) != 0;
    let has_kind = runtime::send(dictionary, "objectForKey:", &[string::make("kind")]) != 0;
    if !has_id || !has_kind {
        return 0;
    }
    let copied = runtime::send(dictionary, "copy", &[]);
    property_set_object(this, "dictionary", copied);
    counted::release(copied);
    this
}

extern "C" fn play_parameters_dictionary(this: Id, _: Sel) -> Id {
    property_get(this, "dictionary").unwrap_or(0) as Id
}

extern "C" fn parameters_descriptor_init(this: Id, _: Sel, queue: Id) -> Id {
    parameters_descriptor_set_queue(this, 0, queue);
    this
}

extern "C" fn parameters_descriptor_queue(this: Id, _: Sel) -> Id {
    let stored = property_get(this, "playParametersQueue").unwrap_or(0) as Id;
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn parameters_descriptor_set_queue(this: Id, _: Sel, queue: Id) {
    let items = collections::array_items(queue);
    let stored = collections::array_from(&items);
    property_set_object(this, "playParametersQueue", stored);
    counted::release(stored);
}

extern "C" fn queue_items_getter(this: Id, _: Sel) -> Id {
    let items = collections::array_items(property_get(this, "items").unwrap_or(0) as Id);
    collections::array_autoreleased(&items)
}

extern "C" fn mutable_queue_insert(this: Id, _: Sel, descriptor: Id, after_item: Id) {
    let added = descriptor_items(descriptor);
    if added.is_empty() {
        return;
    }
    let mut items = collections::array_items(property_get(this, "items").unwrap_or(0) as Id);
    let insert_at = if after_item == 0 {
        0
    } else {
        items
            .iter()
            .position(|&candidate| candidate == after_item)
            .map(|position| position + 1)
            .unwrap_or(items.len())
    };
    items.splice(insert_at..insert_at, added);
    let stored = collections::array_from(&items);
    property_set_object(this, "items", stored);
    counted::release(stored);
}

extern "C" fn mutable_queue_remove(this: Id, _: Sel, item: Id) {
    if item == 0 {
        return;
    }
    let mut items = collections::array_items(property_get(this, "items").unwrap_or(0) as Id);
    items.retain(|&candidate| candidate != item);
    let stored = collections::array_from(&items);
    property_set_object(this, "items", stored);
    counted::release(stored);
}

fn make_controller_instance(class_name: &str) -> Id {
    let instance = runtime::alloc_instance(runtime::class_named(class_name));
    property_set(instance, "playbackState", PLAYBACK_STOPPED);
    property_set(instance, "volume", 1.0f32.to_bits() as u64);
    property_set(instance, "nowPlayingIndex", 0);
    instance
}

extern "C" fn application_music_player(_: Class, _: Sel) -> Id {
    *APPLICATION_MUSIC_PLAYER.get_or_init(|| make_controller_instance("MPMusicPlayerApplicationController"))
}

extern "C" fn application_queue_player(_: Class, _: Sel) -> Id {
    *APPLICATION_QUEUE_PLAYER.get_or_init(|| make_controller_instance("MPMusicPlayerApplicationController"))
}

extern "C" fn system_music_player(_: Class, _: Sel) -> Id {
    *SYSTEM_MUSIC_PLAYER.get_or_init(|| make_controller_instance("MPMusicPlayerSystemController"))
}

extern "C" fn application_perform_transaction(this: Id, _: Sel, queue_transaction: usize, completion_handler: usize) {
    let mutable_queue = runtime::alloc_instance(runtime::class_named("MPMusicPlayerControllerMutableQueue"));
    let initial = collections::array_from(&current_queue_items(this));
    property_set_object(mutable_queue, "items", initial);
    counted::release(initial);

    if queue_transaction != 0 {
        let copied = block_copy(queue_transaction as *mut BlockHeader) as usize;
        let invoke = unsafe { (*(copied as *const BlockHeader)).invoke };
        let call: extern "C" fn(usize, Id) = unsafe { std::mem::transmute(invoke) };
        call(copied, mutable_queue);
        block_release(copied as *mut BlockHeader);
    }

    let updated = collections::array_items(property_get(mutable_queue, "items").unwrap_or(0) as Id);
    let current_item = property_get(this, "nowPlayingItem").unwrap_or(0) as Id;
    update_controller_queue(this, &updated, current_item);

    let snapshot = runtime::alloc_instance(runtime::class_named("MPMusicPlayerControllerQueue"));
    let stored = collections::array_from(&updated);
    property_set_object(snapshot, "items", stored);
    counted::release(stored);
    counted::release(mutable_queue);

    done_blocks::tell_words(completion_handler, [snapshot, 0, 0], vec![snapshot]);
}

extern "C" fn controller_set_queue_descriptor(this: Id, _: Sel, descriptor: Id) {
    property_set_object(this, "queueDescriptor", descriptor);
    let items = descriptor_items(descriptor);
    let start_item = if descriptor != 0 && runtime::responds(descriptor, "startItem") {
        runtime::send(descriptor, "startItem", &[])
    } else {
        0
    };
    property_set(this, "currentPlaybackTime", 0.0f64.to_bits());
    update_controller_queue(this, &items, start_item);
}

extern "C" fn controller_set_queue_store_ids(this: Id, _: Sel, store_ids: Id) {
    let allocated = runtime::alloc_instance(runtime::class_named("MPMusicPlayerStoreQueueDescriptor"));
    let descriptor = runtime::send(allocated, "initWithStoreIDs:", &[store_ids]);
    controller_set_queue_descriptor(this, 0, descriptor);
    counted::release(descriptor);
}

extern "C" fn controller_prepend_descriptor(this: Id, _: Sel, descriptor: Id) {
    let added = descriptor_items(descriptor);
    if added.is_empty() {
        return;
    }
    let mut items = current_queue_items(this);
    let current = property_get(this, "nowPlayingIndex").unwrap_or(NOT_FOUND as u64) as usize;
    let insert_at = if current != NOT_FOUND && current < items.len() {
        current + 1
    } else {
        0
    };
    items.splice(insert_at..insert_at, added);
    let current_item = property_get(this, "nowPlayingItem").unwrap_or(0) as Id;
    update_controller_queue(this, &items, current_item);
}

extern "C" fn controller_append_descriptor(this: Id, _: Sel, descriptor: Id) {
    let added = descriptor_items(descriptor);
    if added.is_empty() {
        return;
    }
    let mut items = current_queue_items(this);
    items.extend(added);
    let current_item = property_get(this, "nowPlayingItem").unwrap_or(0) as Id;
    update_controller_queue(this, &items, current_item);
}

extern "C" fn controller_prepare_with_completion(this: Id, _: Sel, completion: usize) {
    property_set(this, "isPreparedToPlay", 1);
    done_blocks::tell(completion, &[0]);
}

extern "C" fn controller_open_to_play_descriptor(this: Id, _: Sel, descriptor: Id) {
    controller_set_queue_descriptor(this, 0, descriptor);
    runtime::send(this, "play", &[]);
}

extern "C" fn controller_begin_seeking_forward(this: Id, _: Sel) {
    let current = property_get(this, "playbackState").unwrap_or(PLAYBACK_STOPPED);
    if current != PLAYBACK_SEEKING_FORWARD && current != PLAYBACK_SEEKING_BACKWARD {
        property_set(this, "stateBeforeSeeking", current);
    }
    property_set(this, "playbackState", PLAYBACK_SEEKING_FORWARD);
}

extern "C" fn controller_begin_seeking_backward(this: Id, _: Sel) {
    let current = property_get(this, "playbackState").unwrap_or(PLAYBACK_STOPPED);
    if current != PLAYBACK_SEEKING_FORWARD && current != PLAYBACK_SEEKING_BACKWARD {
        property_set(this, "stateBeforeSeeking", current);
    }
    property_set(this, "playbackState", PLAYBACK_SEEKING_BACKWARD);
}

extern "C" fn controller_end_seeking(this: Id, _: Sel) {
    let prior = property_get(this, "stateBeforeSeeking").unwrap_or(PLAYBACK_STOPPED);
    property_set(this, "playbackState", prior);
}
