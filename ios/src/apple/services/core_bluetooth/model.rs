//! The objects of a GATT table and of the other side of a connection.
//!
//! Used by `super::register`, `super::peripheral` and `super::server`. Uses `apple::shared`.
//!
//! Main parts, in order: the classes' table and `register`.

use crate::apple::shared::described::Answer::{Fill, Nothing};
use crate::apple::shared::described::Kind::{Copied, Flag, Strong, Weak, Whole};
use crate::apple::shared::described::{describe, extend, Described, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "CBAttribute",
        properties: &[("UUID", Strong)],
        ..BARE
    },
    Described {
        name: "CBService",
        parent: "CBAttribute",
        properties: &[
            ("peripheral", Weak),
            ("primary", Flag(true)),
            ("includedServices", Copied),
            ("characteristics", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CBMutableService",
        parent: "CBService",
        of_object: &[("initWithType:primary:", Fill(&["UUID", "primary"]))],
        ..BARE
    },
    Described {
        name: "CBCharacteristic",
        parent: "CBAttribute",
        properties: &[
            ("service", Weak),
            ("properties", Whole(0)),
            ("value", Copied),
            ("descriptors", Copied),
            ("broadcasting", Flag(false)),
            ("notifying", Flag(false)),
        ],
        ..BARE
    },
    Described {
        name: "CBMutableCharacteristic",
        parent: "CBCharacteristic",
        properties: &[("permissions", Whole(0)), ("subscribedCentrals", Copied)],
        of_object: &[(
            "initWithType:properties:value:permissions:",
            Fill(&["UUID", "properties", "value", "permissions"]),
        )],
        ..BARE
    },
    Described {
        name: "CBDescriptor",
        parent: "CBAttribute",
        properties: &[("characteristic", Weak), ("value", Strong)],
        ..BARE
    },
    Described {
        name: "CBMutableDescriptor",
        parent: "CBDescriptor",
        of_object: &[("initWithType:value:", Fill(&["UUID", "value"]))],
        ..BARE
    },
    Described {
        name: "CBPeer",
        properties: &[("identifier", Strong)],
        ..BARE
    },
    Described {
        name: "CBCentral",
        parent: "CBPeer",
        properties: &[("maximumUpdateValueLength", Whole(20))],
        ..BARE
    },
    Described {
        name: "CBATTRequest",
        properties: &[
            ("central", Strong),
            ("characteristic", Strong),
            ("offset", Whole(0)),
            ("value", Copied),
        ],
        ..BARE
    },
    Described {
        name: "CBL2CAPChannel",
        properties: &[
            ("peer", Strong),
            ("inputStream", Strong),
            ("outputStream", Strong),
            ("PSM", Whole(0)),
        ],
        ..BARE
    },
    Described {
        name: "CBChannelSoundingProcedureResults",
        properties: &[("distance", Whole(0))],
        ..BARE
    },
    Described {
        name: "CBChannelSoundingSessionConfiguration",
        properties: &[("role", Whole(0))],
        of_object: &[("initWithRole:", Fill(&["role"]))],
        ..BARE
    },
];

const EXTENSIONS: &[Described] = &[Described {
    name: "CBCentralManager",
    of_object: &[("registerForConnectionEventsWithOptions:", Nothing)],
    ..BARE
}];

pub(super) fn register() {
    describe(CLASSES);
    let characteristic = runtime::class_named("CBMutableCharacteristic");
    methods(characteristic, &[("subscribedCentrals", subscribed as usize)]);
}

/// Adds the answers to the managers, once they are there.
pub(super) fn extend_managers() {
    extend(EXTENSIONS);
}

/// An empty list until a central subscribes.
extern "C" fn subscribed(this: Id, _: Sel) -> Id {
    match property_get(this, "subscribedCentrals").unwrap_or(0) as Id {
        0 => {
            let empty = crate::apple::core_data::collections::array_from(&[]);
            property_set_object(this, "subscribedCentrals", empty);
            crate::apple::shared::counted::release(empty);
            empty
        }
        list => list,
    }
}
