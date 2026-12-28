//! The values a record can hold, as plain data: from the game's objects, to them, and in the store.
//!
//! Used by `record`, `database`, `store` and `query`. Uses `core_data` for strings, numbers, data,
//! lists and property lists, and `names` and `shared_classes` for CloudKit's own values.
//!
//! Main parts, in order: `Field`, `RecordKey` and `Link`, reading objects, making objects, and the
//! property-list form.

use super::{blank, date, hold, items, list, made, names, shared_classes, string_of, text};
use crate::apple::core_data::plist::{self, Value};
use crate::apple::core_data::{collections, data, dates, string};
use crate::apple::services::extras;
use crate::apple::shared::counted;
use crate::apple_objects::runtime::{self, Id, Sel};

/// Which record: its name, and the zone and owner it lies in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct RecordKey {
    pub name: String,
    pub zone: String,
    pub owner: String,
}

/// A reference to a record; `cascades` when the record holding it goes with its target.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Link {
    pub target: RecordKey,
    pub cascades: bool,
}

/// Where a location was, and how surely.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Spot {
    pub latitude: f64,
    pub longitude: f64,
    pub altitude: f64,
    pub across: f64,
    pub upward: f64,
    pub time: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Field {
    Text(String),
    Number(Number),
    Data(Vec<u8>),
    Date(f64),
    Location(Spot),
    Reference(Link),
    /// A file of the container's `assets` folder.
    Asset(String),
    /// A file of the game's that the store has not taken in yet.
    NewAsset(String),
    List(Vec<Field>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Number {
    Whole(i64),
    Unsigned(u64),
    Real(f64),
    Truth(bool),
}

/// Whether an object may be a record's value.
pub(super) fn allowed(object: Id) -> bool {
    match field_of(object) {
        Some(Field::List(members)) => members.iter().all(|member| !matches!(member, Field::List(_))),
        Some(_) => true,
        None => false,
    }
}

/// The plain value of an object; `None` for what a record can't hold.
pub(super) fn field_of(object: Id) -> Option<Field> {
    if object == 0 {
        None
    } else if string::is_string(object) {
        Some(Field::Text(string::get(object)))
    } else if collections::is_number(object) {
        Some(Field::Number(match plist::number_value(object) {
            Value::Bool(truth) => Number::Truth(truth),
            Value::Unsigned(number) => Number::Unsigned(number),
            Value::Real(number) => Number::Real(number),
            Value::Integer(number) => Number::Whole(number),
            _ => return None,
        }))
    } else if data::is_data(object) {
        Some(Field::Data(data::bytes(object)))
    } else if collections::is_array(object) {
        items(object)
            .into_iter()
            .map(field_of)
            .collect::<Option<_>>()
            .map(Field::List)
    } else if super::is_kind(object, "NSDate") {
        Some(Field::Date(dates::date_seconds(object)))
    } else if super::is_kind(object, "CKReference") {
        shared_classes::link_of(object).map(Field::Reference)
    } else if super::is_kind(object, "CKAsset") {
        let address = runtime::send(object, "fileURL", &[]);
        let path = string_of(runtime::send(address, "path", &[]));
        (!path.is_empty()).then_some(Field::NewAsset(path))
    } else if super::is_kind(object, "CLLocation") {
        spot_of(object).map(Field::Location)
    } else {
        None
    }
}

/// A method's address, for calls whose numbers travel in other registers than `send` fills.
fn method(object: Id, name: &str) -> Option<(usize, Sel)> {
    let selector = runtime::sel(name);
    runtime::imp_for(object, selector).map(|found| (found, selector))
}

#[repr(C)]
struct Coordinate {
    latitude: f64,
    longitude: f64,
}

fn real_of(object: Id, name: &str) -> f64 {
    method(object, name).map_or(0.0, |(found, selector)| {
        // SAFETY: the method of this name answers a double.
        let ask: extern "C" fn(Id, Sel) -> f64 = unsafe { std::mem::transmute(found) };
        ask(object, selector)
    })
}

fn spot_of(location: Id) -> Option<Spot> {
    let (found, selector) = method(location, "coordinate")?;
    // SAFETY: `coordinate` answers two doubles.
    let ask: extern "C" fn(Id, Sel) -> Coordinate = unsafe { std::mem::transmute(found) };
    let coordinate = ask(location, selector);
    let stamp = runtime::send(location, "timestamp", &[]);
    Some(Spot {
        latitude: coordinate.latitude,
        longitude: coordinate.longitude,
        altitude: real_of(location, "altitude"),
        across: real_of(location, "horizontalAccuracy"),
        upward: real_of(location, "verticalAccuracy"),
        time: if stamp == 0 { 0.0 } else { dates::date_seconds(stamp) },
    })
}

fn location_of(spot: &Spot) -> Id {
    let new = runtime::send(runtime::class_named("CLLocation"), "alloc", &[]);
    let name = "initWithCoordinate:altitude:horizontalAccuracy:verticalAccuracy:timestamp:";
    let Some((found, selector)) = method(new, name) else {
        return 0;
    };
    // SAFETY: the coordinate and the three numbers come in floating-point registers, the date after them.
    let start: extern "C" fn(Id, Sel, f64, f64, f64, f64, f64, Id) -> Id = unsafe { std::mem::transmute(found) };
    let made = start(
        new,
        selector,
        spot.latitude,
        spot.longitude,
        spot.altitude,
        spot.across,
        spot.upward,
        date(spot.time),
    );
    counted::autorelease(made)
}

/// An object for a stored value. `asset_path` says where the game finds a stored file.
pub(super) fn object_of(field: &Field, asset_path: &impl Fn(&str) -> String) -> Id {
    match field {
        Field::Text(words) => text(words),
        Field::Number(Number::Whole(number)) => counted::autorelease(collections::number_int(*number)),
        Field::Number(Number::Unsigned(number)) => counted::autorelease(collections::number_unsigned(*number)),
        Field::Number(Number::Real(number)) => counted::autorelease(collections::number_float(*number)),
        Field::Number(Number::Truth(truth)) => counted::autorelease(collections::number_bool(*truth)),
        Field::Data(bytes) => counted::autorelease(data::make(bytes)),
        Field::Date(seconds) => counted::autorelease(extras::date(*seconds)),
        Field::Location(spot) => location_of(spot),
        Field::Reference(link) => shared_classes::reference_object(link),
        Field::Asset(name) => shared_classes::asset_object(&asset_path(name)),
        Field::NewAsset(path) => shared_classes::asset_object(path),
        Field::List(members) => {
            let objects: Vec<Id> = members.iter().map(|member| object_of(member, asset_path)).collect();
            list(&objects)
        }
    }
}

/// A new `CKRecordID` for a key.
pub(super) fn id_object(key: &RecordKey) -> Id {
    names::record_id(&key.name, names::zone_id(&key.zone, &key.owner))
}

/// The key a `CKRecordID` stands for.
pub(super) fn key_of(record_id: Id) -> Option<RecordKey> {
    if record_id == 0 {
        return None;
    }
    let zone = runtime::send(record_id, "zoneID", &[]);
    let (zone, owner) = names::zone_of(zone);
    Some(RecordKey {
        name: string_of(runtime::send(record_id, "recordName", &[])),
        zone,
        owner,
    })
}

/// A record object with nothing in it yet.
pub(super) fn record_shell(kind: &str, key: &RecordKey) -> Id {
    let record = blank("CKRecord");
    hold(record, "recordType", text(kind));
    hold(record, "recordID", id_object(key));
    record
}

/// A zone object for a zone of this user.
pub(super) fn zone_object(name: &str, capabilities: usize) -> Id {
    let zone = made("CKRecordZone");
    hold(zone, "zoneID", names::zone_id(name, super::CURRENT_USER));
    crate::apple::shared::properties::property_set(zone, "capabilities", capabilities as u64);
    zone
}

// ----- The form kept in the store -----

fn pair(name: &str, value: Value) -> (String, Value) {
    (name.to_string(), value)
}

pub(super) fn key_value(key: &RecordKey) -> Value {
    Value::Array(
        [&key.name, &key.zone, &key.owner]
            .into_iter()
            .map(|part| Value::String(part.clone()))
            .collect(),
    )
}

pub(super) fn key_from(value: &Value) -> Option<RecordKey> {
    match value {
        Value::Array(parts) => match parts.as_slice() {
            [Value::String(name), Value::String(zone), Value::String(owner)] => Some(RecordKey {
                name: name.clone(),
                zone: zone.clone(),
                owner: owner.clone(),
            }),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn link_value(link: &Link) -> Value {
    Value::Dict(vec![
        pair("reference", key_value(&link.target)),
        pair("cascades", Value::Bool(link.cascades)),
    ])
}

pub(super) fn link_from(value: &Value) -> Option<Link> {
    Some(Link {
        target: key_from(value.get("reference")?)?,
        cascades: matches!(value.get("cascades"), Some(Value::Bool(true))),
    })
}

pub(super) fn value_of(field: &Field) -> Value {
    match field {
        Field::Text(words) => Value::String(words.clone()),
        Field::Number(Number::Whole(number)) => Value::Integer(*number),
        Field::Number(Number::Unsigned(number)) => Value::Unsigned(*number),
        Field::Number(Number::Real(number)) => Value::Real(*number),
        Field::Number(Number::Truth(truth)) => Value::Bool(*truth),
        Field::Data(bytes) => Value::Data(bytes.clone()),
        Field::Date(seconds) => Value::Date(*seconds),
        Field::Location(spot) => Value::Dict(vec![pair(
            "location",
            Value::Array(
                [
                    spot.latitude,
                    spot.longitude,
                    spot.altitude,
                    spot.across,
                    spot.upward,
                    spot.time,
                ]
                .into_iter()
                .map(Value::Real)
                .collect(),
            ),
        )]),
        Field::Reference(link) => link_value(link),
        Field::Asset(name) | Field::NewAsset(name) => Value::Dict(vec![pair("asset", Value::String(name.clone()))]),
        Field::List(members) => Value::Array(members.iter().map(value_of).collect()),
    }
}

fn spot_from(value: &Value) -> Option<Spot> {
    let Value::Array(numbers) = value else {
        return None;
    };
    let number = |place: usize| match numbers.get(place) {
        Some(Value::Real(number)) => Some(*number),
        Some(Value::Integer(number)) => Some(*number as f64),
        _ => None,
    };
    Some(Spot {
        latitude: number(0)?,
        longitude: number(1)?,
        altitude: number(2)?,
        across: number(3)?,
        upward: number(4)?,
        time: number(5)?,
    })
}

pub(super) fn field_from(value: &Value) -> Option<Field> {
    Some(match value {
        Value::String(words) => Field::Text(words.clone()),
        Value::Integer(number) => Field::Number(Number::Whole(*number)),
        Value::Unsigned(number) => Field::Number(Number::Unsigned(*number)),
        Value::Real(number) => Field::Number(Number::Real(*number)),
        Value::Bool(truth) => Field::Number(Number::Truth(*truth)),
        Value::Data(bytes) => Field::Data(bytes.clone()),
        Value::Date(seconds) => Field::Date(*seconds),
        Value::Array(members) => Field::List(members.iter().map(field_from).collect::<Option<_>>()?),
        Value::Dict(_) => {
            if let Some(spot) = value.get("location") {
                Field::Location(spot_from(spot)?)
            } else if let Some(Value::String(name)) = value.get("asset") {
                // A name the store did not make means the file is damaged.
                Field::Asset(super::store::made_name(name).then(|| name.clone())?)
            } else {
                Field::Reference(link_from(value)?)
            }
        }
        Value::Uid(_) => return None,
    })
}
