//! `CBPeripheralManager`: advertising and a GATT server for other devices.
//!
//! Used by `super::register` and its news. Uses `super::uuid`, `super::model`'s objects and the phone service.
//! The advertised name stays the phone's own to choose: a game's local name is not sent.
//!
//! Main parts, in order: what is served, `register`, services, advertising, values and answers, and news.

use std::sync::{Mutex, MutexGuard};

use super::uuid;
use super::{
    bytes_of, error, hex, identifier_of, known, new_of, nsuuid, number, on_queue, start, tell_delegate, word, Manager,
    COLUMN, RECORD, SERVICE,
};
use crate::apple::core_data::{collections, data};
use crate::apple::services::phone_services::{self, News};
use crate::apple::shared::counted;
use crate::apple::shared::object::methods;
use crate::apple::shared::properties::{property_get, property_set, property_set_object};
use crate::apple_objects::runtime::{self, Id, Sel};

/// How many updates may be on their way before the game is told to wait.
const UPDATES_AT_ONCE: usize = 32;

#[derive(Default)]
struct Served {
    /// The services added, with the manager that added each.
    services: Vec<(Id, Id)>,
    /// Characteristics by the number the phone knows them by, with their manager.
    characteristics: Vec<(u64, Id, Id)>,
    next: u64,
    centrals: Vec<(String, Id)>,
    /// Updates sent and not yet gone out, and whether the game waits to hear of room.
    waiting: usize,
    wants_room: bool,
    advertising: Id,
}

static SERVED: Mutex<Option<Served>> = Mutex::new(None);

fn lock() -> MutexGuard<'static, Option<Served>> {
    SERVED.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn served<T>(change: impl FnOnce(&mut Served) -> T) -> T {
    change(lock().get_or_insert_with(Served::default))
}

pub(super) fn register() {
    methods(
        runtime::class_named("CBPeripheralManager"),
        &[
            ("init", init as usize),
            ("initWithDelegate:queue:", init_with as usize),
            ("initWithDelegate:queue:options:", init_with_options as usize),
            ("isAdvertising", advertising as usize),
            ("startAdvertising:", advertise as usize),
            ("stopAdvertising", stop as usize),
            ("addService:", add as usize),
            ("removeService:", remove as usize),
            ("removeAllServices", remove_all as usize),
            ("updateValue:forCharacteristic:onSubscribedCentrals:", update as usize),
            ("respondToRequest:withResult:", respond as usize),
            ("setDesiredConnectionLatency:forCentral:", latency as usize),
        ],
    );
}

extern "C" fn init(this: Id, _: Sel) -> Id {
    start(this, 0, 0, false);
    this
}

extern "C" fn init_with(this: Id, _: Sel, delegate: Id, queue: Id) -> Id {
    start(this, delegate, queue, false);
    this
}

extern "C" fn init_with_options(this: Id, _: Sel, delegate: Id, queue: Id, _options: Id) -> Id {
    start(this, delegate, queue, false);
    this
}

fn manager_of(object: Id) -> Option<Manager> {
    known().iter().find(|manager| manager.object == object).copied()
}

fn powered(object: Id) -> bool {
    property_get(object, "state").unwrap_or(0) == super::POWERED_ON
}

pub(super) fn forget(manager: Id) {
    let (ads, services) = served(|served| {
        let ads = served.advertising == manager;
        if ads {
            served.advertising = 0;
        }
        let services = served.services.iter().any(|&(owner, _)| owner == manager);
        (ads, services)
    });
    if ads {
        phone_services::ask(SERVICE, "stopadvertise", &[]);
    }
    if services {
        remove_all(manager, 0);
    }
}

// ----- Services -----

fn items(object: Id, name: &str) -> Vec<Id> {
    match runtime::send(object, name, &[]) {
        0 => Vec::new(),
        list => collections::array_items(list),
    }
}

fn whole(object: Id, name: &str) -> u64 {
    runtime::send(object, name, &[]) as u64
}

/// A service as rows: `s uuid primary`, `c number uuid properties permissions value`, `d uuid value`.
fn rows(manager: Id, service: Id) -> String {
    let text = |uuid_of: Id| uuid::long_text(runtime::send(uuid_of, "UUID", &[]));
    let line = |columns: &[String]| columns.join(&COLUMN.to_string());
    let primary = property_get(service, "primary").unwrap_or(1);
    let mut rows = vec![line(&["s".into(), text(service), primary.to_string()])];
    for characteristic in items(service, "characteristics") {
        let handle = served(|served| {
            served.next += 1;
            served.characteristics.push((served.next, characteristic, manager));
            served.next
        });
        property_set(characteristic, "handle", handle);
        property_set(characteristic, "service", service as u64);
        let value = runtime::send(characteristic, "value", &[]);
        rows.push(line(&[
            "c".into(),
            handle.to_string(),
            text(characteristic),
            whole(characteristic, "properties").to_string(),
            whole(characteristic, "permissions").to_string(),
            // A characteristic made with a value never changes and is answered by the phone.
            if value == 0 {
                "-".into()
            } else {
                hex(&data::bytes(value))
            },
        ]));
        for descriptor in items(characteristic, "descriptors") {
            let value = runtime::send(descriptor, "value", &[]);
            let value = if value == 0 {
                Vec::new()
            } else if data::is_data(value) {
                data::bytes(value)
            } else {
                crate::apple::core_data::string::get(value).into_bytes()
            };
            rows.push(line(&["d".into(), text(descriptor), hex(&value)]));
        }
    }
    rows.join(&RECORD.to_string())
}

extern "C" fn add(this: Id, _: Sel, service: Id) {
    if service == 0 || !powered(this) {
        return;
    }
    counted::retain(service);
    served(|served| served.services.push((this, service)));
    let table = rows(this, service);
    phone_services::ask(SERVICE, "addservice", &[&table]);
}

fn take_out(manager: Id, service: Id) {
    served(|served| {
        served
            .services
            .retain(|&(owner, known)| owner != manager || known != service);
    });
    let characteristics = items(service, "characteristics");
    served(|served| {
        served
            .characteristics
            .retain(|&(_, known, _)| !characteristics.contains(&known));
    });
    let name = uuid::long_text(runtime::send(service, "UUID", &[]));
    phone_services::ask(SERVICE, "removeservice", &[&name]);
    counted::release(service);
}

extern "C" fn remove(this: Id, _: Sel, service: Id) {
    let added = served(|served| served.services.contains(&(this, service)));
    if added {
        take_out(this, service);
    }
}

extern "C" fn remove_all(this: Id, _: Sel) {
    let services: Vec<Id> = served(|served| {
        served
            .services
            .iter()
            .filter(|&&(owner, _)| owner == this)
            .map(|&(_, service)| service)
            .collect()
    });
    services.into_iter().for_each(|service| take_out(this, service));
}

// ----- Advertising -----

extern "C" fn advertising(this: Id, _: Sel) -> bool {
    served(|served| served.advertising == this)
}

extern "C" fn advertise(this: Id, _: Sel, data: Id) {
    if !powered(this) {
        return;
    }
    served(|served| served.advertising = this);
    let listed = match data {
        0 => 0,
        data => collections::dictionary_named(data, "kCBAdvDataServiceUUIDs"),
    };
    let names: Vec<String> = match listed {
        0 => Vec::new(),
        list => collections::array_items(list)
            .into_iter()
            .map(uuid::long_text)
            .collect(),
    };
    phone_services::ask(SERVICE, "advertise", &[&names.join(",")]);
}

extern "C" fn stop(this: Id, _: Sel) {
    let was = served(|served| {
        let was = served.advertising == this;
        if was {
            served.advertising = 0;
        }
        was
    });
    if was {
        phone_services::ask(SERVICE, "stopadvertise", &[]);
    }
}

// ----- Values and answers -----

/// Stands for every subscriber, where a list of addresses would be.
const EVERY_SUBSCRIBER: &str = "*";

extern "C" fn update(this: Id, _: Sel, value: Id, characteristic: Id, centrals: Id) -> bool {
    if characteristic == 0 || !powered(this) {
        return false;
    }
    let room = served(|served| {
        let room = served.waiting < UPDATES_AT_ONCE;
        if room {
            served.waiting += 1;
        } else {
            served.wants_room = true;
        }
        room
    });
    if !room {
        return false;
    }
    // No list is every subscriber; a list is only those in it, also when none of them is known.
    let to = if centrals == 0 {
        EVERY_SUBSCRIBER.to_string()
    } else {
        let wanted = collections::array_items(centrals);
        let addresses: Vec<String> = served(|served| {
            served
                .centrals
                .iter()
                .filter(|(_, central)| wanted.contains(central))
                .map(|(address, _)| address.clone())
                .collect()
        });
        addresses.join(",")
    };
    let handle = property_get(characteristic, "handle").unwrap_or(0).to_string();
    let words = [handle.as_str(), &to];
    phone_services::ask_with_bytes(SERVICE, "update", &words, &data::bytes(value))
}

extern "C" fn respond(_this: Id, _: Sel, request: Id, result: isize) {
    if request == 0 {
        return;
    }
    let number = property_get(request, "request").unwrap_or(0).to_string();
    let words = [number.as_str(), &result.to_string()];
    phone_services::ask_with_bytes(SERVICE, "respond", &words, &bytes_of(request, "value"));
}

extern "C" fn latency(_this: Id, _: Sel, _latency: isize, _central: Id) {}

// ----- News -----

/// The object of another device, kept for good.
fn central(address: &str) -> Id {
    let existing = served(|served| {
        served
            .centrals
            .iter()
            .find(|(known, _)| known == address)
            .map(|&(_, central)| central)
    });
    existing.unwrap_or_else(|| {
        let made = new_of("CBCentral");
        let identifier = nsuuid(&identifier_of(address));
        property_set_object(made, "identifier", identifier);
        counted::release(identifier);
        served(|served| served.centrals.push((address.to_string(), made)));
        made
    })
}

fn characteristic(handle: u64) -> Option<(Id, Manager)> {
    let found = served(|served| {
        served
            .characteristics
            .iter()
            .find(|&&(known, _, _)| known == handle)
            .map(|&(_, characteristic, manager)| (characteristic, manager))
    });
    let (characteristic, manager) = found?;
    Some((characteristic, manager_of(manager)?))
}

/// Tells every manager that has something added or advertised.
fn every_server() -> Vec<Manager> {
    known().iter().filter(|manager| !manager.central).copied().collect()
}

fn tell_later(manager: Manager, message: &'static str, arguments: Vec<usize>, held: &[Id]) {
    on_queue(manager.queue, held, move || {
        tell_delegate(manager.object, message, &arguments);
    });
}

fn subscription(news: &News, on: bool) {
    let Some((object, manager)) = characteristic(number(news, 1) as u64) else {
        return;
    };
    let other = central(word(news, 0));
    property_set(other, "maximumUpdateValueLength", (number(news, 2) - 3).max(20) as u64);
    let mut list = items(object, "subscribedCentrals");
    list.retain(|&known| known != other);
    if on {
        list.push(other);
    }
    let list = collections::array_from(&list);
    property_set_object(object, "subscribedCentrals", list);
    counted::release(list);
    let message = if on {
        "peripheralManager:central:didSubscribeToCharacteristic:"
    } else {
        "peripheralManager:central:didUnsubscribeFromCharacteristic:"
    };
    tell_later(manager, message, vec![other, object], &[]);
}

/// A read or write another device asks for: `address, number, handle, offset, mtu`.
fn request(news: &News) {
    let Some((object, manager)) = characteristic(number(news, 2) as u64) else {
        return;
    };
    let made = new_of("CBATTRequest");
    property_set_object(made, "central", central(word(news, 0)));
    property_set_object(made, "characteristic", object);
    property_set(made, "request", number(news, 1) as u64);
    property_set(made, "offset", number(news, 3) as u64);
    if news.event == "read" {
        tell_later(manager, "peripheralManager:didReceiveReadRequest:", vec![made], &[made]);
    } else {
        let value = data::make(&news.bytes);
        property_set_object(made, "value", value);
        counted::release(value);
        let list = collections::array_from(&[made]);
        tell_later(
            manager,
            "peripheralManager:didReceiveWriteRequests:",
            vec![list],
            &[list],
        );
        counted::release(list);
    }
    counted::release(made);
}

pub(super) fn heard(news: &News) {
    match news.event.as_str() {
        "added" => {
            let added = served(|served| served.services.clone());
            let name = word(news, 0).to_uppercase();
            let found = added
                .into_iter()
                .rev()
                .find(|&(_, service)| uuid::long_text(runtime::send(service, "UUID", &[])) == name);
            let Some((manager, service)) = found else {
                return;
            };
            if let Some(manager) = manager_of(manager) {
                let problem = error("CBErrorDomain", number(news, 1));
                tell_later(
                    manager,
                    "peripheralManager:didAddService:error:",
                    vec![service, problem],
                    &[service, problem],
                );
                counted::release(problem);
            }
        }
        "advertising" => {
            let code = number(news, 0);
            let manager = served(|served| {
                let manager = served.advertising;
                if code != 0 {
                    served.advertising = 0;
                }
                manager
            });
            if let Some(manager) = manager_of(manager) {
                let problem = error("CBErrorDomain", code);
                tell_later(
                    manager,
                    "peripheralManagerDidStartAdvertising:error:",
                    vec![problem],
                    &[problem],
                );
                counted::release(problem);
            }
        }
        "sent" => {
            let room = served(|served| {
                served.waiting = served.waiting.saturating_sub(1);
                let room = served.wants_room && served.waiting < UPDATES_AT_ONCE / 2;
                if room {
                    served.wants_room = false;
                }
                room
            });
            if room {
                for manager in every_server() {
                    tell_later(manager, "peripheralManagerIsReadyToUpdateSubscribers:", Vec::new(), &[]);
                }
            }
        }
        "subscribed" => subscription(news, true),
        "unsubscribed" => subscription(news, false),
        "read" | "write" => request(news),
        _ => {}
    }
}
