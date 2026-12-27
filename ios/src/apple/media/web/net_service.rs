//! Foundation `NSNetService`: publishing and finding a Bonjour service by name.
//!
//! Used by `super::register`. There is no multicast discovery here: services live in the same
//! in-process directory as `CFNetService` (`super::network_services`), so a game finds what it
//! published itself and no other device. `NSStream` has no sockets here, so publishing with
//! `NSNetServiceListenForConnections` fails and `getInputStream:outputStream:` answers NO.
//!
//! Uses `super::{network_constants, network_services, service_text_records}`,
//! `crate::apple::core_data::{collections, data, run_loop, string}`,
//! `crate::apple::shared::{counted, object}`, and `crate::apple_objects::runtime`.
//!
//! Main parts, in order: error codes and the state table, `register`, creation and properties,
//! the TXT record, publishing, resolving, stopping and monitoring.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

use super::network_constants::ERROR_DOMAIN_NET_SERVICES;
use super::network_services::{directory, loopback_sockaddr, RegisteredRecord};
use super::service_text_records;
use crate::apple::core_data::run_loop::{self, Work};
use crate::apple::core_data::{collections, data, string};
use crate::apple::shared::counted;
use crate::apple::shared::game_objects::note_named;
use crate::apple::shared::object::{class_methods, define_class, methods};
use crate::apple_objects::runtime::{self, Class, Id, Sel};

const INSTANCE_SIZE: usize = 8;
const LOCAL_DOMAIN: &str = "local.";
const PUBLISHED_HOST: &str = "localhost.";

const OPTION_NO_AUTO_RENAME: usize = 1 << 0;
const OPTION_LISTEN_FOR_CONNECTIONS: usize = 1 << 1;

/// `NSNetServicesError` values.
const UNKNOWN_ERROR: isize = -72000;
const COLLISION_ERROR: isize = -72001;
const ACTIVITY_IN_PROGRESS: isize = -72003;
const BAD_ARGUMENT: isize = -72004;
const TIMEOUT_ERROR: isize = -72007;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    Idle,
    Publishing,
    Published,
    Resolving,
}

#[derive(Default)]
struct Service {
    domain: String,
    kind: String,
    name: String,
    port: isize,
    delegate: Id,
    run_loop: Id,
    host: Option<String>,
    addresses: Vec<Vec<u8>>,
    /// A retained `NSData`, or 0.
    text_record: Id,
    includes_peer_to_peer: bool,
    monitoring: bool,
    phase: Phase,
    /// Raised by `stop` so that answers still on their way are dropped.
    generation: u64,
}

impl Service {
    fn directory_domain(&self) -> String {
        match self.domain.as_str() {
            "" => LOCAL_DOMAIN.to_string(),
            domain => domain.to_string(),
        }
    }

    fn matches(&self, record: &RegisteredRecord) -> bool {
        record.domain == self.directory_domain() && record.service_type == self.kind && record.name == self.name
    }
}

static SERVICES: Mutex<Option<HashMap<Id, Service>>> = Mutex::new(None);

/// Registers `NSNetService`.
pub(super) fn register() {
    let class = define_class("NSNetService", "NSObject", INSTANCE_SIZE);
    class_methods(
        class,
        &[
            ("dataFromTXTRecordDictionary:", data_from_dictionary as usize),
            ("dictionaryFromTXTRecordData:", dictionary_from_data as usize),
        ],
    );
    methods(
        class,
        &[
            ("initWithDomain:type:name:port:", init_with_port as usize),
            ("initWithDomain:type:name:", init_to_resolve as usize),
            ("domain", domain as usize),
            ("type", kind as usize),
            ("name", name as usize),
            ("port", port as usize),
            ("hostName", host_name as usize),
            ("addresses", addresses as usize),
            ("delegate", delegate as usize),
            ("setDelegate:", set_delegate as usize),
            ("includesPeerToPeer", includes_peer as usize),
            ("setIncludesPeerToPeer:", set_includes_peer as usize),
            ("scheduleInRunLoop:forMode:", schedule as usize),
            ("removeFromRunLoop:forMode:", unschedule as usize),
            ("TXTRecordData", text_record as usize),
            ("setTXTRecordData:", set_text_record as usize),
            ("publish", publish as usize),
            ("publishWithOptions:", publish_with_options as usize),
            ("resolve", resolve as usize),
            ("resolveWithTimeout:", resolve_with_timeout as usize),
            ("stop", stop as usize),
            ("startMonitoring", start_monitoring as usize),
            ("stopMonitoring", stop_monitoring as usize),
            ("getInputStream:outputStream:", get_streams as usize),
        ],
    );
}

fn table() -> MutexGuard<'static, Option<HashMap<Id, Service>>> {
    SERVICES.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Runs `action` on the service's state. `action` must not call the game.
fn with<R>(this: Id, action: impl FnOnce(&mut Service) -> R) -> R {
    action(table().get_or_insert_with(HashMap::new).entry(this).or_default())
}

fn text_or_empty(text: Id) -> String {
    match text {
        0 => String::new(),
        text => string::get(text),
    }
}

fn current_run_loop() -> Id {
    runtime::send(runtime::class_named("NSRunLoop"), "currentRunLoop", &[])
}

extern "C" fn init_with_port(this: Id, _: Sel, domain: Id, kind: Id, name: Id, port: i32) -> Id {
    let run_loop = current_run_loop();
    let (domain, kind, name) = (text_or_empty(domain), text_or_empty(kind), text_or_empty(name));
    with(this, |service| {
        service.domain = domain;
        service.kind = kind;
        service.name = name;
        service.port = port as isize;
        service.run_loop = run_loop;
    });
    this
}

extern "C" fn init_to_resolve(this: Id, selector: Sel, domain: Id, kind: Id, name: Id) -> Id {
    init_with_port(this, selector, domain, kind, name, -1)
}

extern "C" fn domain(this: Id, _: Sel) -> Id {
    string::make(&with(this, |service| service.domain.clone()))
}

extern "C" fn kind(this: Id, _: Sel) -> Id {
    string::make(&with(this, |service| service.kind.clone()))
}

extern "C" fn name(this: Id, _: Sel) -> Id {
    string::make(&with(this, |service| service.name.clone()))
}

extern "C" fn port(this: Id, _: Sel) -> isize {
    with(this, |service| service.port)
}

extern "C" fn host_name(this: Id, _: Sel) -> Id {
    with(this, |service| service.host.clone()).map_or(0, |host| string::make(&host))
}

extern "C" fn addresses(this: Id, _: Sel) -> Id {
    let addresses = with(this, |service| service.addresses.clone());
    if addresses.is_empty() {
        return 0;
    }
    let items: Vec<Id> = addresses.iter().map(|bytes| data::make(bytes)).collect();
    let array = collections::array_from(&items);
    items.into_iter().for_each(counted::release);
    counted::autorelease(array)
}

extern "C" fn delegate(this: Id, _: Sel) -> Id {
    with(this, |service| service.delegate)
}

extern "C" fn set_delegate(this: Id, _: Sel, delegate: Id) {
    note_named(delegate);
    with(this, |service| service.delegate = delegate);
}

extern "C" fn includes_peer(this: Id, _: Sel) -> bool {
    with(this, |service| service.includes_peer_to_peer)
}

extern "C" fn set_includes_peer(this: Id, _: Sel, includes: bool) {
    with(this, |service| service.includes_peer_to_peer = includes);
}

extern "C" fn schedule(this: Id, _: Sel, run_loop: Id, _mode: Id) {
    with(this, |service| service.run_loop = run_loop);
}

/// Taken off its run loop, the service answers on the main one.
extern "C" fn unschedule(this: Id, _: Sel, run_loop: Id, _mode: Id) {
    with(this, |service| {
        if service.run_loop == run_loop {
            service.run_loop = 0;
        }
    });
}

extern "C" fn data_from_dictionary(_: Class, _: Sel, dictionary: Id) -> Id {
    let made = service_text_records::create_record_with_dictionary(0, dictionary);
    if made == 0 {
        return 0;
    }
    counted::autorelease(made)
}

extern "C" fn dictionary_from_data(_: Class, _: Sel, record: Id) -> Id {
    let made = service_text_records::create_dictionary_with_record(0, record);
    if made == 0 {
        return 0;
    }
    counted::autorelease(made)
}

extern "C" fn text_record(this: Id, _: Sel) -> Id {
    with(this, |service| service.text_record)
}

/// Data that is not a TXT record is refused. Watchers of the same published service hear of it.
extern "C" fn set_text_record(this: Id, _: Sel, record: Id) -> bool {
    if record != 0 {
        let parsed = service_text_records::create_dictionary_with_record(0, record);
        if parsed == 0 {
            return false;
        }
        counted::release(parsed);
        counted::keep(record);
    }
    let (old, published) = with(this, |service| {
        let old = std::mem::replace(&mut service.text_record, record);
        let published = (service.phase == Phase::Published)
            .then(|| (service.directory_domain(), service.kind.clone(), service.name.clone()));
        (old, published)
    });
    if old != 0 {
        counted::release(old);
    }
    if let Some((domain, kind, name)) = published {
        publish_text_record(&domain, &kind, &name, record);
    }
    true
}

/// Puts the new record in the directory and tells every service watching that name.
fn publish_text_record(domain: &str, kind: &str, name: &str, record: Id) {
    let bytes = if record == 0 { Vec::new() } else { data::bytes(record) };
    let same =
        |entry: &&mut RegisteredRecord| entry.domain == domain && entry.service_type == kind && entry.name == name;
    if let Some(entry) = directory()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .iter_mut()
        .find(same)
    {
        entry.text_record_data = bytes.clone();
    }
    let watchers: Vec<Id> = table()
        .iter()
        .flatten()
        .filter(|(_, service)| {
            service.monitoring && service.directory_domain() == domain && service.kind == kind && service.name == name
        })
        .map(|(&watcher, _)| watcher)
        .collect();
    for watcher in watchers {
        report_text_record(watcher, bytes.clone());
    }
}

fn report_text_record(this: Id, bytes: Vec<u8>) {
    later(this, move || {
        if !with(this, |service| service.monitoring) {
            return;
        }
        let record = data::make(&bytes);
        counted::keep(record);
        let old = with(this, |service| std::mem::replace(&mut service.text_record, record));
        if old != 0 {
            counted::release(old);
        }
        tell(this, "netService:didUpdateTXTRecordData:", &[record]);
        counted::release(record);
    });
}

/// Runs `action` on the service's run loop unless `stop` comes first.
fn later(this: Id, action: impl FnOnce() + Send + 'static) {
    let (run_loop, generation) = with(this, |service| (service.run_loop, service.generation));
    let work = Work::Native(Box::new(move || {
        if with(this, |service| service.generation) == generation {
            action();
        }
    }));
    run_loop::post_to_object(run_loop, work);
}

/// Sends a delegate message whose first argument is the service, if the delegate has it.
fn tell(this: Id, message: &str, more: &[Id]) {
    let delegate = with(this, |service| service.delegate);
    if delegate == 0 || !runtime::responds(delegate, message) {
        return;
    }
    let mut arguments = vec![this];
    arguments.extend_from_slice(more);
    runtime::send(delegate, message, &arguments);
}

fn tell_failure(this: Id, message: &str, code: isize) {
    let number = |value: isize| {
        runtime::send(
            runtime::class_named("NSNumber"),
            "numberWithInteger:",
            &[value as usize],
        )
    };
    let details = collections::dictionary_from(&[
        (string::hand_out("NSNetServicesErrorCode"), number(code)),
        (
            string::hand_out("NSNetServicesErrorDomain"),
            number(ERROR_DOMAIN_NET_SERVICES as isize),
        ),
    ]);
    tell(this, message, &[counted::autorelease(details)]);
}

fn fail_later(this: Id, message: &'static str, code: isize) {
    later(this, move || tell_failure(this, message, code));
}

extern "C" fn publish(this: Id, selector: Sel) {
    publish_with_options(this, selector, 0);
}

extern "C" fn publish_with_options(this: Id, _: Sel, options: usize) {
    const FAILED: &str = "netService:didNotPublish:";
    let busy = with(this, |service| {
        let busy = service.phase != Phase::Idle;
        if !busy {
            service.phase = Phase::Publishing;
        }
        busy
    });
    if busy {
        return fail_later(this, FAILED, ACTIVITY_IN_PROGRESS);
    }
    later(this, move || {
        tell(this, "netServiceWillPublish:", &[]);
        match enter_in_directory(this, options) {
            Ok(()) => later(this, move || tell(this, "netServiceDidPublish:", &[])),
            Err(code) => {
                with(this, |service| service.phase = Phase::Idle);
                tell_failure(this, FAILED, code);
            }
        }
    });
}

/// An unnamed service takes the device's name, and a taken name gets a number after it.
fn enter_in_directory(this: Id, options: usize) -> Result<(), isize> {
    if options & OPTION_LISTEN_FOR_CONNECTIONS != 0 {
        return Err(UNKNOWN_ERROR);
    }
    let device = runtime::send(runtime::class_named("UIDevice"), "currentDevice", &[]);
    let device_name = string::get(runtime::send(device, "name", &[]));
    let record_bytes = match with(this, |service| service.text_record) {
        0 => Vec::new(),
        record => data::bytes(record),
    };
    with(this, |service| {
        let port = i32::try_from(service.port).unwrap_or(-1);
        if service.kind.is_empty() || port < 0 {
            return Err(BAD_ARGUMENT);
        }
        let wanted = match service.name.as_str() {
            "" => device_name,
            name => name.to_string(),
        };
        let domain = service.directory_domain();
        let mut records = directory().lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let taken = |name: &str| {
            records
                .iter()
                .any(|record| record.domain == domain && record.service_type == service.kind && record.name == name)
        };
        let mut chosen = wanted.clone();
        if taken(&chosen) {
            if options & OPTION_NO_AUTO_RENAME != 0 {
                return Err(COLLISION_ERROR);
            }
            let mut number = 2;
            while taken(&chosen) {
                chosen = format!("{wanted} ({number})");
                number += 1;
            }
        }
        records.push(RegisteredRecord {
            domain: domain.clone(),
            service_type: service.kind.clone(),
            name: chosen.clone(),
            port,
            target_host: PUBLISHED_HOST.to_string(),
            text_record_data: record_bytes,
        });
        service.domain = domain;
        service.name = chosen;
        service.host = Some(PUBLISHED_HOST.to_string());
        service.addresses = vec![loopback_sockaddr(port)];
        service.phase = Phase::Published;
        Ok(())
    })
}

extern "C" fn resolve(this: Id, selector: Sel) {
    resolve_with_timeout(this, selector, 0.0);
}

/// A timeout of 0 keeps looking until `stop`, so an unknown name is then never answered.
extern "C" fn resolve_with_timeout(this: Id, _: Sel, timeout: f64) {
    const FAILED: &str = "netService:didNotResolve:";
    let busy = with(this, |service| {
        let busy = service.phase != Phase::Idle;
        if !busy {
            service.phase = Phase::Resolving;
        }
        busy
    });
    if busy {
        return fail_later(this, FAILED, ACTIVITY_IN_PROGRESS);
    }
    later(this, move || {
        tell(this, "netServiceWillResolve:", &[]);
        if answer_resolve(this) || timeout <= 0.0 {
            return;
        }
        let generation = with(this, |service| service.generation);
        run_loop::post_after(
            timeout,
            Box::new(move || {
                let waiting = with(this, |service| {
                    service.generation == generation && service.phase == Phase::Resolving
                });
                if waiting && !answer_resolve(this) {
                    with(this, |service| service.phase = Phase::Idle);
                    fail_later(this, FAILED, TIMEOUT_ERROR);
                }
            }),
        );
    });
}

/// Fills the service in from the directory and tells the delegate, if the name is there.
fn answer_resolve(this: Id) -> bool {
    let found = with(this, |service| {
        directory()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .find(|record| service.matches(record))
            .cloned()
    });
    let Some(record) = found else {
        return false;
    };
    let text = data::make(&record.text_record_data);
    let old = with(this, |service| {
        service.port = record.port as isize;
        service.host = Some(record.target_host.clone());
        service.addresses = vec![loopback_sockaddr(record.port)];
        service.phase = Phase::Idle;
        std::mem::replace(&mut service.text_record, text)
    });
    if old != 0 {
        counted::release(old);
    }
    later(this, move || tell(this, "netServiceDidResolveAddress:", &[]));
    true
}

extern "C" fn stop(this: Id, _: Sel) {
    let (phase, published) = with(this, |service| {
        let phase = std::mem::take(&mut service.phase);
        service.generation += 1;
        let published = (phase == Phase::Published)
            .then(|| (service.directory_domain(), service.kind.clone(), service.name.clone()));
        (phase, published)
    });
    if let Some((domain, kind, name)) = published {
        directory()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .retain(|record| !(record.domain == domain && record.service_type == kind && record.name == name));
    }
    if phase != Phase::Idle {
        later(this, move || tell(this, "netServiceDidStop:", &[]));
    }
}

extern "C" fn start_monitoring(this: Id, _: Sel) {
    let found = with(this, |service| {
        service.monitoring = true;
        directory()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .find(|record| service.matches(record))
            .map(|record| record.text_record_data.clone())
    });
    if let Some(bytes) = found {
        report_text_record(this, bytes);
    }
}

extern "C" fn stop_monitoring(this: Id, _: Sel) {
    with(this, |service| service.monitoring = false);
}

/// There are no network streams to give.
extern "C" fn get_streams(_: Id, _: Sel, input: *mut Id, output: *mut Id) -> bool {
    for stream in [input, output] {
        if !stream.is_null() {
            unsafe { *stream = 0 };
        }
    }
    false
}
