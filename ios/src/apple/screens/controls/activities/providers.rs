//! `UIActivityItemProvider` and `UIActivityItemsConfiguration` for sharing and copy flows.
//!
//! Used by `super::{register, sheet}`. Uses `super::super::helpers`, `core_data::{collections, string}`,
//! `graphics::geometry`, `shared::{counted, handler_blocks, object, properties, stubs}`,
//! `apple_objects::runtime`, and `apple_system::mach`.
//!
//! Main parts, in order: constants, `register`, `UIActivityItemProvider`, `UIActivityItemsConfiguration`,
//! reading protocol helpers, and `UIResponder`'s configuration property.

use super::super::helpers::{copied, get_id, OBJECT_INSTANCE_SIZE};
use crate::apple::core_data::{collections, string};
use crate::apple::graphics::geometry::Size;
use crate::apple::shared::counted;
use crate::apple::shared::handler_blocks;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple::shared::stubs;
use crate::apple_objects::runtime::{self, Class, Id, Sel};
use crate::apple_system::mach::BlockHeader;

/// Matches `NSOperation`'s instance layout (`{ isa, *mut Operation }`).
const OPERATION_INSTANCE_SIZE: usize = 16;

const METADATA_BLOCK: &str = "activityMetadataProvider";
const ITEM_METADATA_BLOCK: &str = "activityPerItemMetadataProvider";
const PREVIEW_BLOCK: &str = "activityPreviewProvider";
const ACTIVITIES_BLOCK: &str = "activityApplicationActivitiesProvider";

const DEFAULT_INTERACTIONS: [&str; 2] = ["share", "copy"];

/// Registers `UIActivityItemProvider`, `UIActivityItemsConfiguration`, and `UIResponder` support.
pub(super) fn register() {
    runtime::on_object_finished(forget);
    register_provider();
    register_configuration();
    methods(
        runtime::class_named("UIResponder"),
        &[
            ("activityItemsConfiguration", responder_configuration as usize),
            ("setActivityItemsConfiguration:", responder_set_configuration as usize),
        ],
    );
}

/// Items carried by a `UIActivityItemsConfiguration` or any `UIActivityItemsConfigurationReading`.
pub(super) fn configuration_items(configuration: Id) -> Vec<Id> {
    if configuration == 0 {
        return Vec::new();
    }
    let stored = get_id(configuration, "sourceObjects");
    if stored != 0 {
        return collections::array_items(stored);
    }
    if runtime::responds(configuration, "itemProvidersForActivityItemsConfiguration") {
        let providers = runtime::send(configuration, "itemProvidersForActivityItemsConfiguration", &[]);
        if providers != 0 {
            return collections::array_items(providers);
        }
    }
    Vec::new()
}

/// Custom activities offered by a `UIActivityItemsConfigurationReading`.
pub(super) fn configuration_activities(configuration: Id) -> Vec<Id> {
    if configuration == 0 || !runtime::responds(configuration, "applicationActivitiesForActivityItemsConfiguration") {
        return Vec::new();
    }
    let activities = runtime::send(configuration, "applicationActivitiesForActivityItemsConfiguration", &[]);
    if activities == 0 {
        Vec::new()
    } else {
        collections::array_items(activities)
    }
}

fn register_provider() {
    let provider = define_class("UIActivityItemProvider", "NSOperation", OPERATION_INSTANCE_SIZE);
    counted::count_class(provider);
    methods(
        provider,
        &[
            ("initWithPlaceholderItem:", provider_init as usize),
            ("placeholderItem", provider_placeholder as usize),
            ("activityType", provider_activity_type as usize),
            ("item", provider_item as usize),
            ("main", provider_main as usize),
            (
                "activityViewControllerPlaceholderItem:",
                provider_source_placeholder as usize,
            ),
            (
                "activityViewController:itemForActivityType:",
                provider_source_item as usize,
            ),
            (
                "activityViewController:subjectForActivityType:",
                stubs::return_nil as usize,
            ),
            (
                "activityViewController:dataTypeIdentifierForActivityType:",
                stubs::return_nil as usize,
            ),
            (
                "activityViewController:thumbnailImageForActivity:suggestedSize:",
                stubs::return_nil as usize,
            ),
            ("activityViewControllerLinkMetadata:", stubs::return_nil as usize),
        ],
    );
}

fn register_configuration() {
    let configuration = define_class("UIActivityItemsConfiguration", "NSObject", OBJECT_INSTANCE_SIZE);
    class_methods(
        configuration,
        &[
            (
                "activityItemsConfigurationWithObjects:",
                configuration_with_objects as usize,
            ),
            (
                "activityItemsConfigurationWithItemProviders:",
                configuration_with_providers as usize,
            ),
        ],
    );
    methods(
        configuration,
        &[
            ("initWithObjects:", configuration_init_objects as usize),
            ("initWithItemProviders:", configuration_init_providers as usize),
            ("localObject", configuration_local_object as usize),
            ("setLocalObject:", configuration_set_local_object as usize),
            ("supportedInteractions", configuration_interactions as usize),
            ("setSupportedInteractions:", configuration_set_interactions as usize),
            ("metadataProvider", configuration_metadata_provider as usize),
            ("setMetadataProvider:", configuration_set_metadata_provider as usize),
            ("perItemMetadataProvider", configuration_item_metadata_provider as usize),
            (
                "setPerItemMetadataProvider:",
                configuration_set_item_metadata_provider as usize,
            ),
            ("previewProvider", configuration_preview_provider as usize),
            ("setPreviewProvider:", configuration_set_preview_provider as usize),
            (
                "applicationActivitiesProvider",
                configuration_activities_provider as usize,
            ),
            (
                "setApplicationActivitiesProvider:",
                configuration_set_activities_provider as usize,
            ),
            (
                "itemProvidersForActivityItemsConfiguration",
                configuration_read_providers as usize,
            ),
            (
                "activityItemsConfigurationSupportsInteraction:",
                configuration_supports_interaction as usize,
            ),
            (
                "activityItemsConfigurationMetadataForKey:",
                configuration_metadata_for_key as usize,
            ),
            (
                "activityItemsConfigurationMetadataForItemAtIndex:key:",
                configuration_metadata_for_item as usize,
            ),
            (
                "activityItemsConfigurationPreviewForItemAtIndex:intent:suggestedSize:",
                configuration_preview_for_item as usize,
            ),
            (
                "applicationActivitiesForActivityItemsConfiguration",
                configuration_read_activities as usize,
            ),
        ],
    );
}

// ----- UIActivityItemProvider -----

extern "C" fn provider_init(this: Id, _: Sel, placeholder: Id) -> Id {
    property_set_object(this, "placeholderItem", placeholder);
    this
}

extern "C" fn provider_placeholder(this: Id, _: Sel) -> Id {
    get_id(this, "placeholderItem")
}

extern "C" fn provider_activity_type(this: Id, _: Sel) -> Id {
    get_id(this, "activityType")
}

extern "C" fn provider_item(this: Id, _: Sel) -> Id {
    get_id(this, "placeholderItem")
}

extern "C" fn provider_main(this: Id, _: Sel) {
    let resolved = runtime::send(this, "item", &[]);
    property_set_object(this, "resolvedItem", resolved);
    property_set(this, "hasResolvedItem", 1);
}

extern "C" fn provider_source_placeholder(this: Id, _: Sel, _controller: Id) -> Id {
    runtime::send(this, "placeholderItem", &[])
}

extern "C" fn provider_source_item(this: Id, _: Sel, _controller: Id, activity_type: Id) -> Id {
    let same = activity_type == get_id(this, "activityType");
    if same && property_get(this, "hasResolvedItem").unwrap_or(0) != 0 {
        return get_id(this, "resolvedItem");
    }
    property_set_object(this, "activityType", copied(activity_type));
    let resolved = runtime::send(this, "item", &[]);
    property_set_object(this, "resolvedItem", resolved);
    property_set(this, "hasResolvedItem", 1);
    resolved
}

// ----- UIActivityItemsConfiguration -----

extern "C" fn configuration_with_objects(class: Class, _: Sel, objects: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let initialized = runtime::send(allocated, "initWithObjects:", &[objects]);
    counted::autorelease(initialized)
}

extern "C" fn configuration_with_providers(class: Class, _: Sel, providers: Id) -> Id {
    let allocated = runtime::send(class, "alloc", &[]);
    let initialized = runtime::send(allocated, "initWithItemProviders:", &[providers]);
    counted::autorelease(initialized)
}

extern "C" fn configuration_init_objects(this: Id, _: Sel, objects: Id) -> Id {
    let items = collections::array_items(objects);
    let kept = collections::array_from(&items);
    property_set_object(this, "sourceObjects", kept);
    counted::release(kept);

    let provider_class = runtime::class_named("NSItemProvider");
    let mut wrapped = Vec::with_capacity(items.len());
    let mut created = Vec::new();
    for object in items {
        if object == 0 {
            continue;
        }
        if runtime::is_kind_of(object, provider_class) {
            wrapped.push(object);
        } else {
            let allocated = runtime::send(provider_class, "alloc", &[]);
            let provider = runtime::send(allocated, "initWithObject:", &[object]);
            if provider != 0 {
                wrapped.push(provider);
                created.push(provider);
            }
        }
    }
    let providers = collections::array_from(&wrapped);
    property_set_object(this, "itemProviders", providers);
    counted::release(providers);
    for provider in created {
        counted::release(provider);
    }
    this
}

extern "C" fn configuration_init_providers(this: Id, _: Sel, providers: Id) -> Id {
    let items = collections::array_items(providers);
    let kept = collections::array_from(&items);
    property_set_object(this, "itemProviders", kept);
    counted::release(kept);
    this
}

extern "C" fn configuration_local_object(this: Id, _: Sel) -> Id {
    get_id(this, "localObject")
}

extern "C" fn configuration_set_local_object(this: Id, _: Sel, object: Id) {
    property_set_object(this, "localObject", object);
}

extern "C" fn configuration_interactions(this: Id, _: Sel) -> Id {
    let stored = get_id(this, "supportedInteractions");
    if stored != 0 {
        return stored;
    }
    let defaults: Vec<Id> = DEFAULT_INTERACTIONS.iter().map(|name| string::hand_out(name)).collect();
    collections::array_autoreleased(&defaults)
}

extern "C" fn configuration_set_interactions(this: Id, _: Sel, interactions: Id) {
    let list = if interactions == 0 {
        0
    } else {
        collections::array_from(&collections::array_items(interactions))
    };
    property_set_object(this, "supportedInteractions", list);
    if list != 0 {
        counted::release(list);
    }
}

extern "C" fn configuration_metadata_provider(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, METADATA_BLOCK)
}

extern "C" fn configuration_set_metadata_provider(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, METADATA_BLOCK, block);
}

extern "C" fn configuration_item_metadata_provider(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, ITEM_METADATA_BLOCK)
}

extern "C" fn configuration_set_item_metadata_provider(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, ITEM_METADATA_BLOCK, block);
}

extern "C" fn configuration_preview_provider(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, PREVIEW_BLOCK)
}

extern "C" fn configuration_set_preview_provider(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, PREVIEW_BLOCK, block);
}

extern "C" fn configuration_activities_provider(this: Id, _: Sel) -> usize {
    handler_blocks::get(this, ACTIVITIES_BLOCK)
}

extern "C" fn configuration_set_activities_provider(this: Id, _: Sel, block: usize) {
    handler_blocks::set(this, ACTIVITIES_BLOCK, block);
}

// ----- UIActivityItemsConfigurationReading -----

extern "C" fn configuration_read_providers(this: Id, _: Sel) -> Id {
    let stored = get_id(this, "itemProviders");
    if stored != 0 {
        stored
    } else {
        collections::array_autoreleased(&[])
    }
}

extern "C" fn configuration_supports_interaction(this: Id, _: Sel, interaction: Id) -> bool {
    if interaction == 0 {
        return false;
    }
    let wanted = string::get(interaction);
    let stored = get_id(this, "supportedInteractions");
    if stored == 0 {
        return DEFAULT_INTERACTIONS.iter().any(|known| *known == wanted);
    }
    collections::array_items(stored)
        .into_iter()
        .any(|entry| string::get(entry) == wanted)
}

extern "C" fn configuration_metadata_for_key(this: Id, _: Sel, key: Id) -> Id {
    let block = handler_blocks::copy_for_call(this, METADATA_BLOCK);
    if block == 0 {
        return 0;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let answer = invoke(block, key);
    handler_blocks::release(block);
    answer
}

extern "C" fn configuration_metadata_for_item(this: Id, _: Sel, index: isize, key: Id) -> Id {
    let block = handler_blocks::copy_for_call(this, ITEM_METADATA_BLOCK);
    if block == 0 {
        return 0;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, isize, Id) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let answer = invoke(block, index, key);
    handler_blocks::release(block);
    answer
}

extern "C" fn configuration_preview_for_item(this: Id, _: Sel, index: isize, intent: Id, size: Size) -> Id {
    let block = handler_blocks::copy_for_call(this, PREVIEW_BLOCK);
    if block == 0 {
        return 0;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize, isize, Id, Size) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let answer = invoke(block, index, intent, size);
    handler_blocks::release(block);
    answer
}

extern "C" fn configuration_read_activities(this: Id, _: Sel) -> Id {
    let block = handler_blocks::copy_for_call(this, ACTIVITIES_BLOCK);
    if block == 0 {
        return 0;
    }
    let header = block as *const BlockHeader;
    let invoke: extern "C" fn(usize) -> Id = unsafe { std::mem::transmute((*header).invoke) };
    let answer = invoke(block);
    handler_blocks::release(block);
    answer
}

// ----- UIResponder -----

extern "C" fn responder_configuration(this: Id, _: Sel) -> Id {
    get_id(this, "activityItemsConfiguration")
}

extern "C" fn responder_set_configuration(this: Id, _: Sel, configuration: Id) {
    property_set_object(this, "activityItemsConfiguration", configuration);
}

fn forget(object: Id) {
    for key in [METADATA_BLOCK, ITEM_METADATA_BLOCK, PREVIEW_BLOCK, ACTIVITIES_BLOCK] {
        handler_blocks::set(object, key, 0);
    }
}
