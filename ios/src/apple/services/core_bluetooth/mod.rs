//! CoreBluetooth over the phone's Bluetooth LE: scanning, GATT connections, advertising and a GATT server.
//!
//! Used by `apple::register`. Uses `services::phone_services`, whose "bluetooth" service is the phone app's
//! `IosBluetooth.kt`, and `apple::shared` and `core_data`. Where there is no phone a manager reports that
//! Bluetooth is unsupported.
//!
//! Main parts, in order: the parts, `register`, a manager's start and state, its queue, news, and what the
//! parts share.

mod central;
mod model;
mod peripheral;
mod server;
mod uuid;

use std::sync::{Mutex, MutexGuard};

use crate::apple::core_data::run_loop::later::later;
use crate::apple::core_data::{data, string};
use crate::apple::screens::controls::tell;
use crate::apple::services::core_location::info_text;
use crate::apple::services::phone_services::{self, permission, News};
use crate::apple::services::{extras, game_controller};
use crate::apple::shared::counted;
use crate::apple::shared::described::{describe, Described, Kind, BARE};
use crate::apple::shared::object::{class_methods, methods};
use crate::apple::shared::properties::{property_get, property_set};
use crate::apple::shared::sweeper;
use crate::apple_objects::runtime::{self, Class, Id, Sel};

/// The phone app's service (`IosBluetooth.kt`).
const SERVICE: &str = "bluetooth";
/// Between the columns of a row, and between rows.
const COLUMN: char = '\u{1d}';
const RECORD: char = '\u{1e}';
// `CBManagerState`.
const UNSUPPORTED: u64 = 2;
const UNAUTHORIZED: u64 = 3;
const POWERED_OFF: u64 = 4;
const POWERED_ON: u64 = 5;
// `CBManagerAuthorization`.
const NOT_DETERMINED: isize = 0;
const DENIED: isize = 2;
const ALWAYS: isize = 3;

const MANAGERS: &[Described] = &[
    Described {
        name: "CBManager",
        properties: &[("state", Kind::Whole(0)), ("delegate", Kind::Weak)],
        ..BARE
    },
    Described {
        name: "CBCentralManager",
        parent: "CBManager",
        ..BARE
    },
    Described {
        name: "CBPeripheralManager",
        parent: "CBManager",
        ..BARE
    },
];

/// A manager the game has, and the queue it hears on.
#[derive(Clone, Copy)]
struct Manager {
    object: Id,
    queue: Id,
    central: bool,
}

static KNOWN: Mutex<Vec<Manager>> = Mutex::new(Vec::new());

fn known() -> MutexGuard<'static, Vec<Manager>> {
    KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Registers the classes; `CBCentralManager` and `CBPeripheralManager` start here.
pub fn register() {
    uuid::register();
    model::register();
    describe(MANAGERS);
    model::extend_managers();
    let manager = runtime::class_named("CBManager");
    methods(manager, &[("authorization", own_authorization as usize)]);
    class_methods(manager, &[("authorization", authorization as usize)]);
    let peripheral_manager = runtime::class_named("CBPeripheralManager");
    class_methods(peripheral_manager, &[("authorizationStatus", authorization as usize)]);
    central::register();
    peripheral::register();
    server::register();
    for class in ["CBCentralManager", "CBPeripheralManager"] {
        sweeper::sweep_releasing_class(runtime::class_named(class), forget);
    }
    if has_phone() {
        phone_services::listen(SERVICE, heard);
    }
}

fn has_phone() -> bool {
    phone_services::offers(SERVICE)
}

fn forget(gone: Id) {
    known().retain(|manager| manager.object != gone);
    central::forget(gone);
    server::forget(gone);
}

// ----- A manager's start and state -----

extern "C" fn authorization(_this: Class, _: Sel) -> isize {
    if !has_phone() {
        return DENIED;
    }
    match permission::state(SERVICE) {
        permission::State::Allowed => ALWAYS,
        permission::State::NotAsked => NOT_DETERMINED,
        _ => DENIED,
    }
}

extern "C" fn own_authorization(_this: Id, selector: Sel) -> isize {
    authorization(0, selector)
}

fn state_now() -> u64 {
    if !has_phone() {
        return UNSUPPORTED;
    }
    if permission::state(SERVICE) != permission::State::Allowed {
        return UNAUTHORIZED;
    }
    match phone_services::ask_now(SERVICE, "state", &[]).as_deref() {
        Some("on") => POWERED_ON,
        Some("off") => POWERED_OFF,
        _ => UNSUPPORTED,
    }
}

/// A new manager: it asks for Bluetooth as an iPhone does, and tells its state once that is known.
fn start(object: Id, delegate: Id, queue: Id, central: bool) {
    runtime::send(object, "setDelegate:", &[delegate]);
    let manager = Manager { object, queue, central };
    known().push(manager);
    counted::retain(object);
    let ready = move || {
        report(manager, state_now());
        counted::release(manager.object);
    };
    if !has_phone() || permission::state(SERVICE) != permission::State::NotAsked {
        return ready();
    }
    let mut reason = info_text("NSBluetoothAlwaysUsageDescription");
    if reason.is_empty() {
        reason = info_text("NSBluetoothPeripheralUsageDescription");
    }
    if reason.is_empty() {
        crate::log!("bluetooth: the game gives no purpose text in its Info.plist, so it is refused");
        return ready();
    }
    let question = permission::Question {
        title: format!("“{}” Would Like to Use Bluetooth", permission::game_name()),
        message: reason,
    };
    permission::request_explained(SERVICE, question, move |_| ready());
}

/// Sets a manager's state and tells its delegate, on its queue.
fn report(manager: Manager, state: u64) {
    let message = if manager.central {
        "centralManagerDidUpdateState:"
    } else {
        "peripheralManagerDidUpdateState:"
    };
    on_queue(manager.queue, &[manager.object], move || {
        property_set(manager.object, "state", state);
        tell_delegate(manager.object, message, &[]);
    });
}

// ----- The queue -----

/// Runs `work` on a manager's queue (nil: the main one), with `held` kept alive until then.
fn on_queue(queue: Id, held: &[Id], work: impl FnOnce() + Send + 'static) {
    let held: Vec<Id> = held.iter().copied().filter(|&object| object != 0).collect();
    for &object in &held {
        counted::retain(object);
    }
    game_controller::dispatch_on_queue(
        queue,
        Box::new(move || {
            work();
            held.into_iter().for_each(counted::release);
        }),
    );
}

/// Sends the object's delegate a message whose first argument is the object.
fn tell_delegate(object: Id, message: &str, rest: &[usize]) {
    let delegate = property_get(object, "delegate").unwrap_or(0) as Id;
    let mut arguments = vec![object];
    arguments.extend_from_slice(rest);
    tell(delegate, message, &arguments);
}

// ----- News -----

/// News comes on the app's threads: it is taken up on the game's main thread, in the order it came.
fn heard(news: &News) {
    let news = News {
        service: news.service.clone(),
        event: news.event.clone(),
        words: news.words.clone(),
        bytes: news.bytes.clone(),
    };
    later(move || take(&news));
}

fn take(news: &News) {
    match news.event.as_str() {
        "state" => {
            let managers = known().clone();
            let state = state_now();
            if state != POWERED_ON {
                peripheral::lost_all();
            }
            managers.into_iter().for_each(|manager| report(manager, state));
        }
        "found" | "connected" | "failed" | "disconnected" => central::heard(news),
        "services" | "value" | "written" | "notifying" | "rssi" | "descvalue" | "descwritten" | "mtu" => {
            peripheral::heard(news)
        }
        _ => server::heard(news),
    }
}

// ----- What the parts share -----

/// A new object of a class, owned by the caller.
fn new_of(class: &str) -> Id {
    let made = runtime::send(runtime::class_named(class), "alloc", &[]);
    runtime::send(made, "init", &[])
}

fn word(news: &News, place: usize) -> &str {
    news.words.get(place).map_or("", String::as_str)
}

fn number(news: &News, place: usize) -> i64 {
    word(news, place).parse().unwrap_or(0)
}

/// An `NSError` of this domain and code, owned by the caller; nil for code 0.
fn error(domain: &str, code: i64) -> Id {
    if code == 0 {
        return 0;
    }
    let why = match (domain, code) {
        ("CBErrorDomain", 6) => "The connection has timed out unexpectedly.",
        ("CBErrorDomain", 7) => "The specified device has disconnected from us.",
        ("CBErrorDomain", _) => "Peer removed pairing information or the connection failed.",
        _ => "Unknown ATT error.",
    };
    extras::error(domain, code as isize, why)
}

/// The identifier a game gets for a device: the same each time, and not its address.
fn identifier_of(address: &str) -> String {
    let hash = |seed: u64| {
        let text = format!("{}{address}", permission::game_name());
        text.bytes().fold(seed, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3)
        })
    };
    let (high, low) = (hash(0xCBF2_9CE4_8422_2325), hash(0x9E37_79B9_7F4A_7C15));
    format!(
        "{:08X}-{:04X}-{:04X}-{:04X}-{:012X}",
        high >> 32,
        (high >> 16) & 0xFFFF,
        high & 0xFFFF,
        low >> 48,
        low & 0xFFFF_FFFF_FFFF
    )
}

/// An `NSUUID` of a text, owned by the caller.
fn nsuuid(text: &str) -> Id {
    let made = runtime::send(runtime::class_named("NSUUID"), "alloc", &[]);
    let text = string::make(text);
    let made = runtime::send(made, "initWithUUIDString:", &[text]);
    counted::release(text);
    made
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len() / 2)
        .filter_map(|place| u8::from_str_radix(text.get(place * 2..place * 2 + 2)?, 16).ok())
        .collect()
}

/// The bytes of the `NSData` a method of an object answers.
fn bytes_of(object: Id, name: &str) -> Vec<u8> {
    match object {
        0 => Vec::new(),
        object => data::bytes(runtime::send(object, name, &[])),
    }
}
