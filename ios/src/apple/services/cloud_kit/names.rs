//! `CKRecordZoneID`, `CKRecordZone` and `CKRecordID`: the names records and their zones go by.
//!
//! Used by the other files of `cloud_kit` and by games. Uses `shared::{described, object}`.
//!
//! Main parts, in order: `register`, making names from Rust, and the methods.

use super::{blank, complain, described_as, hold, hold_copy, named, string_of, swept, text};
use crate::apple::shared::described::Kind::{Copied, Strong, Whole};
use crate::apple::shared::described::{add_coding, describe, Described, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const CLASSES: &[Described] = &[
    Described {
        name: "CKRecordZoneID",
        properties: &[("zoneName", Copied), ("ownerName", Copied)],
        ..BARE
    },
    Described {
        name: "CKRecordZone",
        properties: &[("zoneID", Copied), ("capabilities", Whole(0)), ("share", Strong)],
        ..BARE
    },
    Described {
        name: "CKRecordID",
        properties: &[("recordName", Copied), ("zoneID", Strong)],
        ..BARE
    },
];

pub(super) fn register() {
    describe(CLASSES);
    for name in ["CKRecordZoneID", "CKRecordZone", "CKRecordID"] {
        swept(runtime::class_named(name));
        add_coding(name);
    }
    methods(
        runtime::class_named("CKRecordZoneID"),
        &[
            ("initWithZoneName:ownerName:", new_zone_id as usize),
            ("copyWithZone:", super::same_object as usize),
            ("isEqual:", zone_id_equal as usize),
            ("hash", zone_id_hash as usize),
            ("description", zone_id_description as usize),
        ],
    );
    let zone = runtime::class_named("CKRecordZone");
    methods(
        zone,
        &[
            ("initWithZoneID:", new_zone as usize),
            ("initWithZoneName:", new_zone_named as usize),
            ("description", zone_description as usize),
        ],
    );
    class_methods(zone, &[("defaultRecordZone", default_zone as usize)]);
    methods(
        runtime::class_named("CKRecordID"),
        &[
            ("initWithRecordName:", new_record_id as usize),
            ("initWithRecordName:zoneID:", new_record_id_in as usize),
            ("copyWithZone:", super::same_object as usize),
            ("isEqual:", record_id_equal as usize),
            ("hash", record_id_hash as usize),
            ("description", record_id_description as usize),
        ],
    );
}

pub(super) fn zone_id(name: &str, owner: &str) -> Id {
    let made = blank("CKRecordZoneID");
    hold(made, "zoneName", text(name));
    hold(made, "ownerName", text(owner));
    made
}

pub(super) fn record_id(name: &str, zone: Id) -> Id {
    let made = blank("CKRecordID");
    hold(made, "recordName", text(name));
    hold(made, "zoneID", zone);
    made
}

/// The name and owner of a zone's id; the usual zone for nil.
pub(super) fn zone_of(zone: Id) -> (String, String) {
    if zone == 0 {
        return (super::DEFAULT_ZONE.to_string(), super::CURRENT_USER.to_string());
    }
    (
        string_of(runtime::send(zone, "zoneName", &[])),
        string_of(runtime::send(zone, "ownerName", &[])),
    )
}

extern "C" fn new_zone_id(this: Id, _: Sel, name: Id, owner: Id) -> Id {
    if !named("zoneName", name) || !named("ownerName", owner) {
        return 0;
    }
    hold_copy(this, "zoneName", name);
    hold_copy(this, "ownerName", owner);
    this
}

/// A zone a game has just made can do nothing yet; the one the database hands back says more.
extern "C" fn new_zone(this: Id, _: Sel, zone: Id) -> Id {
    hold(this, "zoneID", zone);
    this
}

extern "C" fn new_zone_named(this: Id, selector: Sel, name: Id) -> Id {
    if !named("zoneName", name) {
        return 0;
    }
    new_zone(this, selector, zone_id(&string_of(name), super::CURRENT_USER))
}

extern "C" fn default_zone(_: Class, selector: Sel) -> Id {
    new_zone(
        blank("CKRecordZone"),
        selector,
        zone_id(super::DEFAULT_ZONE, super::CURRENT_USER),
    )
}

extern "C" fn new_record_id(this: Id, selector: Sel, name: Id) -> Id {
    new_record_id_in(this, selector, name, zone_id(super::DEFAULT_ZONE, super::CURRENT_USER))
}

extern "C" fn new_record_id_in(this: Id, _: Sel, name: Id, zone: Id) -> Id {
    if !named("recordName", name) {
        return 0;
    }
    if zone == 0 {
        complain("zoneID can not be nil".to_string());
        return 0;
    }
    hold_copy(this, "recordName", name);
    hold(this, "zoneID", zone);
    this
}

extern "C" fn zone_id_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other || (super::is_kind(other, "CKRecordZoneID") && zone_of(this) == zone_of(other))
}

fn word_hash(object: Id) -> usize {
    if object == 0 {
        0
    } else {
        runtime::send(object, "hash", &[])
    }
}

extern "C" fn zone_id_hash(this: Id, _: Sel) -> usize {
    let part = |name| word_hash(runtime::send(this, name, &[]));
    part("zoneName").wrapping_mul(31).wrapping_add(part("ownerName"))
}

extern "C" fn zone_id_description(this: Id, _: Sel) -> Id {
    let (name, owner) = zone_of(this);
    described_as(this, "CKRecordZoneID", &format!("zoneName={name}, ownerName={owner}"))
}

extern "C" fn zone_description(this: Id, _: Sel) -> Id {
    let (name, owner) = zone_of(runtime::send(this, "zoneID", &[]));
    let can: Vec<&str> = [(1, "changes"), (2, "atomic"), (4, "sharing")]
        .into_iter()
        .filter(|(bit, _)| property_get(this, "capabilities").unwrap_or(0) & bit != 0)
        .map(|(_, word)| word)
        .collect();
    let can = if can.is_empty() {
        "none".to_string()
    } else {
        can.join(", ")
    };
    let rest = format!("zoneID={name}:{owner}, capabilities=({can})");
    described_as(this, "CKRecordZone", &rest)
}

fn record_parts(record_id: Id) -> (String, (String, String)) {
    (
        string_of(runtime::send(record_id, "recordName", &[])),
        zone_of(runtime::send(record_id, "zoneID", &[])),
    )
}

extern "C" fn record_id_equal(this: Id, _: Sel, other: Id) -> bool {
    this == other || (super::is_kind(other, "CKRecordID") && record_parts(this) == record_parts(other))
}

extern "C" fn record_id_hash(this: Id, _: Sel) -> usize {
    let zone = zone_id_hash(runtime::send(this, "zoneID", &[]), 0);
    word_hash(runtime::send(this, "recordName", &[]))
        .wrapping_mul(31)
        .wrapping_add(zone)
}

extern "C" fn record_id_description(this: Id, _: Sel) -> Id {
    let (name, (zone, owner)) = record_parts(this);
    described_as(this, "CKRecordID", &format!("recordName={name}, zoneID={zone}:{owner}"))
}
