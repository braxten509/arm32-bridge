//! Circles on the map and beacons: `CLRegion` and its kinds, and the newer conditions.
//!
//! Used by `super::register`, the game, `super::manager` (monitoring) and `super::live` (conditions). Uses
//! `shared::{described, object, properties}` and `super::geometry`.
//!
//! Main parts, in order: the classes written as tables, `register`, regions, circles, and beacons.

use super::geometry::holds;
use super::Coordinate;
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::described::Kind::{Copied, Flag, Real, Strong, Whole};
use crate::apple::shared::described::{describe, Answer, Described, BARE};
use crate::apple::shared::object::{define_class, methods};
use crate::apple::shared::properties::{define_property, property_get, property_set, property_set_new};
use crate::apple_objects::runtime::{self, Id, Sel};

/// What `peripheralDataWithMeasuredPower:` puts a beacon's bytes under, for `CBPeripheralManager`.
pub const BEACON_DATA_KEY: &str = "kCBAdvDataAppleBeaconKey";
/// The measured strength a beacon names when its maker gives none, in dBm.
const USUAL_POWER: i64 = -59;
const UUID_BYTES: usize = 16;

const BEACONS: &[Described] = &[
    Described {
        name: "CLBeacon",
        properties: &[
            ("UUID", Strong),
            ("major", Strong),
            ("minor", Strong),
            ("proximity", Whole(0)),
            ("accuracy", Real(-1.0)),
            ("rssi", Whole(0)),
            ("timestamp", Strong),
        ],
        ..BARE
    },
    Described {
        name: "CLBeaconIdentityConstraint",
        properties: &[("UUID", Strong), ("major", Strong), ("minor", Strong)],
        ..BARE
    },
    Described {
        name: "CLCondition",
        ..BARE
    },
    Described {
        name: "CLBeaconIdentityCondition",
        parent: "CLCondition",
        properties: &[("UUID", Strong), ("major", Strong), ("minor", Strong)],
        of_object: &[
            ("initWithUUID:", Answer::Fill(&["UUID"])),
            ("initWithUUID:major:", Answer::Fill(&["UUID", "major"])),
            ("initWithUUID:major:minor:", Answer::Fill(&["UUID", "major", "minor"])),
        ],
        ..BARE
    },
    Described {
        name: "CLBeaconRegion",
        parent: "CLRegion",
        properties: &[
            ("beaconIdentityConstraint", Strong),
            ("proximityUUID", Copied),
            ("major", Strong),
            ("minor", Strong),
            ("notifyEntryStateOnDisplay", Flag(false)),
        ],
        // Two names for the same thing.
        of_object: &[("UUID", Answer::Same("proximityUUID"))],
        ..BARE
    },
];

/// Makes the classes of regions and beacons.
pub(super) fn register() {
    let region = define_class("CLRegion", "NSObject", 8);
    methods(
        region,
        &[
            (
                "initCircularRegionWithCenter:radius:identifier:",
                init_circular as usize,
            ),
            ("center", center as usize),
            ("radius", radius as usize),
            ("identifier", identifier as usize),
            ("notifyOnEntry", notify_entry as usize),
            ("setNotifyOnEntry:", set_notify_entry as usize),
            ("notifyOnExit", notify_exit as usize),
            ("setNotifyOnExit:", set_notify_exit as usize),
            ("containsCoordinate:", contains as usize),
            ("copyWithZone:", copy as usize),
            ("isEqual:", is_equal as usize),
            ("hash", hash as usize),
            ("description", description as usize),
        ],
    );
    let circle = define_class("CLCircularRegion", "CLRegion", 8);
    methods(circle, &[("initWithCenter:radius:identifier:", init_circular as usize)]);
    describe(BEACONS);
    methods(
        runtime::class_named("CLBeaconRegion"),
        &[
            ("initWithUUID:identifier:", init_beacon as usize),
            ("initWithProximityUUID:identifier:", init_beacon as usize),
            ("initWithUUID:major:identifier:", init_beacon_major as usize),
            ("initWithProximityUUID:major:identifier:", init_beacon_major as usize),
            ("initWithUUID:major:minor:identifier:", init_beacon_minor as usize),
            (
                "initWithProximityUUID:major:minor:identifier:",
                init_beacon_minor as usize,
            ),
            (
                "initWithBeaconIdentityConstraint:identifier:",
                init_beacon_constraint as usize,
            ),
            ("peripheralDataWithMeasuredPower:", peripheral_data as usize),
        ],
    );
    methods(
        runtime::class_named("CLBeaconIdentityConstraint"),
        &[
            ("initWithUUID:", constraint as usize),
            ("initWithUUID:major:", constraint_major as usize),
            ("initWithUUID:major:minor:", constraint_minor as usize),
        ],
    );
}

// ----- Regions -----

define_property!(notify_entry, set_notify_entry, "notifyOnEntry", bool, true);
define_property!(notify_exit, set_notify_exit, "notifyOnExit", bool, true);

fn number(this: Id, key: &'static str) -> f64 {
    property_get(this, key).map_or(0.0, f64::from_bits)
}

fn set_identifier(this: Id, identifier: Id) {
    property_set_new(this, "identifier", string::make(&string::get(identifier)));
}

extern "C" fn init_circular(this: Id, _: Sel, center: Coordinate, radius: f64, identifier: Id) -> Id {
    circle(this, center, radius, identifier)
}

/// Fills `this` as a circle; without an identifier there is none, as on an iPhone.
pub(super) fn circle(this: Id, center: Coordinate, radius: f64, identifier: Id) -> Id {
    if identifier == 0 {
        counted::release(this);
        return 0;
    }
    property_set(this, "latitude", center.latitude.to_bits());
    property_set(this, "longitude", center.longitude.to_bits());
    property_set(this, "radius", radius.to_bits());
    set_identifier(this, identifier);
    this
}

extern "C" fn center(this: Id, _: Sel) -> Coordinate {
    Coordinate {
        latitude: number(this, "latitude"),
        longitude: number(this, "longitude"),
    }
}

extern "C" fn radius(this: Id, _: Sel) -> f64 {
    number(this, "radius")
}

extern "C" fn identifier(this: Id, _: Sel) -> Id {
    property_get(this, "identifier").unwrap_or(0) as Id
}

extern "C" fn contains(this: Id, _: Sel, at: Coordinate) -> bool {
    holds(center(this, 0), radius(this, 0), at)
}

/// Regions can't be changed but for the two switches, so a copy takes over what the region holds.
extern "C" fn copy(this: Id, _: Sel, _zone: usize) -> Id {
    let class = runtime::send(this, "class", &[]);
    let made = runtime::alloc_instance(class);
    for (key, value, held) in crate::apple::shared::properties::stored_properties(this) {
        if held {
            crate::apple::shared::properties::property_set_object(made, key, value as Id);
        } else {
            property_set(made, key, value);
        }
    }
    made
}

/// Two regions of one name are the same region to a location manager.
extern "C" fn is_equal(this: Id, _: Sel, other: Id) -> bool {
    if this == other {
        return true;
    }
    let region = runtime::class_named("CLRegion");
    if other == 0 || runtime::send(other, "isKindOfClass:", &[region]) & 0xFF == 0 {
        return false;
    }
    name_of(this) == name_of(other)
}

/// A region's identifier as text.
pub(super) fn name_of(region: Id) -> String {
    match identifier(region, 0) {
        0 => String::new(),
        text => string::get(text),
    }
}

extern "C" fn hash(this: Id, _: Sel) -> usize {
    match identifier(this, 0) {
        0 => 0,
        text => runtime::send(text, "hash", &[]),
    }
}

extern "C" fn description(this: Id, _: Sel) -> Id {
    let at = center(this, 0);
    let kind = runtime::send(this, "class", &[]);
    let class = runtime::lock().class_name(kind);
    if is_beacon(this) {
        return string::hand_out(&beacon_description(this, &class));
    }
    string::hand_out(&format!(
        "{class} (identifier:'{}', center:<{:+.8},{:+.8}>, radius:{:.2}m)",
        name_of(this),
        at.latitude,
        at.longitude,
        radius(this, 0)
    ))
}

/// The circle a region stands for: none for beacons.
pub(super) fn circle_of(region: Id) -> Option<(Coordinate, f64)> {
    if region == 0 || is_beacon(region) {
        return None;
    }
    Some((center(region, 0), radius(region, 0)))
}

pub(super) fn is_beacon(region: Id) -> bool {
    let beacon = runtime::class_named("CLBeaconRegion");
    runtime::send(region, "isKindOfClass:", &[beacon]) & 0xFF != 0
}

// ----- Beacons -----

fn beacon_description(this: Id, class: &str) -> String {
    let held = |key: &'static str| property_get(this, key).unwrap_or(0) as Id;
    let uuid = match held("proximityUUID") {
        0 => String::new(),
        uuid => string::get(runtime::send(uuid, "UUIDString", &[])),
    };
    let mut words = format!("{class} (identifier:'{}', uuid:{uuid}", name_of(this));
    for key in ["major", "minor"] {
        if held(key) != 0 {
            words.push_str(&format!(", {key}:{}", collections::number_as_i64(held(key))));
        }
    }
    words.push(')');
    words
}

fn fill_beacon(this: Id, uuid: Id, major: Option<u16>, minor: Option<u16>) {
    crate::apple::shared::properties::property_set_object(this, "proximityUUID", uuid);
    for (key, value) in [("major", major), ("minor", minor)] {
        if let Some(value) = value {
            property_set_new(this, key, collections::number_int(i64::from(value)));
        }
    }
}

fn beacon(this: Id, uuid: Id, major: Option<u16>, minor: Option<u16>, identifier: Id) -> Id {
    if identifier == 0 {
        counted::release(this);
        return 0;
    }
    fill_beacon(this, uuid, major, minor);
    set_identifier(this, identifier);
    this
}

extern "C" fn init_beacon(this: Id, _: Sel, uuid: Id, identifier: Id) -> Id {
    beacon(this, uuid, None, None, identifier)
}

extern "C" fn init_beacon_major(this: Id, _: Sel, uuid: Id, major: u16, identifier: Id) -> Id {
    beacon(this, uuid, Some(major), None, identifier)
}

extern "C" fn init_beacon_minor(this: Id, _: Sel, uuid: Id, major: u16, minor: u16, identifier: Id) -> Id {
    beacon(this, uuid, Some(major), Some(minor), identifier)
}

extern "C" fn init_beacon_constraint(this: Id, _: Sel, given: Id, identifier: Id) -> Id {
    if identifier == 0 {
        counted::release(this);
        return 0;
    }
    for key in ["UUID", "major", "minor"] {
        let value = property_get(given, key).unwrap_or(0) as Id;
        let key = if key == "UUID" { "proximityUUID" } else { key };
        crate::apple::shared::properties::property_set_object(this, key, value);
    }
    crate::apple::shared::properties::property_set_object(this, "beaconIdentityConstraint", given);
    set_identifier(this, identifier);
    this
}

fn fill_constraint(this: Id, uuid: Id, major: Option<u16>, minor: Option<u16>) -> Id {
    crate::apple::shared::properties::property_set_object(this, "UUID", uuid);
    for (key, value) in [("major", major), ("minor", minor)] {
        if let Some(value) = value {
            property_set_new(this, key, collections::number_int(i64::from(value)));
        }
    }
    this
}

extern "C" fn constraint(this: Id, _: Sel, uuid: Id) -> Id {
    fill_constraint(this, uuid, None, None)
}

extern "C" fn constraint_major(this: Id, _: Sel, uuid: Id, major: u16) -> Id {
    fill_constraint(this, uuid, Some(major), None)
}

extern "C" fn constraint_minor(this: Id, _: Sel, uuid: Id, major: u16, minor: u16) -> Id {
    fill_constraint(this, uuid, Some(major), Some(minor))
}

/// What a phone sends to be this beacon: the identifier, major, minor and measured strength.
extern "C" fn peripheral_data(this: Id, _: Sel, power: Id) -> Id {
    let uuid = property_get(this, "proximityUUID").unwrap_or(0) as Id;
    if uuid == 0 {
        return 0;
    }
    let mut bytes = vec![0u8; UUID_BYTES];
    runtime::send(uuid, "getUUIDBytes:", &[bytes.as_mut_ptr() as usize]);
    let number = |key: &'static str| match property_get(this, key).unwrap_or(0) as Id {
        0 => 0,
        value => collections::number_as_i64(value) as u16,
    };
    bytes.extend_from_slice(&number("major").to_be_bytes());
    bytes.extend_from_slice(&number("minor").to_be_bytes());
    let power = if power == 0 {
        USUAL_POWER
    } else {
        collections::number_as_i64(power)
    };
    bytes.push(power as i8 as u8);
    let value = data::make(&bytes);
    let dictionary = collections::dictionary_from(&[(string::hand_out(BEACON_DATA_KEY), value)]);
    counted::release(value);
    counted::autorelease(dictionary)
}
