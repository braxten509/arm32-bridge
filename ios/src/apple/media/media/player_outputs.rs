//! `AVPlayerItemLegibleOutput`, `AVPlayerItemMetadataOutput`, and `AVPlayerItemMetadataCollector`.
//!
//! Used by `super::register` so apps attaching subtitle/legible outputs or timed metadata outputs
//! and collectors to `AVPlayerItem` get full delegate, queue, and attachment support.
//!
//! Uses `crate::apple::core_data::collections` and `crate::apple::shared`.
//!
//! Main parts, in order: class tables, `register`, legible/metadata output handlers, and metadata
//! collector plus `AVPlayerItem` collector attachment methods.

use crate::apple::core_data::collections;
use crate::apple::shared::described::Kind::{Copied, Real, Text, Weak};
use crate::apple::shared::described::{describe, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const COLLECTORS_KEY: &str = "mediaDataCollectors";

const CLASSES: &[Described] = &[
    Described {
        name: "AVPlayerItemLegibleOutput",
        parent: "AVPlayerItemOutput",
        properties: &[
            ("delegate", Weak),
            ("advanceIntervalForDelegateInvocation", Real(0.0)),
            (
                "textStylingResolution",
                Text("AVPlayerItemLegibleOutputTextStylingResolutionDefault"),
            ),
            ("mediaSubtypesForNativeRepresentation", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVPlayerItemMetadataOutput",
        parent: "AVPlayerItemOutput",
        properties: &[
            ("delegate", Weak),
            ("advanceIntervalForDelegateInvocation", Real(0.0)),
            ("identifiers", Copied),
        ],
        ..BARE
    },
    Described {
        name: "AVPlayerItemMediaDataCollector",
        ..BARE
    },
    Described {
        name: "AVPlayerItemMetadataCollector",
        parent: "AVPlayerItemMediaDataCollector",
        properties: &[
            ("delegate", Weak),
            ("identifiers", Copied),
            ("classifyingLabels", Copied),
        ],
        ..BARE
    },
];

/// Registers `AVPlayerItemLegibleOutput`, `AVPlayerItemMetadataOutput`,
/// `AVPlayerItemMediaDataCollector`, `AVPlayerItemMetadataCollector`, and `AVPlayerItem` hooks.
pub(super) fn register() {
    describe(CLASSES);
    methods(
        runtime::class_named("AVPlayerItemLegibleOutput"),
        &[
            (
                "initWithMediaSubtypesForNativeRepresentation:",
                legible_init_subtypes as usize,
            ),
            ("setDelegate:queue:", output_set_delegate_queue as usize),
            ("delegateQueue", output_delegate_queue as usize),
            ("dealloc", legible_dealloc as usize),
        ],
    );
    methods(
        runtime::class_named("AVPlayerItemMetadataOutput"),
        &[
            ("initWithIdentifiers:", metadata_output_init as usize),
            ("setDelegate:queue:", output_set_delegate_queue as usize),
            ("delegateQueue", output_delegate_queue as usize),
        ],
    );
    methods(
        runtime::class_named("AVPlayerItemMetadataCollector"),
        &[
            ("initWithIdentifiers:classifyingLabels:", collector_init as usize),
            ("setDelegate:queue:", output_set_delegate_queue as usize),
            ("delegateQueue", output_delegate_queue as usize),
        ],
    );
    methods(
        runtime::class_named("AVPlayerItem"),
        &[
            ("addMediaDataCollector:", item_add_collector as usize),
            ("removeMediaDataCollector:", item_remove_collector as usize),
            ("mediaDataCollectors", item_collectors as usize),
        ],
    );
}

extern "C" fn legible_init_subtypes(this: Id, _: Sel, subtypes: Id) -> Id {
    runtime::send(this, "setMediaSubtypesForNativeRepresentation:", &[subtypes]);
    this
}

extern "C" fn legible_dealloc(this: Id, selector: Sel) {
    super::legible_output::detach_output(this);
    let parent = runtime::class_named("AVPlayerItemOutput");
    let implementation = runtime::lock().lookup(parent, selector);
    if let Some(implementation) = implementation {
        let super_dealloc: extern "C" fn(Id, Sel) = unsafe { std::mem::transmute(implementation) };
        super_dealloc(this, selector);
    }
}

extern "C" fn metadata_output_init(this: Id, _: Sel, identifiers: Id) -> Id {
    runtime::send(this, "setIdentifiers:", &[identifiers]);
    this
}

extern "C" fn collector_init(this: Id, _: Sel, identifiers: Id, labels: Id) -> Id {
    runtime::send(this, "setIdentifiers:", &[identifiers]);
    runtime::send(this, "setClassifyingLabels:", &[labels]);
    this
}

extern "C" fn output_set_delegate_queue(this: Id, _: Sel, delegate: Id, queue: usize) {
    runtime::send(this, "setDelegate:", &[delegate]);
    property_set(this, "delegateQueue", queue as u64);
}

extern "C" fn output_delegate_queue(this: Id, _: Sel) -> usize {
    property_get(this, "delegateQueue").unwrap_or(0) as usize
}

fn collectors_of(item: Id) -> Vec<Id> {
    property_get(item, COLLECTORS_KEY).map_or_else(Vec::new, |list| collections::array_items(list as Id))
}

extern "C" fn item_add_collector(this: Id, _: Sel, collector: Id) {
    let mut list = collectors_of(this);
    if collector == 0 || list.contains(&collector) {
        return;
    }
    list.push(collector);
    let array = collections::array_from(&list);
    property_set_object(this, COLLECTORS_KEY, array);
    crate::apple::shared::counted::release(array);
}

extern "C" fn item_remove_collector(this: Id, _: Sel, collector: Id) {
    let mut list = collectors_of(this);
    list.retain(|&existing| existing != collector);
    let array = collections::array_from(&list);
    property_set_object(this, COLLECTORS_KEY, array);
    crate::apple::shared::counted::release(array);
}

extern "C" fn item_collectors(this: Id, _: Sel) -> Id {
    collections::array_autoreleased(&collectors_of(this))
}
