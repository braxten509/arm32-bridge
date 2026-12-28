//! `CBPeripheral`: a device the game found, its GATT table, and reading, writing and notifications.
//!
//! Used by `super::central` and the news. Uses `super::model`'s objects, `super::uuid` and the phone service.
//! The phone reads a device's whole table at once; the game is told it in the steps it asks for.
//!
//! Main parts, in order: the devices known, `register`, connecting, discovering, reading and writing, and
//! news.

use std::sync::{Mutex, MutexGuard};

use super::uuid;
use super::{
    error, identifier_of, known, new_of, nsuuid, number, on_queue, tell_delegate, word, COLUMN, RECORD, SERVICE,
};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

// `CBPeripheralState`.
pub(super) const DISCONNECTED: u64 = 0;
const CONNECTING: u64 = 1;
pub(super) const CONNECTED: u64 = 2;
/// `CBCharacteristicWriteWithoutResponse`.
const WITHOUT_RESPONSE: isize = 1;

/// A row of a device's table: a service, a characteristic of it, or a descriptor of that.
struct Node {
    kind: char,
    handle: u64,
    /// The service of a characteristic, the characteristic of a descriptor.
    parent: u64,
    uuid: String,
    properties: u64,
    object: Id,
}

struct Device {
    address: String,
    object: Id,
    /// The manager that connects it, 0 before any did.
    manager: Id,
    /// Bytes a packet carries besides its three of header.
    longest: u64,
    table: Vec<Node>,
}

static DEVICES: Mutex<Vec<Device>> = Mutex::new(Vec::new());

fn devices() -> MutexGuard<'static, Vec<Device>> {
    DEVICES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

const PERIPHERAL: &[Described] = &[Described {
    name: "CBPeripheral",
    parent: "CBPeer",
    properties: &[
        ("name", Kind::Copied),
        ("delegate", Kind::Weak),
        ("state", Kind::Whole(0)),
        ("services", Kind::Copied),
        ("RSSI", Kind::Strong),
        ("ancsAuthorized", Kind::Flag(false)),
    ],
    ..BARE
}];

pub(super) fn register() {
    describe(PERIPHERAL);
    methods(
        runtime::class_named("CBPeripheral"),
        &[
            ("discoverServices:", discover_services as usize),
            ("discoverIncludedServices:forService:", discover_included as usize),
            ("discoverCharacteristics:forService:", discover_characteristics as usize),
            ("discoverDescriptorsForCharacteristic:", discover_descriptors as usize),
            ("readValueForCharacteristic:", read as usize),
            ("readValueForDescriptor:", read_descriptor as usize),
            ("writeValue:forCharacteristic:type:", write as usize),
            ("writeValue:forDescriptor:", write_descriptor as usize),
            ("setNotifyValue:forCharacteristic:", notify as usize),
            ("maximumWriteValueLengthForType:", longest_write as usize),
            ("canSendWriteWithoutResponse", can_send as usize),
            ("readRSSI", read_strength as usize),
            ("openL2CAPChannel:", open_channel as usize),
        ],
    );
}

// ----- The devices known -----

fn file() -> String {
    let home = crate::apple::core_data::foundation::bundle::home();
    format!("{home}/Library/Preferences/gamebridge-bluetooth-devices.txt")
}

/// The object of a device, made when first heard of. It is kept for good.
pub(super) fn known_as(address: &str, name: &str) -> Id {
    let existing = devices()
        .iter()
        .find(|device| device.address == address)
        .map(|device| device.object);
    let object = existing.unwrap_or_else(|| {
        let object = new_of("CBPeripheral");
        let identifier = nsuuid(&identifier_of(address));
        property_set_object(object, "identifier", identifier);
        counted::release(identifier);
        devices().push(Device {
            address: address.to_string(),
            object,
            manager: 0,
            longest: 20,
            table: Vec::new(),
        });
        object
    });
    if !name.is_empty() {
        let name = string::make(name);
        property_set_object(object, "name", name);
        counted::release(name);
    }
    object
}

/// The device of an identifier: one heard of now or connected in an earlier run.
pub(super) fn retrieved(identifier: &str) -> Option<Id> {
    let now = devices()
        .iter()
        .find(|device| identifier_of(&device.address) == identifier)
        .map(|device| device.object);
    now.or_else(|| {
        let text = std::fs::read_to_string(file()).unwrap_or_default();
        let address = text.lines().find(|address| identifier_of(address) == identifier)?;
        Some(known_as(address, ""))
    })
}

/// Keeps the address of a connected device in the game's own folder, so that it can be found again.
fn keep(address: &str) {
    let text = std::fs::read_to_string(file()).unwrap_or_default();
    if !text.lines().any(|line| line == address) {
        if let Err(problem) = std::fs::write(file(), format!("{text}{address}\n")) {
            crate::log!("a bluetooth device can't be kept: {problem}");
        }
    }
}

fn address_of(object: Id) -> Option<String> {
    devices()
        .iter()
        .find(|device| device.object == object)
        .map(|device| device.address.clone())
}

/// The object and manager of an address.
pub(super) fn link(address: &str) -> Option<(Id, Id)> {
    let found = devices()
        .iter()
        .find(|device| device.address == address)
        .map(|device| (device.object, device.manager));
    if found.is_some() {
        keep(address);
    }
    found
}

pub(super) fn connected_with(services: &[String]) -> Vec<Id> {
    devices()
        .iter()
        .filter(|device| !device.table.is_empty())
        .filter(|device| {
            device
                .table
                .iter()
                .any(|node| node.kind == 's' && services.contains(&node.uuid))
        })
        .map(|device| device.object)
        .collect()
}

// ----- Connecting -----

pub(super) fn connect(object: Id, manager: Id) {
    let Some(address) = address_of(object) else {
        return;
    };
    if let Some(device) = devices().iter_mut().find(|device| device.object == object) {
        device.manager = manager;
    }
    property_set(object, "state", CONNECTING);
    phone_services::ask(SERVICE, "connect", &[&address]);
}

pub(super) fn disconnect(object: Id) {
    if let Some(address) = address_of(object) {
        phone_services::ask(SERVICE, "disconnect", &[&address]);
    }
}

/// A connection ended: what was discovered is no longer good.
pub(super) fn dropped(object: Id) {
    if let Some(device) = devices().iter_mut().find(|device| device.object == object) {
        for node in device.table.drain(..) {
            counted::release(node.object);
        }
        device.longest = 20;
    }
    property_set_object(object, "services", 0);
}

/// Bluetooth went off: every connection is gone.
pub(super) fn lost_all() {
    let objects: Vec<Id> = devices().iter().map(|device| device.object).collect();
    for object in objects {
        dropped(object);
        property_set(object, "state", DISCONNECTED);
    }
}

// ----- Discovering -----

/// The queue of the manager that connected a peripheral.
fn queue_of(object: Id) -> Id {
    let manager = devices()
        .iter()
        .find(|device| device.object == object)
        .map_or(0, |device| device.manager);
    known()
        .iter()
        .find(|known| known.object == manager)
        .map_or(0, |known| known.queue)
}

/// Tells the peripheral's delegate on its queue; `held` are let go by the caller.
fn tell_later(object: Id, message: &'static str, arguments: Vec<usize>, held: &[Id]) {
    on_queue(queue_of(object), held, move || {
        tell_delegate(object, message, &arguments);
    });
}

fn wanted(list: Id) -> Vec<String> {
    match list {
        0 => Vec::new(),
        list => collections::array_items(list)
            .into_iter()
            .map(uuid::long_text)
            .collect(),
    }
}

fn handle_of(object: Id) -> u64 {
    property_get(object, "handle").unwrap_or(0)
}

/// The objects for the rows of a kind under `parent`, made when first asked for.
fn children(peripheral: Id, kind: char, parent: u64, owner: Id, filter: &[String]) -> Vec<Id> {
    let rows: Vec<(u64, String, u64, Id)> = devices()
        .iter()
        .find(|device| device.object == peripheral)
        .map(|device| {
            device
                .table
                .iter()
                .filter(|node| node.kind == kind && node.parent == parent)
                .filter(|node| filter.is_empty() || filter.contains(&node.uuid))
                .map(|node| (node.handle, node.uuid.clone(), node.properties, node.object))
                .collect()
        })
        .unwrap_or_default();
    rows.into_iter()
        .map(|(handle, name, properties, object)| {
            if object != 0 {
                return object;
            }
            let (class, owner_key) = match kind {
                's' => ("CBService", "peripheral"),
                'c' => ("CBCharacteristic", "service"),
                _ => ("CBDescriptor", "characteristic"),
            };
            let made = new_of(class);
            property_set_object(made, "UUID", uuid::of_text(&name));
            property_set(made, owner_key, owner as u64);
            property_set(made, "handle", handle);
            match kind {
                's' => property_set(made, "primary", properties),
                'c' => property_set(made, "properties", properties),
                _ => {}
            }
            if let Some(device) = devices().iter_mut().find(|device| device.object == peripheral) {
                if let Some(node) = device.table.iter_mut().find(|node| node.handle == handle) {
                    node.object = made;
                }
            }
            made
        })
        .collect()
}

fn set_list(object: Id, key: &'static str, found: &[Id]) {
    // What was discovered before stays.
    let mut all = match property_get(object, key).unwrap_or(0) as Id {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    for &item in found {
        if !all.contains(&item) {
            all.push(item);
        }
    }
    let list = collections::array_from(&all);
    property_set_object(object, key, list);
    counted::release(list);
}

extern "C" fn discover_services(this: Id, _: Sel, services: Id) {
    let Some(address) = address_of(this) else {
        return;
    };
    if property_get(this, "state").unwrap_or(0) != CONNECTED {
        return;
    }
    let filter = wanted(services).join(",");
    phone_services::ask(SERVICE, "discover", &[&address, &filter]);
}

extern "C" fn discover_included(this: Id, _: Sel, _services: Id, service: Id) {
    set_list(service, "includedServices", &[]);
    tell_later(
        this,
        "peripheral:didDiscoverIncludedServicesForService:error:",
        vec![service, 0],
        &[],
    );
}

extern "C" fn discover_characteristics(this: Id, _: Sel, characteristics: Id, service: Id) {
    if service == 0 {
        return;
    }
    let found = children(this, 'c', handle_of(service), service, &wanted(characteristics));
    set_list(service, "characteristics", &found);
    tell_later(
        this,
        "peripheral:didDiscoverCharacteristicsForService:error:",
        vec![service, 0],
        &[],
    );
}

extern "C" fn discover_descriptors(this: Id, _: Sel, characteristic: Id) {
    if characteristic == 0 {
        return;
    }
    let found = children(this, 'd', handle_of(characteristic), characteristic, &[]);
    set_list(characteristic, "descriptors", &found);
    tell_later(
        this,
        "peripheral:didDiscoverDescriptorsForCharacteristic:error:",
        vec![characteristic, 0],
        &[],
    );
}

// ----- Reading and writing -----

/// Gives a command about one row of the device's table.
fn command(peripheral: Id, command: &str, object: Id, more: &str, bytes: Option<&[u8]>) {
    let Some(address) = address_of(peripheral) else {
        return;
    };
    if object == 0 {
        return;
    }
    let words = [address.as_str(), &handle_of(object).to_string(), more];
    match bytes {
        Some(bytes) => phone_services::ask_with_bytes(SERVICE, command, &words, bytes),
        None => phone_services::ask(SERVICE, command, &words),
    };
}

extern "C" fn read(this: Id, _: Sel, characteristic: Id) {
    command(this, "read", characteristic, "", None);
}

extern "C" fn read_descriptor(this: Id, _: Sel, descriptor: Id) {
    command(this, "readdesc", descriptor, "", None);
}

extern "C" fn write(this: Id, _: Sel, value: Id, characteristic: Id, kind: isize) {
    let without = if kind == WITHOUT_RESPONSE { "1" } else { "0" };
    command(this, "write", characteristic, without, Some(&data::bytes(value)));
}

extern "C" fn write_descriptor(this: Id, _: Sel, value: Id, descriptor: Id) {
    command(this, "writedesc", descriptor, "", Some(&data::bytes(value)));
}

extern "C" fn notify(this: Id, _: Sel, on: bool, characteristic: Id) {
    command(this, "notify", characteristic, if on { "1" } else { "0" }, None);
}

extern "C" fn longest_write(this: Id, _: Sel, kind: isize) -> usize {
    if kind != WITHOUT_RESPONSE {
        return 512;
    }
    devices()
        .iter()
        .find(|device| device.object == this)
        .map_or(20, |device| device.longest as usize)
}

extern "C" fn can_send(_this: Id, _: Sel) -> bool {
    true
}

extern "C" fn read_strength(this: Id, _: Sel) {
    if let Some(address) = address_of(this) {
        phone_services::ask(SERVICE, "rssi", &[&address]);
    }
}

/// Channels are not there: the delegate hears an error.
extern "C" fn open_channel(this: Id, _: Sel, _psm: usize) {
    let failure = error("CBErrorDomain", 1);
    tell_later(
        this,
        "peripheral:didOpenL2CAPChannel:error:",
        vec![0, failure],
        &[failure],
    );
    counted::release(failure);
}

// ----- News -----

/// The table: `s handle uuid primary`, `c handle uuid properties`, `d handle uuid`.
fn table(text: &str) -> Vec<Node> {
    let (mut service, mut characteristic) = (0, 0);
    text.split(RECORD)
        .filter_map(|record| {
            let mut columns = record.split(COLUMN);
            let kind = columns.next()?.chars().next()?;
            let handle: u64 = columns.next()?.parse().ok()?;
            let uuid = columns.next()?.to_uppercase();
            let properties = columns.next().and_then(|text| text.parse().ok()).unwrap_or(0);
            let parent = match kind {
                's' => {
                    service = handle;
                    0
                }
                'c' => {
                    characteristic = handle;
                    service
                }
                _ => characteristic,
            };
            Some(Node {
                kind,
                handle,
                parent,
                uuid,
                properties,
                object: 0,
            })
        })
        .collect()
}

fn row(peripheral: Id, handle: u64) -> Id {
    devices()
        .iter()
        .find(|device| device.object == peripheral)
        .and_then(|device| device.table.iter().find(|node| node.handle == handle))
        .map_or(0, |node| node.object)
}

pub(super) fn heard(news: &News) {
    let Some((object, _)) = link(word(news, 0)) else {
        return;
    };
    let failure = |code: i64| error("CBATTErrorDomain", code);
    match news.event.as_str() {
        "mtu" => {
            if let Some(device) = devices().iter_mut().find(|device| device.object == object) {
                device.longest = (number(news, 1) - 3).max(20) as u64;
            }
        }
        "services" => {
            if let Some(device) = devices().iter_mut().find(|device| device.object == object) {
                if device.table.is_empty() {
                    device.table = table(word(news, 1));
                }
            }
            let filter: Vec<String> = word(news, 2)
                .split(',')
                .filter(|part| !part.is_empty())
                .map(str::to_uppercase)
                .collect();
            let found = children(object, 's', 0, object, &filter);
            set_list(object, "services", &found);
            tell_later(object, "peripheral:didDiscoverServices:", vec![0], &[]);
        }
        "rssi" => {
            let strength = collections::number_int(number(news, 1));
            property_set_object(object, "RSSI", strength);
            let problem = failure(number(news, 2));
            tell_later(
                object,
                "peripheral:didReadRSSI:error:",
                vec![strength, problem],
                &[strength, problem],
            );
            counted::release(strength);
            counted::release(problem);
        }
        event => {
            let item = row(object, number(news, 1) as u64);
            if item == 0 {
                return;
            }
            let problem = failure(number(news, 2));
            let message = match event {
                "value" => "peripheral:didUpdateValueForCharacteristic:error:",
                "written" => "peripheral:didWriteValueForCharacteristic:error:",
                "notifying" => "peripheral:didUpdateNotificationStateForCharacteristic:error:",
                "descvalue" => "peripheral:didUpdateValueForDescriptor:error:",
                _ => "peripheral:didWriteValueForDescriptor:error:",
            };
            if problem == 0 && matches!(event, "value" | "descvalue") {
                let value = data::make(&news.bytes);
                property_set_object(item, "value", value);
                counted::release(value);
            }
            if event == "notifying" && problem == 0 {
                property_set(item, "notifying", number(news, 3) as u64);
            }
            tell_later(object, message, vec![item, problem], &[problem]);
            counted::release(problem);
        }
    }
}
