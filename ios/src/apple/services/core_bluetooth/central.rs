//! `CBCentralManager`: scanning, connecting and finding peripherals again.
//!
//! Used by `super::register` and its news. Uses `super::peripheral`, `super::uuid` and the phone service.
//!
//! Main parts, in order: what is scanned for, `register`, scanning, connecting, and news.

use std::sync::{Mutex, MutexGuard};

use super::peripheral;
use super::uuid;
use super::{error, known, number, on_queue, property_set, start, tell_delegate, unhex, word, Manager, SERVICE};
use crate::apple::core_data::{collections, data, string};
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::property_get;
use crate::apple_objects::runtime::{self, Id, Sel};

/// A running scan of a manager.
#[derive(Clone)]
struct Scan {
    manager: Id,
    duplicates: bool,
    seen: Vec<String>,
}

static SCANS: Mutex<Vec<Scan>> = Mutex::new(Vec::new());

fn scans() -> MutexGuard<'static, Vec<Scan>> {
    SCANS.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub(super) fn register() {
    methods(
        runtime::class_named("CBCentralManager"),
        &[
            ("init", init as usize),
            ("initWithDelegate:queue:", init_with as usize),
            ("initWithDelegate:queue:options:", init_with_options as usize),
            ("isScanning", scanning as usize),
            ("scanForPeripheralsWithServices:options:", scan as usize),
            ("stopScan", stop as usize),
            ("connectPeripheral:options:", connect as usize),
            ("cancelPeripheralConnection:", cancel as usize),
            ("retrievePeripheralsWithIdentifiers:", retrieve as usize),
            ("retrieveConnectedPeripheralsWithServices:", connected as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    start(this, 0, 0, true);
    this
}

extern "C" fn init_with(this: Id, _: Sel, delegate: Id, queue: Id) -> Id {
    start(this, delegate, queue, true);
    this
}

extern "C" fn init_with_options(this: Id, _: Sel, delegate: Id, queue: Id, _options: Id) -> Id {
    start(this, delegate, queue, true);
    this
}

fn manager_of(object: Id) -> Option<Manager> {
    known().iter().find(|manager| manager.object == object).copied()
}

fn powered(object: Id) -> bool {
    property_get(object, "state").unwrap_or(0) == super::POWERED_ON
}

// ----- Scanning -----

extern "C" fn scanning(this: Id, _: Sel) -> bool {
    scans().iter().any(|scan| scan.manager == this)
}

/// Stops the phone's scan and starts the one for every manager's wishes.
fn scan_again(services: &str) {
    if scans().is_empty() {
        phone_services::ask(SERVICE, "stopscan", &[]);
    } else {
        phone_services::ask(SERVICE, "scan", &[services]);
    }
}

extern "C" fn scan(this: Id, _: Sel, services: Id, options: Id) {
    // Scanning needs a powered manager; an iPhone only logs the mistake.
    if !powered(this) {
        return;
    }
    let duplicates = match options {
        0 => 0,
        options => collections::dictionary_named(options, "kCBScanOptionAllowDuplicates"),
    };
    let duplicates = duplicates != 0 && runtime::send(duplicates, "boolValue", &[]) & 0xFF != 0;
    let wanted: Vec<String> = match services {
        0 => Vec::new(),
        services => collections::array_items(services)
            .into_iter()
            .map(uuid::long_text)
            .collect(),
    };
    {
        let mut scans = scans();
        scans.retain(|scan| scan.manager != this);
        scans.push(Scan {
            manager: this,
            duplicates,
            seen: Vec::new(),
        });
    }
    scan_again(&wanted.join(","));
}

extern "C" fn stop(this: Id, _: Sel) {
    let was = {
        let mut scans = scans();
        let before = scans.len();
        scans.retain(|scan| scan.manager != this);
        scans.len() < before
    };
    if was && scans().is_empty() {
        scan_again("");
    }
}

pub(super) fn forget(manager: Id) {
    stop(manager, 0);
}

// ----- Connecting -----

extern "C" fn connect(this: Id, _: Sel, object: Id, _options: Id) {
    if object != 0 && powered(this) {
        peripheral::connect(object, this);
    }
}

extern "C" fn cancel(_this: Id, _: Sel, object: Id) {
    if object != 0 {
        peripheral::disconnect(object);
    }
}

extern "C" fn retrieve(_this: Id, _: Sel, identifiers: Id) -> Id {
    let wanted = match identifiers {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let found: Vec<Id> = wanted
        .into_iter()
        .filter_map(|identifier| {
            let text = string::get(runtime::send(identifier, "UUIDString", &[]));
            peripheral::retrieved(&text)
        })
        .collect();
    counted::autorelease(collections::array_from(&found))
}

/// The peripherals this game is connected to that have one of the services.
extern "C" fn connected(_this: Id, _: Sel, services: Id) -> Id {
    let wanted = match services {
        0 => Vec::new(),
        list => collections::array_items(list),
    };
    let wanted: Vec<String> = wanted.into_iter().map(uuid::long_text).collect();
    counted::autorelease(collections::array_from(&peripheral::connected_with(&wanted)))
}

// ----- News -----

/// The advertisement as a dictionary, owned by the caller.
fn advertisement(news: &News) -> Id {
    let mut pairs: Vec<(Id, Id)> = Vec::new();
    let mut put = |key: &str, value: Id| pairs.push((string::make(key), value));
    let uuids = |text: &str| -> Id {
        let list: Vec<Id> = text
            .split(',')
            .filter(|part| !part.is_empty())
            .map(uuid::of_text)
            .collect();
        collections::array_from(&list)
    };
    if !word(news, 1).is_empty() {
        put("kCBAdvDataLocalName", string::make(word(news, 1)));
    }
    if !word(news, 3).is_empty() {
        put("kCBAdvDataTxPowerLevel", collections::number_int(number(news, 3)));
    }
    put("kCBAdvDataIsConnectable", collections::number_int(number(news, 4)));
    if !word(news, 5).is_empty() {
        put("kCBAdvDataServiceUUIDs", uuids(word(news, 5)));
    }
    if !word(news, 6).is_empty() {
        put("kCBAdvDataManufacturerData", data::make(&unhex(word(news, 6))));
    }
    if !word(news, 7).is_empty() {
        let entries: Vec<(Id, Id)> = word(news, 7)
            .split(';')
            .filter_map(|entry| entry.split_once('='))
            .map(|(name, value)| (uuid::of_text(name), data::make(&unhex(value))))
            .collect();
        put("kCBAdvDataServiceData", collections::dictionary_from(&entries));
        entries.into_iter().for_each(|(_, value)| counted::release(value));
    }
    if !word(news, 8).is_empty() {
        put("kCBAdvDataSolicitedServiceUUIDs", uuids(word(news, 8)));
    }
    let dictionary = collections::dictionary_from(&pairs);
    for (key, value) in pairs {
        counted::release(key);
        counted::release(value);
    }
    dictionary
}

fn found(news: &News) {
    let address = word(news, 0).to_string();
    let hearing: Vec<Id> = scans()
        .iter_mut()
        .filter_map(|scan| {
            if !scan.duplicates {
                if scan.seen.contains(&address) {
                    return None;
                }
                scan.seen.push(address.clone());
            }
            Some(scan.manager)
        })
        .collect();
    if hearing.is_empty() {
        return;
    }
    let object = peripheral::known_as(&address, word(news, 1));
    let dictionary = advertisement(news);
    let strength = collections::number_int(number(news, 2));
    for manager in hearing.into_iter().filter_map(manager_of) {
        on_queue(manager.queue, &[manager.object, dictionary, strength], move || {
            let message = "centralManager:didDiscoverPeripheral:advertisementData:RSSI:";
            tell_delegate(manager.object, message, &[object, dictionary, strength]);
        });
    }
    counted::release(dictionary);
    counted::release(strength);
}

pub(super) fn heard(news: &News) {
    if news.event == "found" {
        return found(news);
    }
    let Some((object, manager)) = peripheral::link(word(news, 0)) else {
        return;
    };
    let Some(manager) = manager_of(manager) else {
        return;
    };
    let code = number(news, 1);
    let (state, message, failure) = match news.event.as_str() {
        "connected" => (peripheral::CONNECTED, "centralManager:didConnectPeripheral:", 0),
        "failed" => (
            peripheral::DISCONNECTED,
            "centralManager:didFailToConnectPeripheral:error:",
            error("CBErrorDomain", code),
        ),
        _ => (
            peripheral::DISCONNECTED,
            "centralManager:didDisconnectPeripheral:error:",
            error("CBErrorDomain", code),
        ),
    };
    if state == peripheral::DISCONNECTED {
        peripheral::dropped(object);
    }
    on_queue(manager.queue, &[manager.object, failure], move || {
        property_set(object, "state", state);
        let arguments: &[usize] = if state == peripheral::CONNECTED {
            &[object]
        } else {
            &[object, failure]
        };
        tell_delegate(manager.object, message, arguments);
    });
    counted::release(failure);
}
